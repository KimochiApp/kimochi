use super::*;
use serde_json::json;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "hooked-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(p.join("clips")).unwrap();
        Self(p)
    }
    fn event(&self, e: serde_json::Value) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(self.0.join("events.jsonl")).unwrap();
        writeln!(f, "{e}").unwrap();
    }
    fn clip(&self, seq: u64, start: f64, source: Option<&str>, dur: f64) {
        let name = format!("clips/{seq}.wav");
        crate::wav::write(&self.0.join(&name), &vec![0.2; 16000], 16000).unwrap();
        self.event(json!({"ev":"clip","seq":seq,"s":seq,"api":"dsound","start":start,"t":start+dur*1000.0,"dur":dur,"file":name,"source":source,"fmt":"16000Hz 1ch PCM16","rms":0.1 + seq as f64 * 0.003}));
    }
    fn hooked(&self) -> Hooked {
        let mut h = Hooked::default();
        h.add_capture(self.0.clone());
        h
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn line(id: &str, ts: f64) -> Line {
    Line { uid: id.into(), text: "今日はいい天気ですね".into(), ts, appeared: None, ocr: false, scan: None }
}
#[test]
fn named_voice_wins_over_music_without_a_model_and_is_used_once() {
    let f = Fixture::new();
    f.clip(1, 1000., Some("voice/001"), 1.);
    f.clip(2, 1000., Some("bgm/theme"), 20.);
    let mut h = f.hooked();
    h.line(line("a", 1000.));
    assert!(h.tick(1500.).is_empty());
    let matched = h.tick(2200.);
    assert_eq!(matched.len(), 1);
    assert_eq!(matched[0].clip.seq, 1);
    assert!(h.completed("a"));
    assert!(h.tick(3000.).is_empty());
    h.line(line("b", 1000.));
    assert!(h.tick(3000.).is_empty());
}
#[test]
fn unnamed_voice_requires_repeated_evidence() {
    let f = Fixture::new();
    let mut h = f.hooked();
    for i in 1..=3 {
        let start = i as f64 * 4000.;
        f.clip(i, start, None, 2.);
        h.line(line(&i.to_string(), start));
        let got = h.tick(start + 2200.);
        if i < 3 {
            assert!(got.is_empty());
        } else {
            assert_eq!(got.len(), 3);
        }
    }
}
#[test]
fn ambiguous_simultaneous_voices_fall_back() {
    let f = Fixture::new();
    f.clip(1, 1000., Some("voice/a"), 1.);
    f.clip(2, 1010., Some("voice/b"), 1.);
    let mut h = f.hooked();
    h.line(line("a", 1000.));
    assert!(h.tick(2500.).is_empty());
    assert!(!h.waiting("a", 17000.));
    assert!(h.needs_fallback(17000.));
}
#[test]
fn named_voices_teach_a_bounded_late_start_window() {
    let f = Fixture::new();
    let mut h = f.hooked();
    // Late starts are decided once the timing has settled (five voices): until then a late voice
    // may be the next line's, still typing out.
    for i in 1..=5 {
        let ts = i as f64 * 10000.;
        h.line(line(&i.to_string(), ts));
        f.clip(i, ts + 2500., Some("voice/a"), 1.);
    }
    assert_eq!(h.tick(54000.).len(), 5);
    assert_eq!(h.report.lag_ms, 2900.);
}
#[test]
fn longest_line_in_an_ocr_scan_gets_the_voice() {
    let f = Fixture::new();
    f.clip(1, 1000., Some("voice/a"), 1.);
    let mut h = f.hooked();
    let mut name = line("name", 1000.);
    name.text = "花子".into();
    name.scan = Some("scan".into());
    name.ocr = true;
    let mut dialogue = line("dialogue", 1000.);
    dialogue.scan = name.scan.clone();
    dialogue.ocr = true;
    h.line(name);
    h.line(dialogue);
    let matched = h.tick(2200.);
    assert_eq!(matched.len(), 1);
    assert_eq!(matched[0].line.uid, "dialogue");
}
#[test]
fn partial_log_and_open_stream_end_and_pruning() {
    let f = Fixture::new();
    f.event(json!({"ev":"stream","s":1,"info":{"channel":"voice"}}));
    f.event(json!({"ev":"data","s":1,"t":1000}));
    let mut log = std::fs::OpenOptions::new().append(true).open(f.0.join("events.jsonl")).unwrap();
    write!(log, "{{\"ev\":\"clip\"").unwrap();
    let mut feed = feed::Feed::new(f.0.clone());
    assert_eq!(feed.poll(1200.).unwrap(), 0);
    assert_eq!(feed.open_starts(1200.), vec![1000.]);
    writeln!(log, ",\"s\":1,\"seq\":1,\"start\":1000,\"dur\":2}}").unwrap();
    assert_eq!(feed.poll(3000.).unwrap(), 1);
    assert_eq!(feed.clips()[0].channel.as_deref(), Some("voice"));
    assert!(feed.open_starts(3000.).is_empty());
    assert_eq!(feed.poll(3000.).unwrap(), 0);
    assert!(feed.clip_path("../outside.wav").is_err());
    feed.poll(700000.).unwrap();
    assert!(feed.clips().is_empty());
}
#[cfg(unix)]
#[test]
fn a_capture_reached_through_a_link_is_read_through_it_and_links_inside_are_refused() {
    // From Kimochi's Flatpak the capture is `/proc/self/fd/<n>/…`: resolved, that names a host
    // folder the sandbox does not have, and every clip failed to open (live NScripter, Box64).
    let f = Fixture::new();
    let link = f.0.with_extension("link");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&f.0, &link).unwrap();
    std::fs::create_dir_all(f.0.join("clips")).unwrap();
    crate::wav::write(&f.0.join("clips/1.wav"), &vec![0.1; 1600], 16000).unwrap();
    let feed = feed::Feed::new(link.clone());
    let path = feed.clip_path("clips/1.wav").unwrap();
    assert!(path.starts_with(&link), "{path:?}");
    assert!(feed::decode(&path).is_ok());
    // A link inside the capture could point anywhere.
    let outside = f.0.with_extension("outside.wav");
    crate::wav::write(&outside, &vec![0.1; 1600], 16000).unwrap();
    std::os::unix::fs::symlink(&outside, f.0.join("clips/2.wav")).unwrap();
    assert!(feed.clip_path("clips/2.wav").is_err());
    let _ = std::fs::remove_file(&link);
    let _ = std::fs::remove_file(&outside);
}
#[test]
fn missing_audio_does_not_block_fallback() {
    let f = Fixture::new();
    f.clip(1, 1000., Some("voice/a"), 1.);
    std::fs::remove_file(f.0.join("clips/1.wav")).unwrap();
    let mut h = f.hooked();
    h.line(line("a", 1000.));
    assert!(h.tick(3000.).is_empty());
    assert!(!h.waiting("a", 17000.));
    assert!(h.report.error.is_some());
}
#[test]
fn pcm_bit_depths_are_downmixed_and_bad_audio_returns_errors() {
    let f = Fixture::new();
    for bits in [8, 16, 24, 32] {
        let p = f.0.join(format!("{bits}.wav"));
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 16000,
            bits_per_sample: bits,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&p, spec).unwrap();
        let v = 1i32 << (bits - 2);
        w.write_sample(v).unwrap();
        w.write_sample(-v).unwrap();
        w.finalize().unwrap();
        let (audio, rate) = feed::decode(&p).unwrap();
        assert_eq!(rate, 16000);
        assert_eq!(audio, vec![0.]);
    }
    let bad = f.0.join("bad.ogg");
    std::fs::write(&bad, b"invalid").unwrap();
    assert!(feed::decode(&bad).is_err());
}
#[test]
fn unnamed_stream_can_learn_a_late_start() {
    let f = Fixture::new();
    let mut h = f.hooked();
    for i in 1..=5 {
        let ts = i as f64 * 10000.;
        h.line(line(&i.to_string(), ts));
        f.clip(i, ts + 2500., None, 2.);
    }
    assert_eq!(h.tick(55000.).len(), 5);
    assert_eq!(h.report.lag_ms, 2900.);
}
#[test]
fn forgetting_a_replaced_line_releases_its_clip() {
    let f = Fixture::new();
    f.clip(1, 1000., Some("voice/a"), 1.);
    let mut h = f.hooked();
    h.line(line("old", 1000.));
    assert_eq!(h.tick(2200.).len(), 1);
    h.forget(&["old".into()]);
    h.line(line("replacement", 1000.));
    assert_eq!(h.tick(2300.).len(), 1);
}
#[test]
fn short_buffers_bound_the_wait_for_an_unfinished_stream() {
    let f = Fixture::new();
    f.event(json!({"ev":"data","s":1,"t":1000}));
    let mut h = f.hooked();
    h.max_wait_ms = 8000.;
    h.line(line("a", 1000.));
    h.tick(1100.);
    assert!(h.waiting("a", 2000.));
    assert!(!h.waiting("a", 9001.));
    assert!(h.needs_fallback(9001.));
}
#[test]
fn split_utf8_malformed_records_and_log_truncation_recover() {
    let f = Fixture::new();
    let path = f.0.join("events.jsonl");
    let event =
        json!({"ev":"clip","seq":1,"s":1,"source":"\u{30dc}\u{30a4}\u{30b9}","t":1000,"dur":1}).to_string() + "\n";
    let split = event.as_bytes().iter().position(|b| *b >= 128).unwrap() + 1;
    std::fs::write(&path, &event.as_bytes()[..split]).unwrap();
    let mut feed = feed::Feed::new(f.0.clone());
    assert_eq!(feed.poll(1000.).unwrap(), 0);
    let mut log = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
    log.write_all(&event.as_bytes()[split..]).unwrap();
    writeln!(log, "invalid json").unwrap();
    drop(log);
    assert_eq!(feed.poll(1000.).unwrap(), 1);
    assert_eq!(feed.clips()[0].source.as_deref(), Some("\u{30dc}\u{30a4}\u{30b9}"));
    std::fs::write(path, b"{\"ev\":\"clip\",\"seq\":2,\"t\":2000}\n").unwrap();
    assert_eq!(feed.poll(2000.).unwrap(), 1);
    assert_eq!(feed.clips().len(), 1);
    assert_eq!(feed.clips()[0].seq, 2);
}
#[test]
fn a_pass_held_up_for_minutes_still_matches_every_line_to_its_own_clip() {
    // Live AdvHD: the app's listening pass was held up for over a minute; the lines it then saw
    // were older than the old 60 s horizon and were never matched, though their clips were kept.
    let f = Fixture::new();
    let mut h = f.hooked();
    for i in 1..=5u64 {
        let start = i as f64 * 7000.;
        f.clip(i, start - 330., None, 4.);
        h.line(line(&i.to_string(), start));
    }
    let matched = h.tick(5. * 7000. + 120_000.);
    assert_eq!(matched.len(), 5);
    for m in &matched {
        assert_eq!(m.line.uid, m.clip.seq.to_string());
    }
}
#[test]
fn voices_that_start_before_their_text_teach_the_lead_not_the_lag() {
    // Live AdvHD: every voice starts ~330 ms before the text hook delivers its line, one 640 ms;
    // lines come 1.2-3 s apart. Measured from the line before, each start looked 0.9-2.7 s late,
    // which stretched the lag; the fixed 400 ms lead then missed the 640 ms one.
    let f = Fixture::new();
    let mut h = f.hooked();
    let gaps: [f64; 9] = [6500., 6500., 1200., 1200., 3000., 3000., 3000., 6500., 6500.];
    let mut ts = 10_000.;
    for (i, gap) in gaps.iter().enumerate() {
        let seq = i as u64 + 1;
        let early = if seq == 8 { 640. } else { 330. };
        f.clip(seq, ts - early, None, (gap / 1000. - 0.2).min(4.));
        h.line(line(&seq.to_string(), ts));
        ts += gap;
    }
    let matched = h.tick(ts + 10_000.);
    assert_eq!(matched.len(), gaps.len(), "every line gets its own clip");
    for m in &matched {
        assert_eq!(m.line.uid, m.clip.seq.to_string());
    }
    assert_eq!(h.report.lag_ms, classify::LAG_MS, "no clip started after its line");
    assert!(h.report.lead_ms >= 700. && h.report.lead_ms <= classify::MAX_LEAD_MS, "lead {}", h.report.lead_ms);
}
#[test]
fn voices_played_before_any_known_line_do_not_hide_the_voice() {
    // Live AdvHD after a Kimochi restart: the capture held 32 earlier voice clips whose lines the
    // new session never saw; counted against the voice, they dropped its score to 0.15.
    let f = Fixture::new();
    for i in 1..=30u64 {
        f.clip(i, i as f64 * 7000., None, 4.);
    }
    let mut h = f.hooked();
    let mut matched = Vec::new();
    for i in 31..=34u64 {
        let ts = 400_000. + i as f64 * 7000.;
        f.clip(i, ts - 330., None, 4.);
        h.line(line(&i.to_string(), ts));
        matched.extend(h.tick(ts + 5000.));
    }
    assert_eq!(matched.len(), 4, "groups: {:?}", h.report.groups);
    for m in &matched {
        assert_eq!(m.line.uid, m.clip.seq.to_string());
    }
}
/// Speech detection on real game clips, opt-in: `KIMOCHI_ORT=<onnxruntime.dll>
/// KIMOCHI_VOICE_WAV=<a voiced clip> KIMOCHI_EFFECT_WAV=<a same-format effect, 1.5 s or longer>
/// cargo test --lib hooked::tests::a_long -- --ignored`. Live AdvHD gave a narration line the
/// 3.4 s footsteps that started with it, in the voice's own format.
#[test]
#[ignore]
fn a_long_clip_without_speech_is_never_a_voice() {
    ort::init_from(std::env::var("KIMOCHI_ORT").expect("KIMOCHI_ORT")).commit().unwrap();
    let f = Fixture::new();
    for (seq, var, start) in [(1u64, "KIMOCHI_EFFECT_WAV", 10_000. - 300.), (2, "KIMOCHI_VOICE_WAV", 20_000. - 330.)] {
        let src = std::path::PathBuf::from(std::env::var(var).expect(var));
        let name = format!("clips/{seq}.wav");
        std::fs::copy(&src, f.0.join(&name)).unwrap();
        let (samples, rate) = feed::decode(&f.0.join(&name)).unwrap();
        let dur = samples.len() as f64 / rate as f64;
        assert!(seq == 2 || dur >= 1.5, "the effect must be long enough to judge");
        // Unnamed, as AdvHD's are (a clip named as voice is never second-guessed), and trusted
        // as this game's voice from an earlier session.
        f.event(json!({"ev":"clip","seq":seq,"s":seq,"api":"xaudio2.9","start":start,"t":start+dur*1000.0,"dur":dur,"file":name,"fmt":"float32 1ch 44100Hz"}));
    }
    let mut h = f.hooked();
    h.remembered = Some("xaudio2.9 | float32 1ch 44100Hz | ".into());
    h.speech = Some(crate::vad::Vad::new().unwrap());
    h.line(line("narration", 10_000.));
    h.line(line("spoken", 20_000.));
    let matched = h.tick(60_000.);
    assert_eq!(matched.iter().map(|m| (m.line.uid.as_str(), m.clip.seq)).collect::<Vec<_>>(), vec![("spoken", 2)]);
    assert_eq!(h.report.rejected, 1);
}
/// Opt-in, like the test above: `KIMOCHI_ORT=… KIMOCHI_SHOUT_WAV=<a shouted voice line Silero
/// misses> cargo test --lib hooked::tests::a_shouted -- --ignored`. Live Unity fell back to
/// system audio for a shouted apology, its file named as voice.
#[test]
#[ignore]
fn a_shouted_line_named_as_voice_is_kept() {
    ort::init_from(std::env::var("KIMOCHI_ORT").expect("KIMOCHI_ORT")).commit().unwrap();
    let f = Fixture::new();
    let name = "clips/1.wav";
    std::fs::copy(std::env::var("KIMOCHI_SHOUT_WAV").expect("KIMOCHI_SHOUT_WAV"), f.0.join(name)).unwrap();
    let (samples, rate) = feed::decode(&f.0.join(name)).unwrap();
    let dur = samples.len() as f64 / rate as f64;
    let mut vad = crate::vad::Vad::new().unwrap();
    assert!(vad.speech_share(&samples, rate).unwrap() < MIN_SPEECH_SHARE, "a clip Silero misses");
    f.event(json!({"ev":"clip","seq":1,"s":1,"api":"unity","start":10_000.,"t":10_000.,"dur":dur,"file":name,"source":"Sound/Voice/ch01_003.ogg","fmt":"float32 1ch 48000Hz"}));
    let mut h = f.hooked();
    h.speech = Some(vad);
    h.line(line("shout", 10_004.));
    let matched = h.tick(60_000.);
    assert_eq!(matched.len(), 1);
    assert_eq!(h.report.rejected, 0);
}
#[test]
fn a_few_effects_that_start_with_lines_do_not_unseat_the_voice() {
    // Live AdvHD: a stereo effect group of two clips, both starting with lines (a door, a chime),
    // scored 0.93 against the voice's 1.00 and, as a "competitor", left no group trusted.
    let f = Fixture::new();
    let mut h = f.hooked();
    let mut matched = 0;
    for i in 1..=6u64 {
        let ts = i as f64 * 7000.;
        f.clip(i, ts - 330., None, 4.);
        if i == 4 || i == 5 {
            let name = format!("clips/fx{i}.wav");
            crate::wav::write(&f.0.join(&name), &vec![0.1; 16000], 16000).unwrap();
            f.event(json!({"ev":"clip","seq":100+i,"s":100+i,"api":"dsound","start":ts-330.,"t":ts+3670.,"dur":4.0,"file":name,"fmt":"16000Hz 2ch PCM16"}));
        }
        h.line(line(&i.to_string(), ts));
        let got = h.tick(ts + 5000.);
        assert!(
            got.iter().all(|m| m.line.uid == m.clip.seq.to_string()),
            "{:?}",
            got.iter().map(|m| m.clip.seq).collect::<Vec<_>>()
        );
        matched += got.len();
    }
    assert_eq!(matched, 6, "groups: {:?}", h.report.groups);
    assert!(h.established());
}
#[test]
fn a_remembered_voice_stream_is_trusted_from_its_first_clip() {
    // Live Siglus/AdvHD: until three clips had come with lines in a session, no stream was
    // trusted, and the first voiced lines after every restart went to the system recording.
    let f = Fixture::new();
    let mut h = f.hooked();
    f.clip(1, 6670., None, 4.);
    h.line(line("1", 7000.));
    assert!(h.tick(12_000.).is_empty(), "one unnamed clip is not enough on its own");
    let mut h = f.hooked();
    h.remembered = Some(
        HookClip {
            seq: 0,
            stream: 0,
            api: "dsound".into(),
            start: 0.,
            dur: 0.,
            file: None,
            source: None,
            fmt: Some("16000Hz 1ch PCM16".into()),
            looping: false,
            channel: None,
            rms: None,
        }
        .group(),
    );
    h.line(line("1", 7000.));
    let matched = h.tick(12_000.);
    assert_eq!(matched.len(), 1);
    assert!(h.established());
}
#[test]
fn a_short_sound_that_ends_first_does_not_take_a_longer_voice_starting_with_it() {
    // Live SiglusEngine: a 0.25 s sound and the 1.02 s voice of a short reply started 5 ms apart;
    // the short one ended first and was taken while the voice was still playing.
    let f = Fixture::new();
    let mut h = f.hooked();
    for i in 1..=3u64 {
        let ts = i as f64 * 7000.;
        f.clip(i, ts - 330., None, 4.);
        h.line(line(&i.to_string(), ts));
        h.tick(ts + 5000.);
    }
    assert!(h.established());
    let ts = 30_000.;
    h.line(line("dayone", ts));
    // Both are DirectSound buffers in the voice's format; the voice is still being played.
    f.event(json!({"ev":"stream","s":11,"api":"dsound","fmt":"16000Hz 1ch PCM16","t":ts-430.}));
    f.event(json!({"ev":"data","s":11,"t":ts-421.}));
    f.clip(10, ts - 426., None, 0.25);
    assert!(h.tick(ts + 200.).is_empty(), "waits for the sound still playing");
    let name = "clips/11.wav";
    crate::wav::write(&f.0.join(name), &vec![0.2; 16000], 16000).unwrap();
    f.event(json!({"ev":"clip","seq":11,"s":11,"api":"dsound","start":ts-421.,"t":ts+600.,"dur":1.02,"file":name,"fmt":"16000Hz 1ch PCM16"}));
    let matched = h.tick(ts + 900.);
    assert_eq!(matched.iter().map(|m| m.clip.seq).collect::<Vec<_>>(), vec![11]);
}
fn text_line(id: &str, text: &str, ts: f64) -> Line {
    Line { uid: id.into(), text: text.into(), ts, appeared: None, ocr: false, scan: None }
}
#[test]
fn typed_rows_get_their_voice_and_a_quotes_rows_share_it() {
    // Live KiriKiri: each row is handed over once typed, ~150 ms a character after
    // its voice started, so a voice began ~1.5 s before its quote's first row arrived and ~0.5 s
    // after the narration row before it; the quote's next row carries on the same voice.
    let f = Fixture::new();
    let mut h = f.hooked();
    let mut out = Vec::new();
    for i in 0..7u64 {
        let t = 10_000. + i as f64 * 12_000.;
        h.line(text_line(&format!("n{i}"), "彼女は静かに頷くと、窓の外へ目を向けた。", t));
        let quote = "「ここで待っていて、";
        h.line(text_line(&format!("q{i}"), quote, t + 2000.));
        f.clip(i + 1, t + 2000. - 150. * quote.chars().count() as f64, None, 4.);
        h.line(text_line(&format!("c{i}"), "きっとすぐに戻ってくるから待ってて」", t + 3800.));
        out.extend(h.tick(t + 7000.));
    }
    out.extend(h.tick(100_000.));
    out.extend(h.tick(100_100.));
    let mut got: Vec<(String, u64)> = out.iter().map(|m| (m.line.uid.clone(), m.clip.seq)).collect();
    got.sort();
    let mut want: Vec<(String, u64)> =
        (0..7u64).flat_map(|i| [(format!("q{i}"), i + 1), (format!("c{i}"), i + 1)]).collect();
    want.sort();
    assert_eq!(got, want, "typing {} ms/char", h.report.typing_ms);
    assert!(h.report.typing_ms >= 120. && h.report.typing_ms <= 200., "typing {}", h.report.typing_ms);
}
#[test]
fn whole_line_engines_learn_no_typing_delay() {
    // AdvHD/SiglusEngine hand over whole lines ~330 ms after their voice starts, whatever their length.
    let f = Fixture::new();
    let mut h = f.hooked();
    let texts =
        ["短い", "「これは少し長めの台詞になります」", "「さらにずっと長い台詞で、ひとつの行が二十文字を超えていく」"];
    for i in 0..9u64 {
        let ts = 10_000. + i as f64 * 7000.;
        h.line(text_line(&i.to_string(), texts[i as usize % 3], ts));
        f.clip(i + 1, ts - 330., None, 4.);
        h.tick(ts + 5000.);
    }
    assert_eq!(h.report.typing_ms, 0.);
    assert_eq!(h.report.matched, 9);
}
#[test]
fn a_quote_keeps_its_voice_from_the_narration_row_typed_out_after_it() {
    // Live KiriKiri: a 23-character quote arrived 541 ms after its voice
    // started and a 30-character narration row 845 ms after it; with a small typing delay the row
    // looked 87 ms closer and took the voice.
    let mut lines = vec![text_line("q", "「でも、そんなことは絶対にさせないんだから！」", 10_000. - 920.)];
    lines.push(text_line("n", "彼女は唇をきゅっと結ぶと、何も言わずに窓の外をじっと見つめた", 10_845. - 1240.));
    lines[0].appeared = Some(10_000. - 920.);
    lines[1].appeared = Some(10_845. - 1240.);
    let clip = HookClip {
        seq: 20,
        stream: 6,
        api: "dsound".into(),
        start: 10_000. - 541.,
        dur: 2.87,
        file: Some("x".into()),
        source: None,
        fmt: None,
        looping: false,
        channel: None,
        rms: None,
    };
    let pairs = classify::pair(&lines, &[&clip], 900., 3400.);
    assert_eq!(pairs[0].map(|(i, _)| i), Some(0), "the quote takes its voice");
    assert_eq!(pairs[1], None);
}
#[test]
fn a_stream_named_as_voice_is_established_by_its_first_clip() {
    // Live Ren'Py: three voiced lines in twenty-three; narration kept system audio
    // placed by timing because three matches never came soon enough.
    let f = Fixture::new();
    let mut h = f.hooked();
    f.clip(1, 6670., Some("audio/voice/hero/01.ogg"), 2.7);
    h.line(line("1", 7000.));
    assert_eq!(h.tick(12_000.).len(), 1);
    assert!(h.established());
}
#[test]
fn a_remembered_game_is_established_before_its_first_voice() {
    let f = Fixture::new();
    f.event(json!({"ev":"start","exe":"C:/Games/X/game.exe","t":1000.}));
    let mut h = f.hooked();
    assert!(!h.established());
    h.remembered = Some("renpy | ogg | audio/voice/hero".into());
    h.line(line("narration", 7000.));
    h.tick(8000.);
    assert!(h.established());
    assert_eq!(h.exe(), Some("C:/Games/X/game.exe"));
}
#[test]
fn a_line_waits_for_a_whole_voice_file_still_playing() {
    // Live Unity: each voice is handed over whole as it starts (an AudioClip), and
    // released once it has played; the line stopped waiting 1.9 s in, and went to system audio.
    let f = Fixture::new();
    let name = "clips/1.wav";
    crate::wav::write(&f.0.join(name), &vec![0.2; 16000], 16000).unwrap();
    f.event(json!({"ev":"clip","seq":1,"s":1,"api":"unity","start":1000.,"t":1000.,"dur":6.3,"file":name,"source":"Sound/Voice/ch01_004.ogg","fmt":"float32 1ch 48000Hz"}));
    let mut h = f.hooked();
    h.line(line("a", 1010.));
    assert!(h.tick(1100.).is_empty());
    assert!(h.waiting("a", 4000.), "still playing");
    assert!(h.tick(4000.).is_empty());
    let matched = h.tick(7500.);
    assert_eq!(matched.len(), 1);
    assert!(!h.waiting("a", 7600.));
    assert!(h.established());
}
#[test]
fn a_voice_and_an_effect_starting_together_go_by_the_lines_length() {
    // Artemis: the line's voice (2.7 s) and an effect (1.3 s) in the voice's own format, started
    // in the same instant.
    let f = Fixture::new();
    f.clip(1, 1000., Some("voice/a"), 1.3);
    f.clip(2, 1005., Some("voice/b"), 2.7);
    let mut h = f.hooked();
    let mut l = line("a", 1300.);
    l.text = "魔法使いの少女「後ろにもゴブリンが……きゃっ！」".into();
    h.line(l);
    let matched = h.tick(4500.);
    assert_eq!(matched.len(), 1);
    assert_eq!(matched[0].clip.seq, 2);
}
#[test]
fn one_voice_heard_by_two_adapters_is_used_not_left_untrusted() {
    // Live SiglusEngine: every voice is a mono DirectSound buffer and, at the same
    // moment, Ogg reads from its `koe` archive (a partial first read, then the whole file). Both
    // groups scored as voice, each was the other's competitor, and no line got a hooked voice.
    let f = Fixture::new();
    let mut h = f.hooked();
    let mut matched = Vec::new();
    for i in 1..=6u64 {
        let ts = i as f64 * 9000.;
        f.clip(i, ts - 330., None, 3.);
        for (k, dur) in [(1u64, 0.4), (2, 3.0)] {
            let seq = 100 + i * 10 + k;
            let name = format!("clips/file{seq}.wav");
            crate::wav::write(&f.0.join(&name), &vec![0.2; 16000], 16000).unwrap();
            f.event(json!({"ev":"clip","seq":seq,"s":seq,"api":"file","start":ts-336.,"t":ts-336.,"dur":dur,"file":name,"source":format!("z0001.ovk#{k}"),"fmt":"ogg"}));
        }
        h.line(line(&i.to_string(), ts));
        matched.extend(h.tick(ts + 4000.).into_iter().map(|m| (m.line.uid, m.clip.api)));
    }
    assert_eq!(matched.len(), 6, "groups: {:?}", h.report.groups);
    assert!(matched.iter().all(|(_, api)| api == "dsound"), "{matched:?}");
    assert_eq!(h.voice_group(), Some("dsound | 16000Hz 1ch PCM16 | "));
}
#[test]
fn effects_the_script_plays_with_lines_do_not_unseat_the_voice() {
    // Live SiglusEngine: the script fires a few stereo effects with its lines,
    // timed like a voice (330 ms before the text), and they scored as high as the mono voice: as
    // competitors, no group was trusted. They are the same few sounds again and again.
    let f = Fixture::new();
    let mut h = f.hooked();
    let mut matched = Vec::new();
    for i in 1..=8u64 {
        let ts = i as f64 * 9000.;
        if i % 2 == 0 {
            f.clip(i, ts - 330., None, 2.0 + i as f64 * 0.3);
        }
        if i != 2 && i != 5 && i != 8 {
            let (dur, rms) = [(1.61, 0.142), (0.81, 0.074)][(i % 2) as usize];
            let name = format!("clips/fx{i}.wav");
            crate::wav::write(&f.0.join(&name), &vec![0.1; 16000], 16000).unwrap();
            f.event(json!({"ev":"clip","seq":100+i,"s":100+i,"api":"dsound","start":ts-320.,"t":ts-320.+dur*1000.,"dur":dur,"file":name,"fmt":"pcm16 2ch 48000Hz","rms":rms}));
        }
        h.line(line(&i.to_string(), ts));
        matched.extend(h.tick(ts + 4000.).into_iter().map(|m| (m.line.uid, m.clip.seq)));
    }
    assert!(matched.iter().all(|(uid, seq)| uid == &seq.to_string()), "{matched:?} groups: {:?}", h.report.groups);
    assert!(matched.len() >= 3, "{matched:?} groups: {:?}", h.report.groups);
    assert_eq!(h.voice_group(), Some("dsound | 16000Hz 1ch PCM16 | "), "groups: {:?}", h.report.groups);
}
/// Live SiglusEngine, as a game plays: lines a few seconds apart, some unvoiced;
/// each voice starts 350 ms before its line arrives, heard as a mono DirectSound buffer (its clip
/// written when it ends) and as reads of the `koe` archive (three clips written as it starts: a
/// partial first read, the whole file, an empty re-read). Returns each line given a voice, with
/// the line its clip was played for.
fn siglus_session(remembered: bool) -> Vec<(String, String)> {
    let f = Fixture::new();
    let mut h = f.hooked();
    if remembered {
        h.remembered = Some("dsound | pcm16 1ch 44100Hz | ".into());
    }
    // (gap before the line in ms, voiced, voice length in s)
    let script: [(f64, bool, f64); 15] = [
        (2400., true, 1.15),
        (2350., false, 0.),
        (2300., true, 3.3),
        (3000., true, 1.24),
        (2900., false, 0.),
        (3100., true, 5.29),
        (2200., false, 0.),
        (2400., true, 2.36),
        (2800., true, 1.65),
        (2300., true, 0.36),
        (2600., false, 0.),
        (2500., true, 2.9),
        (2450., true, 1.1),
        (3300., true, 4.2),
        (2200., true, 0.8),
    ];
    let mut events: Vec<(f64, serde_json::Value)> = Vec::new();
    let mut lines = Vec::new();
    let mut ts = 10_000.;
    let mut seq = 0u64;
    for (i, (gap, voiced, dur)) in script.iter().enumerate() {
        ts += gap;
        let uid = format!("L{i}");
        lines.push((
            ts,
            Line {
                uid: uid.clone(), text: format!("「台詞その{i}」"), ts, appeared: None, ocr: false, scan: None
            },
        ));
        if !voiced {
            continue;
        }
        let start = ts - 350.;
        for (k, d, complete) in [(1, 0.43, false), (2, *dur, true), (3, 0.0, true)] {
            seq += 1;
            let name = format!("clips/{uid}-file{k}.wav");
            crate::wav::write(&f.0.join(&name), &vec![0.2; (16000. * d.max(0.01)) as usize], 16000).unwrap();
            events.push((start - 6., json!({"ev":"clip","seq":seq,"s":2+k,"api":"file","start":start-6.,"t":start-6.,"dur":d,"file":name,"source":format!("z0001.ovk#{k}"),"fmt":"ogg","meta":{"archive":"z0001.ovk","complete":complete},"for":uid})));
        }
        seq += 1;
        let name = format!("clips/{uid}-ds.wav");
        crate::wav::write(&f.0.join(&name), &vec![0.2; (16000. * dur) as usize], 16000).unwrap();
        events.push((start + dur * 1000., json!({"ev":"clip","seq":seq,"s":100+seq,"api":"dsound","start":start,"t":start+dur*1000.,"dur":dur,"file":name,"fmt":"pcm16 1ch 44100Hz","rms":0.02 + i as f64 * 0.003,"for":uid})));
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let owner: std::collections::HashMap<(String, u64), String> = events
        .iter()
        .map(|(_, e)| {
            (
                (e["api"].as_str().unwrap().to_string(), e["seq"].as_u64().unwrap()),
                e["for"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let (mut ei, mut li) = (0, 0);
    let mut got = Vec::new();
    let mut now = 10_000.;
    while now < ts + 20_000. {
        while ei < events.len() && events[ei].0 <= now {
            f.event(events[ei].1.clone());
            ei += 1;
        }
        while li < lines.len() && lines[li].0 <= now {
            h.line(lines[li].1.clone());
            li += 1;
        }
        for m in h.tick(now) {
            got.push((m.line.uid.clone(), owner[&(m.clip.api.clone(), m.clip.seq)].clone()));
        }
        now += 250.;
    }
    got
}
#[test]
fn a_voice_heard_twice_goes_to_the_line_it_leads_not_the_one_before() {
    let got = siglus_session(true);
    assert!(got.iter().all(|(line, owner)| line == owner), "{got:?}");
    // Every voiced line, each once.
    let voiced = [0, 2, 3, 5, 7, 8, 9, 11, 12, 13, 14].map(|i| format!("L{i}"));
    let mut lines: Vec<String> = got.iter().map(|(l, _)| l.clone()).collect();
    lines.sort();
    let mut want = voiced.to_vec();
    want.sort();
    assert_eq!(lines, want, "{got:?}");
}
#[test]
fn a_new_game_heard_twice_never_gives_a_line_another_lines_voice() {
    let got = siglus_session(false);
    assert!(got.iter().all(|(line, owner)| line == owner), "{got:?}");
    assert!(got.len() >= 8, "{got:?}");
}
/// Opt-in, like the tests above: `KIMOCHI_ORT=… KIMOCHI_SOFT_WAV=<a soft voiced quote Silero
/// hears no speech in> cargo test --lib hooked::tests::a_soft -- --ignored`. Live SiglusEngine fell
/// back to system audio for a breathy quote (0.00 speech), its clip starting 366 ms before
/// the quote, as all of the game's voices do.
#[test]
#[ignore]
fn a_soft_quote_on_time_in_an_established_stream_keeps_its_voice() {
    ort::init_from(std::env::var("KIMOCHI_ORT").expect("KIMOCHI_ORT")).commit().unwrap();
    let f = Fixture::new();
    let src = std::path::PathBuf::from(std::env::var("KIMOCHI_SOFT_WAV").expect("KIMOCHI_SOFT_WAV"));
    std::fs::copy(&src, f.0.join("clips/1.wav")).unwrap();
    let (samples, rate) = feed::decode(&f.0.join("clips/1.wav")).unwrap();
    let dur = samples.len() as f64 / rate as f64;
    assert!(dur >= 1.5, "the clip must be long enough to be judged");
    f.event(json!({"ev":"clip","seq":1,"s":1,"api":"dsound","start":10_000. - 366.,"t":10_000. - 366. + dur * 1000.,"dur":dur,"file":"clips/1.wav","fmt":"pcm16 1ch 44100Hz"}));
    let mut h = f.hooked();
    h.remembered = Some("dsound | pcm16 1ch 44100Hz | ".into());
    h.speech = Some(crate::vad::Vad::new().unwrap());
    assert!(h.speech.as_mut().unwrap().speech_share(&samples, rate).unwrap() < MIN_SPEECH_SHARE, "Silero must miss it");
    h.line(text_line("soft", "「そうだね」", 10_000.));
    let matched = h.tick(60_000.);
    assert_eq!(matched.iter().map(|m| m.line.uid.as_str()).collect::<Vec<_>>(), vec!["soft"]);
}
#[test]
fn a_voice_that_starts_after_a_pause_is_timed_on_the_game_clock() {
    // The game was paused from 1_100 to 31_100 (Unix ms): its voice started 30 s late by the wall
    // clock, 100 ms after its line by the game's.
    let clock: Clock = std::sync::Arc::new(|t: f64| if t <= 1_100. { t } else { (t - 30_000.).max(1_100.) });
    let f = Fixture::new();
    f.clip(1, 31_200., Some("voice/001"), 1.);
    f.clip(2, 1_000., Some("bgm/theme"), 60.);
    let mut wall = f.hooked();
    wall.line(line("a", 1000.));
    assert!(wall.tick(2_400.).is_empty(), "by the wall clock the voice is far from its line");
    let mut h = f.hooked();
    h.clock = Some(clock);
    h.line(line("a", 1000.));
    let matched = h.tick(2_400.);
    assert_eq!(matched.len(), 1);
    assert_eq!((matched[0].clip.seq, matched[0].clip.start), (1, 1_200.));
}
#[test]
fn effects_in_the_voices_format_are_left_out_and_the_voices_kept() {
    // Live CatSystem2: every sound is a mono DirectSound buffer of one format, voices and effects
    // alike. Each click that advances plays one of two short click sounds just before the line,
    // and a longer effect comes back now and then; the voices, each its own recording, start just
    // before their lines. Counted with the voices, the repeats scored the group 0.13 and no line
    // was given its voice from the game.
    let f = Fixture::new();
    let mut h = f.hooked();
    let mut matched = Vec::new();
    let mut seq = 1000u64;
    let mut sound = |f: &Fixture, start: f64, dur: f64, rms: f64| {
        seq += 1;
        let name = format!("clips/se{seq}.wav");
        crate::wav::write(&f.0.join(&name), &vec![0.1; 16000], 16000).unwrap();
        f.event(json!({"ev":"clip","seq":seq,"s":seq,"api":"dsound","start":start,"t":start+dur*1000.,"dur":dur,"file":name,"fmt":"16000Hz 1ch PCM16","rms":rms}));
    };
    for i in 1..=12u64 {
        let ts = i as f64 * 7000.;
        // The click that advanced to the line.
        let (dur, rms) = [(0.178, 0.3032), (0.241, 0.2959)][(i % 2) as usize];
        sound(&f, ts - 450., dur, rms);
        // An effect played again with some lines.
        if i % 4 == 0 {
            sound(&f, ts - 200., 3.656, 0.0836);
        }
        // Most lines are voiced.
        if i % 3 != 0 {
            f.clip(i, ts - 300., None, 2.0 + i as f64 * 0.37);
        }
        h.line(line(&i.to_string(), ts));
        matched.extend(h.tick(ts + 5000.).into_iter().map(|m| (m.line.uid, m.clip.seq)));
    }
    assert!(matched.len() >= 7, "{matched:?} groups: {:?}", h.report.groups);
    // An effect is known as one once it plays again: the first time (line 4) it can still be
    // taken for a voice; from then on, never.
    let wrong: Vec<_> = matched.iter().filter(|(uid, seq)| uid != &seq.to_string()).collect();
    assert!(wrong.iter().all(|(uid, _)| uid == "4"), "{matched:?} groups: {:?}", h.report.groups);
    assert!(matched.iter().any(|(uid, seq)| uid == "8" && *seq == 8), "{matched:?}");
}
#[test]
fn two_characters_voices_in_two_formats_are_both_the_voice() {
    // Live YU-RIS: one character's voice is mono 44.1 kHz, another's mono 48 kHz. Each group
    // starts with its lines every time, but each was the other's competitor: once the second had
    // a few clips, neither was trusted and the lines fell back to the system recording.
    let f = Fixture::new();
    let mut h = f.hooked();
    let mut matched = Vec::new();
    for i in 1..=12u64 {
        let ts = i as f64 * 7000.;
        if i % 2 == 1 {
            f.clip(i, ts - 330., None, 2.0 + i as f64 * 0.2);
        } else {
            let name = format!("clips/b{i}.wav");
            crate::wav::write(&f.0.join(&name), &vec![0.2; 16000], 16000).unwrap();
            f.event(json!({"ev":"clip","seq":i,"s":200+i,"api":"dsound","start":ts-330.,"t":ts+3000.,"dur":2.5 + i as f64 * 0.1,"file":name,"fmt":"48000Hz 1ch PCM16","rms":0.05 + i as f64 * 0.002}));
        }
        h.line(line(&i.to_string(), ts));
        matched.extend(h.tick(ts + 5000.).into_iter().map(|m| (m.line.uid, m.clip.seq)));
    }
    assert!(matched.iter().all(|(uid, seq)| uid == &seq.to_string()), "{matched:?} groups: {:?}", h.report.groups);
    // Every line of either voice from the sixth on (both groups have been heard enough by then).
    for i in 6..=12u64 {
        assert!(
            matched.iter().any(|(uid, _)| uid == &i.to_string()),
            "line {i}: {matched:?} groups: {:?}",
            h.report.groups
        );
    }
}

// The words pass (`words`): a stand-in recogniser hears in each clip the text it was given.
mod by_words {
    use super::*;
    use crate::sense_voice::HeardChar;

    /// A clip whose samples carry its number (`heard` reads it back).
    fn voice(f: &Fixture, seq: u64, start: f64, dur: f64) {
        let name = format!("clips/{seq}.wav");
        let level = seq as f32 / 100.0;
        crate::wav::write(&f.0.join(&name), &vec![level; (dur * 16000.0) as usize], 16000).unwrap();
        f.event(json!({"ev":"clip","seq":seq,"s":seq,"api":"dsound","start":start,"t":start+dur*1000.0,"dur":dur,"file":name,"source":format!("voice/{seq:03}"),"fmt":"16000Hz 1ch PCM16","rms":0.1 + seq as f64 * 0.003}));
    }
    /// The recogniser: clip `seq` says `said[seq]`, a character every 120 ms.
    fn hearing<'a>(said: &'a [(u64, &'a str)]) -> impl FnMut(&[f32], u32) -> Option<Vec<HeardChar>> + 'a {
        move |samples: &[f32], _| {
            let seq = (samples.first().copied().unwrap_or(0.0) * 100.0).round() as u64;
            let text = said.iter().find(|(s, _)| *s == seq).map_or("", |(_, t)| *t);
            Some(text.chars().enumerate().map(|(i, ch)| HeardChar { ch, ms: 200.0 + i as f64 * 120.0 }).collect())
        }
    }
    fn run(h: &mut Hooked, from: f64, to: f64, said: &[(u64, &str)]) -> Vec<(String, u64)> {
        let mut hear = hearing(said);
        let mut out = Vec::new();
        let mut now = from;
        while now <= to {
            out.extend(h.tick(now).into_iter().map(|m| (m.line.uid, m.clip.seq)));
            out.extend(h.by_words(now, &mut hear).into_iter().map(|m| (m.line.uid, m.clip.seq)));
            now += 250.0;
        }
        out
    }
    const A: &str = "「明日の朝は早いから、もう寝なさいね」";
    const B: &str = "「わかった、でももう少しだけ本を読みたいの」";

    #[test]
    fn a_line_handed_over_long_after_its_voice_gets_it_by_its_words() {
        // The text came in late (its first rows lost, the rest 2.5 s after the voice began):
        // timing's window misses the voice; the clip says the line.
        let f = Fixture::new();
        voice(&f, 1, 10_000., 4.);
        let mut h = f.hooked();
        h.line(text_line("a", "でももう少しだけ本を読みたいの」", 12_500.));
        let said = [(1, "わかったでももう少しだけ本を読みたいの")];
        assert_eq!(run(&mut h, 12_500., 30_000., &said), vec![("a".to_string(), 1)]);
        assert_eq!(h.report.by_words, 1);
    }

    /// An unnamed clip (no source file: an engine reading from its own archive), stereo.
    fn unnamed(f: &Fixture, seq: u64, start: f64, dur: f64) {
        let name = format!("clips/{seq}.wav");
        let level = seq as f32 / 100.0;
        crate::wav::write(&f.0.join(&name), &vec![level; (dur * 16000.0) as usize], 16000).unwrap();
        f.event(json!({"ev":"clip","seq":seq,"s":seq,"api":"dsound","start":start,"t":start+dur*1000.0,"dur":dur,"file":name,"fmt":"pcm16 2ch 44100Hz","rms":0.1 + seq as f64 * 0.003}));
    }

    #[test]
    fn a_stream_heard_saying_a_line_is_the_voice_from_then_on() {
        // Live NScripter: unnamed DirectSound clips, few voiced lines. The first voiced line's text
        // was typed out slowly (its voice began 1.7 s before), so timing alone could not tell; its
        // words could. The stream it came from is the voice from then on: the next line, too short
        // to be told by its words, is given its clip by timing.
        let f = Fixture::new();
        unnamed(&f, 1, 10_000., 5.8);
        let mut h = f.hooked();
        h.line(text_line("a", "「でも…その幾つかを、わたしは既に知っていた…」", 11_700.));
        let said = [(1, "でもそのいくつかを私はすでに知っていた"), (2, "うん")];
        let mut got = run(&mut h, 11_700., 20_000., &said);
        assert_eq!(got, vec![("a".to_string(), 1)]);
        assert!(h.established(), "groups: {:?}", h.report.groups);
        unnamed(&f, 2, 30_000., 0.7);
        h.line(text_line("b", "「…うん」", 30_400.));
        got = run(&mut h, 30_400., 40_000., &said);
        assert_eq!(got, vec![("b".to_string(), 2)], "groups: {:?}", h.report.groups);
    }

    #[test]
    fn the_scenes_music_playing_on_does_not_hold_a_new_games_first_voice() {
        // Live NScripter, a first session: the scene's music starts looping just before the first
        // voiced line and plays on for minutes. Its voice (unnamed, a stream not yet learned) says
        // the line; it is the line's once the music has played longer than any voice, not when the
        // music stops (120 s later, by then placed by timing from the system recording).
        let f = Fixture::new();
        f.event(json!({"ev":"stream","s":90,"api":"dsound","fmt":"pcm16 2ch 44100Hz"}));
        f.event(json!({"ev":"play","s":90,"t":9_300.,"looping":true}));
        f.event(json!({"ev":"data","s":90,"t":200_000.}));
        unnamed(&f, 1, 10_000., 5.0);
        let mut h = f.hooked();
        h.line(text_line("a", "「でも…その幾つかを、わたしは既に知っていた…」", 11_700.));
        let said = [(1, "でもそのいくつかを私はすでに知っていた")];
        assert_eq!(run(&mut h, 11_700., 28_000., &said), vec![("a".to_string(), 1)]);
        assert_eq!(h.report.by_words, 1);
    }

    #[test]
    fn a_line_skipped_to_its_end_still_gets_its_voice() {
        // The game types its text out (80 ms a character, as learned), but the reader clicked to
        // show the rest at once: the 30-character line arrived 300 ms after its voice began, well
        // after where its typing would have put it.
        let f = Fixture::new();
        unnamed(&f, 1, 10_000., 4.0);
        let mut h = f.hooked();
        h.remembered = Some("dsound | pcm16 2ch 44100Hz | ".into());
        h.remembered_typing = Some(80.0);
        let text = "「わかった、でももう少しだけ本を読みたいの。だからもう少しだけ」";
        h.line(text_line("a", text, 10_300.));
        let got = run(&mut h, 10_300., 30_000., &[]);
        assert_eq!(got, vec![("a".to_string(), 1)], "groups: {:?}", h.report.groups);
    }

    #[test]
    fn a_clip_that_says_something_else_is_never_given() {
        let f = Fixture::new();
        voice(&f, 1, 10_000., 4.);
        let mut h = f.hooked();
        h.line(text_line("a", "窓の外では、静かに雨が降り続いている。", 12_500.));
        let said = [(1, "わかったでももう少しだけ本を読みたいの")];
        assert!(run(&mut h, 12_500., 30_000., &said).is_empty());
    }

    #[test]
    fn a_short_line_is_not_decided_by_words() {
        // A gasp or a word is heard in any number of clips.
        let f = Fixture::new();
        voice(&f, 1, 10_000., 2.);
        let mut h = f.hooked();
        h.line(text_line("a", "「えっ！」", 12_500.));
        assert!(run(&mut h, 12_500., 30_000., &[(1, "えっ")]).is_empty());
    }

    #[test]
    fn two_clips_that_both_say_the_line_leave_it_to_the_recording() {
        let f = Fixture::new();
        voice(&f, 1, 10_000., 4.);
        voice(&f, 2, 16_000., 4.);
        let mut h = f.hooked();
        h.line(text_line("a", A, 13_500.));
        let said = [(1, "明日の朝は早いからもう寝なさいね"), (2, "明日の朝は早いからもう寝なさいね")];
        let got = run(&mut h, 13_500., 40_000., &said);
        assert!(got.is_empty(), "{got:?} lag {} lead {}", h.report.lag_ms, h.report.lead_ms);
    }

    #[test]
    fn a_clip_two_lines_claim_goes_to_the_one_it_fits_clearly_better_or_to_neither() {
        // Both lines are near the one clip; only A's words are in it.
        let f = Fixture::new();
        voice(&f, 1, 10_000., 4.);
        let mut h = f.hooked();
        h.line(text_line("a", A, 12_500.));
        h.line(text_line("b", "「明日の朝は早いからね」", 13_500.));
        let got = run(&mut h, 13_500., 40_000., &[(1, "明日の朝は早いからもう寝なさいね")]);
        assert!(got.iter().all(|(uid, _)| uid == "a"), "{got:?}");
    }

    #[test]
    fn rows_of_one_speech_share_its_clip() {
        // A line handed over in two pieces, both late: each piece is its own stretch of the clip.
        let f = Fixture::new();
        voice(&f, 1, 10_000., 6.);
        let mut h = f.hooked();
        h.line(text_line("a", "「わかった、でも", 12_500.));
        h.line(text_line("b", "もう少しだけ本を読みたいの」", 13_000.));
        let mut got = run(&mut h, 13_000., 40_000., &[(1, "わかったでももう少しだけ本を読みたいの")]);
        got.sort();
        assert_eq!(got, vec![("a".to_string(), 1), ("b".to_string(), 1)]);
    }

    #[test]
    fn a_timing_guess_that_says_something_else_gives_way_to_the_clip_that_says_the_line() {
        // Line A arrives 2.4 s after its own voice and just before B's voice starts: timing gives
        // A the clip that follows it (B's). Its words take A's own clip, and B's goes back to B.
        let f = Fixture::new();
        let mut h = f.hooked();
        // Earlier voices on time establish the stream.
        let mut said: Vec<(u64, &str)> = Vec::new();
        for i in 0..4u64 {
            let t = 2_000. + i as f64 * 5_000.;
            voice(&f, 10 + i, t - 330., 2.);
            h.line(text_line(&format!("e{i}"), "「おはよう、今日もいい天気だね」", t));
        }
        said.extend([
            (10, "おはよう今日もいい天気だね"),
            (11, "おはよう今日もいい天気だね"),
            (12, "おはよう今日もいい天気だね"),
            (13, "おはよう今日もいい天気だね"),
        ]);
        voice(&f, 1, 30_000., 2.);
        voice(&f, 2, 32_700., 4.);
        said.extend([(1, "明日の朝は早いからもう寝なさいね"), (2, "わかったでももう少しだけ本を読みたいの")]);
        h.line(text_line("a", A, 32_400.));
        let got = run(&mut h, 2_000., 50_000., &said);
        let a: Vec<u64> = got.iter().filter(|(u, _)| u == "a").map(|(_, s)| *s).collect();
        assert_eq!(a.last(), Some(&1), "{got:?}");
        // B arrives late too: the clip A gave back is its own.
        h.line(text_line("b", B, 37_500.));
        let got = run(&mut h, 50_000., 70_000., &said);
        assert_eq!(got, vec![("b".to_string(), 2)]);
    }

    #[test]
    fn a_pass_stops_hearing_clips_once_its_time_is_spent() {
        // A slow recogniser (a busy machine): one clip a pass, the rest in the passes after.
        let f = Fixture::new();
        voice(&f, 1, 10_000., 2.);
        voice(&f, 2, 11_000., 2.);
        voice(&f, 3, 12_000., 2.);
        let mut h = f.hooked();
        h.line(text_line("a", "窓の外では、静かに雨が降り続いている。", 12_500.));
        h.tick(30_000.);
        let calls = std::cell::Cell::new(0);
        let mut slow = |_: &[f32], _: u32| {
            calls.set(calls.get() + 1);
            std::thread::sleep(std::time::Duration::from_millis(words::PASS_MS as u64 + 20));
            Some(Vec::new())
        };
        h.by_words(30_000., &mut slow);
        assert_eq!(calls.get(), 1);
        h.by_words(30_100., &mut slow);
        h.by_words(30_200., &mut slow);
        h.by_words(30_300., &mut slow);
        assert_eq!(calls.get(), 3, "each clip is heard once");
    }

    #[test]
    fn without_the_recogniser_nothing_changes_and_it_is_tried_again() {
        let f = Fixture::new();
        voice(&f, 1, 10_000., 4.);
        let mut h = f.hooked();
        h.line(text_line("a", "でももう少しだけ本を読みたいの」", 12_500.));
        let mut none = |_: &[f32], _: u32| None;
        h.tick(20_000.);
        assert!(h.by_words(20_000., &mut none).is_empty());
        let said = [(1, "わかったでももう少しだけ本を読みたいの")];
        assert_eq!(run(&mut h, 20_000., 21_000., &said), vec![("a".to_string(), 1)]);
    }
}
#[test]
fn two_voice_files_as_long_as_each_other_are_two_voices() {
    // Live Electron game: whole voice files from the game's archive carry no loudness, and two
    // different voice files were 0.7 ms apart in length: taken for one sound played twice (an
    // effect), the second line never got its voice.
    let f = Fixture::new();
    let mut h = f.hooked();
    let mut matched = Vec::new();
    for i in 1..=8u64 {
        let ts = i as f64 * 6000.;
        let dur = if i == 3 || i == 7 { 2.6002 + (i / 7) as f64 * 0.0007 } else { 1.5 + i as f64 * 0.31 };
        let name = format!("clips/v{i}.wav");
        crate::wav::write(&f.0.join(&name), &vec![0.2; 16000], 16000).unwrap();
        f.event(json!({"ev":"clip","seq":i,"s":i,"api":"file","start":ts+20.,"t":ts+20.,"dur":dur,"file":name,
            "source":format!("data/sound/a_voice{i}.ogg"),"fmt":"ogg","meta":{"channel":"voice"}}));
        h.line(line(&i.to_string(), ts));
        matched.extend(h.tick(ts + 5000.).into_iter().map(|m| (m.line.uid, m.clip.seq)));
    }
    assert_eq!(matched.len(), 8, "{matched:?} groups: {:?}", h.report.groups);
    assert!(matched.iter().all(|(uid, seq)| uid == &seq.to_string()), "{matched:?}");
}
/// One sound of the format KiriKiri plays its voices in (mono 48 kHz DirectSound buffers, no names),
/// as loud as `rms`: the same recording played again measures the same.
fn kirikiri(f: &Fixture, seq: u64, start: f64, dur: f64, rms: f64, fmt: &str) {
    let name = format!("clips/k{seq}.wav");
    crate::wav::write(&f.0.join(&name), &vec![0.2; 16000], 16000).unwrap();
    f.event(json!({"ev":"clip","seq":seq,"s":seq,"api":"dsound","start":start,"t":start+dur*1000.,"dur":dur,"file":name,"fmt":fmt,"rms":rms}));
}
const KIRIKIRI_VOICE: &str = "pcm16 1ch 48000Hz";
fn kirikiri_group(h: &Hooked, fmt: &str) -> classify::Verdict {
    let group = format!("dsound | {fmt} | ");
    h.report.groups.iter().find(|v| v.group == group).cloned().unwrap_or_else(|| panic!("{:?}", h.report.groups))
}
/// Live KiriKiri (2026-11-25): a quote's 6.66 s voice, then the reader replays it from the text
/// box (`replays`, ms after its line; two text-box sounds before the first), then reads on.
/// Counted as one sound played three times, the voice stream scored 0.005 and was set aside,
/// remembered or not. Returns each line given a clip, with the clip, and the voice stream's verdict.
fn replayed_line(remembered: bool, before: bool, replays: &[f64]) -> (Vec<(String, u64)>, classify::Verdict) {
    let f = Fixture::new();
    let mut h = f.hooked();
    if remembered {
        h.remembered = Some(format!("dsound | {KIRIKIRI_VOICE} | "));
    }
    let mut got = Vec::new();
    let mut run = |h: &mut Hooked, now: f64| got.extend(h.tick(now).into_iter().map(|m| (m.line.uid, m.clip.seq)));
    // Two lines voiced before it, or none: it starts the session.
    let mut ts = 10_000.;
    if before {
        for (i, dur) in [(1u64, 2.4), (2, 3.9)] {
            kirikiri(&f, i, ts - 330., dur, 0.05 + i as f64 * 0.01, KIRIKIRI_VOICE);
            h.line(text_line(&i.to_string(), &format!("「台詞その{i}」"), ts));
            run(&mut h, ts + 6000.);
            ts += 8000.;
        }
    }
    kirikiri(&f, 3, ts - 330., 6.6626875, 0.0891, KIRIKIRI_VOICE);
    h.line(text_line("3", "「そんなこと言われても困ります」", ts));
    run(&mut h, ts + 8000.);
    kirikiri(&f, 50, ts + 40_550., 0.6252607709750567, 0.10716, "pcm16 1ch 44100Hz");
    kirikiri(&f, 51, ts + 41_735., 0.6252607709750567, 0.10716, "pcm16 1ch 44100Hz");
    for (k, at) in replays.iter().enumerate() {
        // Auto OCR reads the text box again as the reader clicks, just before the replay: the
        // same line (with the name box, and a misread character), not a new one.
        let read = ts + at - 2164.;
        h.line(Line {
            uid: format!("ocr{k}"),
            text: "芳乃\n「そんなこと言われても困りま寸」".into(),
            ts: read,
            appeared: None,
            ocr: true,
            scan: Some(format!("scan{k}")),
        });
        kirikiri(&f, 60 + k as u64, ts + at, 6.6626875, 0.0891, KIRIKIRI_VOICE);
        run(&mut h, ts + at + 8000.);
    }
    // The reader reads on: the next quotes have voices of their own.
    ts += replays.iter().fold(0., |a: f64, b| a.max(*b)) + 12_000.;
    for (i, dur) in [(4u64, 3.1), (5, 2.2)] {
        kirikiri(&f, i, ts - 330., dur, 0.05 + i as f64 * 0.01, KIRIKIRI_VOICE);
        h.line(text_line(&i.to_string(), &format!("「台詞その{i}」"), ts));
        run(&mut h, ts + 6000.);
        ts += 8000.;
    }
    let verdict = kirikiri_group(&h, KIRIKIRI_VOICE);
    (got, verdict)
}
#[test]
fn a_replayed_voice_line_keeps_a_remembered_stream_the_voice() {
    let (got, verdict) = replayed_line(true, false, &[43_141., 65_808.]);
    assert_eq!(got, [("3", 3), ("4", 4), ("5", 5)].map(|(l, s)| (l.to_string(), s)).to_vec(), "{verdict:?}");
    assert!(verdict.voice > 0.75, "{verdict:?}");
    // (The first replay, by now 20 s from every line, is no longer judged at all.)
    assert!(verdict.reasons.iter().any(|r| r.contains("of its clips replay a line's voice")), "{verdict:?}");
}
#[test]
fn a_replayed_voice_line_does_not_unseat_a_voice_stream_learned_this_session() {
    for replays in [&[43_141., 65_808.][..], &[8_700., 17_000., 25_500.]] {
        let (got, verdict) = replayed_line(false, true, replays);
        assert!(verdict.voice > 0.75, "{verdict:?}");
        // Every line its own voice, each once and as it is read: a replay is never a line's.
        assert_eq!(got, (1..=5u64).map(|i| (i.to_string(), i)).collect::<Vec<_>>(), "{replays:?} {verdict:?}");
        // The replayed line the session's first: once three voices have come with their lines,
        // the stream is the voice, and each of them is given its own.
        let (mut got, verdict) = replayed_line(false, false, replays);
        assert!(verdict.voice > 0.75, "{replays:?} {verdict:?}");
        got.sort();
        assert_eq!(got, (3..=5u64).map(|i| (i.to_string(), i)).collect::<Vec<_>>(), "{replays:?} {verdict:?}");
    }
}
#[test]
fn a_voice_replayed_soon_after_it_ends_is_a_replay_too() {
    // Replayed 2 s after it ended, within the window its own line's voice may start in.
    let (got, verdict) = replayed_line(true, false, &[8_700., 17_000., 25_500.]);
    assert!(verdict.voice > 0.75, "{verdict:?}");
    assert_eq!(got, [("3", 3), ("4", 4), ("5", 5)].map(|(l, s)| (l.to_string(), s)).to_vec(), "{verdict:?}");
}
#[test]
fn a_sound_played_again_as_it_ends_is_still_a_loop() {
    // Ambience started with a line and played again as each play ends (no line between): a
    // sound played again, not a replay.
    let f = Fixture::new();
    let mut h = f.hooked();
    for i in 1..=3u64 {
        let ts = i as f64 * 8000.;
        kirikiri(&f, i, ts - 330., 3.0 + i as f64 * 0.4, 0.05 + i as f64 * 0.01, KIRIKIRI_VOICE);
        h.line(text_line(&i.to_string(), &format!("「台詞その{i}」"), ts));
    }
    let amb = "pcm16 2ch 22050Hz";
    for k in 0..5u64 {
        kirikiri(&f, 100 + k, 40_000. + k as f64 * 2_150., 2.0, 0.03, amb);
    }
    h.line(text_line("4", "地の文", 40_200.));
    h.tick(60_000.);
    let v = kirikiri_group(&h, amb);
    assert!(v.reasons.iter().any(|r| r.contains("play the same sounds again")), "{v:?}");
    assert!(!v.reasons.iter().any(|r| r.contains("replay")), "{v:?}");
    assert!(v.voice < 0.1, "{v:?}");
}
#[test]
fn an_effect_played_again_with_new_lines_is_no_replay() {
    // The script fires the same 1.61 s effect with three different lines, apart: an effect.
    let f = Fixture::new();
    let mut h = f.hooked();
    let texts = ["「行くぞ」と彼は言った", "扉が勢いよく開いた", "風が吹き抜けていく"];
    for (i, text) in texts.iter().enumerate() {
        let ts = 10_000. + i as f64 * 9000.;
        kirikiri(&f, 100 + i as u64, ts - 320., 1.61, 0.142, "pcm16 2ch 48000Hz");
        h.line(text_line(&i.to_string(), text, ts));
    }
    h.tick(40_000.);
    let v = kirikiri_group(&h, "pcm16 2ch 48000Hz");
    assert!(v.reasons.iter().any(|r| r.contains("play the same sounds again")), "{v:?}");
    assert!(!v.reasons.iter().any(|r| r.contains("replay")), "{v:?}");
    assert_eq!(v.clips, 3, "{v:?}");
}
#[test]
fn a_sound_played_again_that_never_started_with_a_line_is_no_replay() {
    let f = Fixture::new();
    let mut h = f.hooked();
    // Each play 13 s or more from every line (and within 20 s of one: played while reading).
    for (k, start) in [25_000., 32_000., 60_000.].into_iter().enumerate() {
        kirikiri(&f, 100 + k as u64, start, 2.0, 0.03, KIRIKIRI_VOICE);
    }
    for (i, ts) in [10_000., 45_000., 80_000.].into_iter().enumerate() {
        h.line(text_line(&i.to_string(), "「台詞」", ts));
    }
    h.tick(90_000.);
    let v = kirikiri_group(&h, KIRIKIRI_VOICE);
    assert!(v.reasons.iter().any(|r| r.contains("play the same sounds again")), "{v:?}");
    assert!(v.voice < 0.1, "{v:?}");
}
/// The live replay with speech detection, opt-in: `KIMOCHI_ORT=<onnxruntime.dll>
/// KIMOCHI_REPLAY_WAV=<a voiced clip> cargo test --lib hooked::tests::a_replayed_voice_line_with -- --ignored`.
#[test]
#[ignore]
fn a_replayed_voice_line_with_speech_detection_keeps_the_stream() {
    ort::init_from(std::env::var("KIMOCHI_ORT").expect("KIMOCHI_ORT")).commit().unwrap();
    let src = std::path::PathBuf::from(std::env::var("KIMOCHI_REPLAY_WAV").expect("KIMOCHI_REPLAY_WAV"));
    let (samples, rate) = feed::decode(&src).unwrap();
    let dur = samples.len() as f64 / rate as f64;
    for remembered in [true, false] {
        let f = Fixture::new();
        let mut h = f.hooked();
        h.speech = Some(crate::vad::Vad::new().unwrap());
        if remembered {
            h.remembered = Some(format!("dsound | {KIRIKIRI_VOICE} | "));
        }
        let play = |seq: u64, start: f64| {
            let name = format!("clips/r{seq}.wav");
            std::fs::copy(&src, f.0.join(&name)).unwrap();
            f.event(json!({"ev":"clip","seq":seq,"s":seq,"api":"dsound","start":start,"t":start+dur*1000.,"dur":dur,"file":name,"fmt":KIRIKIRI_VOICE,"rms":0.0891}));
        };
        let mut got = Vec::new();
        let mut ts = 10_000.;
        if !remembered {
            // Two other voices first (the real clip's speech, as loud as another recording).
            for i in 1..=2u64 {
                let name = format!("clips/v{i}.wav");
                std::fs::copy(&src, f.0.join(&name)).unwrap();
                f.event(json!({"ev":"clip","seq":i,"s":i,"api":"dsound","start":ts-330.,"t":ts-330.+dur*1000.,"dur":dur+i as f64*0.1,"file":name,"fmt":KIRIKIRI_VOICE,"rms":0.05+i as f64*0.01}));
                h.line(text_line(&format!("v{i}"), "「台詞」", ts));
                got.extend(h.tick(ts + dur * 1000. + 2000.).into_iter().map(|m| (m.line.uid, m.clip.seq)));
                ts += dur * 1000. + 4000.;
            }
        }
        play(10, ts - 330.);
        h.line(text_line("a", "「そんなこと言われても困ります」", ts));
        got.extend(h.tick(ts + dur * 1000. + 2000.).into_iter().map(|m| (m.line.uid, m.clip.seq)));
        for (k, at) in [43_141., 65_808.].into_iter().enumerate() {
            // Read again by Auto OCR just before (as live).
            h.line(Line {
                uid: format!("ocr{k}"),
                text: "「そんなこと言われても困ります」".into(),
                ts: ts + at - 2164.,
                appeared: None,
                ocr: true,
                scan: Some(format!("scan{k}")),
            });
            play(11 + k as u64, ts + at);
            got.extend(h.tick(ts + at + dur * 1000. + 2000.).into_iter().map(|m| (m.line.uid, m.clip.seq)));
        }
        let v = kirikiri_group(&h, KIRIKIRI_VOICE);
        assert!(v.voice > 0.75, "remembered {remembered}: {v:?}");
        assert!(got.contains(&("a".to_string(), 10)), "remembered {remembered}: {got:?}");
        assert_eq!(h.report.rejected, 0, "remembered {remembered}");
    }
}
