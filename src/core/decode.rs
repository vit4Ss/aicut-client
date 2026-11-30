//! Frames decoded in-process with the linked FFmpeg libraries (libavformat / libavcodec / libswscale): the
//! editor asks for the picture at a source time while the playhead is dragged, without starting ffmpeg.exe.
//! A decoder stays open per file, so stepping forward continues decoding instead of seeking again.
//! Rotation set by phones (display matrix) is applied, like the ffmpeg command line does.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Once;

use anyhow::{anyhow, bail, Context as _, Result};
use ffmpeg_next as ff;

/// A decoded picture: tightly packed BGRA rows.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    /// Source time of this frame in seconds.
    #[allow(dead_code)]
    pub time: f64,
}

fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if let Err(e) = ff::init() {
            log::warn!("ffmpeg init: {e}");
        }
        ff::util::log::set_level(ff::util::log::Level::Error);
    });
}

/// Clockwise rotation (0, 90, 180, 270) the player must apply, from the stream's display matrix.
fn rotation(stream: &ff::format::stream::Stream) -> u32 {
    // SAFETY: reading the codec parameters' side data of a stream that lives as long as `stream`.
    let theta = unsafe {
        let par = (*stream.as_ptr()).codecpar;
        if par.is_null() {
            return 0;
        }
        let sd = ff::ffi::av_packet_side_data_get((*par).coded_side_data, (*par).nb_coded_side_data, ff::ffi::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX);
        if sd.is_null() || (*sd).size < 36 {
            return 0;
        }
        -ff::ffi::av_display_rotation_get((*sd).data as *const i32)
    };
    if theta.is_nan() {
        return 0;
    }
    let r = ((theta.round() as i64 % 360 + 360) % 360) as u32;
    // snap to quarter turns
    ((r + 45) / 90 % 4) * 90
}

/// One open file.
pub struct Decoder {
    path: PathBuf,
    input: ff::format::context::Input,
    stream: usize,
    time_base: f64,
    decoder: ff::decoder::Video,
    rotation: u32,
    scaler: Option<(ff::software::scaling::Context, (u32, u32, ff::format::Pixel), (u32, u32))>,
    /// The frame last handed out, and one decoded past it: decoding continues from here when the next request
    /// is a little later.
    held: Option<(ff::frame::Video, f64)>,
    ahead: Option<(ff::frame::Video, f64)>,
    /// Frame duration (for "close enough").
    step: f64,
    eof: bool,
}

// SAFETY: FFmpeg's demuxer, decoder and scaler contexts may move between threads as long as one thread uses
// them at a time; a Decoder is only used through `&mut` (the editor keeps its Pool behind a Mutex).
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn open(path: &Path) -> Result<Self> {
        init();
        let input = ff::format::input(path).with_context(|| t!("打不开 {path}", path = path.display()))?;
        let st = input.streams().best(ff::media::Type::Video).ok_or_else(|| anyhow!(t!("{path} 里没有画面", path = path.display())))?;
        let stream = st.index();
        let tb = st.time_base();
        let time_base = if tb.denominator() != 0 { tb.numerator() as f64 / tb.denominator() as f64 } else { 1. / 90_000. };
        let rate = st.avg_frame_rate();
        let step = if rate.numerator() > 0 && rate.denominator() > 0 { rate.denominator() as f64 / rate.numerator() as f64 } else { 1. / 30. };
        let rotation = rotation(&st);
        let mut ctx = ff::codec::context::Context::from_parameters(st.parameters())?;
        // a few threads, not one per core: a still is one frame, and each frame thread makes the decoder run
        // that many frames past it — with 16 that was every core busy on each seek, stop and cut
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
        ctx.set_threading(ff::codec::threading::Config { kind: ff::codec::threading::Type::Frame, count: threads });
        let decoder = ctx.decoder().video()?;
        Ok(Self { path: path.to_path_buf(), input, stream, time_base, decoder, rotation, scaler: None, held: None, ahead: None, step, eof: false })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The frame nearest source time `t`, its long side scaled to at most `long_side` pixels, rotated upright.
    pub fn frame_at(&mut self, t: f64, long_side: u32) -> Result<Frame> {
        let t = t.max(0.);
        let half = self.step * 0.5;
        // keep decoding forward when the new time is just ahead; otherwise seek to the keyframe before it
        let forward = self.held.as_ref().is_some_and(|h| t >= h.1 - half && t <= h.1 + 2.0);
        let mut best: Option<(ff::frame::Video, f64)> = None;
        let mut done = false;
        if forward {
            best = self.held.take();
            if let Some((af, at)) = self.ahead.take() {
                if at > t + half {
                    // the frame on screen is still the right one
                    self.ahead = Some((af, at));
                    done = true;
                } else {
                    done = at + half >= t;
                    best = Some((af, at));
                }
            }
        } else {
            self.held = None;
            self.ahead = None;
            let ts = (t * 1_000_000.) as i64;
            if self.input.seek(ts, ..ts).is_err() {
                self.input.seek(0, ..0).ok();
            }
            self.decoder.flush();
            self.eof = false;
        }
        let mut frame = ff::frame::Video::empty();
        while !done {
            // what the decoder has ready, in order
            while self.decoder.receive_frame(&mut frame).is_ok() {
                let ft = frame.timestamp().or(frame.pts()).unwrap_or(0) as f64 * self.time_base;
                if ft > t + half && best.is_some() {
                    self.ahead = Some((frame.clone(), ft));
                    done = true;
                    break;
                }
                best = Some((frame.clone(), ft));
                if ft + half >= t {
                    done = true;
                    break;
                }
            }
            if done {
                break;
            }
            if self.eof {
                break; // nothing more: the last frame it is
            }
            // feed the next packet of our stream, or tell the decoder the file ended
            let mut fed = false;
            for (s, packet) in self.input.packets() {
                if s.index() == self.stream {
                    self.decoder.send_packet(&packet).ok();
                    fed = true;
                    break;
                }
            }
            if !fed {
                self.decoder.send_eof().ok();
                self.eof = true;
            }
        }
        let Some((f, ft)) = best else { bail!(t!("{path} 在 {t} 秒取不到画面", path = self.path.display(), t = format!("{t:.2}"))) };
        let out = self.convert(&f, ft, long_side);
        self.held = Some((f, ft));
        out
    }

    fn convert(&mut self, f: &ff::frame::Video, time: f64, long_side: u32) -> Result<Frame> {
        let (sw, sh, fmt) = (f.width(), f.height(), f.format());
        if sw == 0 || sh == 0 {
            bail!(t!("空画面"));
        }
        // scale before rotating: the long side is the same either way
        let k = (long_side as f64 / sw.max(sh) as f64).min(1.);
        let even = |v: f64| ((v / 2.).round() as u32 * 2).max(2);
        let (dw, dh) = (even(sw as f64 * k), even(sh as f64 * k));
        let fresh = !matches!(&self.scaler, Some((_, src, dst)) if *src == (sw, sh, fmt) && *dst == (dw, dh));
        if fresh {
            let ctx = ff::software::scaling::Context::get(fmt, sw, sh, ff::format::Pixel::BGRA, dw, dh, ff::software::scaling::Flags::BILINEAR)?;
            self.scaler = Some((ctx, (sw, sh, fmt), (dw, dh)));
        }
        let (scaler, _, _) = self.scaler.as_mut().unwrap();
        let mut out = ff::frame::Video::empty();
        scaler.run(f, &mut out)?;
        let stride = out.stride(0);
        let data = out.data(0);
        let mut bgra = Vec::with_capacity((dw * dh * 4) as usize);
        for y in 0..dh as usize {
            bgra.extend_from_slice(&data[y * stride..y * stride + dw as usize * 4]);
        }
        let (bgra, width, height) = rotate(bgra, dw, dh, self.rotation);
        Ok(Frame { width, height, bgra, time })
    }
}

/// Turn a packed BGRA picture clockwise by 90 / 180 / 270 degrees.
/// A .cube LUT: its size and the RGB values, red changing fastest.
pub struct Lut {
    n: usize,
    rgb: Vec<[f32; 3]>,
}

/// Read a .cube file (3D LUTs; DOMAIN lines other than 0–1 are not supported).
pub fn read_cube(text: &str) -> Option<Lut> {
    let mut n = 0;
    let mut rgb = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(v) = l.strip_prefix("LUT_3D_SIZE") {
            n = v.trim().parse().ok()?;
            continue;
        }
        if l.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            continue; // TITLE, DOMAIN_MIN …
        }
        let v: Vec<f32> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if v.len() == 3 {
            rgb.push([v[0], v[1], v[2]]);
        }
    }
    (n >= 2 && rgb.len() == n * n * n).then_some(Lut { n, rgb })
}

fn lut_for(path: &std::path::Path) -> Option<std::sync::Arc<Lut>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, Option<Arc<Lut>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok()?.get(path) {
        return hit.clone();
    }
    let lut = std::fs::read_to_string(path).ok().and_then(|t| read_cube(&t)).map(Arc::new);
    cache.lock().ok()?.insert(path.to_path_buf(), lut.clone());
    lut
}

impl Lut {
    /// Trilinear look-up of an RGB colour in 0–1.
    fn apply(&self, r: f32, g: f32, b: f32) -> [f32; 3] {
        let m = (self.n - 1) as f32;
        let (fr, fg, fb) = (r.clamp(0., 1.) * m, g.clamp(0., 1.) * m, b.clamp(0., 1.) * m);
        let (r0, g0, b0) = (fr.floor() as usize, fg.floor() as usize, fb.floor() as usize);
        let (r1, g1, b1) = ((r0 + 1).min(self.n - 1), (g0 + 1).min(self.n - 1), (b0 + 1).min(self.n - 1));
        let (dr, dg, db) = (fr - r0 as f32, fg - g0 as f32, fb - b0 as f32);
        let at = |r: usize, g: usize, b: usize| self.rgb[r + g * self.n + b * self.n * self.n];
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
        let c00 = mix(at(r0, g0, b0), at(r1, g0, b0), dr);
        let c10 = mix(at(r0, g1, b0), at(r1, g1, b0), dr);
        let c01 = mix(at(r0, g0, b1), at(r1, g0, b1), dr);
        let c11 = mix(at(r0, g1, b1), at(r1, g1, b1), dr);
        mix(mix(c00, c10, dg), mix(c01, c11, dg), db)
    }
}

/// 色温, 暗角 and the LUT of a clip on a BGRA picture, close enough for the paused player (锐化 is left to
/// playback and the export).
pub fn apply_extras(bgra: &mut [u8], w: u32, h: u32, look: &crate::core::model::ClipLook) {
    let lut = look.lut.as_deref().and_then(lut_for);
    let temp = look.temp.clamp(-1., 1.) as f32;
    let vig = look.vignette.clamp(0., 1.) as f32;
    if lut.is_none() && temp.abs() < 0.01 && vig < 0.01 {
        return;
    }
    let (rg, bg) = (1. + 0.12 * temp, 1. - 0.12 * temp);
    let (cx, cy) = (w as f32 / 2., h as f32 / 2.);
    let rmax = (cx * cx + cy * cy).sqrt().max(1.);
    for (i, px) in bgra.chunks_exact_mut(4).enumerate() {
        let (mut r, mut g, mut b) = (px[2] as f32 / 255., px[1] as f32 / 255., px[0] as f32 / 255.);
        if let Some(l) = &lut {
            [r, g, b] = l.apply(r, g, b);
        }
        r *= rg;
        b *= bg;
        if vig > 0.01 {
            let (x, y) = ((i as u32 % w) as f32 - cx, (i as u32 / w) as f32 - cy);
            let d = (x * x + y * y).sqrt() / rmax;
            let k = 1. - vig * 0.7 * (d * d);
            (r, g, b) = (r * k, g * k, b * k);
        }
        px[2] = (r * 255.).clamp(0., 255.) as u8;
        px[1] = (g * 255.).clamp(0., 255.) as u8;
        px[0] = (b * 255.).clamp(0., 255.) as u8;
    }
}

/// 镜像, 旋转 and 裁剪 of a clip on a BGRA picture, in the export's order (render::geometry): mirror, turn,
/// crop what is shown.
pub fn geometry(bgra: Vec<u8>, w: u32, h: u32, look: &crate::core::model::ClipLook) -> (Vec<u8>, u32, u32) {
    let (mut px, mut w, mut h) = (bgra, w, h);
    if look.flip {
        px = mirror(&px, w, h);
    }
    if look.turns % 4 != 0 {
        (px, w, h) = rotate(px, w, h, (look.turns % 4) as u32 * 90);
    }
    if let Some([x, y, cw, ch]) = look.crop_rect() {
        let (x0, y0) = ((x * w as f64).round() as u32, (y * h as f64).round() as u32);
        let nw = ((cw * w as f64).round() as u32).clamp(1, w - x0.min(w - 1));
        let nh = ((ch * h as f64).round() as u32).clamp(1, h - y0.min(h - 1));
        let mut out = Vec::with_capacity((nw * nh * 4) as usize);
        for row in y0..y0 + nh {
            let start = ((row * w + x0) * 4) as usize;
            out.extend_from_slice(&px[start..start + (nw * 4) as usize]);
        }
        (px, w, h) = (out, nw, nh);
    }
    (px, w, h)
}

fn mirror(src: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let mut out = Vec::with_capacity(src.len());
    for y in 0..h {
        for x in (0..w).rev() {
            out.extend_from_slice(&src[(y * w + x) * 4..(y * w + x) * 4 + 4]);
        }
    }
    out
}

fn rotate(src: Vec<u8>, w: u32, h: u32, deg: u32) -> (Vec<u8>, u32, u32) {
    let (w, h) = (w as usize, h as usize);
    let px = |x: usize, y: usize| &src[(y * w + x) * 4..(y * w + x) * 4 + 4];
    match deg {
        90 => {
            // new (x, y) = old (y, h - 1 - x); new size h × w
            let mut out = Vec::with_capacity(src.len());
            for y in 0..w {
                for x in 0..h {
                    out.extend_from_slice(px(y, h - 1 - x));
                }
            }
            (out, h as u32, w as u32)
        }
        180 => {
            let mut out = Vec::with_capacity(src.len());
            for y in (0..h).rev() {
                for x in (0..w).rev() {
                    out.extend_from_slice(px(x, y));
                }
            }
            (out, w as u32, h as u32)
        }
        270 => {
            let mut out = Vec::with_capacity(src.len());
            for y in 0..w {
                for x in 0..h {
                    out.extend_from_slice(px(w - 1 - y, x));
                }
            }
            (out, h as u32, w as u32)
        }
        _ => (src, w as u32, h as u32),
    }
}

/// The export's colour settings applied to a BGRA picture, closely enough for the still preview: eq's
/// brightness / contrast on luma and saturation on colour, then the red / blue gains.
pub fn apply_colour(bgra: &mut [u8], eq: Option<(f64, f64, f64)>, tint: Option<(f64, f64)>) {
    if eq.is_none() && tint.is_none() {
        return;
    }
    let (b, c, s) = eq.unwrap_or((0., 1., 1.));
    let (rr, bb) = tint.unwrap_or((1., 1.));
    let (b, c, s, rr, bb) = (b as f32, c as f32, s as f32, rr as f32, bb as f32);
    for px in bgra.chunks_exact_mut(4) {
        let (bl, g, r) = (px[0] as f32, px[1] as f32, px[2] as f32);
        let y = 0.299 * r + 0.587 * g + 0.114 * bl;
        let y2 = ((y / 255. - 0.5) * c + 0.5 + b) * 255.;
        let f = |v: f32, gain: f32| ((y2 + (v - y) * s) * gain).clamp(0., 255.) as u8;
        px[2] = f(r, rr);
        px[1] = f(g, 1.);
        px[0] = f(bl, bb);
    }
}

/// A few open decoders, most recently used first (the clips around the playhead).
pub struct Pool {
    open: VecDeque<Decoder>,
    cap: usize,
}

impl Default for Pool {
    fn default() -> Self {
        Self { open: VecDeque::new(), cap: 4 }
    }
}

impl Pool {
    pub fn frame_at(&mut self, path: &Path, t: f64, long_side: u32) -> Result<Frame> {
        let t0 = std::time::Instant::now();
        let (mut d, opened) = match self.open.iter().position(|d| d.path() == path) {
            Some(i) => (self.open.remove(i).unwrap(), ""),
            None => (Decoder::open(path)?, ", opened"),
        };
        let r = d.frame_at(t, long_side);
        crate::perf::took(format_args!("still {} at {t:.2}s ({long_side}px{opened})", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()), t0);
        self.open.push_front(d);
        self.open.truncate(self.cap);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::media::{command, Tools};

    #[test]
    fn cube_luts_invert_and_interpolate() {
        let lut = read_cube("TITLE \"x\"\nLUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n").unwrap();
        let c = lut.apply(0.2, 0.5, 1.0);
        assert!((c[0] - 0.8).abs() < 1e-5 && (c[1] - 0.5).abs() < 1e-5 && c[2].abs() < 1e-5, "{c:?}");
        let mut px = vec![0u8, 0, 255, 255]; // red
        let look = crate::core::model::ClipLook { temp: 1., ..Default::default() };
        apply_extras(&mut px, 1, 1, &look);
        assert!(px[0] == 0 && px[2] == 255, "warm keeps red, cools nothing: {px:?}");
    }

    #[test]
    fn mirror_turn_and_crop_like_the_export() {
        use crate::core::model::ClipLook;
        // 2×1 picture: red, blue
        let px = vec![0, 0, 255, 255, 255, 0, 0, 255];
        let mut l = ClipLook::default();
        l.mirror();
        assert_eq!(geometry(px.clone(), 2, 1, &l), (vec![255, 0, 0, 255, 0, 0, 255, 255], 2, 1), "blue, red");
        let mut l = ClipLook::default();
        l.turn();
        let (out, w, h) = geometry(px.clone(), 2, 1, &l);
        assert_eq!((w, h), (1, 2));
        assert_eq!(out, vec![0, 0, 255, 255, 255, 0, 0, 255], "turned clockwise: red on top");
        // keep the right half of what is shown
        let l = ClipLook { crop: Some([0.5, 0., 0.5, 1.]), ..Default::default() };
        assert_eq!(geometry(px.clone(), 2, 1, &l), (vec![255, 0, 0, 255], 1, 1));
        // mirroring a turned picture = turning the mirrored one back: the shown picture is mirrored left–right
        let mut l = ClipLook::default();
        l.turn();
        l.mirror();
        assert_eq!((l.flip, l.turns), (true, 3));
        // a crop follows a turn: the left half of a wide picture is the top half once turned
        let mut l = ClipLook { crop: Some([0., 0., 0.5, 1.]), ..Default::default() };
        l.turn();
        assert_eq!(l.crop, Some([0., 0., 1., 0.5]));
    }

    #[test]
    fn rotations_turn_the_picture() {
        // 2×1: red, blue
        let src = vec![0, 0, 255, 255, 255, 0, 0, 255];
        let (r90, w, h) = rotate(src.clone(), 2, 1, 90);
        assert_eq!((w, h), (1, 2));
        assert_eq!(r90, vec![0, 0, 255, 255, 255, 0, 0, 255]); // red on top, blue below
        let (r180, _, _) = rotate(src.clone(), 2, 1, 180);
        assert_eq!(r180, vec![255, 0, 0, 255, 0, 0, 255, 255]);
        let (r270, w, h) = rotate(src, 2, 1, 270);
        assert_eq!((w, h), (1, 2));
        assert_eq!(r270, vec![255, 0, 0, 255, 0, 0, 255, 255]); // blue on top
    }

    /// The frame at a time is the one the command line shows there (colour per second), forward steps reuse
    /// the decoder, going back seeks, and a phone's rotation flag turns the picture upright.
    #[test]
    fn decodes_the_frame_at_a_time() {
        let Ok(tools) = Tools::locate() else {
            eprintln!("ffmpeg not installed, skipping");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("colours.mp4");
        // 0–1 s red, 1–2 s green, 2–3 s blue, keyframe every 30 frames, 320×180
        let st = command(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=red:s=320x180:r=30:d=1", "-f", "lavfi", "-i", "color=c=lime:s=320x180:r=30:d=1", "-f", "lavfi", "-i", "color=c=blue:s=320x180:r=30:d=1"])
            .args(["-filter_complex", "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]", "-map", "[v]", "-c:v", "mpeg4", "-q:v", "2", "-g", "30"])
            .arg(&src)
            .status()
            .unwrap();
        assert!(st.success());
        let mut pool = Pool::default();
        let centre = |f: &Frame| {
            let i = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
            (f.bgra[i + 2], f.bgra[i + 1], f.bgra[i]) // r, g, b
        };
        for (t, want) in [(0.5, 'r'), (1.5, 'g'), (1.6, 'g'), (2.9, 'b'), (0.2, 'r'), (2.1, 'b')] {
            let f = pool.frame_at(&src, t, 160).unwrap();
            assert_eq!((f.width, f.height), (160, 90));
            let (r, g, b) = centre(&f);
            let got = if r > 200 && g < 60 { 'r' } else if g > 200 && r < 60 { 'g' } else if b > 200 && r < 60 { 'b' } else { '?' };
            assert_eq!(got, want, "at {t}: rgb {r},{g},{b} (frame time {:.3})", f.time);
            assert!((f.time - t).abs() < 0.05, "frame time {} for {t}", f.time);
        }
        // past the end: the last frame
        let f = pool.frame_at(&src, 10., 160).unwrap();
        assert_eq!(centre(&f).2 > 200, true);

        // a phone clip stored on its side with a 90° flag shows upright (portrait)
        let rot = dir.path().join("rotated.mp4");
        let st = command(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-display_rotation", "-90", "-i"])
            .arg(&src)
            .args(["-c", "copy"])
            .arg(&rot)
            .status()
            .unwrap();
        assert!(st.success());
        let f = Pool::default().frame_at(&rot, 0.5, 160).unwrap();
        assert_eq!((f.width, f.height), (90, 160), "rotated clip decodes portrait");
    }
}
