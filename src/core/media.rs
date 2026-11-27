//! FFmpeg / FFprobe: locate the binaries, read file info, extract frames, find shot boundaries.
//! Everything here is blocking; the UI calls it from the background executor.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use anyhow::{anyhow, bail, Context as _, Result};
use serde_json::Value;

use super::model::{new_id, Asset, AssetKind, AssetStatus, Segment};

/// Seconds an imported still image lasts by default.
pub const IMAGE_SECONDS: f64 = 3.0;
const FILMSTRIP_FRAMES: usize = 18;
const MIN_SEGMENT: f64 = 1.0;
const MAX_SEGMENT: f64 = 8.0;
const SCENE_THRESHOLD: f64 = 0.30;

#[derive(Clone, Debug)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl Tools {
    /// Look next to aicut.exe first (the Windows package ships FFmpeg there), then in PATH.
    pub fn locate() -> Result<Self> {
        Ok(Self { ffmpeg: find_tool("ffmpeg")?, ffprobe: find_tool("ffprobe")? })
    }

    pub fn version(&self) -> Option<String> {
        let out = command(&self.ffmpeg).arg("-version").output().ok()?;
        String::from_utf8_lossy(&out.stdout).lines().next().map(|l| l.to_string())
    }
}

fn find_tool(name: &str) -> Result<PathBuf> {
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [dir.join(&file), dir.join("ffmpeg").join(&file), dir.join("ffmpeg").join("bin").join(&file)] {
                if cand.is_file() {
                    return Ok(cand);
                }
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join(&file);
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    bail!("找不到 {file}。请把 FFmpeg 放在 AICut 程序旁边，或加入系统 PATH。")
}

/// A Command that does not flash a console window on Windows.
pub fn command(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

fn run(mut c: Command) -> Result<Output> {
    let out = c.output().with_context(|| format!("无法运行 {:?}", c.get_program()))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("未知错误");
        bail!("FFmpeg 处理失败：{last}");
    }
    Ok(out)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProbeInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_video: bool,
    pub has_audio: bool,
    /// Clockwise rotation from the stream's display matrix (phones record rotated).
    pub rotation: i32,
}

impl ProbeInfo {
    /// Width/height as displayed (after rotation).
    pub fn display_size(&self) -> (u32, u32) {
        if self.rotation.abs() % 180 == 90 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

pub fn probe(tools: &Tools, path: &Path) -> Result<ProbeInfo> {
    let mut c = command(&tools.ffprobe);
    c.args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"]).arg(path);
    let out = run(c)?;
    parse_probe(&String::from_utf8_lossy(&out.stdout))
}

fn parse_probe(json: &str) -> Result<ProbeInfo> {
    let v: Value = serde_json::from_str(json).context("无法解析 ffprobe 输出")?;
    let mut info = ProbeInfo::default();
    let num = |x: &Value| x.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| x.as_f64());
    if let Some(d) = v.pointer("/format/duration").and_then(num) {
        info.duration = d;
    }
    for s in v["streams"].as_array().into_iter().flatten() {
        match s["codec_type"].as_str() {
            Some("video") if !info.has_video => {
                // Attached cover art in audio files is a "video" stream with disposition attached_pic.
                if s.pointer("/disposition/attached_pic").and_then(|x| x.as_i64()) == Some(1) {
                    continue;
                }
                info.has_video = true;
                info.width = s["width"].as_u64().unwrap_or(0) as u32;
                info.height = s["height"].as_u64().unwrap_or(0) as u32;
                info.fps = parse_rate(s["avg_frame_rate"].as_str()).or_else(|| parse_rate(s["r_frame_rate"].as_str())).unwrap_or(0.);
                if let Some(d) = num(&s["duration"]) {
                    if info.duration <= 0. {
                        info.duration = d;
                    }
                }
                for sd in s["side_data_list"].as_array().into_iter().flatten() {
                    if let Some(r) = sd["rotation"].as_i64() {
                        info.rotation = (-r as i32).rem_euclid(360);
                    }
                }
                if let Some(r) = s.pointer("/tags/rotate").and_then(|x| x.as_str()).and_then(|x| x.parse::<i32>().ok()) {
                    info.rotation = r.rem_euclid(360);
                }
            }
            Some("audio") => info.has_audio = true,
            _ => {}
        }
    }
    if !info.has_video && !info.has_audio {
        bail!("文件里没有可用的画面或声音");
    }
    Ok(info)
}

fn parse_rate(s: Option<&str>) -> Option<f64> {
    let s = s?;
    let (a, b) = s.split_once('/').unwrap_or((s, "1"));
    let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
    (b > 0. && a > 0.).then(|| a / b)
}

/// One JPEG frame at `at` seconds, scaled to `width` px wide.
pub fn extract_frame(tools: &Tools, input: &Path, at: f64, width: u32, out: &Path) -> Result<()> {
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut c = command(&tools.ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-y"]);
    // Seeking a single still image (even to 0) makes ffmpeg drop its only frame.
    if at > 0.001 {
        c.args(["-ss", &format!("{at:.3}")]);
    }
    c.arg("-i")
        .arg(input)
        .args(["-frames:v", "1", "-update", "1", "-vf", &format!("scale={width}:-2"), "-q:v", "4"])
        .arg(out);
    run(c)?;
    if !out.is_file() {
        bail!("没有取到画面（{at:.1} 秒）");
    }
    Ok(())
}

/// Shot boundaries (seconds) where the picture changes a lot.
pub fn detect_scenes(tools: &Tools, input: &Path) -> Result<Vec<f64>> {
    let mut c = command(&tools.ffmpeg);
    c.args(["-hide_banner", "-nostats", "-i"])
        .arg(input)
        .args(["-an", "-vf", &format!("scale=240:-2,select='gt(scene,{SCENE_THRESHOLD})',showinfo"), "-f", "null", "-"]);
    let out = run(c)?;
    Ok(parse_showinfo_times(&String::from_utf8_lossy(&out.stderr)))
}

fn parse_showinfo_times(stderr: &str) -> Vec<f64> {
    stderr
        .lines()
        .filter(|l| l.contains("Parsed_showinfo"))
        .filter_map(|l| {
            let i = l.find("pts_time:")? + "pts_time:".len();
            l[i..].split_whitespace().next()?.parse::<f64>().ok()
        })
        .collect()
}

/// Turn cut points into segments of 1–8 s: short pieces merge into the previous one, long ones are split evenly.
pub fn segments_from_cuts(duration: f64, cuts: &[f64]) -> Vec<(f64, f64)> {
    if duration <= 0. {
        return Vec::new();
    }
    let mut bounds: Vec<f64> = std::iter::once(0.)
        .chain(cuts.iter().copied().filter(|&c| c > 0.05 && c < duration - 0.05))
        .chain(std::iter::once(duration))
        .collect();
    bounds.sort_by(|a, b| a.partial_cmp(b).unwrap());
    bounds.dedup_by(|a, b| (*a - *b).abs() < 1e-3);

    let mut merged: Vec<(f64, f64)> = Vec::new();
    for w in bounds.windows(2) {
        let (a, b) = (w[0], w[1]);
        match merged.last_mut() {
            Some(last) if b - a < MIN_SEGMENT || last.1 - last.0 < MIN_SEGMENT => last.1 = b,
            _ => merged.push((a, b)),
        }
    }
    let mut out = Vec::new();
    for (a, b) in merged {
        let len = b - a;
        if len > MAX_SEGMENT {
            let n = (len / 5.0).ceil().max(2.) as usize;
            let step = len / n as f64;
            for i in 0..n {
                out.push((a + step * i as f64, if i + 1 == n { b } else { a + step * (i + 1) as f64 }));
            }
        } else {
            out.push((a, b));
        }
    }
    out
}

/// Full local analysis of one asset: file info, poster, filmstrip, shot segments with thumbnails.
/// `progress` receives 0..=1. The returned asset has status Ready.
pub fn analyze(tools: &Tools, mut asset: Asset, cache: &Path, progress: &dyn Fn(f32)) -> Result<Asset> {
    let path = asset.path.clone();
    if !path.is_file() {
        bail!("找不到文件：{}", path.display());
    }
    asset.size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    std::fs::create_dir_all(cache)?;
    progress(0.05);
    let info = probe(tools, &path)?;
    let (w, h) = info.display_size();
    asset.width = w;
    asset.height = h;
    asset.fps = info.fps;
    asset.has_audio = info.has_audio;
    progress(0.15);

    match asset.kind {
        AssetKind::Audio => {
            asset.duration = info.duration;
            asset.segments = vec![Segment {
                id: new_id("s"),
                asset_id: asset.id.clone(),
                start: 0.,
                end: info.duration,
                label: "整段音频".into(),
                tags: vec!["音频".into()],
                ..Default::default()
            }];
        }
        AssetKind::Image => {
            asset.duration = IMAGE_SECONDS;
            let poster = cache.join("poster.jpg");
            extract_frame(tools, &path, 0., 480, &poster)?;
            asset.poster = Some(poster.clone());
            asset.filmstrip = vec![poster.clone()];
            asset.segments = vec![Segment {
                id: new_id("s"),
                asset_id: asset.id.clone(),
                start: 0.,
                end: IMAGE_SECONDS,
                label: "图片".into(),
                tags: vec!["图片".into()],
                thumb: Some(poster),
                ..Default::default()
            }];
        }
        AssetKind::Video => {
            if !info.has_video || info.duration <= 0. {
                bail!("这个文件没有可用的画面");
            }
            asset.duration = info.duration;
            let d = info.duration;
            let poster = cache.join("poster.jpg");
            extract_frame(tools, &path, (d * 0.1).min(1.0), 480, &poster)?;
            asset.poster = Some(poster);
            progress(0.25);

            let n = FILMSTRIP_FRAMES.min((d.ceil() as usize).max(2));
            let mut strip = Vec::with_capacity(n);
            for i in 0..n {
                let at = d * (i as f64 + 0.5) / n as f64;
                let f = cache.join(format!("strip_{i:02}.jpg"));
                extract_frame(tools, &path, at, 160, &f)?;
                strip.push(f);
                progress(0.25 + 0.35 * (i + 1) as f32 / n as f32);
            }
            asset.filmstrip = strip;

            if info.has_audio {
                let wave = cache.join("wave.png");
                if waveform(tools, &path, &wave).is_ok() {
                    asset.waveform = Some(wave);
                }
            }
            let cuts = detect_scenes(tools, &path).unwrap_or_default();
            progress(0.75);
            let ranges = segments_from_cuts(d, &cuts);
            let total = ranges.len().max(1);
            asset.segments = ranges
                .into_iter()
                .enumerate()
                .map(|(i, (a, b))| {
                    let thumb = cache.join(format!("seg_{i:03}.jpg"));
                    let ok = extract_frame(tools, &path, (a + b) / 2., 320, &thumb).is_ok();
                    progress(0.75 + 0.25 * (i + 1) as f32 / total as f32);
                    Segment {
                        id: new_id("s"),
                        asset_id: asset.id.clone(),
                        start: a,
                        end: b,
                        label: format!("片段 {}", i + 1),
                        thumb: ok.then_some(thumb),
                        ..Default::default()
                    }
                })
                .collect();
        }
    }
    asset.status = AssetStatus::Ready;
    progress(1.0);
    Ok(asset)
}

/// When to take frames of a segment for AI analysis: just after the start, the middle, just before the end,
/// plus one every 2 s in segments longer than 6 s (at most 8).
pub fn analysis_times(start: f64, end: f64) -> Vec<f64> {
    let d = (end - start).max(0.);
    let pad = (d * 0.1).min(0.3);
    let mut v = vec![start + pad, start + d / 2., (end - pad).max(start)];
    if d > 6. {
        let mut t = start + 2.;
        while t < end - 1. && v.len() < 8 {
            if v.iter().all(|x| (x - t).abs() > 0.8) {
                v.push(t);
            }
            t += 2.;
        }
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v.dedup_by(|a, b| (*a - *b).abs() < 0.05);
    v
}

/// What AI analysis uploads for one file: frames of every segment (JPEG, long side 512 px, base64) and the
/// sound as 16 kHz mono AAC. Never the whole video. `work` is a scratch folder.
pub fn analysis_request(tools: &Tools, asset: &Asset, work: &Path, progress: &dyn Fn(f32)) -> Result<crate::ai::types::AnalyzeSegmentsRequest> {
    use base64::Engine as _;
    use crate::ai::types::{AnalyzeSegmentsRequest, AssetInfo, SegmentFrames};
    let b64 = |p: &Path| -> Result<String> { Ok(base64::engine::general_purpose::STANDARD.encode(std::fs::read(p)?)) };
    std::fs::create_dir_all(work)?;
    let width = if asset.height > asset.width && asset.height > 0 { (512 * asset.width / asset.height).max(64) / 2 * 2 } else { 512 };
    let total = asset.segments.len().max(1);
    let mut segments = Vec::new();
    for (i, s) in asset.segments.iter().enumerate() {
        let mut frames = Vec::new();
        let times = if asset.kind == AssetKind::Image { vec![0.] } else { analysis_times(s.start, s.end) };
        for (k, at) in times.into_iter().enumerate() {
            let f = work.join(format!("s{i:03}_{k}.jpg"));
            if extract_frame(tools, &asset.path, at, width, &f).is_ok() {
                frames.push(b64(&f)?);
            }
        }
        if frames.is_empty() {
            bail!("取不到「{}」的画面", s.label);
        }
        segments.push(SegmentFrames { id: s.id.clone(), start: s.start, end: s.end, frames });
        progress(0.8 * (i + 1) as f32 / total as f32);
    }
    let mut audio_base64 = None;
    if asset.has_audio && asset.kind != AssetKind::Image {
        let out = work.join("audio.m4a");
        let mut c = command(&tools.ffmpeg);
        c.args(["-hide_banner", "-loglevel", "error", "-y", "-i"]).arg(&asset.path).args(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "aac", "-b:a", "24k"]).arg(&out);
        if run(c).is_ok() && out.is_file() {
            audio_base64 = Some(b64(&out)?);
        }
    }
    progress(1.);
    Ok(AnalyzeSegmentsRequest { asset: AssetInfo { name: asset.name.clone(), duration: asset.duration, width: asset.width, height: asset.height }, segments, audio_base64 })
}

/// A fresh asset record for a file the user just imported.
pub fn new_asset(path: &Path) -> Result<Asset> {
    let kind = super::model::kind_for_path(path).ok_or_else(|| anyhow!("不支持这种文件：{}", path.display()))?;
    Ok(Asset {
        id: new_id("a"),
        path: path.to_path_buf(),
        name: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        kind,
        status: AssetStatus::Queued,
        size_bytes: 0,
        duration: 0.,
        width: 0,
        height: 0,
        fps: 0.,
        has_audio: false,
        poster: None,
        filmstrip: Vec::new(),
        waveform: None,
        segments: Vec::new(),
        ai: false,
        lib: None,
    })
}

/// Mono waveform of the whole file as a 1600×60 transparent PNG in a neutral grey (works on both themes).
pub fn waveform(tools: &Tools, input: &Path, out: &Path) -> Result<()> {
    let mut c = command(&tools.ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args(["-filter_complex", "aformat=channel_layouts=mono,showwavespic=s=1600x60:colors=0x8C8C8C", "-frames:v", "1"])
        .arg(out);
    run(c)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_for_analysis() {
        assert_eq!(analysis_times(0., 2.), vec![0.2, 1.0, 1.8]);
        let long = analysis_times(10., 20.);
        assert!(long.len() >= 5 && long.len() <= 8, "{long:?}");
        assert!(long.windows(2).all(|w| w[0] < w[1]));
        assert!(long.iter().all(|t| *t >= 10. && *t <= 20.));
        assert_eq!(analysis_times(5., 5.).len(), 1);
    }

    #[test]
    fn analysis_request_has_frames_and_sound() {
        let Ok(tools) = Tools::locate() else { return };
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("v.mp4");
        let st = std::process::Command::new(&tools.ffmpeg)
            .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=360x640:rate=25:duration=4", "-f", "lavfi", "-i", "sine=d=4", "-shortest", "-c:v", "mpeg4", "-c:a", "aac"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(st.success());
        let a = analyze(&tools, new_asset(&src).unwrap(), &d.path().join("cache"), &|_| {}).unwrap();
        let req = analysis_request(&tools, &a, &d.path().join("work"), &|_| {}).unwrap();
        assert_eq!(req.segments.len(), a.segments.len());
        assert!(req.segments.iter().all(|s| s.frames.len() >= 3));
        assert!(req.audio_base64.as_ref().is_some_and(|b| b.len() > 1000));
        assert_eq!((req.asset.width, req.asset.height), (360, 640));
    }

    #[test]
    fn segments_merge_short_and_split_long() {
        // cut at 0.4 is too close to the start → merged; 20 s tail → split into ~5 s pieces
        let s = segments_from_cuts(30., &[0.4, 3.0, 10.0]);
        assert_eq!(s.first().unwrap().0, 0.);
        assert_eq!(s.last().unwrap().1, 30.);
        assert!(s.iter().all(|(a, b)| b - a >= MIN_SEGMENT - 1e-9 && b - a <= MAX_SEGMENT + 1e-9), "{s:?}");
        for w in s.windows(2) {
            assert!((w[0].1 - w[1].0).abs() < 1e-9, "contiguous");
        }
        assert!(segments_from_cuts(0., &[]).is_empty());
        assert_eq!(segments_from_cuts(5., &[]), vec![(0., 5.)]);
    }

    #[test]
    fn showinfo_parsing() {
        let log = "[Parsed_showinfo_2 @ 0x1] n:   0 pts:  60 pts_time:2.002  duration:1\n\
                   [Parsed_showinfo_2 @ 0x1] n:   1 pts: 120 pts_time:4.004 duration:1\nother line";
        assert_eq!(parse_showinfo_times(log), vec![2.002, 4.004]);
    }

    #[test]
    fn probe_parsing_handles_rotation_and_rates() {
        let json = r#"{"streams":[{"codec_type":"video","width":1920,"height":1080,"avg_frame_rate":"30000/1001",
            "side_data_list":[{"rotation":-90}]},{"codec_type":"audio"}],"format":{"duration":"12.5"}}"#;
        let p = parse_probe(json).unwrap();
        assert_eq!(p.duration, 12.5);
        assert!((p.fps - 29.97).abs() < 0.01);
        assert!(p.has_audio && p.has_video);
        assert_eq!(p.rotation, 90);
        assert_eq!(p.display_size(), (1080, 1920));
    }

    /// End-to-end with the real ffmpeg on this machine: three shots (2 s red, 2 s blue, 3 s test pattern).
    #[test]
    fn analyze_real_video() {
        let Ok(tools) = Tools::locate() else {
            eprintln!("ffmpeg not installed, skipping");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("三个镜头.mp4");
        let mut c = command(&tools.ffmpeg);
        c.args(["-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i", "color=c=red:s=320x568:d=2:r=30",
            "-f", "lavfi", "-i", "color=c=blue:s=320x568:d=2:r=30",
            "-f", "lavfi", "-i", "testsrc2=s=320x568:d=3:r=30",
            "-f", "lavfi", "-i", "sine=f=440:d=7",
            "-filter_complex", "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]",
            "-map", "[v]", "-map", "3:a", "-c:v", "mpeg4", "-q:v", "3", "-c:a", "aac", "-shortest"])
            .arg(&input);
        run(c).unwrap();

        let asset = new_asset(&input).unwrap();
        assert_eq!(asset.kind, AssetKind::Video);
        let steps = std::cell::RefCell::new(Vec::new());
        let done = analyze(&tools, asset, &dir.path().join("cache"), &|p| steps.borrow_mut().push(p)).unwrap();
        assert!(done.is_ready());
        assert!((done.duration - 7.0).abs() < 0.2, "duration {}", done.duration);
        assert_eq!((done.width, done.height), (320, 568));
        assert!(done.has_audio);
        assert!(done.poster.as_ref().unwrap().is_file());
        assert!(done.waveform.as_ref().is_some_and(|w| w.is_file()), "waveform for a file with sound");
        assert!(!done.filmstrip.is_empty() && done.filmstrip.iter().all(|f| f.is_file()));
        let cuts: Vec<f64> = done.segments.iter().map(|s| s.start).collect();
        assert_eq!(done.segments.len(), 3, "segments: {:?}", done.segments.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>());
        assert!((cuts[1] - 2.0).abs() < 0.1 && (cuts[2] - 4.0).abs() < 0.1, "{cuts:?}");
        assert!(done.segments.iter().all(|s| s.thumb.as_ref().is_some_and(|t| t.is_file())));
        let p = steps.borrow();
        assert!(p.windows(2).all(|w| w[1] >= w[0]) && *p.last().unwrap() == 1.0);
    }

    #[test]
    fn analyze_image_and_reject_unknown() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        for (name, w, h) in [("logo.png", 200, 100), ("品牌图.jpg", 432, 768)] {
            let img = dir.path().join(name);
            let mut c = command(&tools.ffmpeg);
            c.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", &format!("color=c=orange:s={w}x{h}"), "-frames:v", "1", "-update", "1"]).arg(&img);
            run(c).unwrap();
            let a = analyze(&tools, new_asset(&img).unwrap(), &dir.path().join(format!("cache-{w}")), &|_| {}).unwrap();
            assert_eq!(a.kind, AssetKind::Image);
            assert_eq!(a.duration, IMAGE_SECONDS);
            assert_eq!((a.width, a.height), (w, h));
            assert_eq!(a.segments.len(), 1);
            assert!(a.poster.as_ref().is_some_and(|p| p.is_file()), "{name} poster");
        }
        assert!(new_asset(Path::new("notes.txt")).is_err());
        let broken = dir.path().join("broken.mp4");
        std::fs::write(&broken, b"not a video").unwrap();
        assert!(analyze(&tools, new_asset(&broken).unwrap(), &dir.path().join("c2"), &|_| {}).is_err());
    }
}
