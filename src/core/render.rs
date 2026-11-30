//! Renders a project's timeline to a video file with FFmpeg: one filtergraph that crops every clip to the
//! output frame, turns stills into clips, fills silent clips with silence, burns the narration as subtitles,
//! evens out loudness, and encodes with the best H.264 encoder this machine has (falling back on failure).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{bail, Context as _, Result};

use super::media::{command, Tools};
use super::model::{Anim, AssetKind, BgFill, ClipLook, Fit, Motion, Placed, Project, SubtitleLook, TextAnim, Transition, TransitionKind};
#[cfg(test)]
use super::model::{TextItem, TextStyle};

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub out: PathBuf,
    /// Output height for portrait / width for landscape is derived from the project aspect.
    pub resolution: Resolution,
    pub fps: u32,
    pub burn_subtitles: bool,
    pub write_srt: bool,
    /// Even out loudness to -14 LUFS (抖音 / TikTok).
    pub loudnorm: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Resolution {
    P720,
    P1080,
    P2160,
}

impl Resolution {
    pub const ALL: [Resolution; 3] = [Resolution::P720, Resolution::P1080, Resolution::P2160];
    pub fn label(self) -> &'static str {
        match self {
            Resolution::P720 => "720P",
            Resolution::P1080 => "1080P",
            Resolution::P2160 => "4K",
        }
    }
    fn scale(self) -> f64 {
        match self {
            Resolution::P720 => 2. / 3.,
            Resolution::P1080 => 1.,
            Resolution::P2160 => 2.,
        }
    }
}

/// Output frame size for a project at a resolution (even numbers).
pub fn frame_size(p: &Project, r: Resolution) -> (u32, u32) {
    let (w, h) = p.brief.aspect.size_1080();
    let even = |v: f64| ((v / 2.).round() * 2.) as u32;
    (even(w as f64 * r.scale()), even(h as f64 * r.scale()))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportResult {
    pub path: PathBuf,
    pub encoder: String,
    pub duration: f64,
    pub size_bytes: u64,
    pub srt: Option<PathBuf>,
    /// 封面 saved next to the video (and embedded in it).
    pub cover: Option<PathBuf>,
}

/// H.264 encoders to try, best first, among those this ffmpeg build has.
pub fn encoders(tools: &Tools) -> Vec<String> {
    let out = command(&tools.ffmpeg).args(["-hide_banner", "-encoders"]).output();
    let list = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let has = |name: &str| list.lines().any(|l| l.split_whitespace().nth(1) == Some(name));
    ["h264_nvenc", "h264_qsv", "h264_amf", "h264_mf", "libx264", "mpeg4"].into_iter().filter(|e| has(e)).map(String::from).collect()
}

pub(crate) fn encoder_args(enc: &str, w: u32) -> Vec<String> {
    let bitrate = if w * 16 >= 1920 * 9 * 2 { "40M" } else if w >= 1000 || w * 16 > 1080 * 9 { "10M" } else { "6M" };
    let mut a: Vec<String> = vec!["-c:v".into(), enc.into()];
    match enc {
        "libx264" => a.extend(["-preset", "medium", "-crf", "20"].map(String::from)),
        "h264_nvenc" => a.extend(["-preset", "p5", "-rc", "vbr", "-cq", "21", "-b:v", bitrate].map(String::from)),
        "h264_qsv" | "h264_amf" | "h264_mf" => a.extend(["-b:v", bitrate].map(String::from)),
        _ => a.extend(["-q:v", "3"].map(String::from)),
    }
    a.extend(["-pix_fmt", "yuv420p", "-movflags", "+faststart"].map(String::from));
    a
}

/// 导出为文件: cut `start..end` of a file into its own MP4, re-encoded so it starts exactly there. Tries the
/// encoders this computer has, best first.
pub fn cut_clip(tools: &Tools, input: &Path, start: f64, end: f64, width: u32, has_audio: bool, out: &Path) -> Result<()> {
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut last = None;
    for enc in encoders(tools) {
        let mut c = command(&tools.ffmpeg);
        c.args(["-hide_banner", "-loglevel", "error", "-y", "-ss", &format!("{start:.3}"), "-i"]).arg(input).args(["-t", &format!("{:.3}", (end - start).max(0.1))]);
        c.args(encoder_args(&enc, width));
        if has_audio {
            c.args(["-c:a", "aac", "-b:a", "192k"]);
        } else {
            c.arg("-an");
        }
        c.arg(out);
        match c.stdout(Stdio::null()).stderr(Stdio::piped()).output() {
            Ok(o) if o.status.success() && out.is_file() => return Ok(()),
            Ok(o) => last = Some(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("").to_string()),
            Err(e) => last = Some(e.to_string()),
        }
    }
    bail!(t!("切不出这一段：{err}", err = last.unwrap_or_else(|| t!("没有可用的编码器").into())))
}

/// 倒放: `start..end` of a file played backwards (sound too), as its own MP4. Made in pieces of a few seconds,
/// last piece first, each reversed on its own and joined: FFmpeg's reverse filter keeps every frame of what it
/// reverses in memory. `progress` gets 0–1.
pub fn reverse_range(tools: &Tools, input: &Path, start: f64, end: f64, width: u32, has_audio: bool, out: &Path, progress: &dyn Fn(f32)) -> Result<()> {
    const PIECE: f64 = 2.0;
    let dir = out.with_extension("parts");
    std::fs::create_dir_all(&dir)?;
    let len = (end - start).max(0.05);
    let n = (len / PIECE).ceil().max(1.) as usize;
    let encs = encoders(tools);
    let mut enc_ok: Option<String> = None;
    let mut list = String::new();
    for k in 0..n {
        let b = end - k as f64 * PIECE;
        let a = (b - PIECE).max(start);
        let part = dir.join(format!("{k:04}.mp4"));
        let mut last = None;
        let tries: Vec<String> = match &enc_ok {
            Some(e) => vec![e.clone()],
            None => encs.clone(),
        };
        for enc in tries {
            let mut c = command(&tools.ffmpeg);
            c.args(["-hide_banner", "-loglevel", "error", "-y", "-ss", &format!("{a:.3}"), "-t", &format!("{:.3}", b - a)]).arg("-i").arg(input);
            c.args(["-vf", "reverse"]);
            if has_audio {
                c.args(["-af", "areverse", "-c:a", "aac", "-b:a", "192k", "-ar", "48000"]);
            } else {
                c.arg("-an");
            }
            c.args(encoder_args(&enc, width.max(2)));
            c.arg(&part);
            match c.stdout(Stdio::null()).stderr(Stdio::piped()).output() {
                Ok(o) if o.status.success() && part.is_file() => {
                    enc_ok = Some(enc);
                    break;
                }
                Ok(o) => last = Some(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("").to_string()),
                Err(e) => last = Some(e.to_string()),
            }
        }
        if enc_ok.is_none() || !part.is_file() {
            std::fs::remove_dir_all(&dir).ok();
            bail!(t!("倒放失败：{err}", err = last.unwrap_or_else(|| t!("没有可用的编码器").into())));
        }
        list.push_str(&format!("file '{}'\n", part.file_name().unwrap().to_string_lossy()));
        progress((k + 1) as f32 / (n + 1) as f32);
    }
    let lf = dir.join("list.txt");
    std::fs::write(&lf, list)?;
    let mut c = command(&tools.ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i"]).arg(&lf).args(["-c", "copy", "-movflags", "+faststart"]).arg(out);
    let o = c.stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    std::fs::remove_dir_all(&dir).ok();
    if !o.status.success() || !out.is_file() {
        bail!(t!("倒放失败：{err}", err = String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("")));
    }
    progress(1.);
    Ok(())
}

/// 定格: the frame at `at` seconds, full size, as a PNG.
pub fn still_frame(tools: &Tools, input: &Path, at: f64, out: &Path) -> Result<()> {
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut c = command(&tools.ffmpeg);
    c.args(["-hide_banner", "-loglevel", "error", "-y"]);
    if at > 0.001 {
        c.args(["-ss", &format!("{at:.3}")]);
    }
    c.arg("-i").arg(input).args(["-frames:v", "1", "-update", "1"]).arg(out);
    let o = c.stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    if !o.status.success() || !out.is_file() {
        bail!(t!("取不到这一帧：{err}", err = String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("")));
    }
    Ok(())
}

/// A CJK font for burnt-in subtitles: Microsoft YaHei on Windows, Noto CJK elsewhere.
pub fn subtitle_font() -> Option<PathBuf> {
    let candidates: &[&str] = if cfg!(windows) {
        &["C:\\Windows\\Fonts\\msyhbd.ttc", "C:\\Windows\\Fonts\\msyh.ttc", "C:\\Windows\\Fonts\\simhei.ttf"]
    } else {
        &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/System/Library/Fonts/PingFang.ttc",
        ]
    };
    candidates.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// Rough rendered width of `text` in units of the font size (CJK ≈ 1, Latin ≈ 0.55).
/// Lay a text item out to fit `max_w` px: lines the user typed stay as they are, a long single line is
/// broken in two like a subtitle; the font shrinks until the widest line fits.
pub fn fit_text(text: &str, max_w: f64, base: f64) -> (Vec<String>, f64) {
    let lines: Vec<String> = text.trim().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    if lines.len() > 1 {
        let widest = lines.iter().map(|l| text_units(l)).fold(0., f64::max).max(1.);
        return (lines, base.min(max_w / widest).max(10.));
    }
    let (lines, size) = fit_subtitle(text, max_w, base);
    let widest = lines.iter().map(|l| text_units(l)).fold(0., f64::max).max(1.);
    (lines, size.min(max_w / widest).max(10.))
}

fn text_units(text: &str) -> f64 {
    text.chars().map(|c| if c.is_ascii() { if c == ' ' { 0.3 } else { 0.58 } } else { 1.0 }).sum()
}

/// Lay a subtitle out to fit `max_w` px: one line if it fits at `base` size, otherwise two lines broken at the
/// punctuation nearest the middle; shrink the font only if a line is still too wide.
pub fn fit_subtitle(text: &str, max_w: f64, base: f64) -> (Vec<String>, f64) {
    let text = text.trim();
    if text_units(text) * base <= max_w {
        return (vec![text.to_string()], base);
    }
    let chars: Vec<char> = text.chars().collect();
    let mid = chars.len() / 2;
    let breaks: Vec<usize> = chars.iter().enumerate().filter(|(_, c)| "，、；：,;: ".contains(**c)).map(|(i, _)| i + 1).collect();
    let cut = breaks.into_iter().filter(|&i| i > 2 && i < chars.len() - 2).min_by_key(|&i| (i as i64 - mid as i64).abs()).unwrap_or(mid);
    let first: String = chars[..cut].iter().collect::<String>().trim_end_matches([' ']).to_string();
    let second: String = chars[cut..].iter().collect::<String>().trim().to_string();
    let widest = text_units(&first).max(text_units(&second));
    let size = base.min(max_w / widest).max(14.);
    (vec![first, second], size)
}

/// Escape a value for use inside an FFmpeg filter option (paths with drive letters, quotes).
fn filter_escape(s: &str) -> String {
    s.replace('\\', "/").replace(':', "\\:").replace('\'', "\\'")
}

fn srt_time(t: f64) -> String {
    let ms = (t.max(0.) * 1000.).round() as u64;
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// Subtitle cues (start, end, text) from the narration lines, clipped to the timeline.
pub fn cues(p: &Project) -> Vec<(f64, f64, String)> {
    let total = p.timeline.duration();
    let mut v: Vec<(f64, f64, String)> = p
        .timeline
        .voice
        .iter()
        .filter(|v| !v.text.trim().is_empty() && v.start < total)
        .map(|v| (v.start, (v.start + v.duration.max(0.8)).min(total), v.text.trim().to_string()))
        .collect();
    // 字幕 of the footage's own speech
    v.extend(p.timeline.captions.iter().filter(|c| !c.text.trim().is_empty() && c.start < total && c.end > c.start).map(|c| (c.start, c.end.min(total), c.text.trim().to_string())));
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}

/// The file of a text font: Windows' own; elsewhere none (the CJK subtitle font is used).
fn text_font(f: crate::core::model::TextFont) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let p = PathBuf::from("C:\\Windows\\Fonts").join(f.windows_file());
    p.is_file().then_some(p)
}

/// Read an .srt file: (start, end, text) per cue; malformed blocks are skipped.
pub fn parse_srt(text: &str) -> Vec<(f64, f64, String)> {
    let time = |s: &str| -> Option<f64> {
        let s = s.trim().replace(',', ".");
        let mut it = s.split(':');
        let (h, m, sec) = (it.next()?.trim().parse::<f64>().ok()?, it.next()?.trim().parse::<f64>().ok()?, it.next()?.trim().parse::<f64>().ok()?);
        Some(h * 3600. + m * 60. + sec)
    };
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut out = Vec::new();
    for block in text.split("\n\n") {
        let lines: Vec<&str> = block.lines().filter(|l| !l.trim().is_empty()).collect();
        let Some(k) = lines.iter().position(|l| l.contains("-->")) else { continue };
        let Some((a, b)) = lines[k].split_once("-->") else { continue };
        let (Some(a), Some(b)) = (time(a), time(b.split_whitespace().next().unwrap_or(""))) else { continue };
        let words = lines[k + 1..].join("\n").trim().to_string();
        if b > a && !words.is_empty() {
            out.push((a, b, words));
        }
    }
    out
}

pub fn srt(p: &Project) -> String {
    let mut s = String::new();
    for (i, (a, b, text)) in cues(p).iter().enumerate() {
        s.push_str(&format!("{}\n{} --> {}\n{}\n\n", i + 1, srt_time(*a), srt_time(*b), text));
    }
    s
}

/// What the shared filtergraph should produce. Export asks for everything; the preview player runs one
/// process for the picture and one for the sound, without subtitles (the player draws them itself).
#[derive(Clone, Debug)]
pub(crate) struct GraphOpts {
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    pub video: bool,
    pub audio: bool,
    pub subtitles: bool,
    pub loudnorm: bool,
    /// Seconds into the music where this timeline starts (preview from the playhead).
    pub music_offset: f64,
    /// Burn 「AI 生成」 into the corner while an AI-generated shot plays (export).
    pub ai_label: bool,
}

pub(crate) struct Graph {
    /// Input arguments (`-ss … -t … -i file`, …).
    pub inputs: Vec<String>,
    pub graph: String,
    /// Output pad labels, e.g. `[vout]` / `[af]`.
    pub video_out: Option<String>,
    pub audio_out: Option<String>,
}

/// Music gain when nothing is being said, and the default dip under narration.
const MUSIC_GAIN_DB: f32 = -9.;
const DEFAULT_DUCK_DB: f32 = -8.;

fn db(v: f32) -> f64 {
    10f64.powf(v as f64 / 20.)
}

/// 闪白 / 黑场 as (duration, colour) for the fade filter; None for other transitions.
fn flash(t: Option<Transition>) -> Option<(f64, &'static str)> {
    let t = t?;
    match t.kind {
        TransitionKind::FlashWhite => Some((t.dur, "white")),
        TransitionKind::FadeBlack => Some((t.dur, "black")),
        _ => None,
    }
}

/// For every cut (index = the clip after it; 0 unused): how long 叠化 / 推移 overlap there, limited by the
/// footage each side has past the cut and by the clips' lengths. 0 = a plain cut.
pub fn overlaps(p: &Project) -> Vec<f64> {
    let tl = &p.timeline;
    let mut ov = vec![0.; tl.clips.len()];
    let room = |c: &crate::core::model::Clip, before: bool| -> f64 {
        let Some(a) = p.assets.iter().find(|a| a.id == c.asset_id) else { return 0. };
        if a.kind == AssetKind::Image {
            return f64::INFINITY;
        }
        let src = if before { c.src_in } else { (a.duration - c.src_out).max(0.) };
        src / c.look.speed()
    };
    for i in 1..tl.clips.len() {
        let Some(t) = tl.clips[i].transition.filter(|t| t.kind.overlaps()) else { continue };
        let (a, b) = (&tl.clips[i - 1], &tl.clips[i]);
        let o = t.dur.clamp(0.2, 1.5).min(2. * room(a, false)).min(2. * room(b, true)).min(a.duration() * 0.8).min(b.duration() * 0.8);
        ov[i] = if o >= 0.1 { o } else { 0. };
    }
    ov
}

/// atempo factors (each within 0.5–2) that multiply to `speed`.
fn atempo(speed: f64) -> Vec<f64> {
    let mut left = speed;
    let mut out = Vec::new();
    while left > 2. + 1e-9 {
        out.push(2.);
        left /= 2.;
    }
    while left < 0.5 - 1e-9 {
        out.push(0.5);
        left /= 0.5;
    }
    if (left - 1.).abs() > 1e-6 {
        out.push(left);
    }
    out
}

/// One clip's picture as `[v{i}]`: speed, framing (fill / whole picture on a blurred copy, zoom, position),
/// slow camera move, colour, constant fps, exact length `d`.
#[allow(clippy::too_many_arguments)]
/// 调色 beyond brightness / contrast / saturation: 色温, 锐化, 暗角 and a LUT (LGPL filters only), each with a
/// trailing comma. Empty when none is set.
pub(crate) fn colour_extras(look: &ClipLook) -> String {
    let mut g = String::new();
    if look.temp.abs() > 0.01 {
        // lower kelvin = warmer picture
        g.push_str(&format!("colortemperature=temperature={:.0},", 6500. - look.temp.clamp(-1., 1.) * 2500.));
    }
    if look.sharpen > 0.01 {
        g.push_str(&format!("unsharp=5:5:{:.2}:5:5:0,", look.sharpen.clamp(0., 1.) * 1.5));
    }
    if look.vignette > 0.01 {
        g.push_str(&format!("vignette=angle={:.3},", 0.25 + look.vignette.clamp(0., 1.) * 0.55));
    }
    if let Some(l) = look.lut.as_ref().filter(|l| l.is_file()) {
        g.push_str(&format!("lut3d=file='{}',", filter_escape(&l.to_string_lossy())));
    }
    g
}

/// 入场 / 出场 slide of a clip laid over black: x and y expressions in the clip's own time `t` (0 … `d`) for a
/// `w` × `h` frame. None when neither animation slides.
fn slide_exprs(look: &ClipLook, d: f64, w: u32, h: u32) -> Option<(String, String)> {
    let l = look.anim_len.clamp(0.1, (d / 2.).max(0.1));
    let pin = format!("(1-min(1,t/{l:.3}))");
    let pout = format!("max(0,(t-{:.3})/{l:.3})", (d - l).max(0.));
    let (mut x, mut y) = (Vec::new(), Vec::new());
    match look.anim_in {
        Anim::Left => x.push(format!("{w}*{pin}")),
        Anim::Right => x.push(format!("-{w}*{pin}")),
        Anim::Up => y.push(format!("{h}*{pin}")),
        Anim::Down => y.push(format!("-{h}*{pin}")),
        _ => {}
    }
    match look.anim_out {
        Anim::Left => x.push(format!("-{w}*{pout}")),
        Anim::Right => x.push(format!("{w}*{pout}")),
        Anim::Up => y.push(format!("-{h}*{pout}")),
        Anim::Down => y.push(format!("{h}*{pout}")),
        _ => {}
    }
    if x.is_empty() && y.is_empty() {
        return None;
    }
    let join = |v: Vec<String>| if v.is_empty() { "0".to_string() } else { v.join("+") };
    Some((join(x), join(y)))
}

/// 镜像, 旋转 and 裁剪 at the source, before the picture is framed: mirror, then turn, then crop what is
/// shown (the order ClipLook::mirror / turn / crop assume). Empty when there is nothing to do.
pub(crate) fn geometry(look: &ClipLook) -> String {
    let mut g = String::new();
    if look.flip {
        g.push_str(",hflip");
    }
    match look.turns % 4 {
        1 => g.push_str(",transpose=clock"),
        2 => g.push_str(",hflip,vflip"),
        3 => g.push_str(",transpose=cclock"),
        _ => {}
    }
    if let Some([x, y, cw, ch]) = look.crop_rect() {
        g.push_str(&format!(",crop=iw*{cw:.4}:ih*{ch:.4}:iw*{x:.4}:ih*{y:.4}"));
    }
    g
}

fn clip_video(k: usize, i: usize, look: &ClipLook, still: bool, w: u32, h: u32, fps: u32, d: f64, fades: (Option<(f64, &str)>, Option<(f64, &str)>)) -> String {
    let sp = look.speed();
    let z = look.zoom.clamp(1., 3.);
    let even = |v: f64| ((v / 2.).round() as u32 * 2).max(2);
    let (zw, zh) = (even(w as f64 * z), even(h as f64 * z));
    let (px, py) = ((look.pan_x.clamp(-1., 1.) + 1.) / 2., (look.pan_y.clamp(-1., 1.) + 1.) / 2.);
    let mut g = String::new();
    let speed = if still || (sp - 1.).abs() < 1e-6 { "setpts=PTS-STARTPTS".to_string() } else { format!("setpts=(PTS-STARTPTS)/{sp:.4}") };
    let speed = format!("{speed}{}", geometry(look));
    let framed = format!("vf{i}");
    // the blurred background is blurred small: much cheaper, looks the same
    let (qw, qh) = (even(w as f64 / 4.), even(h as f64 / 4.));
    match look.fit {
        Fit::Fill => g.push_str(&format!(
            "[{k}:v]{speed},scale={zw}:{zh}:force_original_aspect_ratio=increase,crop={w}:{h}:x=(iw-{w})*{px:.3}:y=(ih-{h})*{py:.3},setsar=1[{framed}];"
        )),
        Fit::Fit if look.bg != BgFill::Blur => {
            // a plain colour around the picture (pad needs the picture inside the frame: crop what overhangs)
            let col = if look.bg == BgFill::White { "white" } else { "black" };
            g.push_str(&format!(
                "[{k}:v]{speed},scale={zw}:{zh}:force_original_aspect_ratio=decrease,crop='min(iw,{w})':'min(ih,{h})':'(iw-min(iw,{w}))*{px:.3}':'(ih-min(ih,{h}))*{py:.3}',pad={w}:{h}:'({w}-iw)*{px:.3}':'({h}-ih)*{py:.3}':color={col},setsar=1[{framed}];"
            ))
        }
        Fit::Fit => g.push_str(&format!(
            "[{k}:v]{speed},split[fa{i}][fb{i}];\
             [fa{i}]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},scale={qw}:{qh},gblur=sigma=6,scale={w}:{h},lutyuv=y='val*0.85'[bg{i}];\
             [fb{i}]scale={zw}:{zh}:force_original_aspect_ratio=decrease[fg{i}];\
             [bg{i}][fg{i}]overlay=x=(W-w)*{px:.3}:y=(H-h)*{py:.3},setsar=1[{framed}];"
        )),
    }
    let mut chain = format!("[{framed}]fps={fps},");
    let frames = ((d * fps as f64).ceil() as u32).max(1);
    let zp = |zexpr: &str, xexpr: &str| {
        // drawn at twice the size first: zoompan moves in whole pixels, which judders at output size
        format!("scale={}:{},zoompan=z='{zexpr}':x='{xexpr}':y='ih/2-(ih/zoom/2)':d=1:s={w}x{h}:fps={fps},", w * 2, h * 2)
    };
    match look.motion {
        Motion::None => {}
        Motion::PushIn => chain.push_str(&zp(&format!("1+0.12*on/{frames}"), "iw/2-(iw/zoom/2)")),
        Motion::PullOut => chain.push_str(&zp(&format!("1.12-0.12*on/{frames}"), "iw/2-(iw/zoom/2)")),
        Motion::PanLeft => chain.push_str(&zp("1.12", &format!("(iw-iw/zoom)*(1-on/{frames})"))),
        Motion::PanRight => chain.push_str(&zp("1.12", &format!("(iw-iw/zoom)*on/{frames}"))),
    }
    // colour with LGPL filters only (the shipped FFmpeg has no eq / boxblur): brightness and contrast on luma
    // with lutyuv, saturation with hue
    if let Some((b, c, s)) = look.eq() {
        if b.abs() > 1e-6 || (c - 1.).abs() > 1e-6 {
            chain.push_str(&format!("lutyuv=y='clip((val-128)*{c:.3}+128+{:.1},0,255)',", b * 255.));
        }
        if (s - 1.).abs() > 1e-6 {
            chain.push_str(&format!("hue=s={s:.3},"));
        }
    }
    if let Some((r, bl)) = look.tint() {
        chain.push_str(&format!("colorchannelmixer=rr={r:.3}:bb={bl:.3},"));
    }
    chain.push_str(&colour_extras(look));
    // 入场 / 出场 渐显 / 渐隐 (from / to black)
    let al = look.anim_len.clamp(0.1, (d / 2.).max(0.1));
    if look.anim_in == Anim::Fade {
        chain.push_str(&format!("fade=t=in:st=0:d={al:.3},"));
    }
    if look.anim_out == Anim::Fade {
        chain.push_str(&format!("fade=t=out:st={:.3}:d={al:.3},", (d - al).max(0.)));
    }
    // 闪白 / 黑场: fade from the colour after the cut, to it before the next one
    if let Some((t, col)) = fades.0 {
        chain.push_str(&format!("fade=t=in:st=0:d={:.3}:color={col},", (t / 2.).min(d / 2.)));
    }
    if let Some((t, col)) = fades.1 {
        let f = (t / 2.).min(d / 2.);
        chain.push_str(&format!("fade=t=out:st={:.3}:d={f:.3}:color={col},", (d - f).max(0.)));
    }
    match slide_exprs(look, d, w, h) {
        // 入场 / 出场 slides: the picture moves over black
        Some((ex, ey)) => g.push_str(&format!(
            "{chain}setsar=1,format=yuv420p,trim=duration={d:.3},setpts=PTS-STARTPTS[vz{i}];color=c=black:s={w}x{h}:r={fps}:d={d:.3}[bk{i}];[bk{i}][vz{i}]overlay=x='{ex}':y='{ey}':shortest=1,format=yuv420p,setsar=1[v{i}];"
        )),
        None => g.push_str(&format!("{chain}setsar=1,format=yuv420p,trim=duration={d:.3},setpts=PTS-STARTPTS[v{i}];")),
    }
    g
}

/// A 画中画 picture: its speed, 镜像 / 旋转 / 裁剪 and colour, scaled to its width on a `w`-wide frame and moved
/// to its start time (it is laid over the main picture with `overlay`).
fn pip_video(k: usize, i: usize, x: &Placed, still: bool, w: u32, fps: u32, len: f64) -> String {
    let look = &x.look;
    let sp = look.speed();
    let speed = if still || (sp - 1.).abs() < 1e-6 { "setpts=PTS-STARTPTS".to_string() } else { format!("setpts=(PTS-STARTPTS)/{sp:.4}") };
    let ow = ((w as f64 * x.scale.clamp(0.05, 4.)) / 2.).round().max(1.) as u32 * 2;
    let mut chain = format!("[{k}:v]{speed}{},scale={ow}:-2,fps={fps},", geometry(look));
    if let Some((b, c, s)) = look.eq() {
        if b.abs() > 1e-6 || (c - 1.).abs() > 1e-6 {
            chain.push_str(&format!("lutyuv=y='clip((val-128)*{c:.3}+128+{:.1},0,255)',", b * 255.));
        }
        if (s - 1.).abs() > 1e-6 {
            chain.push_str(&format!("hue=s={s:.3},"));
        }
    }
    if let Some((r, bl)) = look.tint() {
        chain.push_str(&format!("colorchannelmixer=rr={r:.3}:bb={bl:.3},"));
    }
    chain.push_str(&colour_extras(look));
    let al = look.anim_len.clamp(0.1, (len / 2.).max(0.1));
    let mut fades = String::new();
    if look.anim_in == Anim::Fade {
        fades.push_str(&format!(",fade=t=in:st=0:d={al:.3}:alpha=1"));
    }
    if look.anim_out == Anim::Fade {
        fades.push_str(&format!(",fade=t=out:st={:.3}:d={al:.3}:alpha=1", (len - al).max(0.)));
    }
    let alpha = if look.opacity < 0.999 { format!(",colorchannelmixer=aa={:.3}", look.opacity.clamp(0., 1.)) } else { String::new() };
    format!("{chain}setsar=1,format=yuva420p{alpha}{fades},trim=duration={len:.3},setpts=PTS-STARTPTS+{:.3}/TB[pv{i}];", x.start.max(0.))
}

/// The sound of a placed clip (画中画 or 音频轨): speed, volume, fades, delayed to its start.
fn placed_audio(k: usize, label: &str, x: &Placed, len: f64) -> String {
    let look = &x.look;
    let mut chain = format!("[{k}:a]aresample=48000,aformat=channel_layouts=stereo,asetpts=PTS-STARTPTS,");
    for f in atempo(look.speed()) {
        chain.push_str(&format!("atempo={f:.4},"));
    }
    if look.denoise {
        chain.push_str("afftdn=nf=-25,");
    }
    if (look.volume - 1.).abs() > 0.001 {
        chain.push_str(&format!("volume={:.3},", look.volume.clamp(0., 2.)));
    }
    if look.fade_in > 0.01 {
        chain.push_str(&format!("afade=t=in:st=0:d={:.3},", look.fade_in.min(len / 2.)));
    }
    if look.fade_out > 0.01 {
        let fo = look.fade_out.min(len / 2.);
        chain.push_str(&format!("afade=t=out:st={:.3}:d={fo:.3},", (len - fo).max(0.)));
    }
    let delay = (x.start.max(0.) * 1000.).round() as u64;
    format!("{chain}atrim=duration={len:.3},adelay={delay}:all=1[{label}];")
}

/// Build the inputs and filtergraph for a timeline. Text files for drawtext go to `work`.
pub(crate) fn build_graph(p: &Project, o: &GraphOpts, work: &Path) -> Result<Graph> {
    let tl = &p.timeline;
    if tl.clips.is_empty() {
        bail!(t!("时间线是空的，先生成初剪或加几个镜头"));
    }
    let total = tl.duration();
    let (w, h, fps) = (o.w, o.h, o.fps);
    let mut inputs: Vec<String> = Vec::new();
    let mut n_in = 0usize;
    let mut add_input = |inputs: &mut Vec<String>, pre: Vec<String>, path: &Path| -> usize {
        inputs.extend(pre);
        inputs.push("-i".into());
        inputs.push(path.to_string_lossy().to_string());
        n_in += 1;
        n_in - 1
    };
    let mut graph = String::new();
    let mut concat_in = String::new();
    let ov = overlaps(p);
    let mut seg_len = Vec::with_capacity(tl.clips.len());
    for (i, c) in tl.clips.iter().enumerate() {
        let a = p.assets.iter().find(|a| a.id == c.asset_id).with_context(|| t!("第 {n} 个镜头的素材已被移除", n = i + 1))?;
        if !a.path.is_file() {
            bail!(t!("找不到素材文件：{path}", path = a.path.display()));
        }
        let d = c.duration();
        let look = &c.look;
        let sp = look.speed();
        // footage borrowed past the cuts for 叠化 / 推移 (timeline seconds)
        let head = if i > 0 { ov[i] / 2. } else { 0. };
        let tail = if i + 1 < tl.clips.len() { ov[i + 1] / 2. } else { 0. };
        let len = d + head + tail;
        seg_len.push(len);
        let sound = a.has_audio && a.kind == AssetKind::Video && look.volume > 0.001 && !tl.track("main").muted;
        let needs_input = o.video || (o.audio && sound);
        let idx = needs_input.then(|| {
            let pre: Vec<String> = match a.kind {
                AssetKind::Image => vec!["-loop".into(), "1".into(), "-framerate".into(), fps.to_string(), "-t".into(), format!("{len:.3}")],
                _ => vec!["-ss".into(), format!("{:.3}", (c.src_in - head * sp).max(0.)), "-t".into(), format!("{:.3}", c.src_out - c.src_in + (head + tail) * sp)],
            };
            add_input(&mut inputs, pre, &a.path)
        });
        if o.video {
            let k = idx.unwrap();
            let fades = (flash(tl.clips.get(i).and_then(|c| c.transition).filter(|_| i > 0)), flash(tl.clips.get(i + 1).and_then(|c| c.transition)));
            graph.push_str(&clip_video(k, i, look, a.kind == AssetKind::Image, w, h, fps, len, fades));
        }
        if o.audio {
            // sound: the clip's own audio at its speed and volume, padded/trimmed to length, or silence
            if sound {
                let k = idx.unwrap();
                let mut chain = format!("[{k}:a]aresample=48000,aformat=channel_layouts=stereo,asetpts=PTS-STARTPTS,");
                for f in atempo(sp) {
                    chain.push_str(&format!("atempo={f:.4},"));
                }
                if head > 0. {
                    // the borrowed footage before the cut is picture only
                    chain.push_str(&format!("atrim=start={head:.3},asetpts=PTS-STARTPTS,"));
                }
                if look.denoise {
                    chain.push_str("afftdn=nf=-25,");
                }
                if (look.volume - 1.).abs() > 0.001 {
                    chain.push_str(&format!("volume={:.3},", look.volume.clamp(0., 2.)));
                }
                if look.fade_in > 0.01 {
                    chain.push_str(&format!("afade=t=in:st=0:d={:.3},", look.fade_in.min(d / 2.)));
                }
                if look.fade_out > 0.01 {
                    let fo = look.fade_out.min(d / 2.);
                    chain.push_str(&format!("afade=t=out:st={:.3}:d={fo:.3},", (d - fo).max(0.)));
                }
                graph.push_str(&format!("{chain}apad,atrim=duration={d:.3},asetpts=PTS-STARTPTS[a{i}];"));
            } else {
                graph.push_str(&format!("anullsrc=r=48000:cl=stereo,atrim=duration={d:.3}[a{i}];"));
            }
            concat_in.push_str(&format!("[a{i}]"));
        }
    }
    let n = tl.clips.len();
    if o.video {
        // cuts join back to back; 叠化 / 推移 overlap by what each side borrowed, so the total stays the same
        let mut acc = "v0".to_string();
        let mut acc_len = seg_len[0];
        for i in 1..n {
            let next = if i + 1 == n { "vc".to_string() } else { format!("vj{i}") };
            match tl.clips[i].transition.filter(|t| t.kind.overlaps() && ov[i] > 0.) {
                Some(t) => {
                    let kind = if t.kind == TransitionKind::Slide { "slideleft" } else { "fade" };
                    graph.push_str(&format!("[{acc}][v{i}]xfade=transition={kind}:duration={:.3}:offset={:.3}[{next}];", ov[i], (acc_len - ov[i]).max(0.)));
                    acc_len += seg_len[i] - ov[i];
                }
                None => {
                    graph.push_str(&format!("[{acc}][v{i}]concat=n=2:v=1:a=0[{next}];"));
                    acc_len += seg_len[i];
                }
            }
            acc = next;
        }
        if n == 1 {
            graph.push_str("[v0]null[vc];");
        }
    }
    if o.audio {
        let ain: String = (0..n).map(|i| format!("[a{i}]")).collect();
        graph.push_str(&format!("{ain}concat=n={n}:v=0:a=1[ac];"));
    }
    let _ = concat_in;

    // 画中画 and 音频轨: their inputs, and the sounds they add to the mix
    let mut extra_sound: Vec<String> = Vec::new();
    let mut pip_layers: Vec<(String, f64, f64, String, String)> = Vec::new();
    {
        let mut pips: Vec<&Placed> = tl.overlays.iter().filter(|x| x.start < total && x.duration() > 0.01).collect();
        pips.sort_by_key(|x| x.track);
        for (k, x) in pips.iter().enumerate() {
            let Some(a) = p.assets.iter().find(|a| a.id == x.asset_id).filter(|a| a.path.is_file()) else { continue };
            let key = crate::core::model::pip_key(x.track);
            let state = tl.track(&key);
            let show = o.video && !state.hidden;
            let sound = o.audio && !state.muted && a.has_audio && a.kind == AssetKind::Video && x.look.volume > 0.001;
            if !show && !sound {
                continue;
            }
            let len = x.duration().min(total - x.start);
            let sp = x.look.speed();
            let pre: Vec<String> = match a.kind {
                AssetKind::Image => vec!["-loop".into(), "1".into(), "-framerate".into(), fps.to_string(), "-t".into(), format!("{len:.3}")],
                _ => vec!["-ss".into(), format!("{:.3}", x.src_in), "-t".into(), format!("{:.3}", len * sp)],
            };
            let idx = add_input(&mut inputs, pre, &a.path);
            if show {
                graph.push_str(&pip_video(idx, k, x, a.kind == AssetKind::Image, w, fps, len));
                // position, plus 入场 / 出场 slides in the timeline's time (shifted to the item's own)
                let (cx_, cy_) = (x.x.clamp(-0.5, 1.5), x.y.clamp(-0.5, 1.5));
                let (mut ex, mut ey) = (format!("main_w*{cx_:.4}-overlay_w/2"), format!("main_h*{cy_:.4}-overlay_h/2"));
                if let Some((sx, sy)) = slide_exprs(&x.look, len, w, h) {
                    let local = |e: &str| e.replace('t', &format!("(t-{:.3})", x.start));
                    ex = format!("{ex}+{}", local(&sx));
                    ey = format!("{ey}+{}", local(&sy));
                }
                pip_layers.push((format!("pv{k}"), x.start, x.start + len, ex, ey));
            }
            if sound {
                graph.push_str(&placed_audio(idx, &format!("pa{k}"), x, len));
                extra_sound.push(format!("[pa{k}]"));
            }
        }
        for (k, x) in tl.sounds.iter().enumerate().filter(|(_, x)| x.start < total && x.duration() > 0.01) {
            if !o.audio || tl.track(&crate::core::model::audio_key(x.track)).muted || x.look.volume <= 0.001 {
                continue;
            }
            let Some(a) = p.assets.iter().find(|a| a.id == x.asset_id).filter(|a| a.path.is_file() && a.has_audio || a.kind == AssetKind::Audio) else { continue };
            if !a.path.is_file() {
                continue;
            }
            let len = x.duration().min(total - x.start);
            let idx = add_input(&mut inputs, vec!["-ss".into(), format!("{:.3}", x.src_in), "-t".into(), format!("{:.3}", len * x.look.speed())], &a.path);
            graph.push_str(&placed_audio(idx, &format!("sa{k}"), x, len));
            extra_sound.push(format!("[sa{k}]"));
        }
    }

    let mut video_out = None;
    if o.video {
        let mut vlast = "vc".to_string();
        // 画中画 over the main track, lower tracks first
        for (k, (label, a, b, ex, ey)) in pip_layers.iter().enumerate() {
            let next = format!("vp{k}");
            graph.push_str(&format!("[{vlast}][{label}]overlay=x='{ex}':y='{ey}':eof_action=pass:enable='gte(t,{a})*lt(t,{b})'[{next}];"));
            vlast = next;
        }
        // 文字轨 over the picture, under the subtitles
        let texts: Vec<_> = tl.texts.iter().filter(|x| !x.text.trim().is_empty() && x.start < total && !tl.track("text").hidden).collect();
        if !texts.is_empty() {
            let font = subtitle_font().context(t!("找不到中文字体，无法把文字画到画面上"))?;
            let mut chain = format!("[{vlast}]");
            for (k, x) in texts.iter().enumerate() {
                let base = (h as f64 * x.style.size() * x.scale.clamp(0.4, 3.)).round().max(12.);
                // plates need room for their padding
                let plate = x.plate_colour();
                let room = w as f64 * if plate.is_some() { 0.82 } else { 0.9 };
                let (lines, size) = fit_text(&x.text, room, base);
                let size = size.round();
                let ffile = text_font(x.font).unwrap_or_else(|| font.clone());
                let mut deco = String::new();
                if let Some(pc) = plate {
                    deco.push_str(&format!(":box=1:boxcolor=0x{pc:06x}:boxborderw={}", (size * 0.35).round() as u32));
                }
                if let Some((sc, sw)) = x.outline() {
                    deco.push_str(&format!(":borderw={}:bordercolor=0x{sc:06x}@0.9", (size * sw.clamp(0.02, 0.3)).round().max(1.) as u32));
                }
                if x.shadow {
                    deco.push_str(&format!(":shadowx={0}:shadowy={0}:shadowcolor=black@0.6", (size * 0.06).round().max(2.) as u32));
                }
                let (s0, e0) = (x.start, x.end().min(total));
                let l = x.anim_len.clamp(0.1, ((e0 - s0) / 2.).max(0.1));
                // fades through alpha, slides through the position (a fifth of the frame, fading on the way)
                let pin = format!("(1-min(1,max(0,(t-{s0:.3})/{l:.3})))");
                let pout = format!("min(1,max(0,(t-{:.3})/{l:.3}))", e0 - l);
                let mut alpha: Vec<String> = Vec::new();
                let (mut dx, mut dy) = (Vec::<String>::new(), Vec::<String>::new());
                for (anim, p, sign_in) in [(x.anim_in, &pin, true), (x.anim_out, &pout, false)] {
                    match anim {
                        TextAnim::Fade | TextAnim::Left | TextAnim::Right | TextAnim::Up | TextAnim::Down => alpha.push(format!("(1-{p})")),
                        _ => {}
                    }
                    let dir = if sign_in { 1. } else { -1. };
                    match anim {
                        TextAnim::Left => dx.push(format!("{}*w*0.2*{p}", dir)),
                        TextAnim::Right => dx.push(format!("{}*w*0.2*{p}", -dir)),
                        TextAnim::Up => dy.push(format!("{}*h*0.12*{p}", dir)),
                        TextAnim::Down => dy.push(format!("{}*h*0.12*{p}", -dir)),
                        _ => {}
                    }
                }
                let alpha_opt = if alpha.is_empty() { String::new() } else { format!(":alpha='{}'", alpha.join("*")) };
                let xe = format!("w*{:.4}-text_w/2{}", x.x.clamp(0., 1.), dx.iter().map(|d| format!("+{d}")).collect::<String>());
                let ye = format!("h*{:.4}-text_h/2{}", x.y.clamp(0., 1.), dy.iter().map(|d| format!("+{d}")).collect::<String>());
                let draw = |file: &Path, from: f64, to: f64| {
                    format!(
                        "drawtext=fontfile='{}':textfile='{}':expansion=none:fontsize={}:fontcolor=0x{:06x}{deco}:line_spacing={}:x='{xe}':y='{ye}'{alpha_opt}:enable='gte(t,{from})*lt(t,{to})',",
                        filter_escape(&ffile.to_string_lossy()),
                        filter_escape(&file.to_string_lossy()),
                        size as u32,
                        x.text_color(),
                        (size * 0.25).round() as u32,
                    )
                };
                let full = lines.join("\n");
                let n = full.chars().filter(|c| *c != '\n').count();
                if x.anim_in == TextAnim::Type && (2..=60).contains(&n) {
                    // 打字机: one more letter every step, then the whole text
                    let step = (l / n as f64).clamp(0.03, 0.12);
                    let mut shown = String::new();
                    let mut k = 0;
                    for ch in full.chars() {
                        shown.push(ch);
                        if ch == '\n' {
                            continue;
                        }
                        k += 1;
                        if k == n {
                            break;
                        }
                        let tf = work.join(format!("text_{k}_{}.txt", x.id));
                        std::fs::write(&tf, &shown)?;
                        let a = s0 + (k - 1) as f64 * step;
                        chain.push_str(&draw(&tf, a, a + step));
                    }
                    let tf = work.join(format!("text_{k}.txt"));
                    std::fs::write(&tf, &full)?;
                    chain.push_str(&draw(&tf, s0 + (n - 1) as f64 * step, e0));
                } else {
                    let tf = work.join(format!("text_{k}.txt"));
                    std::fs::write(&tf, &full)?;
                    chain.push_str(&draw(&tf, s0, e0));
                }
            }
            chain.pop();
            chain.push_str("[vtx];");
            graph.push_str(&chain);
            vlast = "vtx".to_string();
        }
        let cues = if o.subtitles { cues(p) } else { Vec::new() };
        if !cues.is_empty() {
            let font = subtitle_font().context(t!("找不到中文字体，无法把字幕烧录到画面（可以只导出 SRT）"))?;
            let st = tl.subtitle;
            let base = (h as f64 * 0.034 * st.scale.clamp(0.6, 1.8)).round().max(18.);
            let mut chain = format!("[{vlast}]");
            for (k, (a, b, text)) in cues.iter().enumerate() {
                let (lines, size) = fit_subtitle(text, w as f64 * 0.9, base);
                let line_h = size * 1.45;
                for (j, line) in lines.iter().enumerate() {
                    let tf = work.join(format!("cue_{k}_{j}.txt"));
                    std::fs::write(&tf, line)?;
                    let y = h as f64 * st.y.clamp(0.05, 0.92) + j as f64 * line_h;
                    let deco = match st.look {
                        SubtitleLook::Plate => format!("fontcolor=white:box=1:boxcolor=black@0.45:boxborderw={}", (size / 3.).round() as u32),
                        SubtitleLook::Outline => format!("fontcolor=white:borderw={}:bordercolor=black@0.9", (size * 0.09).round().max(2.) as u32),
                        SubtitleLook::Yellow => format!("fontcolor=0xffd43b:borderw={}:bordercolor=black@0.9", (size * 0.09).round().max(2.) as u32),
                    };
                    chain.push_str(&format!(
                        // expansion=none: text like 「100%」 must not be read as drawtext's %{{…}} expressions
                        "drawtext=fontfile='{}':textfile='{}':expansion=none:fontsize={}:{deco}:x=(w-text_w)/2:y={y:.0}:enable='gte(t,{a})*lt(t,{b})',",
                        filter_escape(&font.to_string_lossy()),
                        filter_escape(&tf.to_string_lossy()),
                        size.round() as u32,
                    ));
                }
            }
            chain.pop();
            graph.push_str(&chain);
            graph.push_str("[vs];");
            vlast = "vs".into();
        }
        // AI-generated shots carry a visible 「AI 生成」 mark while they play
        let mut at = 0.;
        let mut ai_spans = Vec::new();
        for c in &tl.clips {
            if c.ai {
                ai_spans.push((at, at + c.duration()));
            }
            at += c.duration();
        }
        if o.ai_label && !ai_spans.is_empty() {
            match subtitle_font() {
                Some(font) => {
                    let tf = work.join("ai_label.txt");
                    std::fs::write(&tf, "AI 生成")?;
                    let size = (h as f64 * 0.022).round().max(14.);
                    let when: Vec<String> = ai_spans.iter().map(|(a, b)| format!("between(t,{a:.3},{b:.3})")).collect();
                    graph.push_str(&format!(
                        "[{vlast}]drawtext=fontfile='{}':textfile='{}':expansion=none:fontsize={}:fontcolor=white:box=1:boxcolor=black@0.4:boxborderw={}:x=w-text_w-w*0.04:y=h*0.03:enable='{}'[vai];",
                        filter_escape(&font.to_string_lossy()),
                        filter_escape(&tf.to_string_lossy()),
                        size as u32,
                        (size / 3.).round() as u32,
                        when.join("+"),
                    ));
                    vlast = "vai".into();
                }
                None => log::warn!("no CJK font: AI shots exported without the 「AI 生成」 mark"),
            }
        }
        graph.push_str(&format!("[{vlast}]null[vout];"));
        video_out = Some("[vout]".to_string());
    }

    let mut audio_out = None;
    if o.audio {
        // narration voice files and music, mixed over the clips' own sound
        let mut mix = vec!["[ac]".to_string()];
        let voice_on = !tl.track("voice").muted;
        let spoken: Vec<_> = tl.voice.iter().filter(|v| voice_on && v.audio.as_ref().is_some_and(|f| f.is_file()) && v.start < total && v.start + v.duration > 0.).collect();
        for (k, v) in spoken.iter().enumerate() {
            let idx = add_input(&mut inputs, Vec::new(), v.audio.as_ref().unwrap());
            let skip = if v.start < 0. { format!("atrim=start={:.3},asetpts=PTS-STARTPTS,", -v.start) } else { String::new() };
            let delay = (v.start.max(0.) * 1000.).round() as u64;
            graph.push_str(&format!("[{idx}:a]aresample=48000,aformat=channel_layouts=stereo,{skip}adelay={delay}:all=1[vo{k}];"));
            mix.push(format!("[vo{k}]"));
        }
        if let Some(m) = tl.music.as_ref().filter(|_| !tl.track("music").muted).and_then(|m| m.path.as_ref().filter(|f| f.is_file()).map(|f| (m, f))) {
            let (m, file) = m;
            let idx = add_input(&mut inputs, vec!["-stream_loop".into(), "-1".into()], file);
            let duck = if m.duck_db < 0. { m.duck_db } else { DEFAULT_DUCK_DB };
            let (open, under) = (db(MUSIC_GAIN_DB), db(MUSIC_GAIN_DB + duck));
            let gain = if spoken.is_empty() {
                format!("{open:.4}")
            } else {
                let spans: Vec<String> = spoken.iter().map(|v| format!("between(t,{:.3},{:.3})", v.start, v.start + v.duration)).collect();
                format!("'if({},{under:.4},{open:.4})':eval=frame", spans.join("+"))
            };
            graph.push_str(&format!(
                "[{idx}:a]aresample=48000,aformat=channel_layouts=stereo,atrim=start={:.3}:duration={total:.3},asetpts=PTS-STARTPTS,volume={gain}[mu];",
                o.music_offset.max(0.)
            ));
            mix.push("[mu]".into());
        }
        mix.extend(extra_sound.iter().cloned());
        let mixed = if mix.len() > 1 {
            graph.push_str(&format!("{}amix=inputs={}:duration=first:dropout_transition=0:normalize=0[am];", mix.join(""), mix.len()));
            "[am]"
        } else {
            "[ac]"
        };
        if o.loudnorm {
            graph.push_str(&format!("{mixed}loudnorm=I=-14:TP=-1.5:LRA=11,aresample=48000[af]"));
        } else {
            graph.push_str(&format!("{mixed}anull[af]"));
        }
        audio_out = Some("[af]".to_string());
    }
    let graph = graph.trim_end_matches(';').to_string();
    Ok(Graph { inputs, graph, video_out, audio_out })
}

/// Build the ffmpeg arguments (everything except the encoder and output).
fn build_args(p: &Project, opts: &ExportOptions, work: &Path) -> Result<(Vec<String>, f64)> {
    let (w, h) = frame_size(p, opts.resolution);
    let go = GraphOpts { w, h, fps: opts.fps, video: true, audio: true, subtitles: opts.burn_subtitles, loudnorm: opts.loudnorm, music_offset: 0., ai_label: true };
    let g = build_graph(p, &go, work)?;
    let mut args: Vec<String> = ["-hide_banner", "-y", "-nostats", "-progress", "pipe:1"].map(String::from).to_vec();
    args.extend(g.inputs);
    let script = work.join("graph.txt");
    std::fs::write(&script, &g.graph)?;
    args.extend(["-filter_complex_script".into(), script.to_string_lossy().to_string(), "-map".into(), g.video_out.unwrap(), "-map".into(), g.audio_out.unwrap()]);
    args.extend(["-c:a", "aac", "-b:a", "192k", "-ar", "48000"].map(String::from));
    if p.timeline.clips.iter().any(|c| c.ai) {
        args.extend(["-metadata".into(), "comment=包含 AI 生成的镜头".into()]);
    }
    Ok((args, p.timeline.duration()))
}

/// Export the timeline. `progress` gets 0..=1; set `cancel` to stop. Tries encoders best-first.
pub fn export(tools: &Tools, p: &Project, opts: &ExportOptions, work: &Path, progress: &dyn Fn(f32, &str), cancel: Arc<AtomicBool>) -> Result<ExportResult> {
    std::fs::create_dir_all(work)?;
    if let Some(dir) = opts.out.parent() {
        std::fs::create_dir_all(dir).with_context(|| t!("无法创建导出目录 {path}", path = dir.display()))?;
    }
    let (base, total) = build_args(p, opts, work)?;
    let (w, _) = frame_size(p, opts.resolution);
    let encs = encoders(tools);
    if encs.is_empty() {
        bail!(t!("这份 FFmpeg 里没有可用的视频编码器"));
    }
    let tmp = opts.out.with_extension("part.mp4");
    let mut last_err = String::new();
    for enc in &encs {
        if cancel.load(Ordering::Relaxed) {
            bail!("已取消导出");
        }
        progress(0., enc);
        let mut args = base.clone();
        args.extend(encoder_args(enc, w));
        args.push(tmp.to_string_lossy().to_string());
        let mut child = command(&tools.ffmpeg).args(&args).current_dir(work).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context(t!("无法启动 FFmpeg"))?;
        let stderr = child.stderr.take().unwrap();
        let err_thread = std::thread::spawn(move || {
            let mut tail: Vec<String> = Vec::new();
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                tail.push(line);
                if tail.len() > 30 {
                    tail.remove(0);
                }
            }
            tail
        });
        let stdout = child.stdout.take().unwrap();
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if cancel.load(Ordering::Relaxed) {
                child.kill().ok();
                break;
            }
            // out_time_us / out_time_ms are both microseconds in ffmpeg's progress output
            if let Some(v) = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms=")) {
                if let Ok(us) = v.trim().parse::<f64>() {
                    progress(((us / 1e6) / total).clamp(0., 0.999) as f32, enc);
                }
            }
        }
        let status = child.wait()?;
        let tail = err_thread.join().unwrap_or_default();
        if cancel.load(Ordering::Relaxed) {
            std::fs::remove_file(&tmp).ok();
            bail!("已取消导出");
        }
        if status.success() && tmp.is_file() {
            if opts.out.exists() {
                std::fs::remove_file(&opts.out).ok();
            }
            std::fs::rename(&tmp, &opts.out).context(t!("无法写入导出文件"))?;
            let srt_path = if opts.write_srt && !cues(p).is_empty() {
                let sp = opts.out.with_extension("srt");
                std::fs::write(&sp, srt(p))?;
                Some(sp)
            } else {
                None
            };
            let cover = match &p.timeline.cover {
                Some(c) => match write_cover(tools, c, &opts.out, frame_size(p, opts.resolution)) {
                    Ok(f) => Some(f),
                    Err(e) => {
                        log::warn!("cover: {e:#}");
                        None
                    }
                },
                None => None,
            };
            progress(1., enc);
            let size = std::fs::metadata(&opts.out).map(|m| m.len()).unwrap_or(0);
            return Ok(ExportResult { path: opts.out.clone(), encoder: enc.clone(), duration: total, size_bytes: size, srt: srt_path, cover });
        }
        std::fs::remove_file(&tmp).ok();
        // the last few meaningful lines: FFmpeg's real complaint usually comes just before the summary line
        let meaningful: Vec<&String> = tail.iter().filter(|l| !l.trim().is_empty() && !l.starts_with("  ")).collect();
        last_err = meaningful.iter().rev().take(3).rev().map(|l| l.trim().to_string()).collect::<Vec<_>>().join(" / ");
        log::warn!("encoder {enc} failed: {last_err}");
    }
    bail!(t!("导出失败：{last_err}", last_err = last_err))
}

/// 封面: a frame of the exported video (as it was exported, with its text) or a picture filled to the video's
/// size, saved as 「名字_封面.jpg」 next to it and embedded in the MP4 as its cover picture.
fn write_cover(tools: &Tools, c: &crate::core::model::Cover, video: &Path, (w, h): (u32, u32)) -> Result<PathBuf> {
    let stem = video.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "成片".into());
    let jpg = video.with_file_name(format!("{stem}_封面.jpg"));
    let mut cmd = command(&tools.ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
    match c {
        crate::core::model::Cover::Frame(t) => {
            cmd.args(["-ss", &format!("{:.3}", t.max(0.))]).arg("-i").arg(video).args(["-frames:v", "1", "-q:v", "2"]);
        }
        crate::core::model::Cover::Image(img) => {
            cmd.arg("-i").arg(img).args(["-frames:v", "1", "-q:v", "2", "-vf", &format!("scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}")]);
        }
    }
    let o = cmd.arg(&jpg).stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    if !o.status.success() || !jpg.is_file() {
        bail!("封面图做不出来：{}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or(""));
    }
    // embed it: same streams, plus the picture as the file's cover
    let tmp = video.with_extension("cover.mp4");
    let o = command(&tools.ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(video)
        .arg("-i")
        .arg(&jpg)
        .args(["-map", "0", "-map", "1", "-c", "copy", "-disposition:v:1", "attached_pic", "-movflags", "+faststart"])
        .arg(&tmp)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()?;
    if o.status.success() && tmp.is_file() {
        std::fs::rename(&tmp, video)?;
    } else {
        std::fs::remove_file(&tmp).ok();
        log::warn!("cover not embedded: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or(""));
    }
    Ok(jpg)
}

/// A file name that does not overwrite an earlier export: name.mp4, name (2).mp4, …
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let clean: String = stem.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let first = dir.join(format!("{clean}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..).map(|n| dir.join(format!("{clean} ({n}).{ext}"))).find(|p| !p.exists()).unwrap()
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::media::{analyze, new_asset, probe};
    use crate::core::model::*;

    fn make_project(dir: &Path, tools: &Tools) -> Project {
        // a 6 s landscape clip with sound, and a still image
        let v = dir.join("营地 A.mp4");
        let mut c = command(&tools.ffmpeg);
        c.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=640x360:d=6:r=30", "-f", "lavfi", "-i", "sine=f=440:d=6", "-c:v", "mpeg4", "-q:v", "4", "-c:a", "aac", "-shortest"]).arg(&v);
        assert!(c.status().unwrap().success());
        let img = dir.join("logo.png");
        let mut c = command(&tools.ffmpeg);
        c.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=orange:s=400x300", "-frames:v", "1", "-update", "1"]).arg(&img);
        assert!(c.status().unwrap().success());
        let a = analyze(tools, new_asset(&v).unwrap(), &dir.join("c1"), &|_| {}).unwrap();
        let b = analyze(tools, new_asset(&img).unwrap(), &dir.join("c2"), &|_| {}).unwrap();
        let mut p: Project = serde_json::from_str(r#"{"version":1,"id":"p","name":"测试","created":"2026-11-27T00:00:00+08:00","modified":"2026-11-27T00:00:00+08:00"}"#).unwrap();
        p.timeline.clips = vec![
            Clip { id: "c1".into(), asset_id: a.id.clone(), src_in: 1.0, src_out: 3.5, locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None },
            Clip { id: "c2".into(), asset_id: b.id.clone(), src_in: 0.0, src_out: 1.5, locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None },
            Clip { id: "c3".into(), asset_id: a.id.clone(), src_in: 4.0, src_out: 5.0, locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None },
        ];
        p.timeline.voice = vec![VoiceLine { id: "v".into(), start: 0.2, text: "周末上山，咖啡也不将就：100%".into(), duration: 1.8, audio: None, by_ai: false }];
        p.assets = vec![a, b];
        p
    }

    #[test]
    fn cut_clip_is_exact() {
        let Ok(tools) = Tools::locate() else { return };
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src.mp4");
        let st = std::process::Command::new(&tools.ffmpeg)
            .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=25:duration=6", "-f", "lavfi", "-i", "sine=d=6", "-shortest", "-c:v", "mpeg4", "-c:a", "aac"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(st.success());
        let out = d.path().join("片段").join("cut.mp4");
        cut_clip(&tools, &src, 2.0, 3.5, 320, true, &out).unwrap();
        let info = crate::core::media::probe(&tools, &out).unwrap();
        assert!((info.duration - 1.5).abs() < 0.15, "{}", info.duration);
        assert!(info.has_audio);
    }

    #[test]
    fn atempo_factors_multiply_to_the_speed() {
        for sp in [0.25, 0.5, 0.75, 1.0, 1.5, 3.0, 4.0] {
            let f = atempo(sp);
            assert!(f.iter().all(|x| (0.5..=2.0).contains(x)), "{sp}: {f:?}");
            assert!((f.iter().product::<f64>() - sp).abs() < 1e-9, "{sp}: {f:?}");
        }
        assert!(atempo(1.0).is_empty());
    }

    /// Text items are drawn where and when they say: the frame differs from one without them at the text's
    /// place while it shows, and nowhere else.
    #[test]
    fn texts_are_drawn_over_the_picture() {
        let Ok(tools) = Tools::locate() else { return };
        if subtitle_font().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut p = make_project(dir.path(), &tools);
        p.timeline.voice.clear();
        let opts = |out: PathBuf| ExportOptions { out, resolution: Resolution::P720, fps: 30, burn_subtitles: false, write_srt: false, loudnorm: false };
        let plain = export(&tools, &p, &opts(dir.path().join("plain.mp4")), &dir.path().join("w0"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
        // a title far wider than the frame is broken into two lines and shrunk, not cut off
        let (lines, size) = fit_text("周末上山，咖啡也不将就的便携手冲套装", 720. * 0.9, 1280. * 0.06);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| text_units(l) * size <= 720. * 0.9 + 1e-6), "{lines:?} at {size}");
        let mut price = TextItem::new(TextStyle::Price, 0.5, "到手价 ¥99 100%");
        price.y = 0.62;
        p.timeline.texts = vec![price, TextItem::new(TextStyle::Title, 3.0, "周末上山")];
        let with = export(&tools, &p, &opts(dir.path().join("text.mp4")), &dir.path().join("w1"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
        let gray = |f: &Path, at: &str| {
            command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-ss", at, "-i"]).arg(f).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"]).output().unwrap().stdout
        };
        let (a, b) = (gray(&with.path, "1.0"), gray(&plain.path, "1.0"));
        let rows = |y0: usize, y1: usize| (720 * y0..720 * y1).filter(|&i| (a[i] as i32 - b[i] as i32).abs() > 40).count();
        assert!(rows(740, 850) > 3000, "price tag drawn around y = 0.62: {}", rows(740, 850));
        assert!(rows(0, 400) < 300, "title not shown yet at 1 s: {}", rows(0, 400));
    }

    /// 叠化 / 推移 borrow footage past the cut and 闪白 / 黑场 fade through a colour, all without changing
    /// the timeline's length; overlaps shrink to the footage there is.
    #[test]
    fn transitions_keep_the_length() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let mut p = make_project(dir.path(), &tools);
        p.timeline.voice.clear();
        // clips: video 1.0–3.5, image 1.5 s, video 4.0–5.0 (6 s source)
        p.timeline.clips[1].transition = Some(Transition { kind: TransitionKind::Dissolve, dur: 0.8 });
        p.timeline.clips[2].transition = Some(Transition { kind: TransitionKind::FlashWhite, dur: 0.4 });
        let ov = overlaps(&p);
        assert!((ov[1] - 0.8).abs() < 1e-9, "{ov:?}");
        assert_eq!(ov[2], 0., "a flash does not overlap");
        // a slide into the last clip, which has 4 s of footage before it but the image before it is short
        p.timeline.clips[2].transition = Some(Transition { kind: TransitionKind::Slide, dur: 1.5 });
        let ov = overlaps(&p);
        assert!((ov[2] - 0.8).abs() < 1e-9, "limited to 80% of the 1 s clip: {ov:?}");
        let total = p.timeline.duration();
        for (k, kind) in [(0, TransitionKind::Slide), (1, TransitionKind::FadeBlack)] {
            p.timeline.clips[2].transition = Some(Transition { kind, dur: 0.6 });
            let out = dir.path().join(format!("t{k}.mp4"));
            let opts = ExportOptions { out: out.clone(), resolution: Resolution::P720, fps: 30, burn_subtitles: false, write_srt: false, loudnorm: false };
            let r = export(&tools, &p, &opts, &dir.path().join(format!("w{k}")), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
            let info = probe(&tools, &r.path).unwrap();
            assert!((info.duration - total).abs() < 0.2, "{kind:?}: {} vs {total}", info.duration);
        }
    }

    /// Speed, framing, motion, colour and sound settings export at the timeline's length; a whole-picture
    /// clip keeps the sides that a filled one cuts off; a muted clip is silent.
    #[test]
    fn clip_settings_reach_the_export() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let mut p = make_project(dir.path(), &tools);
        p.timeline.voice.clear();
        let c0 = &mut p.timeline.clips[0];
        c0.look = ClipLook { fit: Fit::Fit, speed: 2., motion: Motion::PushIn, filter: Filter::Warm, volume: 0.5, fade_in: 0.3, fade_out: 0.3, ..Default::default() };
        let c2 = &mut p.timeline.clips[2];
        c2.look = ClipLook { zoom: 1.5, pan_x: -1., speed: 0.5, volume: 0., motion: Motion::PanRight, brightness: 0.4, ..Default::default() };
        let total = p.timeline.duration();
        assert!((total - (1.25 + 1.5 + 2.0)).abs() < 1e-9, "{total}");
        let out = dir.path().join("looks.mp4");
        let opts = ExportOptions { out: out.clone(), resolution: Resolution::P720, fps: 30, burn_subtitles: false, write_srt: false, loudnorm: false };
        let r = export(&tools, &p, &opts, &dir.path().join("work"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
        let info = probe(&tools, &r.path).unwrap();
        assert_eq!((info.width, info.height), (720, 1280));
        assert!((info.duration - total).abs() < 0.25, "duration {} vs {total}", info.duration);
        // the whole-picture clip shows blurred background above and below the 16:9 picture
        let frame = command(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-ss", "0.6", "-i"])
            .arg(&r.path)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"])
            .output()
            .unwrap()
            .stdout;
        assert_eq!(frame.len(), 720 * 1280);
        // the muted slow clip at the end is silent
        let vol = command(&tools.ffmpeg)
            .args(["-hide_banner", "-ss", &format!("{:.2}", total - 1.5), "-i"])
            .arg(&r.path)
            .args(["-vn", "-af", "volumedetect", "-f", "null", "-"])
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&vol.stderr);
        let max = log.lines().find_map(|l| l.split("max_volume:").nth(1)).and_then(|v| v.trim().trim_end_matches(" dB").parse::<f64>().ok()).unwrap_or(0.);
        assert!(max < -50., "muted clip max volume {max} dB");
    }

    #[test]
    fn reverses_a_range_in_pieces() {
        let Ok(tools) = Tools::locate() else { return };
        let d = tempfile::tempdir().unwrap();
        // 5 s whose frames carry their own time: the reversed copy starts with the last one
        let src = d.path().join("count.mp4");
        let st = command(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=black:s=160x120:r=25:d=5,format=yuv420p", "-f", "lavfi", "-i", "sine=f=300:d=5"])
            .args(["-vf", "geq=lum='if(lt(T,2.5),40,220)':cb=128:cr=128", "-c:v", "mpeg4", "-c:a", "aac", "-shortest"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(st.success());
        let out = d.path().join("rev.mp4");
        let steps = std::cell::Cell::new(0);
        reverse_range(&tools, &src, 0.5, 4.5, 160, true, &out, &|_| steps.set(steps.get() + 1)).unwrap();
        assert!(steps.get() >= 3, "progress per piece");
        let info = crate::core::media::probe(&tools, &out).unwrap();
        assert!((info.duration - 4.0).abs() < 0.25, "length {}", info.duration);
        assert!(info.has_audio);
        // first frame bright (it was the end), last dark
        let luma = |at: f64| {
            let o = command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-ss", &format!("{at}")]).arg("-i").arg(&out).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"]).output().unwrap();
            o.stdout.iter().map(|&b| b as u64).sum::<u64>() / o.stdout.len().max(1) as u64
        };
        let (a, b) = (luma(0.1), luma(3.8));
        assert!(a > 150 && b < 90, "reversed: {a} then {b}");
        // 定格 takes a full-size still
        let still = d.path().join("s.png");
        still_frame(&tools, &src, 1.0, &still).unwrap();
        assert!(still.is_file());
    }

    #[test]
    fn exports_a_real_file_with_fallback_encoders() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let p = make_project(dir.path(), &tools);
        assert!((p.timeline.duration() - 5.0).abs() < 1e-9);
        let out = unique_path(&dir.path().join("导出"), "测试/成片:15s", "mp4");
        assert!(out.file_name().unwrap().to_string_lossy().contains("测试_成片_15s"));
        let opts = ExportOptions { out: out.clone(), resolution: Resolution::P720, fps: 30, burn_subtitles: subtitle_font().is_some(), write_srt: true, loudnorm: true };
        let seen = std::sync::Mutex::new(Vec::new());
        let r = export(&tools, &p, &opts, &dir.path().join("work"), &|f, e| seen.lock().unwrap().push((f, e.to_string())), Arc::new(AtomicBool::new(false))).unwrap();
        let info = probe(&tools, &r.path).unwrap();
        assert_eq!((info.width, info.height), (720, 1280), "9:16 at 720P");
        assert!((info.duration - 5.0).abs() < 0.25, "duration {}", info.duration);
        assert!(info.has_audio);
        assert!(r.size_bytes > 10_000);
        let srt = std::fs::read_to_string(r.srt.unwrap()).unwrap();
        assert!(srt.contains("00:00:00,200 --> 00:00:02,000") && srt.contains("周末上山"), "{srt}");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.last().unwrap().0, 1.0);
        eprintln!("exported with {} after trying {:?}", r.encoder, seen.iter().map(|s| s.1.clone()).collect::<std::collections::BTreeSet<_>>());
        if opts.burn_subtitles {
            // the subtitle really is in the picture: compare with an export without it
            let plain = dir.path().join("plain.mp4");
            let o2 = ExportOptions { out: plain.clone(), burn_subtitles: false, ..opts.clone() };
            export(&tools, &p, &o2, &dir.path().join("work2"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
            let gray = |f: &Path| {
                let out = command(&tools.ffmpeg)
                    .args(["-hide_banner", "-loglevel", "error", "-ss", "1.0", "-i"])
                    .arg(f)
                    .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"])
                    .output()
                    .unwrap();
                out.stdout
            };
            let (a, b) = (gray(&r.path), gray(&plain));
            assert_eq!(a.len(), 720 * 1280);
            let band = 720 * 900..720 * 1050; // around y = 0.74 h
            let changed = band.clone().filter(|&i| (a[i] as i32 - b[i] as i32).abs() > 40).count();
            assert!(changed > 3000, "subtitle pixels changed: {changed}");
            let elsewhere = (0..720 * 300).filter(|&i| (a[i] as i32 - b[i] as i32).abs() > 40).count();
            assert!(elsewhere < 500, "top of the frame unchanged: {elsewhere}");
        }
        // a second export with the same name does not overwrite
        std::fs::write(dir.path().join("导出").join("x.mp4"), b"x").unwrap();
        assert!(unique_path(&dir.path().join("导出"), "x", "mp4").ends_with("x (2).mp4"));
    }

    #[test]
    fn pip_and_sound_tracks_are_in_the_export() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let mut p = make_project(dir.path(), &tools);
        p.timeline.voice.clear();
        p.timeline.texts.clear();
        // a red picture and a beep, as project files
        let red = dir.path().join("red.mp4");
        let beep = dir.path().join("beep.wav");
        assert!(command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=red:s=320x180:r=25:d=3", "-c:v", "mpeg4"]).arg(&red).status().unwrap().success());
        assert!(command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=f=1000:d=2"]).arg(&beep).status().unwrap().success());
        let mut a_red = crate::core::media::new_asset(&red).unwrap();
        a_red.status = crate::core::model::AssetStatus::Ready;
        let mut a_beep = crate::core::media::new_asset(&beep).unwrap();
        a_beep.has_audio = true;
        let (rid, bid) = (a_red.id.clone(), a_beep.id.clone());
        p.assets.push(a_red);
        p.assets.push(a_beep);
        // 画中画: top-right quarter from 1 s to 3 s; a beep on 音频 1 from 0.5 s
        let mut pip = Placed::new(&rid, 1, 1.0, 0., 2.);
        (pip.x, pip.y, pip.scale) = (0.75, 0.25, 0.4);
        p.timeline.overlays.push(pip);
        p.timeline.sounds.push(Placed::new(&bid, 1, 0.5, 0., 1.5));
        let opts = ExportOptions { out: dir.path().join("pip.mp4"), resolution: Resolution::P720, fps: 30, burn_subtitles: false, write_srt: false, loudnorm: false };
        let r = export(&tools, &p, &opts, &dir.path().join("w"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
        let rgb = |at: f64| {
            command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-ss", &format!("{at}")]).arg("-i").arg(&r.path).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap().stdout
        };
        let px = |f: &[u8], x: usize, y: usize| {
            let i = (y * 720 + x) * 3;
            (f[i], f[i + 1], f[i + 2])
        };
        let during = rgb(2.0);
        let (r_, g_, b_) = px(&during, 540, 320);
        assert!(r_ > 180 && g_ < 80 && b_ < 80, "red picture-in-picture at the top right: {:?}", (r_, g_, b_));
        let (r2, g2, b2) = px(&rgb(0.5), 540, 320);
        assert!(!(r2 > 180 && g2 < 80 && b2 < 80), "not there before it starts");
        let (r3, g3, b3) = px(&during, 180, 960);
        assert!(!(r3 > 180 && g3 < 80 && b3 < 80), "only in its corner");
        // a clip moved up from the main track keeps filling the frame: a 16:9 picture over the 9:16 frame at
        // 3.2× the frame's width covers it, top to bottom and side to side
        let mut q = p.clone();
        (q.timeline.overlays[0].x, q.timeline.overlays[0].y, q.timeline.overlays[0].scale) = (0.5, 0.5, 3.2);
        let of = ExportOptions { out: dir.path().join("fill.mp4"), ..opts.clone() };
        let rf = export(&tools, &q, &of, &dir.path().join("wf"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
        let ff = command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-ss", "2.0"]).arg("-i").arg(&rf.path).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap().stdout;
        for (x, y) in [(10, 10), (710, 10), (360, 640), (10, 1270), (710, 1270)] {
            let (r_, g_, b_) = px(&ff, x, y);
            assert!(r_ > 180 && g_ < 80 && b_ < 80, "filled at ({x}, {y}): {:?}", (r_, g_, b_));
        }
        // the beep is in the sound: louder than the clips' own sound around 1 s
        let pcm = |muted: bool| {
            let mut q = p.clone();
            q.timeline.tracks.insert(crate::core::model::audio_key(1), crate::core::model::TrackState { muted, ..Default::default() });
            let o = ExportOptions { out: dir.path().join(format!("s{muted}.mp4")), ..opts.clone() };
            let r = export(&tools, &q, &o, &dir.path().join(format!("ws{muted}")), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
            let raw = command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-ss", "0.8", "-t", "0.5"]).arg("-i").arg(&r.path).args(["-f", "s16le", "-ac", "1", "-ar", "16000", "-"]).output().unwrap().stdout;
            let n = raw.len() / 2;
            (raw.chunks_exact(2).map(|c| (i16::from_le_bytes([c[0], c[1]]) as f64).powi(2)).sum::<f64>() / n.max(1) as f64).sqrt()
        };
        // 封面 from a frame: saved next to the video, which still plays
        let mut q = p.clone();
        q.timeline.cover = Some(crate::core::model::Cover::Frame(2.0));
        let oc = ExportOptions { out: dir.path().join("cover.mp4"), ..opts.clone() };
        let rc = export(&tools, &q, &oc, &dir.path().join("wc"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
        let cover = rc.cover.expect("cover written");
        assert!(cover.file_name().unwrap().to_string_lossy().ends_with("_封面.jpg") && cover.is_file());
        assert!((probe(&tools, &rc.path).unwrap().duration - 5.0).abs() < 0.3, "the video is intact");
        let (on, off) = (pcm(false), pcm(true));
        // RMS of two mixed sounds: on² ≈ off² + beep²; the beep alone is ~2000 here
        let beep = (on * on - off * off).max(0.).sqrt();
        assert!(beep > 1000., "beep audible: {on:.0} with the track, {off:.0} muted (beep ≈ {beep:.0})");
    }

    #[test]
    fn animations_colour_and_fill_are_in_the_export() {
        use crate::core::model::{Anim, BgFill, Fit};
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let mut p = make_project(dir.path(), &tools);
        p.timeline.voice.clear();
        let opts = ExportOptions { out: dir.path().join("a.mp4"), resolution: Resolution::P720, fps: 30, burn_subtitles: false, write_srt: false, loudnorm: false };
        let rgb = |f: &Path, at: f64| command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-ss", &format!("{at}")]).arg("-i").arg(f).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap().stdout;
        let px = |f: &[u8], x: usize, y: usize| {
            let i = (y * 720 + x) * 3;
            (f[i] as i32, f[i + 1] as i32, f[i + 2] as i32)
        };
        // the plain export, to compare with
        let plain = export(&tools, &p, &opts, &dir.path().join("w0"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap().path;
        // clip 1: fades in, slides out to the left, shown whole on white, with 色温 / 锐化 / 暗角; a 画中画 that fades
        // and slides; clip 3 through an inverting LUT
        let cube = dir.path().join("invert.cube");
        std::fs::write(&cube, "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n").unwrap();
        {
            let l = &mut p.timeline.clips[0].look;
            (l.anim_in, l.anim_out, l.anim_len) = (Anim::Fade, Anim::Left, 0.5);
            (l.fit, l.bg) = (Fit::Fit, BgFill::White);
            (l.temp, l.sharpen, l.vignette) = (0.6, 0.5, 0.4);
        }
        p.timeline.clips[2].look.lut = Some(cube.clone());
        let aid = p.assets[0].id.clone();
        let mut pip = Placed::new(&aid, 1, 0.5, 2., 3.5);
        (pip.look.anim_in, pip.look.anim_out) = (Anim::Fade, Anim::Right);
        p.timeline.overlays.push(pip);
        let o2 = ExportOptions { out: dir.path().join("b.mp4"), ..opts.clone() };
        let r = export(&tools, &p, &o2, &dir.path().join("w1"), &|_, _| {}, Arc::new(AtomicBool::new(false))).expect("every filter is in this FFmpeg");
        assert!((probe(&tools, &r.path).unwrap().duration - 5.0).abs() < 0.3);
        // fades in from black
        let first = rgb(&r.path, 0.0);
        let (a, b, c) = px(&first, 360, 640);
        assert!(a + b + c < 120, "starts dark: {:?}", (a, b, c));
        // a light fill above and below the landscape picture (white, warmed and darkened a little by 色温 / 暗角,
        // which act on the whole frame), where the plain export shows the picture itself
        let mid = rgb(&r.path, 1.2);
        let (a, b, c) = px(&mid, 360, 200);
        assert!(a + b + c > 480, "light fill: {:?}", (a, b, c));
        let (pa, pb, pc) = px(&rgb(&plain, 1.2), 360, 200);
        assert!(((a - pa).abs() + (b - pb).abs() + (c - pc).abs()) > 60, "differs from the filled-frame picture");
        // clip 3 (from 4.0 s) through the inverting LUT: colours flipped against the plain export
        let (inv, pl) = (rgb(&r.path, 4.5), rgb(&plain, 4.5));
        let diff: i64 = (0..720 * 1280 * 3).step_by(997).map(|i| (inv[i] as i64 + pl[i] as i64 - 255).abs()).sum::<i64>() / (720 * 1280 * 3 / 997) as i64;
        assert!(diff < 70, "inverted: mean |inv + plain − 255| = {diff}");
    }

    #[test]
    fn srt_files_are_read() {
        let cues = parse_srt("\u{feff}1\r\n00:00:01,500 --> 00:00:03,000\r\n第一句\r\n\r\n2\r\n00:01:02,250 --> 00:01:04,000 X1:0\r\n第二句\r\n两行\r\n\r\nbad\r\n");
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0], (1.5, 3.0, "第一句".to_string()));
        assert!((cues[1].0 - 62.25).abs() < 1e-9 && cues[1].2 == "第二句\n两行");
    }

    #[test]
    fn styled_text_typewriter_and_captions() {
        use crate::core::model::{Caption, TextAnim, TextFont};
        let Ok(tools) = Tools::locate() else { return };
        if subtitle_font().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut p = make_project(dir.path(), &tools);
        p.timeline.voice.clear();
        let mut x = TextItem::new(TextStyle::Title, 0.5, "周末上山咖啡也不将就");
        (x.font, x.stroke, x.plate, x.shadow, x.anim_in, x.anim_out, x.anim_len) = (TextFont::Kai, Some((0xe5322d, 0.12)), Some(Some(0x000000)), true, TextAnim::Type, TextAnim::Up, 1.0);
        x.duration = 3.;
        p.timeline.texts = vec![x];
        p.timeline.captions = vec![Caption { id: "c".into(), start: 3.6, end: 4.6, text: "水温九十二度".into() }];
        let right = crate::core::timeline::split_item(&mut p.timeline, crate::core::timeline::SplitTarget::Caption(0), 4.).unwrap();
        p.timeline.captions[right].text = "开始冲泡".into();
        let opts = ExportOptions { out: dir.path().join("t.mp4"), resolution: Resolution::P720, fps: 30, burn_subtitles: true, write_srt: true, loudnorm: false };
        let r = export(&tools, &p, &opts, &dir.path().join("w"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
        let srt = std::fs::read_to_string(r.srt.unwrap()).unwrap();
        assert_eq!(parse_srt(&srt), vec![(3.6, 4., "水温九十二度".into()), (4., 4.6, "开始冲泡".into())]);
        // the typewriter has drawn fewer letters early on than at the end of its entrance
        let gray = |at: f64| command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-ss", &format!("{at}")]).arg("-i").arg(&r.path).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"]).output().unwrap().stdout;
        let band = |f: &[u8]| (720 * 180..720 * 340).filter(|&i| f[i] < 20).count();
        let (early, later) = (band(&gray(0.62)), band(&gray(1.8)));
        assert!(later > early + 500, "more of the plate later: {early} → {later}");
    }

    #[test]
    fn only_the_right_title_and_caption_are_visible_on_the_cut_frame() {
        use crate::core::timeline::{split_item, SplitTarget};
        let Ok(tools) = Tools::locate() else { return };
        if subtitle_font().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut p = make_project(dir.path(), &tools);
        p.timeline.clips = vec![p.timeline.clips[1].clone()]; // static background
        p.timeline.voice.clear();
        p.timeline.texts.push(TextItem::new(TextStyle::Price, 0., "原价"));
        p.timeline.captions.push(Caption { id: "s".into(), start: 0., end: 1.5, text: "第一句字幕".into() });
        split_item(&mut p.timeline, SplitTarget::Text(0), 1.).unwrap();
        split_item(&mut p.timeline, SplitTarget::Caption(0), 1.).unwrap();
        p.timeline.texts[1].x = 0.8;
        p.timeline.texts[1].text = "折扣".into();
        p.timeline.captions[1].text = "买".into();

        let frames = |p: &Project| {
            let opts = GraphOpts { w: 192, h: 128, fps: 10, video: true, audio: false, subtitles: true, loudnorm: false, music_offset: 0., ai_label: false };
            let g = build_graph(p, &opts, dir.path()).unwrap();
            let output = command(&tools.ffmpeg).args(["-loglevel", "error"]).args(g.inputs)
                .args(["-filter_complex", &g.graph, "-map", &g.video_out.unwrap(), "-ss", "0.9", "-frames:v", "2", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
                .output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(output.stdout.len(), 2 * 192 * 128 * 3);
            output.stdout
        };
        let both = frames(&p);
        p.timeline.texts.remove(0);
        p.timeline.captions.remove(0);
        let right_only = frames(&p);
        let one_frame = 192 * 128 * 3;
        assert!(both[..one_frame] != right_only[..one_frame], "the left text is visible before the cut");
        assert!(both[one_frame..] == right_only[one_frame..], "the left text must be gone on the cut frame");
        assert!(right_only[..one_frame] != right_only[one_frame..], "the right text is visible at the cut");
    }

    #[test]
    fn ai_shots_carry_a_visible_mark() {
        let Ok(tools) = Tools::locate() else { return };
        if subtitle_font().is_none() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut p = make_project(dir.path(), &tools);
        p.timeline.voice.clear();
        let opts = ExportOptions { out: dir.path().join("plain.mp4"), resolution: Resolution::P720, fps: 30, burn_subtitles: false, write_srt: false, loudnorm: false };
        export(&tools, &p, &opts, &dir.path().join("w1"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
        p.timeline.clips[0].ai = true; // 0 – 2.5 s
        let o2 = ExportOptions { out: dir.path().join("ai.mp4"), ..opts.clone() };
        export(&tools, &p, &o2, &dir.path().join("w2"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap();
        let gray = |f: &Path, at: &str| {
            command(&tools.ffmpeg).args(["-hide_banner", "-loglevel", "error", "-ss", at, "-i"]).arg(f).args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"]).output().unwrap().stdout
        };
        // top-right corner: rows 20–90, columns 480–700 of 720×1280
        let corner = |a: &[u8], b: &[u8]| (20..90).flat_map(|y| (480..700).map(move |x| y * 720 + x)).filter(|&i| (a[i] as i32 - b[i] as i32).abs() > 40).count();
        let (a, b) = (gray(&dir.path().join("ai.mp4"), "1.0"), gray(&dir.path().join("plain.mp4"), "1.0"));
        assert!(corner(&a, &b) > 300, "mark drawn during the AI shot: {}", corner(&a, &b));
        let (a, b) = (gray(&dir.path().join("ai.mp4"), "3.5"), gray(&dir.path().join("plain.mp4"), "3.5"));
        assert!(corner(&a, &b) < 50, "no mark on other shots: {}", corner(&a, &b));
    }

    #[test]
    fn subtitles_fit_the_frame() {
        let (l, s) = fit_subtitle("三分钟现冲", 972., 65.);
        assert_eq!((l.len(), s), (1, 65.));
        let (l, s) = fit_subtitle("RIDGE 随行套装，磨豆冲煮一包带走。", 972., 65.);
        assert_eq!(l, vec!["RIDGE 随行套装，".to_string(), "磨豆冲煮一包带走。".to_string()]);
        assert!(l.iter().all(|x| text_units(x) * s <= 972.));
        let long = "这是一句非常非常非常非常非常非常非常非常非常非常非常非常长而且没有任何标点符号的旁白文字";
        let (l, s) = fit_subtitle(long, 972., 65.);
        assert_eq!(l.len(), 2);
        assert!(s < 65. && l.iter().all(|x| text_units(x) * s <= 972. + 1.));
    }

    #[test]
    fn cancel_stops_the_export() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let p = make_project(dir.path(), &tools);
        let cancel = Arc::new(AtomicBool::new(true));
        let opts = ExportOptions { out: dir.path().join("o.mp4"), resolution: Resolution::P720, fps: 30, burn_subtitles: false, write_srt: false, loudnorm: false };
        let e = export(&tools, &p, &opts, &dir.path().join("w"), &|_, _| {}, cancel).unwrap_err();
        assert!(e.to_string().contains("取消"));
        assert!(!dir.path().join("o.mp4").exists());
    }

    #[test]
    fn empty_timeline_and_missing_files_are_reported() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let mut p = make_project(dir.path(), &tools);
        let opts = ExportOptions { out: dir.path().join("o.mp4"), resolution: Resolution::P720, fps: 30, burn_subtitles: false, write_srt: false, loudnorm: false };
        let mut empty = p.clone();
        empty.timeline.clips.clear();
        assert!(export(&tools, &empty, &opts, &dir.path().join("w"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap_err().to_string().contains("时间线是空的"));
        p.assets[0].path = dir.path().join("gone.mp4");
        assert!(export(&tools, &p, &opts, &dir.path().join("w"), &|_, _| {}, Arc::new(AtomicBool::new(false))).unwrap_err().to_string().contains("找不到素材文件"));
    }
}
