//! 素材页 原片回看 + 原片时间线 (screens/assets_real.rs): the selected asset at full picture quality, played with
//! sound, and its segments cut, joined and moved by hand. Segments belong to the 素材库 item; edits go there and
//! the open project follows (its 必用镜头 and 参考片 fills move to the segment that now holds their picture).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{Context, RenderImage, ScrollHandle};

use crate::app::{AicutApp, Page};
use crate::core::decode::Pool;
use crate::core::model::{Asset, AssetKind, CutBy, Segment};
use crate::core::preview::{Playback, Tick};
use crate::core::{media, segments as segops};

/// Long side of the still shown at the playhead (sharp on a large stage).
const STILL_SIZE: u32 = 1280;
/// Long side and rate of playback.
const PLAY_SIZE: u32 = 960;
const PLAY_FPS: u32 = 30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SrcDrag {
    /// Scrubbing on the ruler / tracks.
    Playhead,
    /// Moving the boundary after segment `i`; `t` is where it is now (applied on release).
    Boundary { i: usize, t: f64 },
    /// The zoom slider's knob.
    Zoom,
}

/// Closest zoom: pixels per second (about 6–7 px per frame at 30 fps).
pub const MAX_ZOOM: f32 = 200.;

pub struct SourceView {
    /// Seconds into the selected asset.
    pub playhead: f64,
    /// Project asset the playhead belongs to.
    pub asset: Option<String>,
    /// The picture at the playhead, decoded from the file (or, when that fails, taken by FFmpeg into a file).
    pub still: Option<Arc<RenderImage>>,
    pub still_file: Option<PathBuf>,
    want: Option<(PathBuf, AssetKind, f64)>,
    busy: bool,
    decoders: Arc<Mutex<Pool>>,
    /// Playing through the FFmpeg pipes (when libmpv is not there).
    pub playing: Option<Playback>,
    /// libmpv player for the asset on screen (kept while paused, so playing again is instant), whether it is
    /// playing now, and the last frame serial taken from it.
    pub mpv: Option<(String, crate::core::mpv::Mpv)>,
    pub mpv_playing: bool,
    mpv_seen: u64,
    /// The asset a libmpv player is being opened for (in the background), whether to play as soon as it is
    /// there (or as soon as libmpv itself has loaded), and assets libmpv could not open (FFmpeg plays those).
    pub mpv_opening: Option<String>,
    mpv_play_when_open: bool,
    mpv_failed: std::collections::HashSet<String>,
    pub play_frame: Option<Arc<RenderImage>>,
    play_gen: u64,
    play_t0: f64,
    /// Pixels per second on the 原片时间线; 0 = fit the whole file to the panel.
    pub zoom: f32,
    pub scroll: ScrollHandle,
    /// Where the timeline's track area is (x in the window) and how wide the panel is, set while drawing.
    pub tl_x: std::cell::Cell<f32>,
    pub tl_w: std::cell::Cell<f32>,
    /// Pixels per second as drawn (fit or `zoom`), set while drawing.
    pub tl_k: std::cell::Cell<f64>,
    /// The kept keyframe pictures of the asset on screen (read once per asset).
    pub kf: std::cell::RefCell<Option<(PathBuf, Vec<(f64, PathBuf)>)>>,
    pub drag: Option<SrcDrag>,
    /// The zoom slider's track on screen (window x, width), set while drawing.
    pub zoom_track: std::rc::Rc<std::cell::Cell<(f32, f32)>>,
    /// Pictures being made for new segments, and segments no picture could be made for.
    thumbs_busy: bool,
    thumbs_failed: Vec<String>,
}

impl Default for SourceView {
    fn default() -> Self {
        Self {
            playhead: 0.,
            asset: None,
            still: None,
            still_file: None,
            want: None,
            busy: false,
            decoders: Default::default(),
            playing: None,
            mpv: None,
            mpv_playing: false,
            mpv_seen: 0,
            mpv_opening: None,
            mpv_play_when_open: false,
            mpv_failed: Default::default(),
            play_frame: None,
            play_gen: 0,
            play_t0: 0.,
            zoom: 0.,
            scroll: ScrollHandle::new(),
            tl_x: Default::default(),
            tl_w: Default::default(),
            tl_k: std::cell::Cell::new(1.),
            kf: Default::default(),
            drag: None,
            zoom_track: Default::default(),
            thumbs_busy: false,
            thumbs_failed: Vec::new(),
        }
    }
}

impl SourceView {
    /// Window x → seconds in the asset on the 原片时间线.
    pub fn x_to_time(&self, x: f32) -> f64 {
        let scroll = f32::from(self.scroll.offset().x);
        ((x - self.tl_x.get() - scroll) as f64 / self.tl_k.get().max(1e-6)).max(0.)
    }

    /// The keyframe pictures kept for the asset whose cache is `cache` (cached here).
    pub fn keyframes(&self, cache: &std::path::Path) -> Vec<(f64, PathBuf)> {
        let mut k = self.kf.borrow_mut();
        if k.as_ref().map(|(c, _)| c.as_path()) != Some(cache) {
            *k = Some((cache.to_path_buf(), media::keyframe_index(cache)));
        }
        k.as_ref().map(|(_, v)| v.clone()).unwrap_or_default()
    }
}

impl AicutApp {
    /// The asset shown in 原片回看: the selected segment's.
    pub fn src_asset(&self) -> Option<&Asset> {
        let p = self.project.as_ref()?;
        let id = self.sel_segment.as_ref()?;
        p.assets.iter().find(|a| a.segments.iter().any(|s| &s.id == id))
    }

    /// Select a segment (card or block): the playhead goes to its start.
    pub fn src_select(&mut self, seg_id: &str, cx: &mut Context<Self>) {
        self.sel_segment = Some(seg_id.to_string());
        let start = self.src_asset().and_then(|a| a.segments.iter().find(|s| s.id == seg_id).map(|s| s.start));
        let aid = self.src_asset().map(|a| a.id.clone());
        if self.src.asset != aid {
            self.src_stop(cx);
            self.drop_mpv();
            self.src.asset = aid;
            self.src.zoom = 0.;
        }
        if let Some(t) = start {
            self.src_seek(t, cx);
        }
    }

    /// Move the playhead (the segment under it becomes the selected one).
    pub fn src_seek(&mut self, t: f64, cx: &mut Context<Self>) {
        let Some(a) = self.src_asset().cloned() else { return };
        let t = t.clamp(0., a.duration.max(0.));
        self.src.playhead = t;
        self.src.asset = Some(a.id.clone());
        if let Some(i) = segops::index_at(&a.segments, t) {
            self.sel_segment = Some(a.segments[i].id.clone());
        }
        if self.src.mpv_playing {
            // libmpv seeks in place
            if let Some((_, p)) = &self.src.mpv {
                p.seek(t);
            }
        } else if self.src.playing.is_some() {
            self.src_stop(cx);
            self.src_play(cx);
        } else {
            self.src.want = Some((a.path.clone(), a.kind, t));
            self.src_pump(cx);
            self.src_prepare_mpv(false, cx);
        }
        cx.notify();
    }

    /// Decode the picture at the playhead (newest request wins).
    fn src_pump(&mut self, cx: &mut Context<Self>) {
        if self.src.busy {
            return;
        }
        let Some((path, kind, t)) = self.src.want.take() else { return };
        self.src.busy = true;
        let pool = self.src.decoders.clone();
        let tools = self.tools.clone();
        let cache = self.store.cache_dir.join("stills");
        enum Got {
            Decoded((u32, u32), Vec<u8>),
            File(PathBuf),
        }
        let job = cx.background_executor().spawn(async move {
            let at = if kind == AssetKind::Video { t } else { 0. };
            match pool.lock().map_err(|_| anyhow::anyhow!("decoder pool poisoned")).and_then(|mut p| p.frame_at(&path, at, STILL_SIZE)) {
                Ok(f) => Ok(Got::Decoded((f.width, f.height), f.bgra)),
                Err(e) => {
                    // the command-line FFmpeg as a fallback
                    log::warn!("source still: {e:#}");
                    let tools = tools.ok_or_else(|| anyhow::anyhow!("no ffmpeg"))?;
                    let out = cache.join(format!("{}.jpg", (at * 1000.) as u64));
                    if !out.is_file() {
                        media::extract_frame(&tools, &path, at, STILL_SIZE, &out)?;
                    }
                    Ok(Got::File(out))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let r: anyhow::Result<Got> = job.await;
            this.update(cx, |app, cx| {
                app.src.busy = false;
                if app.src.want.is_none() {
                    match r {
                        Ok(Got::Decoded(size, bgra)) => {
                            if let Some(img) = crate::editor_ops::render_image(size, bgra) {
                                if let Some(old) = app.src.still.replace(img) {
                                    crate::ui::release_image(old, cx);
                                }
                                app.src.still_file = None;
                            }
                        }
                        Ok(Got::File(f)) => {
                            if let Some(old) = app.src.still.take() {
                                crate::ui::release_image(old, cx);
                            }
                            app.src.still_file = Some(f);
                        }
                        Err(e) => log::warn!("source still: {e:#}"),
                    }
                }
                app.src_pump(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Scroll the 原片时间线 so the playhead stays on screen.
    pub fn src_keep_in_view(&mut self) {
        let k = self.src.tl_k.get() as f32;
        let view = (self.src.tl_w.get() - 32. - crate::screens::panels::TRACK_HEAD).max(50.);
        let off = f32::from(self.src.scroll.offset().x);
        let x = self.src.playhead as f32 * k + off;
        if x < 0. || x > view - 20. {
            let new = -(self.src.playhead as f32 * k - view * 0.3).max(0.);
            let cur = self.src.scroll.offset();
            self.src.scroll.set_offset(gpui::point(gpui::px(new), cur.y));
        }
    }

    /// Pixels per second that fit the whole file into the timeline panel.
    pub fn src_fit(&self) -> f32 {
        let d = self.src_asset().map(|a| a.duration).unwrap_or(1.);
        ((self.src.tl_w.get() - 32. - crate::screens::panels::TRACK_HEAD).max(50.) / d.max(0.1) as f32).max(0.0001)
    }

    /// Pixels per second now.
    pub fn src_k(&self) -> f32 {
        if self.src.zoom > 0. {
            self.src.zoom
        } else {
            self.src_fit()
        }
    }

    /// Where the zoom is between 「整条」 (0) and the closest (1), on a log scale (as the slider shows it).
    pub fn src_zoom_fraction(&self) -> f32 {
        let fit = self.src_fit();
        if fit >= MAX_ZOOM {
            return 0.;
        }
        ((self.src_k() / fit).ln() / (MAX_ZOOM / fit).ln()).clamp(0., 1.)
    }

    /// Zoom the 原片时间线 by `factor` around window x `at` (None = around the playhead).
    pub fn src_zoom(&mut self, factor: f32, at: Option<f32>, cx: &mut Context<Self>) {
        let k = self.src_k() * factor;
        self.src_zoom_to(k, at, cx);
    }

    /// Set the slider fraction (0 whole file … 1 closest).
    pub fn src_zoom_fraction_to(&mut self, f: f32, cx: &mut Context<Self>) {
        let fit = self.src_fit();
        let k = fit * (MAX_ZOOM / fit).max(1.).powf(f.clamp(0., 1.));
        self.src_zoom_to(k, None, cx);
    }

    /// Zoom to `k` px/s, keeping the time under window x `at` (or the playhead) where it is on screen.
    pub fn src_zoom_to(&mut self, k: f32, at: Option<f32>, cx: &mut Context<Self>) {
        if self.src_asset().is_none() {
            return;
        }
        let fit = self.src_fit();
        let cur = self.src_k();
        let new = k.clamp(fit, MAX_ZOOM.max(fit));
        let t_at = match at {
            Some(x) => self.src.x_to_time(x),
            None => self.src.playhead,
        };
        let view = (self.src.tl_w.get() - 32. - crate::screens::panels::TRACK_HEAD).max(50.);
        let px_at = match at {
            Some(x) => x - self.src.tl_x.get(),
            // the playhead stays where it is on screen (or goes to a third of the way when it was off screen)
            None => {
                let p = self.src.playhead as f32 * cur + f32::from(self.src.scroll.offset().x);
                if p < 0. || p > view { view * 0.3 } else { p }
            }
        };
        self.src.zoom = if (new - fit).abs() < 0.0001 { 0. } else { new };
        self.src.tl_k.set(new as f64);
        let d = self.src_asset().map(|a| a.duration).unwrap_or(0.) as f32;
        let max_off = (d * new - view).max(0.);
        let off = -(t_at as f32 * new - px_at).clamp(0., max_off);
        let y = self.src.scroll.offset().y;
        self.src.scroll.set_offset(gpui::point(gpui::px(off), y));
        cx.notify();
    }

    /// Scroll the 原片时间线 sideways by `dx` px (the plain mouse wheel).
    pub fn src_scroll_by(&mut self, dx: f32, cx: &mut Context<Self>) {
        let view = (self.src.tl_w.get() - 32. - crate::screens::panels::TRACK_HEAD).max(50.);
        let d = self.src_asset().map(|a| a.duration).unwrap_or(0.) as f32;
        let max_off = (d * self.src_k() - view).max(0.);
        let cur = self.src.scroll.offset();
        let off = (f32::from(cur.x) - dx).clamp(-max_off, 0.);
        self.src.scroll.set_offset(gpui::point(gpui::px(off), cur.y));
        cx.notify();
    }

    /// One frame (or one second with Shift) back or forward.
    pub fn src_step(&mut self, dir: f64, big: bool, cx: &mut Context<Self>) {
        let fps = self.src_asset().map(|a| if a.fps > 1. { a.fps } else { 30. }).unwrap_or(30.);
        let step = if big { 1. } else { 1. / fps };
        let t = self.src.playhead + dir * step;
        self.src_seek(t, cx);
        self.src_keep_in_view();
    }

    /// Previous / next segment's start.
    pub fn src_jump(&mut self, dir: i32, cx: &mut Context<Self>) {
        let Some(a) = self.src_asset() else { return };
        let t = self.src.playhead;
        let target = if dir < 0 {
            a.segments.iter().rev().map(|s| s.start).find(|s| *s < t - 0.05)
        } else {
            a.segments.iter().map(|s| s.start).find(|s| *s > t + 0.05)
        };
        if let Some(t) = target {
            self.src_seek(t, cx);
            self.src_keep_in_view();
        }
    }

    /// Playing now (libmpv or the FFmpeg pipes).
    /// Playing, or about to (the player is starting).
    pub fn src_is_playing(&self) -> bool {
        self.src.mpv_playing || self.src.playing.is_some() || self.src.mpv_play_when_open
    }

    pub fn src_toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.src_is_playing() {
            let last = self.src.play_frame.take();
            let mpv = self.src.mpv_playing;
            self.src_stop(cx);
            let t = self.src.playhead;
            match last.filter(|_| mpv) {
                // the frame on screen is the one at the playhead: it stays, instead of decoding it again
                Some(img) => {
                    if let Some(old) = self.src.still.replace(img) {
                        crate::ui::release_image(old, cx);
                    }
                    self.src.still_file = None;
                    self.src.want = None;
                    if let Some(id) = self.src_asset().and_then(|a| segops::index_at(&a.segments, t).map(|i| a.segments[i].id.clone())) {
                        self.sel_segment = Some(id);
                    }
                    cx.notify();
                }
                None => self.src_seek(t, cx),
            }
        } else {
            self.src_play(cx);
        }
    }

    /// The size libmpv draws `a` at: its own shape, long side 1280.
    fn mpv_size(a: &Asset) -> (u32, u32) {
        let (w, h) = if a.width > 0 && a.height > 0 { (a.width as f32, a.height as f32) } else { (16., 9.) };
        let k = 1280. / w.max(h);
        (((w * k) as u32 / 2 * 2).max(2), ((h * k) as u32 / 2 * 2).max(2))
    }

    /// A libmpv player goes away on a thread of its own (closing it waits for its decoder).
    fn drop_mpv(&mut self) {
        if let Some(old) = self.src.mpv.take() {
            std::thread::spawn(move || drop(old));
        }
    }

    /// Have a paused libmpv player ready for the 原片 on screen, opened in the background, so that play starts
    /// at once. `now`: also when the 原片 is not on screen (play was pressed).
    pub fn src_prepare_mpv(&mut self, now: bool, cx: &mut Context<Self>) {
        if crate::core::mpv::loaded() != Some(true) {
            return;
        }
        if !now && !(self.page == Page::Workspace && self.focus == crate::app::Focus::Source) {
            return;
        }
        let Some(a) = self.src_asset().cloned() else { return };
        if a.kind != AssetKind::Video || self.src.mpv_failed.contains(&a.id) {
            return;
        }
        if self.src.mpv.as_ref().is_some_and(|(id, p)| *id == a.id && p.failed().is_none()) || self.src.mpv_opening.as_deref() == Some(a.id.as_str()) {
            return;
        }
        self.drop_mpv();
        self.src.mpv_opening = Some(a.id.clone());
        let (id, path, t0, size) = (a.id.clone(), a.path.clone(), self.src.playhead, Self::mpv_size(&a));
        let job = cx.background_executor().spawn(async move {
            let t = std::time::Instant::now();
            let r = crate::core::mpv::Mpv::open(&path, t0, size, true);
            crate::perf::took(format_args!("opening libmpv"), t);
            r
        });
        cx.spawn(async move |this, cx| {
            let r = job.await;
            this.update(cx, |app, cx| {
                let wanted = app.src.mpv_opening.as_deref() == Some(id.as_str()) && app.src_asset().is_some_and(|a| a.id == id);
                if app.src.mpv_opening.as_deref() == Some(id.as_str()) {
                    app.src.mpv_opening = None;
                }
                match r {
                    Ok(p) if wanted => app.src.mpv = Some((id, p)),
                    Ok(p) => {
                        std::thread::spawn(move || drop(p));
                        return;
                    }
                    Err(e) => {
                        log::warn!("libmpv: {e:#}; playing with FFmpeg");
                        app.src.mpv_failed.insert(id);
                    }
                }
                if std::mem::take(&mut app.src.mpv_play_when_open) {
                    app.src_play(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Play the file from the playhead to its end, with sound.
    pub fn src_play(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.src_asset().cloned() else { return };
        if a.kind != AssetKind::Video {
            return;
        }
        let Some(tools) = self.tools.clone() else {
            return self.notify_user(t!("找不到 FFmpeg，无法播放"), true, cx);
        };
        let mut t0 = self.src.playhead;
        if t0 >= a.duration - 0.05 {
            t0 = 0.;
        }
        match crate::core::mpv::loaded() {
            // libmpv is still loading: play once it is there (the window does not wait for it)
            None => {
                if !self.src.mpv_play_when_open {
                    self.src.mpv_play_when_open = true;
                    cx.spawn(async move |this, cx| {
                        while crate::core::mpv::loaded().is_none() {
                            cx.background_executor().timer(Duration::from_millis(50)).await;
                        }
                        this.update(cx, |app, cx| {
                            if std::mem::take(&mut app.src.mpv_play_when_open) {
                                app.src_play(cx);
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                cx.notify();
                return;
            }
            Some(true) if !self.src.mpv_failed.contains(&a.id) => {
                if self.src.mpv.as_ref().is_some_and(|(id, p)| *id == a.id && p.failed().is_none()) {
                    self.src_play_mpv(t0, cx);
                } else {
                    // the player opens in the background and plays when it is there
                    self.src.mpv_play_when_open = true;
                    self.src_prepare_mpv(true, cx);
                    cx.notify();
                }
                return;
            }
            _ => {}
        }
        let mut p = self.preview_project(&a);
        p.timeline.clips = vec![crate::core::model::Clip { id: "c".into(), asset_id: a.id.clone(), src_in: t0, src_out: a.duration, locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None }];
        match Playback::start(&tools, &p, 0., PLAY_SIZE, PLAY_FPS, true) {
            Ok(pb) => {
                self.src.playing = Some(pb);
                self.src.play_t0 = t0;
                self.src.play_gen += 1;
                let gen = self.src.play_gen;
                cx.spawn(async move |this, cx| loop {
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                    if !this.update(cx, |app, cx| app.src_tick(gen, cx)).unwrap_or(false) {
                        break;
                    }
                })
                .detach();
                cx.notify();
            }
            Err(e) => self.notify_user(format!("{e:#}"), true, cx),
        }
    }

    /// Let go of the asset on screen (it is being removed): stop playing, drop its pictures and decoder.
    pub fn src_forget(&mut self, cx: &mut Context<Self>) {
        self.src_stop(cx);
        self.drop_mpv();
        if let Some(old) = self.src.still.take() {
            crate::ui::release_image(old, cx);
        }
        self.src.still_file = None;
        self.src.want = None;
        self.src.asset = None;
        self.src.playhead = 0.;
        self.src.zoom = 0.;
        self.src.drag = None;
        // the decoder keeps the file open (Windows would not let it be moved or deleted)
        self.src.decoders = Default::default();
    }

    /// Play with the libmpv player of the asset on screen (open and paused) from `t0`.
    fn src_play_mpv(&mut self, t0: f64, cx: &mut Context<Self>) {
        let Some((_, p)) = &self.src.mpv else { return };
        // frames it drew before (paused somewhere else) are not shown
        self.src.mpv_seen = p.serial();
        p.seek(t0);
        p.set_pause(false);
        self.src.mpv_playing = true;
        self.src.play_t0 = t0;
        self.src.play_gen += 1;
        let gen = self.src.play_gen;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(10)).await;
            if !this.update(cx, |app, cx| app.src_tick_mpv(gen, cx)).unwrap_or(false) {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    fn src_tick_mpv(&mut self, gen: u64, cx: &mut Context<Self>) -> bool {
        if self.src.play_gen != gen || !self.src.mpv_playing {
            return false;
        }
        let here = self.page == Page::Workspace && self.focus == crate::app::Focus::Source;
        let still_there = self.src.asset.as_ref().is_some_and(|id| self.project.as_ref().is_some_and(|p| p.assets.iter().any(|a| &a.id == id)));
        if !here || !still_there {
            self.src_stop(cx);
            return false;
        }
        let Some((_, p)) = &self.src.mpv else {
            self.src_stop(cx);
            return false;
        };
        if let Some(e) = p.failed() {
            self.src_stop(cx);
            self.drop_mpv();
            self.notify_user(t!("播放出错：{e}", e = e), true, cx);
            return false;
        }
        let ended = p.ended();
        let t = p.time();
        if let Some((serial, size, bgra)) = p.take_frame(self.src.mpv_seen) {
            self.src.mpv_seen = serial;
            if let Some(img) = crate::editor_ops::render_image(size, bgra) {
                crate::perf::frame();
                if self.src.play_frame.is_none() {
                    log::info!("source playback: first frame at {t:.2} (libmpv)");
                }
                if let Some(old) = self.src.play_frame.replace(img) {
                    crate::ui::release_image(old, cx);
                }
                // a new frame is shown even when the play time has not moved yet
                cx.notify();
            }
        }
        if (t - self.src.playhead).abs() > 1e-4 {
            self.src.playhead = t;
            self.src_keep_in_view();
            if let Some(a) = self.src_asset() {
                if let Some(i) = segops::index_at(&a.segments, t) {
                    let id = a.segments[i].id.clone();
                    self.sel_segment = Some(id);
                }
            }
            cx.notify();
        }
        if ended {
            self.src_stop(cx);
            let t = self.src.playhead;
            self.src_seek(t, cx);
            return false;
        }
        true
    }

    pub fn src_stop(&mut self, cx: &mut Context<Self>) {
        self.src.mpv_play_when_open = false;
        if self.src.mpv_playing {
            self.src.mpv_playing = false;
            self.src.play_gen += 1;
            if let Some((_, p)) = &self.src.mpv {
                p.set_pause(true);
            }
        }
        if self.src.playing.take().is_some() {
            self.src.play_gen += 1;
        }
        if let Some(old) = self.src.play_frame.take() {
            crate::ui::release_image(old, cx);
        }
        cx.notify();
    }

    fn src_tick(&mut self, gen: u64, cx: &mut Context<Self>) -> bool {
        if self.src.play_gen != gen {
            return false;
        }
        // stop when the page changes or the asset playing is no longer in the project
        let here = self.page == Page::Workspace && self.focus == crate::app::Focus::Source;
        let still_there = self.src.asset.as_ref().is_some_and(|id| self.project.as_ref().is_some_and(|p| p.assets.iter().any(|a| &a.id == id)));
        let Some(pb) = self.src.playing.as_mut().filter(|_| here && still_there) else {
            self.src_stop(cx);
            return false;
        };
        let size = pb.size;
        match pb.tick() {
            Tick::Waiting => true,
            Tick::Frame { time, frame } => {
                if let Some(img) = frame.and_then(|f| crate::editor_ops::render_image(size, f)) {
                    crate::perf::frame();
                    if self.src.play_frame.is_none() {
                        log::info!("source playback: first frame at {:.2}", self.src.play_t0 + time);
                    }
                    if let Some(old) = self.src.play_frame.replace(img) {
                        crate::ui::release_image(old, cx);
                    }
                }
                self.src.playhead = self.src.play_t0 + time;
                self.src_keep_in_view();
                // the segment under the playhead is the selected one
                if let Some(a) = self.src_asset() {
                    if let Some(i) = segops::index_at(&a.segments, self.src.playhead) {
                        let id = a.segments[i].id.clone();
                        self.sel_segment = Some(id);
                    }
                }
                cx.notify();
                true
            }
            Tick::Failed(e) => {
                self.src_stop(cx);
                self.notify_user(t!("播放出错：{e}", e = e), true, cx);
                false
            }
            Tick::Ended => {
                self.src.playing = None;
                self.src.play_gen += 1;
                let t = self.src.playhead;
                self.src_seek(t, cx);
                false
            }
        }
    }

    // ------------------------------------------------------------------ cutting

    fn src_edit(&mut self, how: CutBy, cx: &mut Context<Self>, f: impl FnOnce(&Asset, &mut Vec<Segment>) -> bool) {
        let Some(a) = self.src_asset().cloned() else { return };
        let mut segs = a.segments.clone();
        if !f(&a, &mut segs) {
            return;
        }
        self.apply_segments(&a, segs, how, cx);
    }

    /// 在这里切开 (S): cut the segment under the playhead.
    pub fn src_split(&mut self, cx: &mut Context<Self>) {
        let t = self.src.playhead;
        let mut done = false;
        self.src_edit(CutBy::Hand, cx, |_, segs| {
            done = segops::split_at(segs, t).is_some();
            done
        });
        if !done {
            self.notify_user(t!("离片段的开头或结尾太近，切不开（每段至少 0.4 秒）"), true, cx);
        }
    }

    /// 合并到下一段: the selected segment takes in the next one.
    pub fn src_merge_next(&mut self, cx: &mut Context<Self>) {
        let sel = self.sel_segment.clone();
        self.src_edit(CutBy::Hand, cx, |_, segs| match segs.iter().position(|s| Some(&s.id) == sel.as_ref()) {
            Some(i) => segops::merge_next(segs, i),
            None => false,
        });
    }

    /// The boundary after segment `i` moved to `t` (snapping happens while dragging).
    pub fn src_move_boundary(&mut self, i: usize, t: f64, cx: &mut Context<Self>) {
        self.src_edit(CutBy::Hand, cx, |_, segs| segops::move_boundary(segs, i, t));
    }

    /// 按画面变化自动切: cut at every picture change found on import.
    pub fn src_auto_split(&mut self, cx: &mut Context<Self>) {
        self.src_edit(CutBy::Scene, cx, |a, segs| {
            let ranges = media::ranges_at_cuts(a.duration, &a.cuts);
            *segs = segops::from_ranges(&a.id, &ranges);
            true
        });
    }

    /// 恢复整条: one piece again.
    pub fn src_reset_whole(&mut self, cx: &mut Context<Self>) {
        self.src_edit(CutBy::Whole, cx, |a, segs| {
            *segs = segops::whole(a);
            true
        });
    }

    /// Save new segments for `a` (a project asset): on its 素材库 item when it has one (the project follows),
    /// else in the project. 必用镜头 and 参考片 fills move to the segment holding their picture now.
    pub fn apply_segments(&mut self, a: &Asset, segs: Vec<Segment>, how: CutBy, cx: &mut Context<Self>) {
        let t0 = std::time::Instant::now();
        log::info!("segments of {}: {} -> {} ({how:?}) {:?}", a.name, a.segments.len(), segs.len(), segs.iter().map(|s| (s.start * 100.).round() / 100.).collect::<Vec<_>>());
        let map = segops::remap(&a.segments, &segs);
        match a.lib.clone() {
            Some(lib_id) => {
                let lib_segs: Vec<Segment> = segs.iter().cloned().map(|mut s| {
                    s.asset_id = lib_id.clone();
                    s
                }).collect();
                self.lib_update(&lib_id, cx, |it| {
                    it.asset.segments = lib_segs;
                    it.asset.cut_by = how;
                });
            }
            None => {
                let aid = a.id.clone();
                let segs = segs.clone();
                self.edit_project(cx, |p| {
                    if let Some(x) = p.assets.iter_mut().find(|x| x.id == aid) {
                        x.segments = segs;
                        x.cut_by = how;
                    }
                });
            }
        }
        self.remap_project_refs(&map, cx);
        // keep a sensible selection: the segment under the playhead
        if let Some(i) = segops::index_at(&segs, self.src.playhead) {
            self.sel_segment = Some(segs[i].id.clone());
        }
        self.src_fill_thumbs(cx);
        crate::perf::took(format_args!("applying {} segments", segs.len()), t0);
        cx.notify();
    }

    /// The open project's 必用镜头 and 参考片 fills that pointed at segments now gone move to the segment that
    /// holds their picture (`segments::remap`).
    pub fn remap_project_refs(&mut self, map: &std::collections::HashMap<String, String>, cx: &mut Context<Self>) {
        if map.is_empty() {
            return;
        }
        self.edit_project(cx, |p| {
            for id in p.pinned.iter_mut() {
                if let Some(n) = map.get(id) {
                    *id = n.clone();
                }
            }
            p.pinned.sort();
            p.pinned.dedup();
            if let Some(r) = p.reference.as_mut() {
                for sh in r.shots.iter_mut() {
                    if let Some(f) = sh.fill.as_mut() {
                        if let Some(n) = f.segment_id.as_ref().and_then(|id| map.get(id)) {
                            f.segment_id = Some(n.clone());
                        }
                    }
                }
            }
        });
        if let Some(id) = self.sel_segment.clone().and_then(|id| map.get(&id).cloned()) {
            self.sel_segment = Some(id);
        }
    }

    /// Pictures for segments that have none yet (after cutting): kept keyframe pictures for long videos, else
    /// one frame each from the file. Works through the 素材库 items, then the project's own assets.
    pub fn src_fill_thumbs(&mut self, cx: &mut Context<Self>) {
        if self.src.thumbs_busy {
            return;
        }
        let Some(tools) = self.tools.clone() else { return };
        let skip = self.src.thumbs_failed.clone();
        let needs = |a: &Asset| a.is_ready() && a.segments.iter().any(|s| s.thumb.is_none() && !skip.contains(&s.id));
        // (library item id or None, project asset id, the asset)
        let job: Option<(Option<String>, Asset)> = self
            .lib
            .items()
            .iter()
            .find(|it| !it.missing && needs(&it.asset))
            .map(|it| (Some(it.id().to_string()), it.asset.clone()))
            .or_else(|| self.project.as_ref().and_then(|p| p.assets.iter().find(|a| a.lib.is_none() && needs(a)).map(|a| (None, a.clone()))));
        let Some((lib, a)) = job else { return };
        let cache = self.store.asset_cache(lib.as_deref().unwrap_or(&a.id));
        self.src.thumbs_busy = true;
        let aid = a.id.clone();
        let wanted: Vec<String> = a.segments.iter().filter(|s| s.thumb.is_none() && !skip.contains(&s.id)).map(|s| s.id.clone()).collect();
        let task = cx.background_executor().spawn(async move {
            let kf = media::keyframe_index(&cache);
            a.segments
                .iter()
                .filter(|s| wanted.contains(&s.id))
                .map(|s| (s.id.clone(), media::segment_thumb(&tools, &a, &cache, &kf, s.start, s.end)))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let got = task.await;
            this.update(cx, |app, cx| {
                app.src.thumbs_busy = false;
                // a segment no picture can be made for is not tried again this session
                app.src.thumbs_failed.extend(got.iter().filter(|(_, t)| t.is_none()).map(|(id, _)| id.clone()));
                let set = |segs: &mut Vec<Segment>| {
                    for s in segs.iter_mut() {
                        if let Some((_, Some(t))) = got.iter().find(|(id, _)| *id == s.id) {
                            s.thumb = Some(t.clone());
                        }
                    }
                };
                match lib {
                    Some(l) => app.lib_update(&l, cx, |it| set(&mut it.asset.segments)),
                    None => app.edit_project(cx, |p| {
                        if let Some(x) = p.assets.iter_mut().find(|x| x.id == aid) {
                            set(&mut x.segments);
                        }
                    }),
                }
                app.src_fill_thumbs(cx);
            })
            .ok();
        })
        .detach();
    }
}
