//! What the machine and Kimochi were doing, every few seconds, while verbose logging is on
//! (`debug_report::heartbeat`): for reports of the whole computer freezing, where the last
//! records before the gap are all there is to go on.
//!
//! Linux reads `/proc`: Kimochi's own CPU and memory, its child processes' (the web views, the
//! OCR engines) by name, and the system's free memory, swap and memory pressure. Elsewhere a
//! sample is empty and the heartbeat carries only its timing and counts.
// The `/proc` parsers are used by Linux's `sample` only; elsewhere just the tests call them.
#![cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]
use serde_json::{json, Map, Value};

/// `utime + stime` (fields 14 and 15) and the parent pid (field 4) from `/proc/<pid>/stat`.
/// The command name (field 2) may hold spaces and parentheses, so fields count from its last `)`.
pub fn parse_stat(stat: &str) -> Option<(String, u32, u64)> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let name = stat.get(open + 1..close)?.to_string();
    let rest: Vec<&str> = stat.get(close + 1..)?.split_whitespace().collect();
    // rest[0] is field 3 (state), so field n is rest[n - 3].
    let ppid = rest.get(1)?.parse().ok()?;
    let utime: u64 = rest.get(11)?.parse().ok()?;
    let stime: u64 = rest.get(12)?.parse().ok()?;
    Some((name, ppid, utime + stime))
}

/// `VmRSS` and `Threads` from `/proc/<pid>/status`.
pub fn parse_status(status: &str) -> (u64, u64) {
    let field = |key: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
            .unwrap_or(0)
    };
    (field("VmRSS:"), field("Threads:"))
}

/// What Kimochi's own resident memory is made of, from `/proc/self/status`, in MB: `anonMb`
/// (heap and anonymous mappings: what malloc hands out), `fileMb` (mapped files: libraries,
/// models), `shmemMb` (shared memory: Wayland and PipeWire buffers, memfds) and `swapMb` (what
/// was pushed out). A leak shows in the one that grows (#420).
pub fn parse_status_memory(status: &str) -> Value {
    let mb = |key: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
            .map(|kb| kb / 1024)
    };
    json!({
        "anonMb": mb("RssAnon:"),
        "fileMb": mb("RssFile:"),
        "shmemMb": mb("RssShmem:"),
        "swapMb": mb("VmSwap:"),
    })
}

/// Resident memory by mapping, from `/proc/self/smaps`, largest first, in kB: `[heap]`,
/// `[anon]` (anonymous mappings: big malloc blocks, thread stacks, GPU staging), `memfd:…`
/// (shared buffers from PipeWire or Wayland), `/dev/dri/…` (GPU memory mapped in), and files by
/// name. Swapped-out pages count too (`Swap:`), so a mapping that grew into swap still shows.
pub fn group_smaps(smaps: &str) -> Vec<(String, u64)> {
    use std::collections::HashMap;
    let mut groups: HashMap<String, u64> = HashMap::new();
    let mut current: Option<String> = None;
    for line in smaps.lines() {
        let mut fields = line.split_whitespace();
        let first = fields.next().unwrap_or("");
        // A mapping's header: `start-end perms offset dev inode [path]`.
        if first.contains('-') && first.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            let path: Vec<&str> = fields.skip(4).collect();
            let path = path.join(" ");
            let path = path.strip_suffix(" (deleted)").unwrap_or(&path);
            let name = match path {
                "" => "[anon]".to_string(),
                p if p.starts_with('[') => p.to_string(),
                // memfd names say who made them (`memfd:pipewire-memfd`, `memfd:wayland-shm`).
                p if p.starts_with("/memfd:") => p[1..].to_string(),
                p if p.starts_with("/dev/") => p.to_string(),
                p => p.rsplit('/').next().unwrap_or(p).to_string(),
            };
            current = Some(name);
            continue;
        }
        if first == "Rss:" || first == "Swap:" {
            if let (Some(name), Some(kb)) = (&current, fields.next().and_then(|v| v.parse::<u64>().ok())) {
                *groups.entry(name.clone()).or_default() += kb;
            }
        }
    }
    let mut groups: Vec<(String, u64)> = groups.into_iter().filter(|(_, kb)| *kb > 0).collect();
    groups.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    groups
}

/// The resident set of this process in kB, from `/proc/self/statm` (cheap: one short read).
#[cfg(target_os = "linux")]
pub fn own_rss_kb() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf has no preconditions.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    Some(pages * u64::try_from(page).ok().filter(|p| *p > 0).unwrap_or(4096) / 1024)
}

/// glibc's own account of the heap, in MB: `arenaMb` (taken with brk), `mmapMb` (large blocks
/// in mappings of their own), `inUseMb` (handed out and not freed) and `freeMb` (kept for reuse).
/// Growth in `inUseMb` is allocations nobody frees; RSS growth without it is outside malloc
/// (GPU, shared buffers, a library's own mappings).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn malloc_info() -> Value {
    // SAFETY: mallinfo2 only reads glibc's allocator statistics.
    let info = unsafe { libc::mallinfo2() };
    let mb = |bytes: usize| bytes / (1024 * 1024);
    json!({
        "arenaMb": mb(info.arena),
        "mmapMb": mb(info.hblkhd),
        "inUseMb": mb(info.uordblks + info.hblkhd),
        "freeMb": mb(info.fordblks),
    })
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn malloc_info() -> Value {
    Value::Null
}

/// Kimochi's threads by name with their CPU since the last reading, busiest first. Threads of one
/// pool share a name (`tokio-runtime-w`) and are summed, with how many there are.
pub fn busiest_threads(
    now: &[(u32, String, u64)],
    before: &std::collections::HashMap<u32, u64>,
    elapsed_ms: u64,
) -> Value {
    use std::collections::BTreeMap;
    let mut by_name: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for (tid, name, ticks) in now {
        let cpu = before.get(tid).map_or(0, |b| cpu_percent(*b, *ticks, elapsed_ms, 100));
        let slot = by_name.entry(name.as_str()).or_default();
        slot.0 += cpu;
        slot.1 += 1;
    }
    let mut rows: Vec<(&str, u64, u64)> = by_name.into_iter().map(|(n, (cpu, count))| (n, cpu, count)).collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    Value::Array(
        rows.into_iter()
            .filter(|(_, cpu, _)| *cpu > 0)
            .take(8)
            .map(|(name, cpu, n)| json!({ "name": name, "cpu": cpu, "n": n }))
            .collect(),
    )
}

/// The capture counters' change since `before` (`pwThreads` is how many run now, not a change).
pub fn counter_delta(now: &Value, before: Option<&Value>) -> Value {
    let Some(now) = now.as_object() else { return Value::Null };
    let mut out = Map::new();
    for (key, value) in now {
        let current = value.as_u64().unwrap_or(0);
        let delta = if key == "pwThreads" {
            current
        } else {
            current.saturating_sub(before.and_then(|b| b.get(key)).and_then(Value::as_u64).unwrap_or(0))
        };
        out.insert(key.clone(), json!(delta));
    }
    Value::Object(out)
}

/// The `/proc/meminfo` fields a freeze report needs, in MB.
pub fn parse_meminfo(meminfo: &str) -> Value {
    let kb = |key: &str| {
        meminfo
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
    };
    let mb = |key: &str| kb(key).map(|v| v / 1024);
    json!({
        "totalMb": mb("MemTotal"),
        "availableMb": mb("MemAvailable"),
        "swapTotalMb": mb("SwapTotal"),
        "swapFreeMb": mb("SwapFree"),
    })
}

/// `avg10` of the `some` line of `/proc/pressure/<resource>`: the share of the last ten seconds
/// in which at least one task waited on it. Memory pressure climbing toward 100 is a machine
/// thrashing on swap.
pub fn parse_pressure(pressure: &str) -> Option<f64> {
    pressure
        .lines()
        .find(|line| line.starts_with("some"))?
        .split_whitespace()
        .find_map(|field| field.strip_prefix("avg10="))?
        .parse()
        .ok()
}

/// CPU use between two readings, as a percentage of one core (400 is four cores flat out).
pub fn cpu_percent(before: u64, after: u64, elapsed_ms: u64, ticks_per_second: u64) -> u64 {
    if elapsed_ms == 0 || after < before {
        return 0;
    }
    (after - before) * 100_000 / ticks_per_second.max(1) / elapsed_ms
}

/// Takes samples and remembers the previous one, so each reports CPU since the last.
#[derive(Default)]
pub struct Sampler {
    previous: Option<Reading>,
    /// Kimochi's own threads' CPU ticks at the last reading, by thread id, and when.
    threads: Option<Reading>,
    /// The capture counters at the last `vitals`.
    capture: Option<Value>,
}

/// When a sample was taken, and each process's CPU ticks then, by pid.
type Reading = (std::time::Instant, std::collections::HashMap<u32, u64>);

impl Sampler {
    /// Kimochi and its children, and the system, now; `Value::Null` where `/proc` isn't.
    #[cfg(target_os = "linux")]
    pub fn sample(&mut self) -> Value {
        use std::collections::HashMap;
        let read = |path: &str| std::fs::read_to_string(path).ok();
        let me = std::process::id();
        let now = std::time::Instant::now();
        // Kimochi and its direct children: the web views and engines it started.
        let mut processes: HashMap<u32, (String, u64, u64, u64)> = HashMap::new();
        if let Ok(entries) = std::fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
                let Some((name, ppid, ticks)) = read(&format!("/proc/{pid}/stat")).as_deref().and_then(parse_stat)
                else {
                    continue;
                };
                if pid != me && ppid != me {
                    continue;
                }
                let (rss, threads) = read(&format!("/proc/{pid}/status")).as_deref().map_or((0, 0), parse_status);
                processes.insert(pid, (name, ticks, rss, threads));
            }
        }
        let elapsed = self.previous.as_ref().map(|(at, _)| now.duration_since(*at).as_millis() as u64);
        let cpu = |pid: u32, ticks: u64| -> Option<u64> {
            let before = self.previous.as_ref()?.1.get(&pid)?;
            Some(cpu_percent(*before, ticks, elapsed?, 100))
        };
        let mut children: Map<String, Value> = Map::new();
        let mut own = json!(null);
        for (&pid, (name, ticks, rss, threads)) in &processes {
            let entry = json!({ "cpu": cpu(pid, *ticks), "rssMb": rss / 1024, "threads": threads });
            if pid == me {
                own = entry;
            } else {
                // Several web views share a name: summed, with how many there are.
                let slot = children.entry(name.clone()).or_insert_with(|| json!({ "n": 0, "cpu": 0, "rssMb": 0 }));
                slot["n"] = json!(slot["n"].as_u64().unwrap_or(0) + 1);
                slot["cpu"] = json!(slot["cpu"].as_u64().unwrap_or(0) + cpu(pid, *ticks).unwrap_or(0));
                slot["rssMb"] = json!(slot["rssMb"].as_u64().unwrap_or(0) + rss / 1024);
            }
        }
        self.previous = Some((now, processes.iter().map(|(&pid, (_, ticks, ..))| (pid, *ticks)).collect()));
        let load: Vec<f64> = read("/proc/loadavg")
            .map(|l| l.split_whitespace().take(3).filter_map(|v| v.parse().ok()).collect())
            .unwrap_or_default();
        if let (Some(object), Some(status)) = (own.as_object_mut(), read("/proc/self/status")) {
            object.insert("memory".into(), parse_status_memory(&status));
            object.insert("busiest".into(), self.busiest());
        }
        let capture = kimochi_capture::counters::snapshot();
        let capture_delta = counter_delta(&capture, self.capture.as_ref());
        self.capture = Some(capture);
        json!({
            "kimochi": own,
            "capture": capture_delta,
            "children": children,
            "memory": read("/proc/meminfo").as_deref().map_or(json!(null), parse_meminfo),
            "pressure": {
                "memory": read("/proc/pressure/memory").as_deref().and_then(parse_pressure),
                "cpu": read("/proc/pressure/cpu").as_deref().and_then(parse_pressure),
                "io": read("/proc/pressure/io").as_deref().and_then(parse_pressure),
            },
            "load": load,
        })
    }

    /// Kimochi's busiest threads since the last reading (see [`busiest_threads`]).
    #[cfg(target_os = "linux")]
    fn busiest(&mut self) -> Value {
        let now = std::time::Instant::now();
        let mut threads: Vec<(u32, String, u64)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/proc/self/task") {
            for entry in entries.flatten() {
                let Some(tid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
                let stat = std::fs::read_to_string(entry.path().join("stat")).ok();
                if let Some((name, _, ticks)) = stat.as_deref().and_then(parse_stat) {
                    threads.push((tid, name, ticks));
                }
            }
        }
        let busiest = match &self.threads {
            Some((at, before)) => busiest_threads(&threads, before, now.duration_since(*at).as_millis() as u64),
            None => Value::Array(Vec::new()),
        };
        self.threads = Some((now, threads.into_iter().map(|(tid, _, ticks)| (tid, ticks)).collect()));
        busiest
    }

    /// Where Kimochi's memory is, in detail, for a `memory-surge` record: resident memory by
    /// mapping (`group_smaps`, the largest dozen), glibc's heap account, the memory kinds, the
    /// busiest threads since the last reading and the capture counters since the last `vitals`.
    /// Heavier than a sample (it reads every mapping), so only taken when memory jumps.
    #[cfg(target_os = "linux")]
    pub fn surge(&mut self) -> Value {
        let mappings: Vec<Value> = std::fs::read_to_string("/proc/self/smaps")
            .map(|smaps| {
                group_smaps(&smaps)
                    .into_iter()
                    .take(12)
                    .map(|(name, kb)| json!({ "name": name, "mb": kb / 1024 }))
                    .collect()
            })
            .unwrap_or_default();
        json!({
            "memory": std::fs::read_to_string("/proc/self/status").as_deref().map_or(Value::Null, parse_status_memory),
            "malloc": malloc_info(),
            "mappings": mappings,
            "busiest": self.busiest(),
            "capture": counter_delta(&kimochi_capture::counters::snapshot(), self.capture.as_ref()),
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn sample(&mut self) -> Value {
        let _ = (&self.previous, &self.threads, &self.capture);
        Value::Null
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_fields_count_from_the_last_parenthesis() {
        let stat = "4242 (Web (Content) x) S 4000 4242 4242 0 -1 4194560 100 0 0 0 1500 250 0 0 20 0 30 0 99 0 0";
        assert_eq!(parse_stat(stat), Some(("Web (Content) x".into(), 4000, 1750)));
        assert_eq!(parse_stat("garbage"), None);
    }

    #[test]
    fn status_meminfo_and_pressure_are_read() {
        assert_eq!(parse_status("Name:\tk\nVmRSS:\t  204800 kB\nThreads:\t31\n"), (204800, 31));
        let mem = parse_meminfo(
            "MemTotal:       16000000 kB\nMemAvailable:    1024000 kB\nSwapTotal: 1048576 kB\nSwapFree: 0 kB\n",
        );
        assert_eq!(mem["totalMb"], 15625);
        assert_eq!(mem["availableMb"], 1000);
        assert_eq!(mem["swapFreeMb"], 0);
        let pressure = "some avg10=42.50 avg60=10.00 avg300=1.00 total=1\nfull avg10=5.00 avg60=0 avg300=0 total=1\n";
        assert_eq!(parse_pressure(pressure), Some(42.5));
        assert_eq!(parse_pressure(""), None);
    }

    #[test]
    fn memory_kinds_come_from_status() {
        let status = "VmRSS:\t 3145728 kB\nRssAnon:\t 2097152 kB\nRssFile:\t 524288 kB\nRssShmem:\t 524288 kB\nVmSwap:\t 1024 kB\n";
        let m = parse_status_memory(status);
        assert_eq!(
            (m["anonMb"].as_u64(), m["fileMb"].as_u64(), m["shmemMb"].as_u64()),
            (Some(2048), Some(512), Some(512))
        );
        assert_eq!(m["swapMb"], 1);
        assert!(parse_status_memory("")["anonMb"].is_null());
    }

    #[test]
    fn smaps_group_by_mapping_largest_first() {
        let smaps = "\
55d0c0000000-55d0c8000000 rw-p 00000000 00:00 0                          [heap]
Rss:              131072 kB
Swap:                  0 kB
7f0000000000-7f0010000000 rw-p 00000000 00:00 0
Rss:              262144 kB
Swap:              65536 kB
7f0100000000-7f0101000000 rw-s 00000000 00:01 4242                       /memfd:pipewire-memfd (deleted)
Rss:               14400 kB
7f0200000000-7f0201000000 rw-s 00000000 00:01 4243                       /memfd:pipewire-memfd (deleted)
Rss:               14400 kB
7f0300000000-7f0300100000 r-xp 00000000 fd:00 99                         /usr/lib64/libwebkit2gtk-4.1.so.0.19.5
Rss:               40000 kB
7f0400000000-7f0400100000 rw-s 1a000000 00:06 512                        /dev/dri/renderD128
Rss:                   0 kB
";
        let groups = group_smaps(smaps);
        assert_eq!(
            groups,
            vec![
                ("[anon]".to_string(), 327680),
                ("[heap]".to_string(), 131072),
                ("libwebkit2gtk-4.1.so.0.19.5".to_string(), 40000),
                ("memfd:pipewire-memfd".to_string(), 28800),
            ],
            "swap counts, memfds add up, empty mappings drop"
        );
    }

    #[test]
    fn busiest_threads_sum_a_pool_and_skip_idle_ones() {
        let before: std::collections::HashMap<u32, u64> = [(1, 100), (2, 100), (3, 100), (4, 0)].into();
        let now = vec![
            (1, "kimochi-pw-nati".to_string(), 300),
            (2, "tokio-runtime-w".to_string(), 150),
            (3, "tokio-runtime-w".to_string(), 150),
            (4, "kimochi-vitals".to_string(), 0),
            (5, "new".to_string(), 50),
        ];
        let rows = busiest_threads(&now, &before, 1000);
        assert_eq!(
            rows,
            json!([{ "name": "kimochi-pw-nati", "cpu": 200, "n": 1 }, { "name": "tokio-runtime-w", "cpu": 100, "n": 2 }])
        );
    }

    #[test]
    fn counters_report_their_change_and_live_threads_as_they_are() {
        let before = json!({ "pwBuffers": 10, "pwThreads": 1, "conversions": 4 });
        let now = json!({ "pwBuffers": 70, "pwThreads": 1, "conversions": 4, "frameBytes": 5 });
        assert_eq!(
            counter_delta(&now, Some(&before)),
            json!({ "pwBuffers": 60, "pwThreads": 1, "conversions": 0, "frameBytes": 5 })
        );
        assert_eq!(counter_delta(&now, None)["pwBuffers"], 70);
    }

    #[test]
    fn cpu_is_a_share_of_one_core() {
        // 1000 ticks at 100 a second over 5 s: two cores' worth.
        assert_eq!(cpu_percent(0, 1000, 5000, 100), 200);
        assert_eq!(cpu_percent(10, 5, 5000, 100), 0);
        assert_eq!(cpu_percent(0, 10, 0, 100), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_sample_finds_this_process() {
        let mut sampler = Sampler::default();
        sampler.sample();
        let second = sampler.sample();
        assert!(second["kimochi"]["rssMb"].as_u64().is_some());
        assert!(second["kimochi"]["cpu"].as_u64().is_some());
        assert!(second["memory"]["totalMb"].as_u64().is_some_and(|mb| mb > 0));
        assert!(second["kimochi"]["memory"]["anonMb"].as_u64().is_some());
        assert!(second["capture"]["pwThreads"].as_u64().is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_surge_says_where_this_process_keeps_its_memory() {
        assert!(own_rss_kb().is_some_and(|kb| kb > 0));
        let detail = Sampler::default().surge();
        let mappings = detail["mappings"].as_array().expect("mappings");
        assert!(!mappings.is_empty() && mappings[0]["name"].is_string());
        assert!(detail["memory"]["anonMb"].as_u64().is_some());
        #[cfg(target_env = "gnu")]
        assert!(detail["malloc"]["inUseMb"].as_u64().is_some());
    }
}
