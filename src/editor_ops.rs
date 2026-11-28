//! Real editor actions on the root view: playhead, selection, ripple edits with undo, frame preview, narration lines.

use base64::Engine as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{point, px, Context, PathPromptOptions, RenderImage, ScrollHandle};

use crate::app::AicutApp;
use crate::core::model::{kind_for_path, new_id, AssetKind, MusicTrack, Timeline, VoiceLine};
use crate::core::preview::{Playback, Tick};
use crate::core::{media, timeline as tlops};

/// Preview picture: long side in pixels, and frame rate.
const PLAY_SIZE: u32 = 720;
const PLAY_FPS: u32 = 30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    Playhead,
    /// Dragging clip `clip`'s left / right edge; `last_x` is the mouse x at the previous event.
    TrimIn { clip: usize, last_x: f32 },
    TrimOut { clip: usize, last_x: f32 },
}

pub struct EditState {
    pub playhead: f64,
    pub sel_clip: Option<usize>,
    /// Pixels per second on the timeline.
    pub zoom: f32,
    pub history: tlops::History,
    pub drag: Option<Drag>,
    pub scroll: ScrollHandle,
    /// Frame shown in the player, and the frame we want next.
    pub preview: Option<PathBuf>,
    pub preview_want: Option<(PathBuf, String, f64, PathBuf)>,
    pub preview_busy: bool,
    /// Voice line whose text is in the narration input.
    pub sel_line: Option<usize>,
    /// Running preview playback, the frame it shows, and a counter that retires old timer loops.
    pub playing: Option<Playback>,
    pub play_frame: Option<Arc<RenderImage>>,
    pub play_gen: u64,
    /// 素材面板 search: what was typed, where to look, what came back.
    pub search: String,
    pub search_whole: bool,
    pub search_q: crate::core::search::Query,
    pub hits: Vec<crate::core::search::Hit>,
    /// 「AI 改短」 is running for this narration line.
    pub shortening: Option<usize>,
    /// 配音 in progress: line ids still to voice, how many were asked, how many failed.
    pub voicing: Option<VoiceJob>,
    /// The picture under the playhead, decoded in-process (core/decode.rs) while not playing.
    pub scrub_frame: Option<Arc<RenderImage>>,
    pub decoders: Arc<std::sync::Mutex<crate::core::decode::Pool>>,
}

#[derive(Clone, Debug, Default)]
pub struct VoiceJob {
    pub queue: Vec<String>,
    pub total: usize,
    pub failed: Vec<String>,
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            playhead: 0.,
            sel_clip: Some(0),
            zoom: 80.,
            history: Default::default(),
            drag: None,
            scroll: ScrollHandle::new(),
            preview: None,
            preview_want: None,
            preview_busy: false,
            sel_line: None,
            playing: None,
            play_frame: None,
            play_gen: 0,
            search: String::new(),
            search_whole: false,
            search_q: Default::default(),
            hits: Vec::new(),
            shortening: None,
            voicing: None,
            scrub_frame: None,
            decoders: Default::default(),
        }
    }
}

/// Wrap a BGRA frame from the preview decoder as an image GPUI can draw.
pub(crate) fn render_image(size: (u32, u32), bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    let buf = image::RgbaImage::from_raw(size.0, size.1, bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

impl AicutApp {
    fn timeline(&self) -> Option<&Timeline> {
        self.project.as_ref().map(|p| &p.timeline)
    }

    /// Change the timeline with undo support, then save.
    pub fn edit_timeline(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Timeline)) {
        self.stop_play(cx);
        let Some(before) = self.timeline().cloned() else { return };
        self.ed.history.record(&before);
        self.edit_project(cx, |p| f(&mut p.timeline));
        self.clamp_editor(cx);
    }

    /// Keep selection and playhead valid after the timeline changed.
    fn clamp_editor(&mut self, cx: &mut Context<Self>) {
        self.stop_play(cx);
        let (n, total) = self.timeline().map(|t| (t.clips.len(), t.duration())).unwrap_or((0, 0.));
        if let Some(i) = self.ed.sel_clip {
            if i >= n {
                self.ed.sel_clip = n.checked_sub(1);
            }
        }
        self.ed.playhead = self.ed.playhead.clamp(0., total);
        self.request_preview(cx);
        cx.notify();
    }

    pub fn reset_editor(&mut self, cx: &mut Context<Self>) {
        self.stop_play(cx);
        self.ed.history.clear();
        self.ed.playhead = 0.;
        self.ed.sel_clip = self.timeline().filter(|t| !t.clips.is_empty()).map(|_| 0);
        self.ed.preview = None;
        if let Some(old) = self.ed.scrub_frame.take() {
            cx.defer(move |cx| cx.drop_image(old, None));
        }
        self.ed.sel_line = None;
        self.sync_line_input(cx);
        self.request_preview(cx);
    }

    pub fn set_playhead(&mut self, t: f64, cx: &mut Context<Self>) {
        self.stop_play(cx);
        let total = self.timeline().map(|t| t.duration()).unwrap_or(0.);
        self.ed.playhead = t.clamp(0., total);
        if let Some((i, _)) = self.timeline().and_then(|tl| tlops::clip_at(tl, self.ed.playhead)) {
            if self.ed.sel_clip != Some(i) {
                self.ed.sel_clip = Some(i);
                self.pick_line_for_clip(cx);
            }
        }
        self.request_preview(cx);
        cx.notify();
    }

    pub fn select_clip(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(tl) = self.timeline() else { return };
        if i >= tl.clips.len() {
            return;
        }
        let start = tlops::starts(tl)[i];
        self.stop_play(cx);
        let Some(tl) = self.timeline() else { return };
        let into = (tl.clips[i].duration() * 0.3).min(0.5);
        self.ed.sel_clip = Some(i);
        // Put the playhead a little into the clip so the preview shows it.
        self.ed.playhead = start + into;
        self.pick_line_for_clip(cx);
        self.request_preview(cx);
        cx.notify();
    }

    fn selected_locked(&mut self, cx: &mut Context<Self>) -> bool {
        let locked = self.ed.sel_clip.and_then(|i| self.timeline().and_then(|t| t.clips.get(i))).is_some_and(|c| c.locked);
        if locked {
            self.notify_user("这个镜头已锁定，先解锁才能改画面（旁白仍可编辑）", true, cx);
        }
        locked
    }

    pub fn split_at_playhead(&mut self, cx: &mut Context<Self>) {
        let t = self.ed.playhead;
        let Some(tl) = self.timeline() else { return };
        let Some((i, _)) = tlops::clip_at(tl, t) else { return };
        if tl.clips[i].locked {
            self.notify_user("这个镜头已锁定，先解锁才能分割", true, cx);
            return;
        }
        let mut copy = tl.clone();
        if tlops::split(&mut copy, t).is_none() {
            self.notify_user("离镜头边缘太近，不能在这里分割", true, cx);
            return;
        }
        let mut new_index = None;
        self.edit_timeline(cx, |tl| new_index = tlops::split(tl, t));
        self.ed.sel_clip = new_index;
        cx.notify();
    }

    pub fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        if self.selected_locked(cx) {
            return;
        }
        self.edit_timeline(cx, |tl| {
            if i < tl.clips.len() {
                tl.clips.remove(i);
            }
        });
    }

    pub fn move_selected(&mut self, dir: i32, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        let mut to = i;
        self.edit_timeline(cx, |tl| to = tlops::shift(tl, i, dir));
        self.select_clip(to, cx);
    }

    pub fn toggle_lock(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        self.edit_timeline(cx, |tl| {
            if let Some(c) = tl.clips.get_mut(i) {
                c.locked = !c.locked;
            }
        });
    }

    /// Trim the selected clip's in (`which_in`) or out point by `delta` seconds.
    pub fn nudge_trim(&mut self, which_in: bool, delta: f64, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        if self.selected_locked(cx) {
            return;
        }
        let Some(p) = self.project.as_ref() else { return };
        let len = tlops::source_len(p, &p.timeline.clips[i].asset_id);
        self.edit_timeline(cx, |tl| {
            if which_in {
                tlops::trim_in(tl, i, delta, len);
            } else {
                tlops::trim_out(tl, i, delta, len);
            }
        });
    }

    /// Mouse drag on the timeline. `x` is the window x of the pointer; `x_to_time` converts it.
    pub fn drag_to(&mut self, x: f32, time: f64, cx: &mut Context<Self>) {
        let Some(drag) = self.ed.drag else { return };
        match drag {
            Drag::Playhead => self.set_playhead(time, cx),
            Drag::TrimIn { clip, last_x } | Drag::TrimOut { clip, last_x } => {
                let delta = ((x - last_x) / self.ed.zoom) as f64;
                if delta.abs() < 1e-4 {
                    return;
                }
                let Some(p) = self.project.as_ref() else { return };
                let Some(c) = p.timeline.clips.get(clip) else { return };
                let len = tlops::source_len(p, &c.asset_id);
                let is_in = matches!(drag, Drag::TrimIn { .. });
                // History was recorded when the drag started; edit without recording again.
                self.edit_project(cx, |p| {
                    if is_in {
                        // Dragging the left edge right shortens the clip: the in point moves right.
                        tlops::trim_in(&mut p.timeline, clip, delta, len);
                    } else {
                        tlops::trim_out(&mut p.timeline, clip, delta, len);
                    }
                });
                self.ed.drag = Some(if is_in { Drag::TrimIn { clip, last_x: x } } else { Drag::TrimOut { clip, last_x: x } });
                self.clamp_editor(cx);
            }
        }
    }

    pub fn start_drag(&mut self, d: Drag, cx: &mut Context<Self>) {
        self.stop_play(cx);
        if matches!(d, Drag::TrimIn { .. } | Drag::TrimOut { .. }) {
            if let Some(tl) = self.timeline().cloned() {
                self.ed.history.record(&tl);
            }
        }
        self.ed.drag = Some(d);
        cx.notify();
    }

    pub fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.ed.drag.take().is_some() {
            self.refresh_projects();
            cx.notify();
        }
    }

    /// Add a segment after the selected clip (or at the end).
    pub fn add_segment(&mut self, asset_id: String, start: f64, end: f64, cx: &mut Context<Self>) {
        let after = self.ed.sel_clip;
        // A whole long segment rarely fits a short promo: take up to 3 s from its middle.
        let len = (end - start).min(3.0);
        let a = start + ((end - start) - len) / 2.;
        let mut idx = 0;
        self.edit_timeline(cx, |tl| idx = tlops::insert(tl, after, &asset_id, a, a + len));
        self.select_clip(idx, cx);
        self.refresh_projects();
    }

    pub fn replace_selected(&mut self, asset_id: String, start: f64, end: f64, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        if self.selected_locked(cx) {
            return;
        }
        self.edit_timeline(cx, |tl| tlops::replace(tl, i, &asset_id, start, end));
        self.select_clip(i, cx);
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(cur) = self.timeline().cloned() else { return };
        if let Some(prev) = self.ed.history.undo(&cur) {
            self.edit_project(cx, |p| p.timeline = prev);
            self.clamp_editor(cx);
            self.sync_line_input(cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(cur) = self.timeline().cloned() else { return };
        if let Some(next) = self.ed.history.redo(&cur) {
            self.edit_project(cx, |p| p.timeline = next);
            self.clamp_editor(cx);
            self.sync_line_input(cx);
        }
    }

    pub fn zoom(&mut self, factor: f32, cx: &mut Context<Self>) {
        self.ed.zoom = (self.ed.zoom * factor).clamp(20., 400.);
        cx.notify();
    }

    // ------------------------------------------------------------------ narration

    /// The line that starts inside the selected clip, if any.
    fn pick_line_for_clip(&mut self, cx: &mut Context<Self>) {
        let line = (|| {
            let tl = self.timeline()?;
            let i = self.ed.sel_clip?;
            let s = tlops::starts(tl);
            tl.voice.iter().position(|v| v.start >= s[i] - 1e-6 && v.start < s[i + 1])
        })();
        if line != self.ed.sel_line {
            self.ed.sel_line = line;
            self.sync_line_input(cx);
        }
    }

    pub fn sync_line_input(&mut self, cx: &mut Context<Self>) {
        let text = self.ed.sel_line.and_then(|i| self.timeline().and_then(|t| t.voice.get(i))).map(|v| v.text.clone()).unwrap_or_default();
        if let Some(inputs) = &self.inputs {
            let input = inputs.line.clone();
            input.update(cx, |x, cx| x.set_text(text, cx));
        }
    }

    pub fn add_line(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        let Some(tl) = self.timeline() else { return };
        let start = tlops::starts(tl)[i] + 0.1;
        let mut idx = 0;
        self.edit_timeline(cx, |tl| {
            tl.voice.push(VoiceLine { id: new_id("v"), start, text: String::new(), duration: 0., audio: None });
            tl.voice.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
            idx = tl.voice.iter().position(|v| (v.start - start).abs() < 1e-9 && v.text.is_empty()).unwrap_or(0);
        });
        self.ed.sel_line = Some(idx);
        self.sync_line_input(cx);
    }

    pub fn delete_line(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_line else { return };
        self.edit_timeline(cx, |tl| {
            if i < tl.voice.len() {
                tl.voice.remove(i);
            }
        });
        self.ed.sel_line = None;
        self.sync_line_input(cx);
    }

    /// Typing in the narration box (not recorded per keystroke in undo).
    pub fn set_line_text(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_line else { return };
        self.edit_project(cx, |p| {
            if let Some(v) = p.timeline.voice.get_mut(i) {
                v.duration = crate::ai::estimate_speech_seconds(&text);
                v.text = text;
                v.audio = None;
            }
        });
    }

    /// 「AI 改短」: the backend rewrites the selected line to fit in `max_seconds`.
    pub fn shorten_line(&mut self, max_seconds: f64, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_line else { return };
        let Some(text) = self.timeline().and_then(|t| t.voice.get(i)).map(|v| v.text.clone()) else { return };
        let crate::ai::Ai::Remote(remote) = self.ai() else {
            return self.notify_user("AI 改短要先在「设置 · AI 与云端」里连接后端", true, cx);
        };
        if self.ed.shortening.is_some() || text.trim().is_empty() {
            return;
        }
        self.ed.shortening = Some(i);
        cx.notify();
        let req = crate::ai::types::ShortenRequest { text: text.clone(), max_seconds: (max_seconds * 10.).floor() / 10., voice: "zh_female_natural".into() };
        let task = cx.background_executor().spawn(async move { remote.shorten(&req) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            this.update(cx, |app, cx| {
                app.ed.shortening = None;
                match r {
                    // only if the line is still there and unchanged
                    Ok(resp) if app.timeline().and_then(|t| t.voice.get(i)).is_some_and(|v| v.text == text) => {
                        let before = app.timeline().cloned();
                        let keep = app.ed.sel_line;
                        app.ed.sel_line = Some(i);
                        app.set_line_text(resp.text.clone(), cx);
                        if let Some(b) = before {
                            app.ed.history.record(&b); // 改短 can be undone
                        }
                        app.ed.sel_line = keep;
                        app.sync_line_input(cx);
                        app.notify_user(format!("已改短：{}（约 {:.1} 秒）", resp.text, resp.estimated_seconds), false, cx);
                    }
                    Ok(_) => {}
                    Err(e) => app.notify_user(format!("AI 改短没有成功：{e}"), true, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 配音: voice the given lines (by id) one after another through the backend. The audio goes into the
    /// project folder (voice/<line id>.wav) and its real length replaces the estimate.
    pub fn voice_lines(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if !self.ai().is_remote() {
            return self.notify_user("配音要先在「设置 · AI 与云端」里连接后端", true, cx);
        }
        if self.ed.voicing.is_some() || ids.is_empty() {
            return;
        }
        self.ed.voicing = Some(VoiceJob { total: ids.len(), queue: ids, failed: Vec::new() });
        self.voice_next(cx);
    }

    fn voice_next(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.ed.voicing.as_mut() else { return };
        if job.queue.is_empty() {
            let job = self.ed.voicing.take().unwrap_or_default();
            let ok = job.total - job.failed.len();
            self.refresh_account(cx);
            if job.failed.is_empty() {
                self.notify_user(format!("配音完成：{ok} 句。播放就能听到，导出时一起混进去"), false, cx);
            } else {
                self.notify_user(format!("配音完成 {ok} 句，{} 句没成功：{}", job.failed.len(), job.failed.join("；")), true, cx);
            }
            return cx.notify();
        }
        let id = job.queue.remove(0);
        let (Some(p), crate::ai::Ai::Remote(remote)) = (self.project.clone(), self.ai()) else {
            self.ed.voicing = None;
            return;
        };
        let Some(line) = p.timeline.voice.iter().find(|v| v.id == id).cloned() else { return self.voice_next(cx) };
        if line.text.trim().is_empty() {
            return self.voice_next(cx);
        }
        let dir = self.store.project_dir(&p.id).join("voice");
        let tools = self.tools.clone();
        let task = cx.background_executor().spawn(async move {
            let req = crate::ai::types::SynthesizeRequest { text: line.text.clone(), voice: "zh_female_natural".into(), speed: 1.0 };
            let resp = remote.synthesize(&req).map_err(|e| e.to_string())?;
            let bytes = base64::engine::general_purpose::STANDARD.decode(resp.audio_base64.as_bytes()).map_err(|e| format!("声音数据不对：{e}"))?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let ext = if resp.format.is_empty() { "wav".to_string() } else { resp.format.clone() };
            let path = dir.join(format!("{}.{ext}", line.id));
            std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
            // measure it (exact even when the backend could not tell the length)
            let secs = tools.as_ref().and_then(|t| crate::core::media::probe(t, &path).ok()).map(|i| i.duration).filter(|d| *d > 0.).unwrap_or(resp.duration);
            Ok::<_, String>((path, secs, line.text))
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            this.update(cx, |app, cx| {
                match r {
                    Ok((path, secs, text)) => {
                        // only if the line is still there with the same words
                        app.edit_project(cx, |p| {
                            if let Some(v) = p.timeline.voice.iter_mut().find(|v| v.id == id && v.text == text) {
                                v.audio = Some(path);
                                if secs > 0. {
                                    v.duration = secs;
                                }
                            }
                        });
                    }
                    Err(e) => {
                        if let Some(j) = app.ed.voicing.as_mut() {
                            j.failed.push(e);
                        }
                    }
                }
                app.voice_next(cx);
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------------ preview frame

    /// Show the frame under the playhead: decoded in-process by the linked FFmpeg (core/decode.rs), the
    /// command line only if that fails. Requests made while one is running collapse into the newest.
    pub fn request_preview(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_ref() else { return };
        let Some((i, src_t)) = tlops::source_time_at(&p.timeline, self.ed.playhead) else {
            self.ed.preview = None;
            if let Some(old) = self.ed.scrub_frame.take() {
                cx.defer(move |cx| cx.drop_image(old, None));
            }
            return;
        };
        let clip = &p.timeline.clips[i];
        let Some(asset) = p.assets.iter().find(|a| a.id == clip.asset_id) else { return };
        let at = if asset.kind == crate::core::model::AssetKind::Video { src_t } else { 0. };
        let key_ms = (at * 10.).round() as i64 * 100; // 0.1 s steps for the command-line fallback's cache
        let out = self.store.asset_cache(&asset.id).join("frames").join(format!("{key_ms:08}.jpg"));
        self.ed.preview_want = Some((asset.path.clone(), asset.id.clone(), at, out));
        self.pump_preview(cx);
    }

    fn pump_preview(&mut self, cx: &mut Context<Self>) {
        if self.ed.preview_busy {
            return;
        }
        let Some((src, _aid, at, out)) = self.ed.preview_want.take() else { return };
        let tools = self.tools.clone();
        let pool = self.ed.decoders.clone();
        self.ed.preview_busy = true;
        enum Got {
            Decoded((u32, u32), Vec<u8>),
            Jpg(PathBuf),
        }
        let job = cx.background_executor().spawn(async move {
            let decoded = pool.lock().map_err(|_| anyhow::anyhow!("decoder pool poisoned")).and_then(|mut p| p.frame_at(&src, at, 960));
            match decoded {
                Ok(f) => Ok(Got::Decoded((f.width, f.height), f.bgra)),
                Err(e) => {
                    log::warn!("in-process decode failed, using ffmpeg: {e:#}");
                    if out.is_file() {
                        return Ok(Got::Jpg(out));
                    }
                    let tools = tools.ok_or_else(|| anyhow::anyhow!("no ffmpeg"))?;
                    let at = (at * 10.).round() / 10.;
                    media::extract_frame(&tools, &src, at, 720, &out).map(|_| Got::Jpg(out))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let r = job.await;
            this.update(cx, |app, cx| {
                app.ed.preview_busy = false;
                // only show it if nothing newer was asked for meanwhile; otherwise fetch the newer one
                if app.ed.preview_want.is_none() {
                    match r {
                        Ok(Got::Decoded(size, bgra)) => {
                            if let Some(img) = render_image(size, bgra) {
                                if let Some(old) = app.ed.scrub_frame.replace(img) {
                                    cx.defer(move |cx| cx.drop_image(old, None));
                                }
                            }
                            app.clear_play_frame(cx);
                        }
                        Ok(Got::Jpg(path)) => {
                            app.ed.preview = Some(path);
                            if let Some(old) = app.ed.scrub_frame.take() {
                                cx.defer(move |cx| cx.drop_image(old, None));
                            }
                            app.clear_play_frame(cx);
                        }
                        Err(e) => log::warn!("preview frame: {e:#}"),
                    }
                }
                app.pump_preview(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------------ music

    pub fn pick_music(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("选择配乐".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |app, cx| app.set_music(path, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// Lay a local audio file under the whole timeline (looped if shorter).
    pub fn set_music(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if kind_for_path(&path) != Some(AssetKind::Audio) {
            self.notify_user("请选择音频文件（mp3、wav、m4a、aac、flac、ogg）", true, cx);
            return;
        }
        let name = path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "配乐".into());
        self.edit_timeline(cx, |tl| tl.music = Some(MusicTrack { name, path: Some(path), duck_db: 0. }));
        self.notify_user("已加入配乐，预览和导出都会带上", false, cx);
    }

    pub fn remove_music(&mut self, cx: &mut Context<Self>) {
        self.edit_timeline(cx, |tl| tl.music = None);
    }

    // ------------------------------------------------------------------ playback

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.ed.playing.is_some() {
            self.stop_play(cx);
            self.request_preview(cx);
        } else {
            self.start_play(cx);
        }
        cx.notify();
    }

    pub fn start_play(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_ref() else { return };
        let total = p.timeline.duration();
        if p.timeline.clips.is_empty() {
            self.notify_user("时间线是空的，先生成初剪或加几个镜头", true, cx);
            return;
        }
        let Some(tools) = self.tools.clone() else {
            self.notify_user("找不到 FFmpeg，无法播放", true, cx);
            return;
        };
        // at the end: play again from the start
        let t0 = if self.ed.playhead >= total - 0.05 { 0. } else { self.ed.playhead };
        match Playback::start(&tools, p, t0, PLAY_SIZE, PLAY_FPS, true) {
            Ok(pb) => {
                log::info!("preview: playing {:.2}s from {t0:.2}s at {}x{}", pb.len, pb.size.0, pb.size.1);
                self.ed.playing = Some(pb);
                self.ed.play_gen += 1;
                let gen = self.ed.play_gen;
                cx.spawn(async move |this, cx| loop {
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                    let go_on = this.update(cx, |app, cx| app.play_tick(gen, cx)).unwrap_or(false);
                    if !go_on {
                        break;
                    }
                })
                .detach();
            }
            Err(e) => self.notify_user(&format!("{e}"), true, cx),
        }
    }

    /// Stop playback, keeping the playhead where it got to. The last frame stays up until a still replaces it.
    pub fn stop_play(&mut self, cx: &mut Context<Self>) {
        if self.ed.playing.take().is_some() {
            self.ed.play_gen += 1;
            cx.notify();
        }
    }

    pub fn is_playing(&self) -> bool {
        self.ed.playing.is_some()
    }

    fn clear_play_frame(&mut self, cx: &mut Context<Self>) {
        if let Some(old) = self.ed.play_frame.take() {
            // free the texture once this update is done (the window is not borrowed then)
            cx.defer(move |cx| cx.drop_image(old, None));
        }
    }

    fn play_tick(&mut self, gen: u64, cx: &mut Context<Self>) -> bool {
        if self.ed.play_gen != gen {
            return false;
        }
        let in_editor = self.page == crate::app::Page::Workflow(crate::app::Step::Editor) && self.overlay == crate::app::Overlay::None;
        let Some(pb) = self.ed.playing.as_mut().filter(|_| in_editor) else {
            self.stop_play(cx);
            return false;
        };
        let size = pb.size;
        let end = pb.t0 + pb.len;
        match pb.tick() {
            Tick::Waiting => true,
            Tick::Frame { time, frame } => {
                if let Some(img) = frame.and_then(|f| render_image(size, f)) {
                    if let Some(old) = self.ed.play_frame.replace(img) {
                        cx.defer(move |cx| cx.drop_image(old, None));
                    }
                }
                self.follow_playhead(time, cx);
                true
            }
            Tick::Ended => {
                log::info!("preview: played to {end:.2}s");
                self.stop_play(cx);
                self.follow_playhead(end, cx);
                self.request_preview(cx);
                false
            }
            Tick::Failed(msg) => {
                self.stop_play(cx);
                self.notify_user(&msg, true, cx);
                false
            }
        }
    }

    /// Move the playhead during playback: select the clip under it and keep it in view on the timeline.
    fn follow_playhead(&mut self, t: f64, cx: &mut Context<Self>) {
        self.ed.playhead = t;
        if let Some((i, _)) = self.timeline().and_then(|tl| tlops::clip_at(tl, t)) {
            if self.ed.sel_clip != Some(i) {
                self.ed.sel_clip = Some(i);
                self.pick_line_for_clip(cx);
            }
        }
        let view_w = f32::from(self.ed.scroll.bounds().size.width);
        if view_w > 0. {
            let off = self.ed.scroll.offset();
            let x = t as f32 * self.ed.zoom + f32::from(off.x);
            if x > view_w - 40. || x < 0. {
                let new_x = -(t as f32 * self.ed.zoom - 60.).max(0.);
                self.ed.scroll.set_offset(point(px(new_x), off.y));
            }
        }
        cx.notify();
    }
}
