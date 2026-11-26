//! Real editor actions on the root view: playhead, selection, ripple edits with undo, frame preview, narration lines.

use std::path::PathBuf;

use gpui::{Context, ScrollHandle};

use crate::app::AicutApp;
use crate::core::model::{new_id, Timeline, VoiceLine};
use crate::core::{media, timeline as tlops};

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
        }
    }
}

impl AicutApp {
    fn timeline(&self) -> Option<&Timeline> {
        self.project.as_ref().map(|p| &p.timeline)
    }

    /// Change the timeline with undo support, then save.
    pub fn edit_timeline(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Timeline)) {
        let Some(before) = self.timeline().cloned() else { return };
        self.ed.history.record(&before);
        self.edit_project(cx, |p| f(&mut p.timeline));
        self.clamp_editor(cx);
    }

    /// Keep selection and playhead valid after the timeline changed.
    fn clamp_editor(&mut self, cx: &mut Context<Self>) {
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
        self.ed.history.clear();
        self.ed.playhead = 0.;
        self.ed.sel_clip = self.timeline().filter(|t| !t.clips.is_empty()).map(|_| 0);
        self.ed.preview = None;
        self.ed.sel_line = None;
        self.sync_line_input(cx);
        self.request_preview(cx);
    }

    pub fn set_playhead(&mut self, t: f64, cx: &mut Context<Self>) {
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

    // ------------------------------------------------------------------ preview frame

    /// Show the frame under the playhead: cached jpg if we have it, otherwise extract it in the background.
    pub fn request_preview(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_ref() else { return };
        let Some((i, src_t)) = tlops::source_time_at(&p.timeline, self.ed.playhead) else {
            self.ed.preview = None;
            return;
        };
        let clip = &p.timeline.clips[i];
        let Some(asset) = p.assets.iter().find(|a| a.id == clip.asset_id) else { return };
        let key_ms = (src_t * 10.).round() as i64 * 100; // 0.1 s steps
        let out = self.store.asset_cache(&asset.id).join("frames").join(format!("{key_ms:08}.jpg"));
        if out.is_file() {
            self.ed.preview = Some(out);
            self.ed.preview_want = None;
            cx.notify();
            return;
        }
        let at = if asset.kind == crate::core::model::AssetKind::Video { key_ms as f64 / 1000. } else { 0. };
        self.ed.preview_want = Some((asset.path.clone(), asset.id.clone(), at, out));
        self.pump_preview(cx);
    }

    fn pump_preview(&mut self, cx: &mut Context<Self>) {
        if self.ed.preview_busy {
            return;
        }
        let Some((src, _aid, at, out)) = self.ed.preview_want.take() else { return };
        let Some(tools) = self.tools.clone() else { return };
        self.ed.preview_busy = true;
        let job = cx.background_executor().spawn({
            let out = out.clone();
            async move { media::extract_frame(&tools, &src, at, 720, &out).map(|_| out) }
        });
        cx.spawn(async move |this, cx| {
            let r = job.await;
            this.update(cx, |app, cx| {
                app.ed.preview_busy = false;
                if let Ok(path) = r {
                    // Only show it if nothing newer was asked for meanwhile; otherwise fetch the newer one.
                    if app.ed.preview_want.is_none() {
                        app.ed.preview = Some(path);
                    }
                }
                app.pump_preview(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
