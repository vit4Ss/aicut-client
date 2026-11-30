//! Preview playback: plays the timeline from the playhead with FFmpeg, using the same filtergraph as the export.
//! One process decodes the picture to raw BGRA frames (small size), another the sound to 48 kHz stereo f32
//! for the speakers. The UI calls [`Playback::tick`] on a timer to get the frame for the current time.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::num::NonZero;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context as _, Result};

use super::media::{command, Tools};
use super::model::Project;
use super::render::{build_graph, frame_size, GraphOpts, Resolution};
use super::timeline as tlops;

const RATE: u32 = 48_000;
/// Sound is handed to the speakers in 0.1 s pieces.
const CHUNK_FRAMES: usize = 4_800;
/// How long to wait for the sound before starting the picture without it.
const AUDIO_WAIT: Duration = Duration::from_millis(1500);

const AUDIO_STARTING: u8 = 0;
const AUDIO_READY: u8 = 1;
const AUDIO_PLAYING: u8 = 2;
const AUDIO_NONE: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioStatus {
    Starting,
    Playing,
    /// No output device (or it failed): the picture plays silently.
    Unavailable,
}

/// The project with its timeline cut to start at `t0`, narration shifted with it (a line already being spoken
/// gets a negative start). Music is offset separately (see `audio_args`).
pub fn from_time(p: &Project, t0: f64) -> Project {
    let mut q = p.clone();
    let tl = &mut q.timeline;
    let Some((i, off)) = tlops::clip_at(tl, t0) else { return q };
    tl.clips.drain(..i);
    if let Some(first) = tl.clips.first_mut() {
        first.src_in = (first.src_in + off * first.look.speed()).min(first.src_out);
    }
    // a sliver of less than a frame is not worth decoding
    if tl.clips.first().is_some_and(|c| c.duration() < 0.02) && tl.clips.len() > 1 {
        tl.clips.remove(0);
    }
    // everything before the new first frame moves out of the timeline
    let shift = p.timeline.duration() - tl.duration();
    for v in &mut tl.voice {
        v.start -= shift;
    }
    tl.voice.retain(|v| v.start + v.duration.max(0.5) > 0.);
    for x in &mut tl.texts {
        x.start -= shift;
    }
    tl.texts.retain(|x| x.end() > 0.);
    // 画中画 and sounds: shifted too; one already playing starts part-way into its source
    for list in [&mut tl.overlays, &mut tl.sounds] {
        for o in list.iter_mut() {
            o.start -= shift;
            if o.start < 0. {
                o.src_in = (o.src_in - o.start * o.look.speed()).min(o.src_out);
                o.start = 0.;
            }
        }
        list.retain(|o| o.duration() > 0.02);
    }
    if let Some(crate::core::model::Cover::Frame(t)) = tl.cover.as_mut() {
        *t -= shift;
    }
    q
}

/// Picture size for the preview: the output aspect with its long side at `long_side` (even numbers).
pub fn preview_size(p: &Project, long_side: u32) -> (u32, u32) {
    let (w, h) = frame_size(p, Resolution::P1080);
    let k = long_side as f64 / w.max(h) as f64;
    let even = |v: f64| (((v * k) / 2.).round() * 2.).max(2.) as u32;
    (even(w as f64), even(h as f64))
}

struct Shared {
    stop: AtomicBool,
    go: AtomicBool,
    audio: AtomicU8,
    video_done: AtomicBool,
    error: Mutex<Option<String>>,
    children: Mutex<Vec<Child>>,
}

impl Shared {
    fn fail(&self, msg: String) {
        let mut e = self.error.lock().unwrap();
        if e.is_none() {
            *e = Some(msg);
        }
    }
}

pub enum Tick {
    /// Still buffering.
    Waiting,
    /// Current timeline time, and a new frame (BGRA, `size`) if the picture moved on.
    Frame { time: f64, frame: Option<Vec<u8>> },
    Ended,
    Failed(String),
}

pub struct Playback {
    pub t0: f64,
    /// Seconds from t0 to the end of the timeline.
    pub len: f64,
    pub fps: u32,
    pub size: (u32, u32),
    frames: Receiver<Vec<u8>>,
    pending: VecDeque<Vec<u8>>,
    disconnected: bool,
    shared: Arc<Shared>,
    started: Option<Instant>,
    created: Instant,
    /// Index of the last frame handed out (-1 = none yet).
    shown: i64,
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        for c in self.shared.children.lock().unwrap().iter_mut() {
            c.kill().ok();
            c.wait().ok();
        }
    }
}

fn base_args() -> Vec<String> {
    ["-hide_banner", "-nostats", "-loglevel", "error", "-nostdin"].map(String::from).to_vec()
}

/// FFmpeg arguments for the picture (raw BGRA frames on stdout).
pub(crate) fn video_args(p: &Project, size: (u32, u32), fps: u32) -> Result<Vec<String>> {
    let o = GraphOpts { w: size.0, h: size.1, fps, video: true, audio: false, subtitles: false, loudnorm: false, music_offset: 0., ai_label: false };
    let g = build_graph(p, &o, &std::env::temp_dir())?;
    let mut a = base_args();
    a.extend(g.inputs);
    a.extend(["-filter_complex".into(), g.graph, "-map".into(), g.video_out.unwrap()]);
    a.extend(["-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"].map(String::from));
    Ok(a)
}

/// FFmpeg arguments for the sound (48 kHz stereo f32 little-endian on stdout).
pub(crate) fn audio_args(p: &Project, music_offset: f64) -> Result<Vec<String>> {
    let o = GraphOpts { w: 2, h: 2, fps: 30, video: false, audio: true, subtitles: false, loudnorm: false, music_offset, ai_label: false };
    let g = build_graph(p, &o, &std::env::temp_dir())?;
    let mut a = base_args();
    a.extend(g.inputs);
    a.extend(["-filter_complex".into(), g.graph, "-map".into(), g.audio_out.unwrap()]);
    a.extend(["-f", "f32le", "-ar", "48000", "-ac", "2", "pipe:1"].map(String::from));
    Ok(a)
}

/// Read until `buf` is full or the stream ends; returns the number of bytes read.
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> usize {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    n
}

fn spawn_ffmpeg(tools: &Tools, args: &[String], sh: &Arc<Shared>, what: &'static str) -> Result<std::process::ChildStdout> {
    let mut child = command(&tools.ffmpeg).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context(t!("无法启动 FFmpeg"))?;
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let sh2 = sh.clone();
    std::thread::spawn(move || {
        let last = BufReader::new(err).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()).last();
        if let Some(l) = last {
            if !sh2.stop.load(Ordering::Relaxed) {
                log::warn!("preview {what}: {l}");
                if what == "video" {
                    sh2.fail(t!("无法播放：{l}", l = l));
                }
            }
        }
    });
    sh.children.lock().unwrap().push(child);
    Ok(out)
}

impl Playback {
    /// Start playing `p` from timeline time `t0`. With `sound` false (tests) no audio device is opened.
    pub fn start(tools: &Tools, p: &Project, t0: f64, long_side: u32, fps: u32, sound: bool) -> Result<Self> {
        let total = p.timeline.duration();
        if p.timeline.clips.is_empty() || total <= 0. {
            bail!(t!("时间线是空的，先生成初剪或加几个镜头"));
        }
        let t0 = t0.clamp(0., total);
        let q = from_time(p, t0);
        let len = q.timeline.duration();
        if len < 0.05 {
            bail!(t!("已经播放到结尾"));
        }
        let size = preview_size(p, long_side);
        let vargs = video_args(&q, size, fps)?;
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            go: AtomicBool::new(false),
            audio: AtomicU8::new(if sound { AUDIO_STARTING } else { AUDIO_NONE }),
            video_done: AtomicBool::new(false),
            error: Mutex::new(None),
            children: Mutex::new(Vec::new()),
        });

        // picture
        let mut out = spawn_ffmpeg(tools, &vargs, &shared, "video")?;
        let (tx, rx) = sync_channel::<Vec<u8>>(10);
        let frame_bytes = (size.0 * size.1 * 4) as usize;
        let sh = shared.clone();
        std::thread::spawn(move || {
            loop {
                let mut buf = vec![0u8; frame_bytes];
                if read_full(&mut out, &mut buf) < frame_bytes || tx.send(buf).is_err() {
                    break;
                }
            }
            sh.video_done.store(true, Ordering::Relaxed);
        });

        // sound
        if sound {
            let aargs = audio_args(&q, t0)?;
            let tools = tools.clone();
            let sh = shared.clone();
            std::thread::spawn(move || audio_thread(&tools, &aargs, &sh));
        }

        Ok(Self { t0, len, fps, size, frames: rx, pending: VecDeque::new(), disconnected: false, shared, started: None, created: Instant::now(), shown: -1 })
    }

    pub fn audio_status(&self) -> AudioStatus {
        match self.shared.audio.load(Ordering::Relaxed) {
            AUDIO_STARTING | AUDIO_READY => AudioStatus::Starting,
            AUDIO_PLAYING => AudioStatus::Playing,
            _ => AudioStatus::Unavailable,
        }
    }

    pub fn is_started(&self) -> bool {
        self.started.is_some()
    }

    fn fill(&mut self) {
        while self.pending.len() < 12 {
            match self.frames.try_recv() {
                Ok(f) => self.pending.push_back(f),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.disconnected = true;
                    break;
                }
            }
        }
    }

    /// Advance to the current time. Call every ~16 ms.
    pub fn tick(&mut self) -> Tick {
        self.fill();
        let Some(start) = self.started else {
            if let Some(e) = self.shared.error.lock().unwrap().clone() {
                return Tick::Failed(e);
            }
            if self.pending.is_empty() {
                if self.disconnected {
                    return Tick::Failed(t!("无法播放：没有解码出画面").into());
                }
                return Tick::Waiting;
            }
            let audio = self.shared.audio.load(Ordering::Relaxed);
            if audio == AUDIO_STARTING && self.created.elapsed() < AUDIO_WAIT {
                return Tick::Waiting;
            }
            // picture and sound are both buffered: start the clock together
            self.shared.go.store(true, Ordering::Relaxed);
            self.started = Some(Instant::now());
            self.shown = 0;
            return Tick::Frame { time: self.t0, frame: self.pending.pop_front() };
        };
        let elapsed = start.elapsed().as_secs_f64();
        if elapsed >= self.len {
            return Tick::Ended;
        }
        let target = (elapsed * self.fps as f64).floor() as i64;
        let mut frame = None;
        while self.shown < target {
            match self.pending.pop_front() {
                Some(f) => {
                    frame = Some(f);
                    self.shown += 1;
                }
                None => {
                    self.fill();
                    if self.pending.is_empty() {
                        break;
                    }
                }
            }
        }
        if frame.is_none() && self.pending.is_empty() && self.disconnected && self.shared.video_done.load(Ordering::Relaxed) && elapsed + 0.1 >= self.len {
            return Tick::Ended;
        }
        Tick::Frame { time: self.t0 + elapsed, frame }
    }

    /// Wait for the next decoded frame (tests).
    #[cfg(test)]
    fn next_frame_blocking(&mut self, timeout: Duration) -> Option<Vec<u8>> {
        self.frames.recv_timeout(timeout).ok()
    }
}

fn audio_thread(tools: &Tools, args: &[String], sh: &Arc<Shared>) {
    let sink = match rodio::DeviceSinkBuilder::open_default_sink() {
        Ok(mut s) => {
            s.log_on_drop(false);
            s
        }
        Err(e) => {
            log::info!("no audio output: {e}");
            sh.audio.store(AUDIO_NONE, Ordering::Relaxed);
            return;
        }
    };
    let player = rodio::Player::connect_new(sink.mixer());
    player.pause();
    let mut out = match spawn_ffmpeg(tools, args, sh, "audio") {
        Ok(o) => o,
        Err(e) => {
            log::warn!("preview audio: {e}");
            sh.audio.store(AUDIO_NONE, Ordering::Relaxed);
            return;
        }
    };
    let (ch, rate) = (NonZero::new(2u16).unwrap(), NonZero::new(RATE).unwrap());
    let mut buf = vec![0u8; CHUNK_FRAMES * 2 * 4];
    let mut queued = 0usize;
    let mut playing = false;
    let begin = |player: &rodio::Player| -> bool {
        sh.audio.store(AUDIO_READY, Ordering::Relaxed);
        while !sh.go.load(Ordering::Relaxed) {
            if sh.stop.load(Ordering::Relaxed) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        player.play();
        sh.audio.store(AUDIO_PLAYING, Ordering::Relaxed);
        true
    };
    while !sh.stop.load(Ordering::Relaxed) {
        let n = read_full(&mut out, &mut buf);
        let n = n - n % 8;
        if n == 0 {
            break;
        }
        let samples: Vec<f32> = buf[..n].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        player.append(rodio::buffer::SamplesBuffer::new(ch, rate, samples));
        queued += 1;
        if !playing && queued >= 3 {
            if !begin(&player) {
                return;
            }
            playing = true;
        }
        // stay about a second ahead of the speakers
        while player.len() > 10 && !sh.stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    if !playing && queued > 0 && !sh.stop.load(Ordering::Relaxed) {
        if !begin(&player) {
            return;
        }
    }
    while !player.empty() && !sh.stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(20));
    }
    player.stop();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::media::{analyze, new_asset};
    use crate::core::model::*;

    fn clip(a: &str, i: f64, o: f64) -> Clip {
        Clip { id: new_id("c"), asset_id: a.into(), src_in: i, src_out: o, locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None }
    }

    fn project() -> Project {
        let mut p: Project = serde_json::from_str(r#"{"version":1,"id":"p","name":"测试","created":"2026-11-27T00:00:00+08:00","modified":"2026-11-27T00:00:00+08:00"}"#).unwrap();
        p.timeline.clips = vec![clip("a", 1., 3.), clip("b", 0., 1.5), clip("a", 4., 5.)];
        p.timeline.voice = vec![
            VoiceLine { id: "v1".into(), start: 0.2, text: "一".into(), duration: 1.0, audio: None, by_ai: false },
            VoiceLine { id: "v2".into(), start: 2.5, text: "二".into(), duration: 1.5, audio: None, by_ai: false },
        ];
        p
    }

    #[test]
    fn timeline_from_the_playhead() {
        let p = project();
        let q = from_time(&p, 2.5);
        assert_eq!(q.timeline.clips.len(), 2);
        assert!((q.timeline.clips[0].src_in - 0.5).abs() < 1e-9, "second clip entered 0.5 s in");
        assert!((q.timeline.duration() - 2.0).abs() < 1e-9, "4.5 s timeline, 2 s left");
        assert_eq!(q.timeline.voice.len(), 1, "line that ended before the playhead is dropped");
        assert!(q.timeline.voice[0].start.abs() < 1e-9);
        let q = from_time(&p, 3.0);
        assert!((q.timeline.voice[0].start + 0.5).abs() < 1e-9, "line already speaking starts before 0");
        let q = from_time(&p, 0.);
        assert_eq!(q.timeline.clips.len(), 3);
        assert!((q.timeline.voice[0].start - 0.2).abs() < 1e-9);
        // exactly on a cut: no zero-length sliver
        let q = from_time(&p, 2.0);
        assert_eq!(q.timeline.clips.len(), 2);
        assert!((q.timeline.duration() - 2.5).abs() < 1e-9);
    }

    #[test]
    fn preview_keeps_the_output_aspect() {
        let mut p = project();
        assert_eq!(preview_size(&p, 720), (406, 720));
        p.brief.aspect = Aspect::Landscape;
        assert_eq!(preview_size(&p, 720), (720, 406));
        p.brief.aspect = Aspect::Square;
        assert_eq!(preview_size(&p, 720), (720, 720));
    }

    fn real_project(dir: &std::path::Path, tools: &Tools) -> Project {
        let v = dir.join("营地.mp4");
        let mut c = command(&tools.ffmpeg);
        c.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x240:d=4:r=30", "-f", "lavfi", "-i", "sine=f=440:d=4", "-c:v", "mpeg4", "-c:a", "aac", "-shortest"]).arg(&v);
        assert!(c.status().unwrap().success());
        let img = dir.join("logo.png");
        let mut c = command(&tools.ffmpeg);
        c.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=orange:s=200x150", "-frames:v", "1", "-update", "1"]).arg(&img);
        assert!(c.status().unwrap().success());
        let a = analyze(tools, new_asset(&v).unwrap(), &dir.join("c1"), &|_| {}).unwrap();
        let b = analyze(tools, new_asset(&img).unwrap(), &dir.join("c2"), &|_| {}).unwrap();
        let mut p = project();
        p.timeline.clips = vec![clip(&a.id, 0.5, 2.0), clip(&b.id, 0., 1.0), clip(&a.id, 3.0, 3.5)];
        p.assets = vec![a, b];
        p
    }

    #[test]
    fn decodes_frames_and_sound_from_the_playhead() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let p = real_project(dir.path(), &tools);
        assert!((p.timeline.duration() - 3.0).abs() < 1e-9);
        // picture: 2 s left from t0 = 1.0 at 30 fps
        let mut pb = Playback::start(&tools, &p, 1.0, 160, 30, false).unwrap();
        assert_eq!(pb.size, (90, 160));
        assert!((pb.len - 2.0).abs() < 1e-9);
        let mut n = 0;
        while let Some(f) = pb.next_frame_blocking(Duration::from_secs(10)) {
            assert_eq!(f.len(), 90 * 160 * 4);
            if n == 30 {
                // 1.0 s in: the orange still (BGRA: blue low, red high)
                let px = &f[(80 * 90 + 45) * 4..(80 * 90 + 45) * 4 + 4];
                assert!(px[2] > 200 && px[0] < 80, "orange expected, got {px:?}");
            }
            n += 1;
        }
        assert!((58..=62).contains(&n), "frames decoded: {n}");
        // sound: same span, 48 kHz stereo f32
        let out = command(&tools.ffmpeg).args(audio_args(&from_time(&p, 1.0), 1.0).unwrap()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let secs = out.stdout.len() as f64 / (RATE as f64 * 2. * 4.);
        assert!((secs - 2.0).abs() < 0.05, "audio seconds {secs}");
        let loud = out.stdout[..RATE as usize * 8 / 2].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]).abs()).fold(0f32, f32::max);
        assert!(loud > 0.05, "first half second carries the clip's tone: {loud}");
    }

    #[test]
    fn ticks_follow_the_clock() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let p = real_project(dir.path(), &tools);
        let mut pb = Playback::start(&tools, &p, 2.4, 160, 30, false).unwrap();
        let began = Instant::now();
        let mut frames = 0;
        let mut last_time = 0.;
        loop {
            match pb.tick() {
                Tick::Waiting => assert!(began.elapsed() < Duration::from_secs(10), "never started"),
                Tick::Frame { time, frame } => {
                    assert!(time >= 2.4 - 1e-9 && time >= last_time);
                    last_time = time;
                    frames += frame.is_some() as usize;
                }
                Tick::Ended => break,
                Tick::Failed(e) => panic!("{e}"),
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        assert!(last_time > 2.9 && last_time <= 3.0 + 1e-9, "ran to the end: {last_time}");
        assert!(frames >= 12, "frames shown in 0.6 s: {frames}");
    }

    #[test]
    fn music_and_voice_files_are_mixed() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let mut p = real_project(dir.path(), &tools);
        // silent picture-only timeline: the image clip, so all sound comes from voice + music
        p.timeline.clips = vec![p.timeline.clips[1].clone(), p.timeline.clips[1].clone()];
        let tone = |name: &str, f: u32, d: &str| {
            let path = dir.path().join(name);
            let s = command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", &format!("sine=f={f}:d={d}")]).arg(&path).status().unwrap();
            assert!(s.success());
            path
        };
        p.timeline.voice = vec![VoiceLine { id: "v".into(), start: 1.0, text: "说".into(), duration: 0.5, audio: Some(tone("v.wav", 300, "0.5")), by_ai: false }];
        p.timeline.music = Some(MusicTrack { name: "bgm".into(), path: Some(tone("m.wav", 800, "1")), duck_db: 0., beats: Vec::new() });
        let out = command(&tools.ffmpeg).args(audio_args(&p, 0.).unwrap()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let s: Vec<f32> = out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let peak = |a: f64, b: f64| s[(a * RATE as f64) as usize * 2..(b * RATE as f64) as usize * 2].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((s.len() as f64 / (RATE as f64 * 2.) - 2.0).abs() < 0.05, "length follows the clips");
        let music_only = peak(0.2, 0.8);
        let with_voice = peak(1.1, 1.4);
        assert!(music_only > 0.02 && music_only < 0.2, "looped music under -9 dB: {music_only}");
        assert!(peak(1.6, 1.9) > 0.02, "music loops past its 1 s length");
        assert!(with_voice > music_only, "voice is added on top: {with_voice} vs {music_only}");
    }
}
