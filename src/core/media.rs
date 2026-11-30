//! FFmpeg / FFprobe: locate the binaries, read file info, extract frames, find shot boundaries.
//! Everything here is blocking; the UI calls it from the background executor.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use anyhow::{anyhow, bail, Context as _, Result};
use serde_json::Value;

use super::model::{new_id, Asset, AssetKind, AssetStatus, CutBy, Segment};

/// What `analyze` produces: 2 = the file is not cut, picture changes are kept as candidates (0.12.61).
pub const IMPORT_VERSION: u32 = 2;

/// Seconds an imported still image lasts by default.
pub const IMAGE_SECONDS: f64 = 3.0;
const FILMSTRIP_FRAMES: usize = 18;
const MIN_SEGMENT: f64 = 1.0;
const MAX_SEGMENT: f64 = 8.0;
const SCENE_THRESHOLD: f64 = 0.30;
/// Videos at least this long (seconds) are analysed from their keyframes only: one quick pass instead of
/// decoding every frame (an hour of 1080p took the better part of an hour). Encoders put a keyframe on most
/// shot changes, so cuts are still found; shorter videos are decoded fully for exact cut points.
const KEYFRAME_ANALYSIS_FROM: f64 = 300.;
/// About the most segments one video gets: longer videos get longer segments (a two-hour video would
/// otherwise make ~900).
const MAX_SEGMENTS: f64 = 240.;
/// scdet threshold (0–100) between consecutive keyframes. Keyframes are seconds apart, so a real shot change
/// scores 25–35 and frames of one shot stay well under 10; only candidates, so better one too many than missed.
const KEYFRAME_SCENE_THRESHOLD: f64 = 15.;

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
    bail!(t!("找不到 {file}。请把 FFmpeg 放在 AICut 程序旁边，或加入系统 PATH。", file = file))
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

/// `command` for long passes over a whole file in the background (analysis): below normal priority, so
/// playback and the window keep the processor they need while it runs.
pub fn background_command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = command(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        c.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    c
}

/// Runs FFmpeg with `-progress pipe:1` (put it before the input), reporting how far it got as a share of
/// `duration`. Returns FFmpeg's log (stderr).
fn run_with_progress(mut c: Command, duration: f64, progress: &dyn Fn(f32)) -> Result<String> {
    use std::io::{BufRead, Read};
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().with_context(|| t!("无法运行 {program}", program = format!("{:?}", c.get_program())))?;
    let mut err = child.stderr.take().context("no stderr")?;
    let log = std::thread::spawn(move || {
        let mut b = Vec::new();
        err.read_to_end(&mut b).ok();
        b
    });
    let out = std::io::BufReader::new(child.stdout.take().context("no stdout")?);
    for line in out.lines().map_while(std::result::Result::ok) {
        if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()) {
            if duration > 0. {
                progress((us / 1e6 / duration).clamp(0., 1.) as f32);
            }
        }
    }
    let status = child.wait()?;
    let log = String::from_utf8_lossy(&log.join().unwrap_or_default()).into_owned();
    if !status.success() {
        let last = log.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(t!("未知错误"));
        bail!(t!("FFmpeg 处理失败：{last}", last = last));
    }
    Ok(log)
}

fn run(mut c: Command) -> Result<Output> {
    let out = c.output().with_context(|| t!("无法运行 {program}", program = format!("{:?}", c.get_program())))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(t!("未知错误"));
        bail!(t!("FFmpeg 处理失败：{last}", last = last));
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
    let v: Value = serde_json::from_str(json).context(t!("无法解析 ffprobe 输出"))?;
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
        bail!(t!("文件里没有可用的画面或声音"));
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
        bail!(t!("没有取到画面（{at} 秒）", at = format!("{at:.1}")));
    }
    Ok(())
}

/// Shot boundaries (seconds) where the picture changes a lot. Decodes every frame.
pub fn detect_scenes(tools: &Tools, input: &Path) -> Result<Vec<f64>> {
    detect_scenes_with(tools, input, 0., &|_| {})
}

/// `detect_scenes`, reporting progress over a video of `duration` seconds.
pub fn detect_scenes_with(tools: &Tools, input: &Path, duration: f64, progress: &dyn Fn(f32)) -> Result<Vec<f64>> {
    let mut c = background_command(&tools.ffmpeg);
    c.args(["-hide_banner", "-nostats", "-progress", "pipe:1", "-i"])
        .arg(input)
        .args(["-an", "-sn", "-dn", "-vf", &format!("scale=240:-2,select='gt(scene,{SCENE_THRESHOLD})',showinfo"), "-f", "null", "-"]);
    let log = run_with_progress(c, duration, progress)?;
    Ok(parse_showinfo_times(&log))
}

/// The one segment of a file nobody cut yet.
pub fn whole_segment(a: &Asset) -> Segment {
    Segment {
        id: new_id("s"),
        asset_id: a.id.clone(),
        start: 0.,
        end: a.duration,
        label: "整条素材".into(),
        thumb: a.poster.clone(),
        ..Default::default()
    }
}

/// keyframes/index.json: the keyframe pictures' times, in file order.
fn write_keyframe_index(dir: &Path, frames: &[(f64, PathBuf)]) -> Result<()> {
    let list: Vec<(f64, String)> = frames.iter().map(|(t, p)| (*t, p.file_name().unwrap_or_default().to_string_lossy().into_owned())).collect();
    std::fs::write(dir.join("index.json"), serde_json::to_vec(&list)?)?;
    Ok(())
}

/// The keyframe pictures kept for a long video (empty for short ones).
pub fn keyframe_index(cache: &Path) -> Vec<(f64, PathBuf)> {
    let dir = cache.join("keyframes");
    let Ok(b) = std::fs::read(dir.join("index.json")) else { return Vec::new() };
    let list: Vec<(f64, String)> = serde_json::from_slice(&b).unwrap_or_default();
    list.into_iter().map(|(t, f)| (t, dir.join(f))).filter(|(_, p)| p.is_file()).collect()
}

/// A picture for a segment `a..b`: a kept keyframe picture inside it, else one taken from the file.
pub fn segment_thumb(tools: &Tools, asset: &Asset, cache: &Path, keyframes: &[(f64, PathBuf)], a: f64, b: f64) -> Option<PathBuf> {
    if asset.kind == AssetKind::Image {
        return asset.poster.clone();
    }
    if let Some(k) = keyframe_for(keyframes, a, b).filter(|_| keyframes.iter().any(|(t, _)| *t >= a - 0.05 && *t < b)) {
        return Some(k);
    }
    let out = cache.join("segments").join(format!("{:010}_{:010}.jpg", (a * 1000.) as u64, (b * 1000.) as u64));
    if out.is_file() {
        return Some(out);
    }
    extract_frame(tools, &asset.path, (a + b) / 2., 320, &out).ok().map(|_| out)
}

/// Long videos: one pass over the keyframes only. Returns the shot changes (scdet) and a small picture of
/// every keyframe with its time, saved in `dir` as kf_00001.jpg…
pub fn keyframe_pass(tools: &Tools, input: &Path, dir: &Path, duration: f64, progress: &dyn Fn(f32)) -> Result<(Vec<f64>, Vec<(f64, PathBuf)>)> {
    std::fs::create_dir_all(dir)?;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("kf_")) {
            std::fs::remove_file(e.path()).ok();
        }
    }
    let mut c = background_command(&tools.ffmpeg);
    c.args(["-hide_banner", "-nostats", "-progress", "pipe:1", "-skip_frame", "nokey", "-i"])
        .arg(input)
        .args(["-an", "-sn", "-dn", "-vf", &format!("scale=320:-2,scdet=threshold={KEYFRAME_SCENE_THRESHOLD},showinfo"), "-fps_mode", "passthrough", "-q:v", "5"])
        .arg(dir.join("kf_%05d.jpg"));
    let log = run_with_progress(c, duration, progress)?;
    Ok(parse_keyframe_log(&log, dir))
}

/// scdet's cut times, and showinfo's frame times matched to the numbered pictures (in output order).
fn parse_keyframe_log(log: &str, dir: &Path) -> (Vec<f64>, Vec<(f64, PathBuf)>) {
    let cuts = log
        .lines()
        .filter_map(|l| {
            let i = l.find("lavfi.scd.time:")? + "lavfi.scd.time:".len();
            l[i..].split(|c: char| c.is_whitespace() || c == ',').find(|w| !w.is_empty())?.parse::<f64>().ok()
        })
        .collect();
    let frames = parse_showinfo_times(log)
        .into_iter()
        .enumerate()
        .map(|(i, t)| (t, dir.join(format!("kf_{:05}.jpg", i + 1))))
        .filter(|(_, p)| p.is_file())
        .collect();
    (cuts, frames)
}

/// The keyframe picture for a segment: one inside it, nearest its middle; else the nearest one.
fn keyframe_for(frames: &[(f64, PathBuf)], a: f64, b: f64) -> Option<PathBuf> {
    let mid = (a + b) / 2.;
    let dist = |t: f64| (t - mid).abs();
    frames
        .iter()
        .filter(|(t, _)| *t >= a - 0.05 && *t < b)
        .min_by(|x, y| dist(x.0).total_cmp(&dist(y.0)))
        .or_else(|| frames.iter().min_by(|x, y| dist(x.0).total_cmp(&dist(y.0))))
        .map(|(_, p)| p.clone())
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

/// One piece per shot: cut at every picture change, pieces shorter than a second join the previous one.
/// Long shots stay whole (「按画面变化自动切」).
pub fn ranges_at_cuts(duration: f64, cuts: &[f64]) -> Vec<(f64, f64)> {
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
    merged
}

/// Turn cut points into segments of 1–8 s (longer for very long videos, so there are at most about
/// `MAX_SEGMENTS`): short pieces merge into the previous one, long ones are split evenly.
#[allow(dead_code)]
pub fn segments_from_cuts(duration: f64, cuts: &[f64]) -> Vec<(f64, f64)> {
    // long pieces are cut into ~5/8 of the longest length; keep the count near MAX_SEGMENTS
    let max_len = MAX_SEGMENT.max(duration / (MAX_SEGMENTS * 0.625));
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
        if len > max_len {
            let n = (len / (max_len * 0.625)).ceil().max(2.) as usize;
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

/// The whole import of a file in one go (tests, project-only files): [`analyze_quick`], then for a video
/// [`analyze_details`].
pub fn analyze(tools: &Tools, asset: Asset, cache: &Path, progress: &dyn Fn(f32)) -> Result<Asset> {
    let mut a = analyze_quick(tools, asset, cache)?;
    progress(0.2);
    if a.details_pending {
        let d = analyze_details(tools, &a, cache, &|p| progress(0.2 + 0.8 * p))?;
        apply_details(&mut a, d);
    }
    progress(1.0);
    Ok(a)
}

/// The quick part of an import (a second or two, like 剪映 the file can be used right after): file info, a
/// poster and the whole file as one segment. For a video `details_pending` is set: [`analyze_details`] makes
/// its pictures, waveform and picture changes in the background.
pub fn analyze_quick(tools: &Tools, mut asset: Asset, cache: &Path) -> Result<Asset> {
    let path = asset.path.clone();
    if !path.is_file() {
        bail!(t!("找不到文件：{path}", path = path.display()));
    }
    asset.size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    std::fs::create_dir_all(cache)?;
    let info = probe(tools, &path)?;
    let (w, h) = info.display_size();
    asset.width = w;
    asset.height = h;
    asset.fps = info.fps;
    asset.has_audio = info.has_audio;
    match asset.kind {
        AssetKind::Audio => {
            asset.duration = info.duration;
            asset.segments = vec![Segment {
                id: new_id("s"),
                asset_id: asset.id.clone(),
                start: 0.,
                end: info.duration,
                label: t!("整段音频").into(),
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
                label: t!("图片").into(),
                tags: vec!["图片".into()],
                thumb: Some(poster),
                ..Default::default()
            }];
        }
        AssetKind::Video => {
            if !info.has_video || info.duration <= 0. {
                bail!(t!("这个文件没有可用的画面"));
            }
            asset.duration = info.duration;
            let poster = cache.join("poster.jpg");
            extract_frame(tools, &path, (info.duration * 0.1).min(1.0), 480, &poster)?;
            asset.poster = Some(poster);
            // Nothing is cut here: the whole file is one segment until AI analysis (or the user) cuts it.
            asset.cut_by = CutBy::Whole;
            asset.segments = vec![whole_segment(&asset)];
            asset.details_pending = true;
        }
    }
    asset.status = AssetStatus::Ready;
    asset.import_v = IMPORT_VERSION;
    Ok(asset)
}

/// What [`analyze_details`] makes for a video.
pub struct Details {
    pub filmstrip: Vec<PathBuf>,
    pub waveform: Option<PathBuf>,
    pub cuts: Vec<f64>,
}

/// The slow part of a video's import, which reads the whole file (in the background, below normal priority):
/// the filmstrip (for long files a small picture of every keyframe, kept in the cache), the waveform and the
/// picture changes (where 自动切 cuts and dragged cuts snap). Never touches the segments.
pub fn analyze_details(tools: &Tools, asset: &Asset, cache: &Path, progress: &dyn Fn(f32)) -> Result<Details> {
    let path = asset.path.clone();
    if !path.is_file() {
        bail!(t!("找不到文件：{path}", path = path.display()));
    }
    let d = asset.duration;
    let long = d >= KEYFRAME_ANALYSIS_FROM;
    let mut filmstrip = Vec::new();
    if !long {
        let n = FILMSTRIP_FRAMES.min((d.ceil() as usize).max(2));
        for i in 0..n {
            let at = d * (i as f64 + 0.5) / n as f64;
            let f = cache.join(format!("strip_{i:02}.jpg"));
            extract_frame(tools, &path, at, 160, &f)?;
            filmstrip.push(f);
            progress(0.25 * (i + 1) as f32 / n as f32);
        }
    }
    progress(0.25);
    let mut waveform = None;
    if asset.has_audio {
        let wave = cache.join("wave.png");
        if waveform_with(tools, &path, &wave, d, &|p| progress(0.25 + 0.2 * p)).is_ok() {
            waveform = Some(wave);
        }
    }
    progress(0.45);
    // shot changes: every frame for short videos, keyframes only for long ones (with their pictures)
    let (cuts, keyframes) = if long {
        keyframe_pass(tools, &path, &cache.join("keyframes"), d, &|p| progress(0.45 + 0.5 * p)).unwrap_or_default()
    } else {
        (detect_scenes_with(tools, &path, d, &|p| progress(0.45 + 0.5 * p)).unwrap_or_default(), Vec::new())
    };
    if long && !keyframes.is_empty() {
        let n = FILMSTRIP_FRAMES.min(keyframes.len());
        filmstrip = (0..n).map(|i| keyframes[i * keyframes.len() / n].1.clone()).collect();
    } else if long {
        // no keyframe pictures (odd file): a filmstrip the slow way
        filmstrip = (0..FILMSTRIP_FRAMES)
            .filter_map(|i| {
                let f = cache.join(format!("strip_{i:02}.jpg"));
                extract_frame(tools, &path, d * (i as f64 + 0.5) / FILMSTRIP_FRAMES as f64, 160, &f).ok().map(|_| f)
            })
            .collect();
    }
    if long {
        // the keyframe pictures stay: thumbnails for the segments cut later, and the timeline's filmstrip
        write_keyframe_index(&cache.join("keyframes"), &keyframes).ok();
    }
    progress(1.0);
    Ok(Details { filmstrip, waveform, cuts })
}

/// Put [`analyze_details`]' results on the asset (its segments stay as they are).
pub fn apply_details(a: &mut Asset, d: Details) {
    a.filmstrip = d.filmstrip;
    if d.waveform.is_some() {
        a.waveform = d.waveform;
    }
    a.cuts = d.cuts;
    a.details_pending = false;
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
            bail!(t!("取不到「{label}」的画面", label = s.label));
        }
        segments.push(SegmentFrames { id: s.id.clone(), start: s.start, end: s.end, frames, times: Vec::new() });
        progress(0.8 * (i + 1) as f32 / total as f32);
    }
    let audio_base64 = speech_audio(tools, asset, work)?;
    progress(1.);
    Ok(AnalyzeSegmentsRequest {
        asset: AssetInfo { name: asset.name.clone(), duration: asset.duration, width: asset.width, height: asset.height },
        mode: None,
        segments,
        cuts: Vec::new(),
        audio_base64,
    })
}

/// The sound as 16 kHz mono AAC, base64 (for speech recognition); None when there is none.
fn speech_audio(tools: &Tools, asset: &Asset, work: &Path) -> Result<Option<String>> {
    use base64::Engine as _;
    if !asset.has_audio || asset.kind == AssetKind::Image {
        return Ok(None);
    }
    let out = work.join("audio.m4a");
    let mut c = background_command(&tools.ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-y", "-i"]).arg(&asset.path).args(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "aac", "-b:a", "24k"]).arg(&out);
    if run(c).is_ok() && out.is_file() {
        return Ok(Some(base64::engine::general_purpose::STANDARD.encode(std::fs::read(&out)?)));
    }
    Ok(None)
}

/// Most frames in one time window of an AI timeline analysis.
const WINDOW_FRAMES: usize = 6;

/// Time windows for AI timeline analysis, covering the whole file: shots (cut at the picture changes found on
/// import) grouped up to about `duration / 120` seconds (at least 10), long shots split; each with the times
/// of the frames to show — at least one in every shot it holds.
pub fn timeline_windows(duration: f64, cuts: &[f64]) -> Vec<(f64, f64, Vec<f64>)> {
    if duration <= 0. {
        return Vec::new();
    }
    let max_len = (duration / 120.).max(10.);
    let mut pieces: Vec<(f64, f64)> = Vec::new();
    for (a, b) in ranges_at_cuts(duration, cuts) {
        let n = ((b - a) / max_len).ceil().max(1.) as usize;
        let step = (b - a) / n as f64;
        for i in 0..n {
            pieces.push((a + step * i as f64, if i + 1 == n { b } else { a + step * (i + 1) as f64 }));
        }
    }
    let mut groups: Vec<Vec<(f64, f64)>> = Vec::new();
    for p in pieces {
        match groups.last_mut() {
            Some(g) if p.1 - g[0].0 <= max_len + 1e-9 => g.push(p),
            _ => groups.push(vec![p]),
        }
    }
    groups
        .into_iter()
        .map(|g| {
            let (a, b) = (g[0].0, g[g.len() - 1].1);
            let mut times: Vec<f64> = if g.len() >= WINDOW_FRAMES {
                // many short shots: the middles of WINDOW_FRAMES of them, spread out
                (0..WINDOW_FRAMES).map(|i| g[i * (g.len() - 1) / (WINDOW_FRAMES - 1)]).map(|(x, y)| (x + y) / 2.).collect()
            } else {
                // a frame per shot, more for the longer ones
                let len = b - a;
                g.iter()
                    .flat_map(|(x, y)| {
                        let k = (((y - x) / len) * WINDOW_FRAMES as f64).round().max(1.) as usize;
                        (0..k).map(move |i| x + (y - x) * (i as f64 + 0.5) / k as f64)
                    })
                    .collect()
            };
            times.truncate(WINDOW_FRAMES);
            (a, b, times)
        })
        .collect()
}

/// What AI timeline analysis uploads: the whole file as time windows with frames at known times (kept keyframe
/// pictures for long videos, otherwise taken from the file; long side 512 px), the picture changes and the
/// sound. Returns the windows too (id, start, end).
pub fn timeline_request(tools: &Tools, asset: &Asset, cache: &Path, work: &Path, progress: &dyn Fn(f32)) -> Result<(crate::ai::types::AnalyzeSegmentsRequest, Vec<(String, f64, f64)>)> {
    use base64::Engine as _;
    use crate::ai::types::{AnalyzeSegmentsRequest, AssetInfo, SegmentFrames};
    let b64 = |p: &Path| -> Result<String> { Ok(base64::engine::general_purpose::STANDARD.encode(std::fs::read(p)?)) };
    std::fs::create_dir_all(work)?;
    let width = if asset.height > asset.width && asset.height > 0 { (512 * asset.width / asset.height).max(64) / 2 * 2 } else { 512 };
    let kf = keyframe_index(cache);
    let wins = timeline_windows(asset.duration, &asset.cuts);
    let total = wins.len().max(1);
    let mut segments = Vec::new();
    let mut ranges = Vec::new();
    for (i, (a, b, times)) in wins.into_iter().enumerate() {
        let mut frames = Vec::new();
        let mut at = Vec::new();
        for t in times {
            // a kept keyframe picture inside the window, nearest the wanted time
            let k = kf.iter().filter(|(kt, _)| *kt >= a && *kt < b && !at.contains(kt)).min_by(|x, y| (x.0 - t).abs().total_cmp(&(y.0 - t).abs()));
            if let Some((kt, f)) = k {
                frames.push(b64(f)?);
                at.push(*kt);
                continue;
            }
            let f = work.join(format!("w{i:03}_{}.jpg", at.len()));
            if extract_frame(tools, &asset.path, t, width, &f).is_ok() {
                frames.push(b64(&f)?);
                at.push(t);
            }
        }
        if frames.is_empty() {
            bail!(t!("取不到 {a}–{b} 秒的画面", a = format!("{:.1}", a), b = format!("{:.1}", b)));
        }
        // the server wants the times in order
        let mut paired: Vec<(f64, String)> = at.into_iter().zip(frames).collect();
        paired.sort_by(|x, y| x.0.total_cmp(&y.0));
        let id = format!("w{}", i + 1);
        ranges.push((id.clone(), a, b));
        segments.push(SegmentFrames { id, start: a, end: b, times: paired.iter().map(|p| p.0).collect(), frames: paired.into_iter().map(|p| p.1).collect() });
        progress(0.8 * (i + 1) as f32 / total as f32);
    }
    let audio_base64 = speech_audio(tools, asset, work)?;
    progress(1.);
    let req = AnalyzeSegmentsRequest {
        asset: AssetInfo { name: asset.name.clone(), duration: asset.duration, width: asset.width, height: asset.height },
        mode: Some("timeline".into()),
        segments,
        cuts: asset.cuts.clone(),
        audio_base64,
    };
    Ok((req, ranges))
}

/// A fresh asset record for a file the user just imported.
pub fn new_asset(path: &Path) -> Result<Asset> {
    let kind = super::model::kind_for_path(path).ok_or_else(|| anyhow!(t!("不支持这种文件：{path}", path = path.display())))?;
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
        details_pending: false,
        waveform: None,
        segments: Vec::new(),
        ai: false,
        lib: None,
        cuts: Vec::new(),
        cut_by: Default::default(),
        import_v: 0,
    })
}

/// Mono waveform of the whole file as a 1600×60 transparent PNG in a neutral grey (works on both themes).
#[allow(dead_code)]
pub fn waveform(tools: &Tools, input: &Path, out: &Path) -> Result<()> {
    waveform_with(tools, input, out, 0., &|_| {})
}

/// The sound as a 1600×60 picture, reporting progress over `duration` seconds (it reads the whole track).
pub fn waveform_with(tools: &Tools, input: &Path, out: &Path, duration: f64, progress: &dyn Fn(f32)) -> Result<()> {
    let mut c = background_command(&tools.ffmpeg);
    c.args(["-hide_banner", "-nostats", "-loglevel", "error", "-progress", "pipe:1", "-y", "-i"])
        .arg(input)
        .args(["-sn", "-dn", "-filter_complex", "aformat=channel_layouts=mono,showwavespic=s=1600x60:colors=0x8C8C8C", "-frames:v", "1"])
        .arg(out);
    run_with_progress(c, duration, progress)?;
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
    fn timeline_windows_cover_the_file() {
        // a 60 s file with shots at 0–4, 4–30, 30–31.5, 31.5–60
        let w = timeline_windows(60., &[4., 30., 31.5]);
        assert_eq!(w[0].0, 0.);
        assert_eq!(w.last().unwrap().1, 60.);
        for p in w.windows(2) {
            assert!((p[0].1 - p[1].0).abs() < 1e-9, "contiguous");
        }
        for (a, b, times) in &w {
            assert!(b - a <= 10. + 1e-9, "windows of at most 10 s here: {a}–{b}");
            assert!(!times.is_empty() && times.len() <= WINDOW_FRAMES);
            assert!(times.iter().all(|t| t >= a && t < b));
            assert!(times.windows(2).all(|p| p[0] < p[1]));
        }
        // every shot has a frame
        for (x, y) in ranges_at_cuts(60., &[4., 30., 31.5]) {
            assert!(w.iter().flat_map(|(_, _, t)| t.iter()).any(|t| *t >= x && *t < y), "shot {x}–{y} unseen");
        }
        // two hours: about 120 windows
        let long = timeline_windows(7200., &[]);
        assert!(long.len() >= 115 && long.len() <= 125, "{}", long.len());
    }

    #[test]
    fn auto_cut_follows_picture_changes_only() {
        assert_eq!(ranges_at_cuts(600., &[200., 400.]), vec![(0., 200.), (200., 400.), (400., 600.)]);
        assert_eq!(ranges_at_cuts(10., &[0.5, 5., 5.4]), vec![(0., 5.4), (5.4, 10.)], "pieces under a second join the previous one");
        assert_eq!(ranges_at_cuts(10., &[]), vec![(0., 10.)]);
    }

    #[test]
    fn long_videos_get_fewer_longer_segments() {
        let s = segments_from_cuts(7200., &[600., 3600.]);
        assert!(s.len() <= MAX_SEGMENTS as usize + 10 && s.len() >= 200, "{}", s.len());
        assert!(s.iter().all(|(a, b)| b - a <= 48. + 1e-6));
        assert_eq!((s[0].0, s.last().unwrap().1), (0., 7200.));
        assert!(s.iter().any(|(a, _)| (*a - 600.).abs() < 1e-6), "cuts stay segment starts");
        assert!(segments_from_cuts(60., &[]).iter().all(|(a, b)| b - a <= MAX_SEGMENT + 1e-6), "short videos unchanged");
    }

    #[test]
    fn keyframe_log_parsing() {
        let d = tempfile::tempdir().unwrap();
        for i in 1..=3 {
            std::fs::write(d.path().join(format!("kf_{i:05}.jpg")), b"jpg").unwrap();
        }
        let log = "[Parsed_showinfo_2 @ 0x1] config in time_base: 1/15360, frame_rate: 30/1\n\
                   [Parsed_showinfo_2 @ 0x1] n:   0 pts:      0 pts_time:0       duration:512\n\
                   [scdet @ 0x2] lavfi.scd.score: 32.181, lavfi.scd.time: 5\n\
                   [Parsed_showinfo_2 @ 0x1] n:   1 pts:  76800 pts_time:5       duration:512\n\
                   [Parsed_showinfo_2 @ 0x1] n:   2 pts: 153600 pts_time:10      duration:512\n";
        let (cuts, frames) = parse_keyframe_log(log, d.path());
        assert_eq!(cuts, vec![5.]);
        assert_eq!(frames.iter().map(|f| f.0).collect::<Vec<_>>(), vec![0., 5., 10.]);
        assert_eq!(frames[1].1, d.path().join("kf_00002.jpg"));
        assert_eq!(keyframe_for(&frames, 5., 9.), Some(d.path().join("kf_00002.jpg")), "the one inside the segment");
        assert_eq!(keyframe_for(&frames, 11., 13.), Some(d.path().join("kf_00003.jpg")), "else the nearest");
    }

    /// A video over 5 minutes is analysed from its keyframes: cut found, a picture for every segment, quickly.
    #[test]
    fn long_video_uses_keyframes() {
        let Ok(tools) = Tools::locate() else { return };
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("long.mp4");
        let st = std::process::Command::new(&tools.ffmpeg)
            .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=10:duration=160", "-f", "lavfi", "-i", "smptebars=size=320x180:rate=10:duration=160"])
            .args(["-f", "lavfi", "-i", "sine=d=320", "-filter_complex", "[0:v][1:v]concat=n=2:v=1:a=0[v]", "-map", "[v]", "-map", "2:a", "-c:v", "mpeg4", "-g", "50", "-q:v", "8", "-c:a", "aac", "-shortest"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(st.success());
        let steps = std::sync::Mutex::new(Vec::new());
        let started = std::time::Instant::now();
        let a = analyze(&tools, crate::core::media::new_asset(&src).unwrap(), &d.path().join("cache"), &|p| steps.lock().unwrap().push(p)).unwrap();
        let took = started.elapsed();
        assert!((a.duration - 320.).abs() < 1.);
        assert!(a.cuts.iter().any(|c| (c - 160.).abs() < 0.6), "the picture change at 160 s: {:?}", a.cuts);
        assert_eq!(a.segments.len(), 1, "not cut on import");
        // the keyframe pictures stay for later cuts: a segment cut later gets one without decoding
        let kf = keyframe_index(&d.path().join("cache"));
        assert!(kf.len() >= 30, "{}", kf.len());
        let thumb = segment_thumb(&tools, &a, &d.path().join("cache"), &kf, 100., 140.).unwrap();
        assert!(thumb.starts_with(d.path().join("cache").join("keyframes")), "{thumb:?}");
        assert_eq!(a.filmstrip.len(), FILMSTRIP_FRAMES);
        assert!(a.waveform.is_some());
        let steps = steps.into_inner().unwrap();
        assert!(steps.iter().filter(|p| **p > 0.55 && **p < 0.9).count() >= 1, "progress moves while it reads the video: {steps:?}");
        assert!(steps.windows(2).all(|w| w[1] >= w[0] - 1e-6), "progress only goes forward");
        eprintln!("long video analysed in {took:?}, {} segments", a.segments.len());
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
        // nothing is cut on import: one whole segment; the picture changes are kept as candidate cuts
        assert_eq!(done.segments.len(), 1);
        assert_eq!((done.segments[0].start, done.segments[0].label.as_str()), (0., "整条素材"));
        assert!((done.segments[0].end - done.duration).abs() < 1e-9);
        assert_eq!(done.cut_by, CutBy::Whole);
        let cuts = done.cuts.clone();
        assert_eq!(cuts.len(), 2, "{cuts:?}");
        assert!((cuts[0] - 2.0).abs() < 0.1 && (cuts[1] - 4.0).abs() < 0.1, "{cuts:?}");
        assert!(done.segments[0].thumb.as_ref().is_some_and(|t| t.is_file()));
        assert_eq!(ranges_at_cuts(done.duration, &cuts).len(), 3, "「按画面变化自动切」 gives the three shots");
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
