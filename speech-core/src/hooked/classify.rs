//! Which hooked clips are the voice, and which clip is each line's.
//!
//! Engines often open a new buffer, voice or source for every sound, so clips are judged in groups
//! (adapter, format, channel or the source's folder). A group is scored from what is known without
//! listening: names and channels (`voice`, `vo_`, `koe`, `ボイス` vs `bgm`, `se_`...), looping, clip
//! lengths, mono, and, with lines, how often its clips start just after a line appears (the
//! strongest signal: a VN starts the voice with the line).
use super::HookClip;
use crate::timeline::Line;
use serde::Serialize;
use std::collections::BTreeMap;

/// How long before a line's anchor its voice may start (the hook and the text hook see the same
/// moment from two sides), and before an OCR line with no appearance time (read late). Live
/// AdvHD and SiglusEngine voices start ~330 ms before the text hook delivers the line, now and
/// then 500-640 ms: the window starts at `LEAD_MS` and learns, down to `MIN_LEAD_MS`.
pub const LEAD_MS: f64 = 700.0;
pub const MIN_LEAD_MS: f64 = 400.0;
pub const OCR_LEAD_MS: f64 = 1600.0;
/// The lead never goes past this, however early a game's voices start before its text arrives.
pub const MAX_LEAD_MS: f64 = 1500.0;
/// How long after a line's anchor its voice may start, before the window adapts.
pub const LAG_MS: f64 = 1500.0;
/// The window's lag never goes past this, however late a game starts its voices.
pub const MAX_LAG_MS: f64 = 4000.0;

const VOICE_WORDS: &[&str] =
    &["voice", "/vo/", "vo_", "_vo", "koe", "/v/", "voc_", "vox", "serif", "セリフ", "ボイス", "音声"];
const NOT_VOICE_WORDS: &[&str] = &[
    "bgm", "music", "/bgs", "bgs_", "/me/", "/se/", "se_", "se0", "se1", "sfx", "sound/", "ambient", "amb_", "jingle",
    "/sys", "system", "click", "cursor", "decision", "buzzer", "cancel",
];

/// +1 when a name says voice, -1 when it says music or effects, 0 when it says nothing.
pub fn name_says(s: &str) -> i32 {
    let l = s.to_lowercase().replace('\\', "/");
    if VOICE_WORDS.iter().any(|w| l.contains(w)) {
        1
    } else if NOT_VOICE_WORDS.iter().any(|w| l.contains(w)) {
        -1
    } else {
        0
    }
}

pub(crate) fn clip_name(c: &HookClip) -> String {
    format!("{} {}", c.source.as_deref().unwrap_or(""), c.channel.as_deref().unwrap_or(""))
}

/// How long before `line`'s anchor its voice may start, with `lead` the window's (learned) lead.
/// How long after a line's anchor its voice may start. A hook line whose anchor the typing delay
/// moved back (`Hooked::typed`) may also have been skipped to its end (a click shows the rest at
/// once): its voice then started anywhere up to its arrival, so the window reaches that far
/// whatever the delay, from fully typed out to skipped at once.
pub fn lag(line: &Line, lag: f64) -> f64 {
    if line.ocr {
        return lag;
    }
    lag.max(line.ts - line.anchor() + SKIP_LAG_MS)
}
/// Past a skipped line's arrival, how late its voice may still start.
pub const SKIP_LAG_MS: f64 = 700.0;

pub fn lead(line: &Line, lead: f64) -> f64 {
    if line.ocr && line.appeared.is_none() {
        OCR_LEAD_MS.max(lead)
    } else {
        lead
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub group: String,
    /// 0..1: how likely the group is the voice.
    pub voice: f64,
    pub clips: usize,
    pub median_dur: f64,
    /// Its clips' names or channel say voice (no listening needed to trust it).
    pub named: bool,
    /// How many of its clips start with a line (0..1; 0 with no lines to judge by).
    pub with_lines: f64,
    pub reasons: Vec<String>,
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn near(start: f64, windows: &[(f64, f64, f64)]) -> bool {
    windows.iter().any(|(a, lead, lag)| start >= a - lead && start <= a + lag)
}

/// Two clips are one recording played twice: as long as each other to the millisecond, and as
/// loud where the adapter measured it (a stream cut short at its buffer's end, which many clips
/// share, is told apart by its loudness).
fn same_sound(a: &HookClip, b: &HookClip) -> bool {
    // Two files of their own: different names are different sounds, however close their lengths
    // (whole-file clips carry no loudness to tell them apart; two voice files 0.7 ms apart). A
    // numbered read from an archive (`z0001.ovk#3`) names the archive, not the sound: those are
    // told by length (live SiglusEngine: the same 0.41 s piece read from several archives).
    if let (Some(x), Some(y)) = (a.source.as_deref(), b.source.as_deref()) {
        if x != y && !x.contains('#') && !y.contains('#') {
            return false;
        }
    }
    // Pieces an adapter makes of one sound start together (`per_sound`): not the sound again.
    (a.start - b.start).abs() > ECHO_MS
        && a.dur > 0.0
        && (a.dur - b.dur).abs() < 0.002
        && match (a.rms, b.rms) {
            (Some(x), Some(y)) => (x - y).abs() <= 0.01 * x.max(y),
            (None, None) => true,
            _ => false,
        }
}

/// Whether `c` is a sound its group plays again (another of `clips` in its group is the same
/// recording): an effect, never a voice (`same_sound`).
pub fn repeated(c: &HookClip, clips: &[HookClip]) -> bool {
    let group = c.group();
    let itself = |o: &HookClip| o.seq == c.seq && o.stream == c.stream && o.start == c.start;
    clips.iter().any(|o| !itself(o) && o.group() == group && same_sound(c, o))
}

/// A sound played again at least this long after it ended is played again on its own: a loop
/// plays again as it ends.
const REPLAY_GAP_MS: f64 = 1000.0;
/// The shortest sound taken for a replayed line: clicks and blips played again are effects.
const REPLAY_MIN_S: f64 = 0.8;
/// How long before its line a replayed voice may first have started: a typed-out row arrives
/// seconds after its voice (KiriKiri), before the game's typing delay is known.
const REPLAY_LEAD_MS: f64 = 4000.0;

/// Whether `c` is a line's voice the reader played again (from the text box or the backlog): the
/// same recording (`same_sound`) as an earlier clip of its group that started with a line, played
/// again with no line of its own (none that arrived after the first play ended starts with it),
/// and not as the first play ended (a loop plays again as it ends). It says nothing about its
/// group: it is neither a sound played again (an effect) nor a voice of its own, and is left out
/// of both (live KiriKiri: one line's voice replayed twice scored the voice stream 0.005, and
/// the game's remembered voice stream was set aside). An effect the script fires with its lines
/// starts with a new line every time, and is still told apart as one. Without lines, nothing is
/// a replay.
pub fn replay(c: &HookClip, clips: &[HookClip], lines: &[Line]) -> bool {
    if lines.is_empty() || c.looping || c.dur < REPLAY_MIN_S {
        return false;
    }
    let starts_with = |start: f64, l: &Line, lead_ms: f64| {
        let a = l.anchor();
        start >= a - lead(l, lead_ms) && start <= a + MAX_LAG_MS
    };
    let group = c.group();
    let again = |o: &HookClip| o.group() == group && same_sound(c, o);
    // A loop's every play follows the one before as it ends.
    if clips.iter().any(|o| again(o) && (c.start - (o.start + o.dur * 1000.0)).abs() < REPLAY_GAP_MS) {
        return false;
    }
    clips.iter().any(|o| {
        let ended = o.start + o.dur * 1000.0;
        if o.start >= c.start || o.looping || c.start < ended + REPLAY_GAP_MS || !again(o) {
            return false;
        }
        let first: Vec<&Line> = lines.iter().filter(|l| starts_with(o.start, l, REPLAY_LEAD_MS)).collect();
        // A line read again (Auto OCR reads the text box again as it refreshes) is not a new one.
        !first.is_empty()
            && !lines.iter().any(|l| {
                l.anchor() > ended
                    && starts_with(c.start, l, MAX_LEAD_MS)
                    && !first.iter().any(|f| same_text(&f.text, &l.text))
            })
    })
}

/// Two readings of one line: the shorter's character pairs are mostly in the longer (one may
/// carry a name box, or an OCR misreading, the other not). Too short a line (an exclamation, an
/// ellipsis) could be any line's: never the same.
fn same_text(a: &str, b: &str) -> bool {
    let pairs = |t: &str| {
        let chars = crate::matching::fold(t).0;
        chars.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()
    };
    let (a, b) = (pairs(a), pairs(b));
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short.len() >= 3 && short.iter().filter(|p| long.contains(p)).count() as f64 >= 0.6 * short.len() as f64
}

/// How many clips a group needs that are not repeats, for its repeats to be told apart as effects.
const UNREPEATED: usize = 3;

/// Scores every group of `clips`. Higher `voice` = more likely the voice.
pub fn classify(clips: &[HookClip], lines: &[Line], lead_ms: f64, lag: f64) -> Vec<Verdict> {
    let mut by: BTreeMap<String, Vec<&HookClip>> = BTreeMap::new();
    for c in clips {
        by.entry(c.group()).or_default().push(c);
    }
    let windows: Vec<(f64, f64, f64)> =
        lines.iter().map(|l| (l.anchor(), lead(l, lead_ms), self::lag(l, lag))).collect();
    let mut out = Vec::new();
    for (group, all) in by {
        let mut logit = -0.5f64;
        let mut reasons = Vec::new();
        // The same sound played again and again: effects (a game's script can fire them with its
        // lines, timed like a voice: live SiglusEngine, a 1.61 s effect 330 ms before two lines).
        // No two voice lines are one recording. A group that is mostly those is effects. One with
        // enough other clips is voices and effects in one format (CatSystem2: a mono DirectSound
        // buffer for each, the text box's click sounds among them): it is judged on the others,
        // and the repeats are never a line's voice (`repeated`).
        let again: Vec<&HookClip> =
            all.iter().copied().filter(|&c| all.iter().any(|&o| !std::ptr::eq(c, o) && same_sound(c, o))).collect();
        let total = all.len() as f64;
        let share = again.len() as f64 / total;
        let unrepeated: Vec<&HookClip> =
            all.iter().copied().filter(|c| !again.iter().any(|a| std::ptr::eq(*a, *c))).collect();
        let clips = if total >= 3.0 && share >= 0.34 && unrepeated.len() >= UNREPEATED && share < 0.75 {
            logit -= share;
            reasons.push(format!("{} of its clips play the same sounds again (left out as effects)", again.len()));
            unrepeated
        } else {
            if total >= 3.0 && share >= 0.34 {
                logit -= 2.0 + 4.0 * share;
                reasons.push(format!("{} of its clips play the same sounds again", again.len()));
            }
            all.clone()
        };
        let n = clips.len() as f64;
        let says: Vec<i32> = clips.iter().map(|c| name_says(&clip_name(c))).collect();
        let yes = says.iter().filter(|s| **s > 0).count() as f64 / n;
        let no = says.iter().filter(|s| **s < 0).count() as f64 / n;
        let named = yes > 0.5;
        if named {
            logit += 4.0;
            reasons.push("named voice".into());
        } else if no > 0.5 {
            logit -= 4.0;
            reasons.push("named music/effects".into());
        }
        if clips.iter().filter(|c| c.looping).count() as f64 / n > 0.5 {
            logit -= 3.0;
            reasons.push("loops".into());
        }
        let mut with_lines = 0.0;
        let med = median(clips.iter().map(|c| c.dur).filter(|d| *d > 0.0).collect());
        if med > 30.0 {
            logit -= 3.0;
            reasons.push(format!("long clips (median {med:.0} s)"));
        } else if med > 0.0 && med < 0.6 {
            logit -= 1.5;
            reasons.push(format!("short clips (median {med:.2} s)"));
        } else if (1.2..=12.0).contains(&med) {
            logit += 0.5;
        }
        if clips.iter().filter(|c| c.fmt.as_deref().is_some_and(|f| f.contains("1ch"))).count() as f64 / n > 0.5 {
            logit += 0.7;
            reasons.push("mono".into());
        }
        if !windows.is_empty() {
            let rate = clips.iter().filter(|c| near(c.start, &windows)).count() as f64 / n;
            with_lines = rate;
            let covered = windows.iter().filter(|w| clips.iter().any(|c| near(c.start, &[**w]))).count();
            let cover = covered as f64 / windows.len() as f64;
            // A group of one or two clips says little either way.
            let weight = (n / 3.0).min(1.0);
            logit += weight * (6.0 * (rate - 0.4) + 3.0 * cover);
            reasons.push(format!("{:.0}% start with a line, {:.0}% of lines have one", rate * 100.0, cover * 100.0));
        }
        out.push(Verdict {
            group,
            voice: 1.0 / (1.0 + (-logit).exp()),
            clips: clips.len(),
            median_dur: med,
            named,
            with_lines,
            reasons,
        });
    }
    out.sort_by(|a, b| b.voice.partial_cmp(&a.voice).unwrap());
    out
}

/// Of the lines groups `a` and `b` each start a clip with, the share both do (of the fewer). Two
/// characters' voices recorded in two formats (YU-RIS: one at 44.1 kHz, another at 48 kHz) start
/// with different lines; a sound that comes with the voice starts with the same ones.
pub fn shared_lines(clips: &[HookClip], lines: &[Line], a: &str, b: &str, lead_ms: f64, lag: f64) -> f64 {
    let with = |g: &str| -> Vec<usize> {
        lines
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                let w = [(l.anchor(), lead(l, lead_ms), self::lag(l, lag))];
                clips.iter().any(|c| c.group() == g && near(c.start, &w))
            })
            .map(|(i, _)| i)
            .collect()
    };
    let (x, y) = (with(a), with(b));
    let both = x.iter().filter(|i| y.contains(i)).count();
    both as f64 / x.len().min(y.len()).max(1) as f64
}

/// How close two clips' starts are for them to be one sound heard twice.
pub const ECHO_MS: f64 = 100.0;

/// Groups `a` and `b` hear the same sounds through two adapters: most clips of each start with one
/// of the other's (from the first sound: one adapter can make three clips of it while the other
/// makes one). Live SiglusEngine: each voice is a mono DirectSound buffer and, at the same
/// moment, Ogg reads from its `koe` archive. Such groups are one candidate, not competitors (as
/// competitors, each left the other untrusted and the game fell back to the system recording).
pub fn echoes(clips: &[HookClip], a: &str, b: &str) -> bool {
    let starts = |g: &str| clips.iter().filter(|c| c.group() == g).map(|c| c.start).collect::<Vec<_>>();
    let (x, y) = (starts(a), starts(b));
    let share = |p: &[f64], q: &[f64]| {
        p.iter().filter(|s| q.iter().any(|t| (*s - t).abs() <= ECHO_MS)).count() as f64 / p.len().max(1) as f64
    };
    a != b && !x.is_empty() && !y.is_empty() && share(&x, &y) >= 0.6 && share(&y, &x) >= 0.6
}

/// How many clips group `g` makes of each sound: 1 for a capture that hears each sound once, more
/// for one that hears it in pieces (the `koe` archive's reads: a partial first read, the whole file,
/// a read again). Of two groups that echo each other, the one with fewer is the clean capture.
pub fn per_sound(clips: &[HookClip], g: &str) -> f64 {
    let mut starts: Vec<f64> = clips.iter().filter(|c| c.group() == g).map(|c| c.start).collect();
    starts.sort_by(f64::total_cmp);
    let mut sounds = 0usize;
    let mut last = f64::NEG_INFINITY;
    for s in &starts {
        if s - last > ECHO_MS {
            sounds += 1;
        }
        last = *s;
    }
    starts.len() as f64 / sounds.max(1) as f64
}

/// Groups taken as voice: above 0.55, or the best one if it clearly leads and is above 0.3.
pub fn voice_groups(verdicts: &[Verdict]) -> Vec<String> {
    let mut v: Vec<String> = verdicts.iter().filter(|x| x.voice > 0.55).map(|x| x.group.clone()).collect();
    if v.is_empty() {
        if let Some(best) = verdicts.first().filter(|b| b.voice >= 0.3) {
            if verdicts.get(1).is_none_or(|s| best.voice - s.voice > 0.15) {
                v.push(best.group.clone());
            }
        }
    }
    v
}

/// A clip that can be a line's voice: in a voice group, not named music/effects, not a loop.
pub fn candidate(c: &HookClip, voice: &[String]) -> bool {
    voice.contains(&c.group()) && name_says(&clip_name(c)) >= 0 && !c.looping
}

/// `text` opens a quote near its start (after a speaker's name, at most).
pub fn opens_quote(text: &str) -> bool {
    text.chars().take(16).any(|c| c == '「' || c == '『')
}

/// Voiced lines are quotes, mostly: of a quote and a narration row near the same voice, the quote
/// takes it unless the row is clearly closer (live KiriKiri: a narration row typed out just
/// after a quote took the quote's voice by 87 ms). Voiced narration with no quote near still pairs.
pub const UNQUOTED_MS: f64 = 300.0;
fn unquoted(line: &Line) -> f64 {
    if opens_quote(&line.text) {
        0.0
    } else {
        UNQUOTED_MS
    }
}

/// Pairs lines with candidate clips starting in `[anchor - lead, anchor + lag]`, nearest first
/// (a start before the line costs double; a very short clip loses to a line-length one), each
/// clip and each line used once. Returns, per line, the index into `clips` and the offset.
pub fn pair(lines: &[Line], clips: &[&HookClip], lead_ms: f64, lag: f64) -> Vec<Option<(usize, f64)>> {
    let mut pairs: Vec<(f64, usize, usize, f64)> = Vec::new();
    for (li, l) in lines.iter().enumerate() {
        let (a, lead, lag) = (l.anchor(), lead(l, lead_ms), self::lag(l, lag));
        for (ci, c) in clips.iter().enumerate() {
            let d = c.start - a;
            if (-lead..=lag).contains(&d) {
                let short = if c.dur > 0.0 && c.dur < 0.8 { 700.0 } else { 0.0 };
                pairs.push((if d < 0.0 { -d * 2.0 } else { d } + short + unquoted(l), li, ci, d));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let mut out = vec![None; lines.len()];
    let mut used = vec![false; clips.len()];
    for (_, li, ci, d) in pairs {
        if out[li].is_none() && !used[ci] {
            out[li] = Some((ci, d));
            used[ci] = true;
        }
    }
    out
}
