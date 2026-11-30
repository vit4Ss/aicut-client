//! Real editor actions on the root view: playhead, selection, ripple edits with undo, frame preview, narration lines.

use base64::Engine as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{point, px, Context, PathPromptOptions, RenderImage, ScrollHandle};

use crate::app::AicutApp;
use crate::core::model::{kind_for_path, new_id, AssetKind, Clip, MusicTrack, Placed, Timeline, VoiceLine};
use crate::core::preview::{Playback, Tick};
use crate::core::{media, timeline as tlops};

/// Preview picture: long side in pixels, and frame rate.
const PLAY_SIZE: u32 = 720;
const PLAY_FPS: u32 = 30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    Playhead,
    /// Dragging clip `clip`'s left / right edge from window x `x0`; `orig` = its (src_in, src_out) then.
    TrimIn { clip: usize, x0: f32, orig: (f64, f64) },
    TrimOut { clip: usize, x0: f32, orig: (f64, f64) },
    /// Pressing on a clip body: becomes a move once the pointer travels a few pixels. `y0` is where the pointer
    /// started (dragged up onto a 画中画 track it leaves the main track, like 剪映) and `grab` how far into the
    /// clip it was pressed (seconds).
    Move { clip: usize, x0: f32, y0: f32, grab: f64, moving: bool },
    /// Dragging narration line `line` along the timeline; `orig` = its start then.
    Line { line: usize, x0: f32, orig: f64, moving: bool },
    /// The bar between the player and the timeline; `orig` = the player row's height then.
    /// A text item moved along the timeline (`orig` = its start) or made longer / shorter (`orig` = its length).
    Text { idx: usize, x0: f32, orig: f64, moving: bool },
    TextEnd { idx: usize, x0: f32, orig: f64, moving: bool },
    /// A 画中画 (`pip`) or sound moved along its track, and to another track by moving up / down (`y0` is
    /// where the pointer started; `orig` its start and track then).
    Placed { pip: bool, idx: usize, x0: f32, y0: f32, orig: (f64, u8), moving: bool },
    /// Its left end dragged (`orig` = start, src_in then) or its right end (`orig.1` = src_out then).
    PlacedIn { pip: bool, idx: usize, x0: f32, orig: (f64, f64) },
    PlacedOut { pip: bool, idx: usize, x0: f32, orig: (f64, f64) },
    /// The zoom slider's knob.
    Zoom,
}

/// Rows of the timeline (with the gap under each): moving a 画中画 / sound up or down by one changes its track.
/// Video tracks are all as tall as the main one, like 剪映.
pub const PIP_ROW: f32 = 54.;
pub const AUDIO_ROW: f32 = 36.;

/// A segment dragged from the 素材 panel onto the timeline.
#[derive(Clone)]
pub struct SegDrag {
    pub asset_id: String,
    pub start: f64,
    pub end: f64,
    pub label: gpui::SharedString,
    pub thumb: Option<PathBuf>,
}

/// The card that follows the pointer while a segment is dragged.
pub struct SegGhost {
    pub label: gpui::SharedString,
    pub thumb: Option<PathBuf>,
    pub bg: gpui::Rgba,
    pub fg: gpui::Rgba,
}

impl gpui::Render for SegGhost {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
        use gpui::{div, img, prelude::*};
        div()
            .p(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .bg(self.bg)
            .shadow_lg()
            .opacity(0.92)
            .when_some(self.thumb.clone(), |d, th| d.child(img(th).w(px(64.)).h(px(36.)).rounded(px(4.)).object_fit(gpui::ObjectFit::Cover)))
            .child(div().pr(px(6.)).text_size(px(12.)).text_color(self.fg).child(self.label.clone()))
    }
}

/// Where a dragged segment was dropped on the timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropOn {
    Main,
    Pip(u8),
    Sound(u8),
}

/// How a click on a clip changes the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    One,
    /// Ctrl-click: add / remove this clip.
    Toggle,
    /// Shift-click: everything from the current clip to this one.
    Range,
}

/// 花字: name, style, colour, 描边, 底色, 阴影, 字体.
#[allow(clippy::type_complexity)]
pub const TEXT_PRESETS: [(&str, crate::core::model::TextStyle, Option<u32>, Option<(u32, f64)>, Option<Option<u32>>, bool, crate::core::model::TextFont); 8] = {
    use crate::core::model::{TextFont as F, TextStyle as S};
    [
        ("白字黑边", S::Title, Some(0xffffff), Some((0x000000, 0.1)), Some(None), false, F::YaHei),
        ("黄字黑边", S::Title, Some(0xffd43b), Some((0x000000, 0.1)), Some(None), false, F::YaHei),
        ("白字红底", S::Title, Some(0xffffff), Some((0x000000, 0.)), Some(Some(0xe5322d)), false, F::YaHei),
        ("黑字黄底", S::Title, Some(0x1a1a1a), Some((0x000000, 0.)), Some(Some(0xffd43b)), false, F::YaHei),
        ("白字黑底", S::Title, Some(0xffffff), Some((0x000000, 0.)), Some(Some(0x111111)), false, F::YaHei),
        ("红字白边", S::Title, Some(0xe5322d), Some((0xffffff, 0.12)), Some(None), false, F::Hei),
        ("综艺描边", S::Title, Some(0xffe14d), Some((0xd6262b, 0.16)), Some(None), true, F::Hei),
        ("楷体投影", S::Title, Some(0xffffff), Some((0x000000, 0.)), Some(None), true, F::Kai),
    ]
};

/// Timeline zoom range, pixels per second.
/// Timeline zoom (pixels a second): the most zoomed in (40 px a frame at 30 fps); zoomed out it goes as far as
/// the whole timeline in view (`zoom_range`), however long it is, but at least to this.
pub const ZOOM_MAX: f32 = 1200.;
pub const ZOOM_MIN: f32 = 8.;

/// Snap distance on the timeline, in pixels.
const SNAP_PX: f32 = 8.;

pub struct EditState {
    pub playhead: f64,
    /// The clip the properties panel shows (the last one clicked).
    pub sel_clip: Option<usize>,
    /// Other selected clips (Ctrl / Shift click); `sel_clip` is always selected too.
    pub sel_more: std::collections::BTreeSet<usize>,
    /// Ctrl+C: clips to paste.
    pub clipboard: Vec<crate::core::model::Clip>,
    /// While a clip is dragged: the boundary it would drop at, and the pointer's timeline x.
    pub drop_at: Option<usize>,
    /// A main clip dragged up onto 画中画 track N (N past the last: a new track); a 画中画 dragged down onto the
    /// main track.
    pub drop_track: Option<u8>,
    pub drop_main: bool,
    pub drag_t: f64,
    /// A snap line shown while dragging (timeline seconds).
    pub snap_at: Option<f64>,
    /// Extra height the user gave the player row by dragging the splitter (pixels, may be negative).
    /// Where the timeline panel starts (x in the window), set while drawing it: pointer x → time.
    pub tl_x: std::cell::Cell<f32>,
    /// The timeline's visible width (px), set while drawing: how far it can zoom out.
    pub tl_view_w: std::cell::Cell<f32>,
    /// Properties pane tab: 0 镜头与旁白, 1 画面, 2 速度与声音.
    pub prop_tab: usize,
    /// The cut whose 转场 the properties pane shows (index of the clip after it).
    pub sel_transition: Option<usize>,
    /// The text item the properties pane shows.
    pub sel_text: Option<usize>,
    /// The 配乐 is selected (its properties: 踩点, 更换, 移除).
    pub sel_music: bool,
    /// 自动吸附: edges and the playhead snap to cuts, beats and other items.
    pub snap_on: bool,
    /// Where the zoom slider is in the window (x, width), set while drawing it.
    pub zoom_track: std::rc::Rc<std::cell::Cell<(f32, f32)>>,
    /// The 字幕 (caption) the properties pane shows.
    pub sel_caption: Option<usize>,
    /// The 画中画 (true) or sound (false) the properties pane shows.
    pub sel_placed: Option<(bool, usize)>,
    /// Show 抖音's text and button areas over the player.
    pub safe_area: bool,
    /// The 比例 menu under the player is open; when it last closed (a press on its button then must not reopen it).
    pub aspect_menu: bool,
    pub aspect_menu_closed: Option<std::time::Instant>,
    /// Pixels per second on the timeline.
    pub zoom: f32,
    pub history: tlops::History,
    pub drag: Option<Drag>,
    /// Keep the original clip for each linked item throughout a main-track edge drag.
    trim_anchors: Vec<tlops::Anchor>,
    pub scroll: ScrollHandle,
    /// Frame shown in the player, and the frame we want next.
    pub preview: Option<PathBuf>,
    pub preview_want: Option<(PathBuf, String, f64, PathBuf)>,
    pub preview_busy: bool,
    /// Voice line whose text is in the narration input.
    pub sel_line: Option<usize>,
    /// A click on the narration lane, as opposed to a main clip with a narration line in its inspector.
    pub voice_picked: bool,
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
    /// 倒放 being made: the clip's id and how far it is (0–1).
    pub reversing: Option<(String, f32)>,
    /// 定格 being taken.
    pub freezing: bool,
    /// The 裁剪 dialog, while open.
    pub crop: Option<CropEdit>,
    /// 画中画 pictures under the playhead while paused (id, picture), drawn over the main one.
    pub scrub_pips: Vec<(String, Arc<RenderImage>)>,
    /// Dragging in the player: the selected 画中画 or the main picture.
    pub pdrag: Option<PlayerDrag>,
    pub pdrag_moved: bool,
}

/// A drag in the paused player (one undo step per drag).
#[derive(Clone, Copy, Debug)]
pub enum PlayerDrag {
    /// Move the selected 画中画: pointer start, its centre then, the frame size in px.
    PipMove { x0: f32, y0: f32, orig: (f64, f64), frame: (f32, f32) },
    /// Resize it from a corner: the centre in window px and the distance to the pointer at the start.
    PipScale { cx: f32, cy: f32, d0: f32, orig: f64 },
    /// Pan the main picture: pointer start, its pan then, and how far the picture overhangs the frame (px).
    MainPan { x0: f32, y0: f32, orig: (f64, f64), over: (f32, f32) },
    /// Zoom it from a corner, around the frame's centre.
    MainZoom { cx: f32, cy: f32, d0: f32, orig: f64 },
}

/// The 裁剪 dialog: which clip, the rectangle (shares of the shown picture), a fixed shape or free, the
/// picture (mirrored and turned, not cropped) and its size, and what is being dragged.
pub struct CropEdit {
    pub clip: usize,
    pub rect: [f64; 4],
    /// Width ÷ height of the crop in pixels; None = 自由.
    pub ratio: Option<f64>,
    pub frame: Option<Arc<RenderImage>>,
    pub size: (u32, u32),
    pub drag: Option<CropDrag>,
}

#[derive(Clone, Copy, Debug)]
pub struct CropDrag {
    /// 0–3 corners (left-top, right-top, right-bottom, left-bottom), 4–7 edges (top, right, bottom, left), 8 the
    /// whole rectangle.
    pub handle: u8,
    /// Pointer position when the drag began (window px) and the rectangle then.
    pub x0: f32,
    pub y0: f32,
    pub start: [f64; 4],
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
            sel_more: Default::default(),
            clipboard: Vec::new(),
            drop_at: None,
            drop_track: None,
            drop_main: false,
            drag_t: 0.,
            snap_at: None,
            tl_x: Default::default(),
            tl_view_w: std::cell::Cell::new(1000.),
            prop_tab: 0,
            sel_transition: None,
            sel_text: None,
            sel_music: false,
            snap_on: true,
            zoom_track: Default::default(),
            sel_caption: None,
            sel_placed: None,
            safe_area: false,
            aspect_menu: false,
            aspect_menu_closed: None,
            zoom: 80.,
            history: Default::default(),
            drag: None,
            trim_anchors: Vec::new(),
            scroll: ScrollHandle::new(),
            preview: None,
            preview_want: None,
            preview_busy: false,
            sel_line: None,
            voice_picked: false,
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
            reversing: None,
            freezing: false,
            crop: None,
            scrub_pips: Vec::new(),
            pdrag: None,
            pdrag_moved: false,
            decoders: Default::default(),
        }
    }
}

impl EditState {
    pub fn clear_item_selection(&mut self) {
        self.sel_transition = None;
        self.sel_text = None;
        self.sel_placed = None;
        self.sel_caption = None;
        self.sel_music = false;
        self.voice_picked = false;
    }

    fn split_target(&self) -> Option<tlops::SplitTarget> {
        use tlops::SplitTarget::*;
        if self.sel_music || self.voice_picked || self.sel_transition.is_some() {
            None
        } else if let Some(i) = self.sel_caption {
            Some(Caption(i))
        } else if let Some(i) = self.sel_text {
            Some(Text(i))
        } else {
            Some(match self.sel_placed {
                Some((true, i)) => Overlay(i),
                Some((false, i)) => Sound(i),
                None => Main,
            })
        }
    }

    /// History restores entire lists. An inspector must stay with its item, even when its index changes.
    fn restore_selection(&mut self, old: &Timeline, new: &Timeline) {
        fn locate<T>(old: &[T], new: &[T], index: usize, id: fn(&T) -> &str) -> Option<usize> {
            let name = id(old.get(index)?);
            new.iter().position(|item| id(item) == name)
        }
        let clip = |i| locate(&old.clips, &new.clips, i, |c| &c.id);
        let under_head = |tl: &Timeline| tlops::clip_at(tl, self.playhead).map(|(i, _)| i);
        self.sel_clip = if self.sel_clip == under_head(old) { under_head(new) } else { self.sel_clip.and_then(clip) };
        self.sel_more = self.sel_more.iter().copied().filter_map(clip).filter(|i| Some(*i) != self.sel_clip).collect();
        self.sel_transition = self.sel_transition.and_then(clip).filter(|&i| i > 0);
        self.sel_caption = self.sel_caption.and_then(|i| locate(&old.captions, &new.captions, i, |x| &x.id));
        self.sel_text = self.sel_text.and_then(|i| locate(&old.texts, &new.texts, i, |x| &x.id));
        self.sel_placed = self.sel_placed.and_then(|(pip, i)| {
            let (from, to) = if pip { (&old.overlays, &new.overlays) } else { (&old.sounds, &new.sounds) };
            locate(from, to, i, |x| &x.id).map(|index| (pip, index))
        });
        self.sel_line = self.sel_line.and_then(|i| locate(&old.voice, &new.voice, i, |x| &x.id));
        self.voice_picked &= self.sel_line.is_some();
        self.sel_music &= new.music.is_some();
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    use crate::core::model::Caption;
    use tlops::SplitTarget;

    #[test]
    fn splitting_and_restoring_a_caption_keeps_the_inspector_on_that_caption() {
        let mut old = Timeline::default();
        old.captions = vec![
            Caption { id: "opening".into(), start: 0., end: 2., text: "开场".into() },
            Caption { id: "next".into(), start: 2., end: 3., text: "下一句".into() },
        ];
        let mut ed = EditState::default();
        ed.sel_caption = Some(0);
        let mut split = old.clone();
        let right = tlops::split_item(&mut split, ed.split_target().unwrap(), 1.).unwrap();
        ed.sel_caption = Some(right);
        ed.restore_selection(&split, &old);
        assert_eq!(ed.split_target(), Some(SplitTarget::Caption(0)));
        ed.restore_selection(&old, &split);
        assert_eq!(ed.split_target(), Some(SplitTarget::Caption(right)));
        assert_eq!(split.captions[right].id, "opening");
        ed.clear_item_selection();
        assert_eq!(ed.split_target(), Some(SplitTarget::Main));
        ed.voice_picked = true;
        assert!(ed.split_target().is_none());
        ed.clear_item_selection();
        ed.sel_music = true;
        assert!(ed.split_target().is_none());
    }
}

/// Wrap a BGRA frame from the preview decoder as an image GPUI can draw.
pub(crate) fn render_image(size: (u32, u32), bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    let buf = image::RgbaImage::from_raw(size.0, size.1, bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

impl AicutApp {
    pub fn timeline(&self) -> Option<&Timeline> {
        self.project.as_ref().map(|p| &p.timeline)
    }

    /// Change the timeline as one undo step named `label`, then save.
    pub fn edit_timeline(&mut self, label: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut Timeline)) {
        self.try_edit_timeline(label, cx, |tl| Ok(f(tl)));
    }

    /// A refused edit must leave the saved project and both sides of the undo history alone.
    fn try_edit_timeline<T>(&mut self, label: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut Timeline) -> Result<T, &'static str>) -> Option<T> {
        let before = &self.project.as_ref()?.timeline;
        let mut next = before.clone();
        let result = match f(&mut next) {
            Ok(result) => result,
            Err(message) => {
                self.notify_user(message, true, cx);
                return None;
            }
        };
        if !before.unlinked && !next.unlinked {
            tlops::relink(&mut next, &mut tlops::anchors(before));
        }
        self.ed.history.record(before, label);
        self.stop_play(cx);
        self.edit_project(cx, |p| p.timeline = next);
        self.clamp_editor(cx);
        Some(result)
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
        self.ed.sel_more.retain(|&i| i < n);
        self.ed.playhead = self.ed.playhead.clamp(0., total);
        self.request_preview(cx);
        cx.notify();
    }

    pub fn reset_editor(&mut self, cx: &mut Context<Self>) {
        self.stop_play(cx);
        self.ed.history.clear();
        self.ed.clear_item_selection();
        self.ed.drag = None;
        self.ed.trim_anchors.clear();
        self.ed.playhead = 0.;
        self.ed.sel_clip = self.timeline().filter(|t| !t.clips.is_empty()).map(|_| 0);
        self.ed.sel_more.clear();
        self.ed.preview = None;
        if let Some(old) = self.ed.scrub_frame.take() {
            crate::ui::release_image(old, cx);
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
            if self.ed.sel_clip != Some(i) && self.ed.sel_more.is_empty() {
                self.ed.sel_clip = Some(i);
                if !self.ed.voice_picked {
                    self.pick_line_for_clip(cx);
                }
            }
        }
        self.request_preview(cx);
        cx.notify();
    }

    /// All selected clips, in timeline order.
    pub fn selected(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.ed.sel_more.iter().copied().chain(self.ed.sel_clip).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    pub fn select_clip(&mut self, i: usize, cx: &mut Context<Self>) {
        self.pick_clip(i, Pick::One, cx)
    }

    pub fn pick_clip(&mut self, i: usize, how: Pick, cx: &mut Context<Self>) {
        let Some(tl) = self.timeline() else { return };
        if i >= tl.clips.len() {
            return;
        }
        self.ed.clear_item_selection();
        match how {
            Pick::One => self.ed.sel_more.clear(),
            Pick::Toggle => {
                if self.ed.sel_clip == Some(i) || self.ed.sel_more.contains(&i) {
                    self.ed.sel_more.remove(&i);
                    if self.ed.sel_clip == Some(i) {
                        self.ed.sel_clip = self.ed.sel_more.iter().next_back().copied();
                        if let Some(j) = self.ed.sel_clip {
                            self.ed.sel_more.remove(&j);
                        }
                    }
                    cx.notify();
                    return;
                }
                if let Some(j) = self.ed.sel_clip {
                    self.ed.sel_more.insert(j);
                }
            }
            Pick::Range => {
                let from = self.ed.sel_clip.unwrap_or(i);
                self.ed.sel_more = (from.min(i)..=from.max(i)).collect();
            }
        }
        let tl = self.timeline().unwrap();
        let start = tlops::starts(tl)[i];
        self.stop_play(cx);
        let tl = self.timeline().unwrap();
        let into = (tl.clips[i].duration() * 0.3).min(0.5);
        self.ed.sel_clip = Some(i);
        self.ed.sel_more.remove(&i);
        // Put the playhead a little into the clip so the preview shows it.
        self.ed.playhead = start + into;
        self.pick_line_for_clip(cx);
        self.request_preview(cx);
        cx.notify();
    }

    /// Select clip `i` without moving the playhead (a click on its picture in the player).
    pub fn select_clip_here(&mut self, i: usize, cx: &mut Context<Self>) {
        self.ed.clear_item_selection();
        self.ed.sel_clip = Some(i);
        self.ed.sel_more.clear();
        self.pick_line_for_clip(cx);
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let n = self.timeline().map(|t| t.clips.len()).unwrap_or(0);
        if n == 0 {
            return;
        }
        self.ed.clear_item_selection();
        self.ed.sel_more = (0..n).collect();
        let keep = self.ed.sel_clip.unwrap_or(0);
        self.ed.sel_clip = Some(keep);
        self.ed.sel_more.remove(&keep);
        cx.notify();
    }

    fn selected_locked(&mut self, cx: &mut Context<Self>) -> bool {
        let locked = self.ed.sel_clip.and_then(|i| self.timeline().and_then(|t| t.clips.get(i))).is_some_and(|c| c.locked);
        if locked {
            self.notify_user(t!("这个镜头已锁定，先解锁才能改画面（旁白仍可编辑）"), true, cx);
        }
        locked
    }

    pub fn split_at_playhead(&mut self, cx: &mut Context<Self>) {
        use tlops::SplitTarget::*;
        let at = self.ed.playhead;
        let Some(target) = self.ed.split_target() else {
            return self.notify_user(t!("所选内容不支持分割"), true, cx);
        };
        let Some(right) = self.try_edit_timeline(t!("分割"), cx, |tl| tlops::split_item(tl, target, at)) else { return };
        match target {
            Main => self.select_clip_here(right, cx),
            Overlay(_) => self.pick_placed(true, right, cx),
            Sound(_) => self.pick_placed(false, right, cx),
            Text(_) => self.pick_text(right, cx),
            Caption(_) => self.pick_caption(right, cx),
        }
    }

    pub fn join_at_cut(&mut self, right: usize, cx: &mut Context<Self>) {
        let Some(left) = self.try_edit_timeline(t!("合并连续镜头"), cx, |tl| tlops::join_at_cut(tl, right)) else { return };
        self.select_clip_here(left, cx);
    }

    pub fn join_selected_cut(&mut self, cx: &mut Context<Self>) {
        let right = if self.ed.split_target() == Some(tlops::SplitTarget::Main) && self.ed.sel_more.is_empty() {
            self.ed.sel_clip
        } else {
            self.ed.sel_transition
        };
        match right {
            Some(i) if i > 0 => self.join_at_cut(i, cx),
            _ => self.notify_user(t!("请先选中主轨上的切点"), true, cx),
        }
    }

    /// Delete every selected clip (locked ones stay); the rest close up.
    pub fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if self.ed.sel_text.is_some() {
            return self.delete_text(cx);
        }
        if self.ed.sel_caption.is_some() {
            return self.delete_caption(cx);
        }
        if let Some((pip, k)) = self.ed.sel_placed {
            return self.delete_placed(pip, k, cx);
        }
        if self.ed.sel_music {
            if !self.track_locked("music", cx) {
                self.ed.sel_music = false;
                self.remove_music(cx);
            }
            return;
        }
        if self.ed.voice_picked {
            if !self.track_locked("voice", cx) {
                self.ed.voice_picked = false;
                self.delete_line(cx);
            }
            return;
        }
        if self.track_locked("main", cx) {
            return;
        }
        if let Some(i) = self.ed.sel_transition {
            if self.timeline().and_then(|t| t.clips.get(i)).is_some_and(|c| !c.locked && c.transition.is_some()) {
                self.set_transition(i, None, false, cx);
            }
            return;
        }
        let sel = self.selected();
        if sel.is_empty() {
            return;
        }
        let locked = sel.iter().filter(|&&i| self.timeline().and_then(|t| t.clips.get(i)).is_some_and(|c| c.locked)).count();
        if locked == sel.len() {
            self.selected_locked(cx);
            return;
        }
        let first = sel[0];
        let label = if sel.len() > 1 { t!("删除 {n} 个镜头", n = sel.len() - locked) } else { t!("删除镜头").to_string() };
        self.edit_timeline(&label, cx, |tl| {
            tlops::remove_many(tl, &sel);
        });
        self.ed.sel_more.clear();
        let n = self.timeline().map(|t| t.clips.len()).unwrap_or(0);
        self.ed.sel_clip = if n == 0 { None } else { Some(first.min(n - 1)) };
        if locked > 0 {
            self.notify_user(t!("{locked} 个锁定的镜头没有删除", locked = locked), false, cx);
        }
        cx.notify();
    }

    pub fn move_selected(&mut self, dir: i32, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        let mut to = i;
        self.edit_timeline(t!("移动镜头"), cx, |tl| to = tlops::shift(tl, i, dir));
        self.select_clip(to, cx);
    }

    pub fn toggle_lock(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        self.edit_timeline(t!("锁定镜头"), cx, |tl| {
            if let Some(c) = tl.clips.get_mut(i) {
                c.locked = !c.locked;
                c.by_ai = false; // locking it is a decision about it
            }
        });
    }

    /// Ctrl+C: remember the selected clips.
    pub fn copy_selected(&mut self, cx: &mut Context<Self>) {
        let sel = self.selected();
        let Some(tl) = self.timeline() else { return };
        self.ed.clipboard = sel.iter().filter_map(|&i| tl.clips.get(i).cloned()).collect();
        if !self.ed.clipboard.is_empty() {
            self.notify_user(t!("已复制 {n} 个镜头，Ctrl+V 粘贴到选中镜头后面", n = self.ed.clipboard.len()), false, cx);
        }
    }

    /// Ctrl+V: the copied clips go after the selected clip (or at the end).
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if self.ed.clipboard.is_empty() {
            return;
        }
        let clips = self.ed.clipboard.clone();
        let at = self.selected().last().map(|i| i + 1).unwrap_or(usize::MAX);
        let mut r = 0..0;
        self.edit_timeline(t!("粘贴"), cx, |tl| r = tlops::insert_clips(tl, at, &clips));
        self.ed.sel_more = r.clone().collect();
        if let Some(last) = r.clone().last() {
            self.ed.sel_more.remove(&last);
            self.select_after_edit(last, cx);
        }
    }

    /// Ctrl+D: a copy of the selected clips right after them.
    pub fn duplicate(&mut self, cx: &mut Context<Self>) {
        let keep = std::mem::take(&mut self.ed.clipboard);
        self.copy_quiet();
        self.paste(cx);
        self.ed.clipboard = keep;
    }

    fn copy_quiet(&mut self) {
        let sel = self.selected();
        if let Some(tl) = self.timeline() {
            self.ed.clipboard = sel.iter().filter_map(|&i| tl.clips.get(i).cloned()).collect();
        }
    }

    fn select_after_edit(&mut self, i: usize, cx: &mut Context<Self>) {
        self.ed.sel_clip = Some(i);
        if let Some(start) = self.timeline().map(|tl| tlops::starts(tl)[i]) {
            self.ed.playhead = start + 0.05;
        }
        self.request_preview(cx);
        cx.notify();
    }

    /// Change the picture / speed / sound settings of every selected clip as one undo step. Changing a clip
    /// AI placed counts as reviewing it.
    pub fn set_look(&mut self, label: &str, cx: &mut Context<Self>, f: impl Fn(&mut crate::core::model::ClipLook)) {
        let sel = self.selected();
        if sel.is_empty() {
            return;
        }
        let keep = self.ed.playhead;
        let first = sel[0];
        let old_start = self.timeline().map(|tl| tlops::starts(tl)[first]).unwrap_or(0.);
        let into = (keep - old_start).max(0.);
        self.edit_timeline(label, cx, |tl| {
            for &i in &sel {
                if let Some(c) = tl.clips.get_mut(i) {
                    f(&mut c.look);
                    c.look.speed = c.look.speed(); // keep it in range
                    c.by_ai = false;
                }
            }
        });
        // a speed change moves everything after it: keep the playhead in the first changed clip
        if let Some((s, d)) = self.timeline().map(|tl| (tlops::starts(tl)[first], tl.clips[first].duration())) {
            self.ed.playhead = s + into.min((d - 0.01).max(0.));
        }
        self.request_preview(cx);
        cx.notify();
    }

    // ------------------------------------------------------------------ other tracks

    /// A segment from the 素材 panel dropped on the timeline at `t`: into the main track at the nearest cut,
    /// or onto a 画中画 / 音频 track (a new one when dropped on the empty row).
    pub fn drop_segment(&mut self, d: SegDrag, on: DropOn, t: f64, cx: &mut Context<Self>) {
        let Some(a) = self.project.as_ref().and_then(|p| p.assets.iter().find(|a| a.id == d.asset_id)).cloned() else { return };
        // the whole segment, like 剪映 (a 2-hour file stays 2 hours; it is cut on the timeline)
        let end = d.end.max(d.start + tlops::MIN_CLIP);
        log::info!("dropped {} on {on:?} at {t:.2}", a.name);
        match on {
            DropOn::Main => {
                if a.kind == AssetKind::Audio {
                    return self.notify_user(t!("声音请拖到下面的音频轨"), true, cx);
                }
                if self.track_locked("main", cx) {
                    return;
                }
                let at = self.timeline().map(|tl| tlops::drop_index(tl, t)).unwrap_or(0);
                let clip = crate::core::model::Clip { id: new_id("c"), asset_id: a.id.clone(), src_in: d.start, src_out: end, locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None };
                self.edit_timeline(t!("添加片段"), cx, |tl| tl.clips.insert(at.min(tl.clips.len()), clip));
                self.select_clip(at, cx);
                self.request_preview(cx);
            }
            DropOn::Pip(tr) => {
                if a.kind == AssetKind::Audio {
                    return self.notify_user(t!("声音请拖到下面的音频轨"), true, cx);
                }
                self.add_placed(true, a.id.clone(), d.start, end, t, Some(tr), cx);
            }
            DropOn::Sound(tr) => {
                if a.kind == AssetKind::Image || (a.kind == AssetKind::Video && !a.has_audio) {
                    return self.notify_user(t!("这段没有声音"), true, cx);
                }
                self.add_placed(false, a.id.clone(), d.start, d.end.max(d.start + tlops::MIN_CLIP), t, Some(tr), cx);
            }
        }
        self.refresh_projects();
    }

    /// A track switched to 锁定: say so and refuse.
    pub fn track_locked(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let locked = self.timeline().is_some_and(|tl| tl.track(key).locked);
        if locked {
            self.notify_user(t!("这条轨道已锁定，点轨道左边的锁解开"), true, cx);
        }
        locked
    }

    /// 静音 / 隐藏 / 锁定 a whole track (`what`: 0 静音, 1 隐藏, 2 锁定).
    pub fn toggle_track(&mut self, key: String, what: u8, cx: &mut Context<Self>) {
        let label = [t!("轨道静音"), t!("隐藏轨道"), t!("锁定轨道")][what.min(2) as usize];
        self.edit_timeline(label, cx, |tl| {
            let st = tl.tracks.entry(key).or_default();
            match what {
                0 => st.muted = !st.muted,
                1 => st.hidden = !st.hidden,
                _ => st.locked = !st.locked,
            }
        });
        self.request_preview(cx);
    }

    /// A drag starts in the paused player (one undo step for the whole drag).
    pub fn start_player_drag(&mut self, d: PlayerDrag, cx: &mut Context<Self>) {
        self.stop_play(cx);
        let label = match d {
            PlayerDrag::PipMove { .. } => t!("移动画中画"),
            PlayerDrag::PipScale { .. } => t!("调整画中画大小"),
            PlayerDrag::MainPan { .. } => t!("调整位置"),
            PlayerDrag::MainZoom { .. } => t!("放大画面"),
        };
        if let Some(tl) = self.timeline().cloned() {
            self.ed.history.record(&tl, label);
        }
        self.ed.pdrag = Some(d);
        self.ed.pdrag_moved = false;
        cx.notify();
    }

    pub fn player_drag_to(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(d) = self.ed.pdrag else { return };
        let dist = |cx_: f32, cy_: f32| ((x - cx_).powi(2) + (y - cy_).powi(2)).sqrt();
        let pip = self.ed.sel_placed.filter(|s| s.0).map(|s| s.1);
        let clip = self.timeline().and_then(|tl| tlops::clip_at(tl, self.ed.playhead)).map(|(i, _)| i);
        self.ed.pdrag_moved = true;
        self.edit_project(cx, |p| {
            let tl = &mut p.timeline;
            match d {
                PlayerDrag::PipMove { x0, y0, orig, frame } => {
                    if let Some(o) = pip.and_then(|k| tl.overlays.get_mut(k)) {
                        o.x = (orig.0 + ((x - x0) / frame.0.max(1.)) as f64).clamp(-0.5, 1.5);
                        o.y = (orig.1 + ((y - y0) / frame.1.max(1.)) as f64).clamp(-0.5, 1.5);
                    }
                }
                PlayerDrag::PipScale { cx: c0, cy: c1, d0, orig } => {
                    if let Some(o) = pip.and_then(|k| tl.overlays.get_mut(k)) {
                        o.scale = (orig * (dist(c0, c1) / d0.max(1.)) as f64).clamp(0.05, 4.);
                    }
                }
                PlayerDrag::MainPan { x0, y0, orig, over } => {
                    if let Some(c) = clip.and_then(|i| tl.clips.get_mut(i)) {
                        // the picture follows the pointer: its left edge moves (frame − picture) / 2 per unit of pan
                        if over.0.abs() > 1. {
                            c.look.pan_x = (orig.0 + ((x - x0) * 2. / over.0) as f64).clamp(-1., 1.);
                        }
                        if over.1.abs() > 1. {
                            c.look.pan_y = (orig.1 + ((y - y0) * 2. / over.1) as f64).clamp(-1., 1.);
                        }
                        c.by_ai = false;
                    }
                }
                PlayerDrag::MainZoom { cx: c0, cy: c1, d0, orig } => {
                    if let Some(c) = clip.and_then(|i| tl.clips.get_mut(i)) {
                        c.look.zoom = (orig * (dist(c0, c1) / d0.max(1.)) as f64).clamp(1., 3.);
                        c.by_ai = false;
                    }
                }
            }
        });
        cx.notify();
    }

    pub fn end_player_drag(&mut self, cx: &mut Context<Self>) {
        if self.ed.pdrag.take().is_none() {
            return;
        }
        if !self.ed.pdrag_moved {
            self.ed.history.pop_last();
        }
        self.request_preview(cx);
        cx.notify();
    }

    /// 踩点: find the 配乐's beats (in the background) and mark them on its track; edges snap to them.
    pub fn detect_beats(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.timeline().and_then(|t| t.music.clone()) else {
            return self.notify_user(t!("先选一段配乐"), true, cx);
        };
        let (Some(path), Some(tools)) = (m.path.clone().filter(|f| f.is_file()), self.tools.clone()) else {
            return self.notify_user(t!("配乐文件找不到了"), true, cx);
        };
        let total = self.timeline().map(|t| t.duration()).unwrap_or(60.);
        self.notify_user(t!("正在找节拍…"), false, cx);
        let job = cx.background_executor().spawn(async move { crate::core::beats::detect(&tools, &path, total + 1.) });
        cx.spawn(async move |this, cx| {
            let r = job.await;
            this.update(cx, |app, cx| match r {
                Ok(b) if b.len() >= 2 => {
                    let bpm = 60. / ((b[b.len() - 1] - b[0]) / (b.len() - 1) as f64);
                    let n = b.len();
                    app.edit_timeline(t!("踩点"), cx, |tl| {
                        if let Some(m) = tl.music.as_mut() {
                            m.beats = b;
                        }
                    });
                    app.notify_user(t!("找到 {n} 个节拍点（约 {bpm} BPM），拖镜头边缘会吸附到节拍；也可以「按节拍对齐镜头」", n = n, bpm = format!("{bpm:.0}")), false, cx);
                }
                Ok(_) => app.notify_user(t!("这段音乐里没找到清楚的节拍"), true, cx),
                Err(e) => app.notify_user(format!("{e:#}"), true, cx),
            })
            .ok();
        })
        .detach();
    }

    /// 按节拍对齐镜头: every cut moves to the nearest beat (the clip before it gets longer or shorter, what follows
    /// moves with it), as long as no clip gets shorter than half of what it was.
    pub fn align_to_beats(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_ref() else { return };
        let Some(beats) = p.timeline.music.as_ref().map(|m| m.beats.clone()).filter(|b| b.len() >= 2) else {
            return self.notify_user(t!("先给配乐「踩点」"), true, cx);
        };
        if p.timeline.track("main").locked {
            return self.notify_user(t!("主轨已锁定"), true, cx);
        }
        let lens: Vec<f64> = p.timeline.clips.iter().map(|c| tlops::source_len(p, &c.asset_id)).collect();
        let mut moved = 0;
        self.edit_timeline(t!("按节拍对齐镜头"), cx, |tl| {
            for i in 0..tl.clips.len().saturating_sub(1) {
                if tl.clips[i].locked {
                    continue;
                }
                let cut = tlops::starts(tl)[i + 1];
                let d = tl.clips[i].duration();
                let Some(&b) = beats.iter().min_by(|a, b| (*a - cut).abs().total_cmp(&(*b - cut).abs())) else { continue };
                let delta = b - cut;
                if delta.abs() < 0.01 || d + delta < (d * 0.5).max(tlops::MIN_CLIP) {
                    continue;
                }
                let applied = tlops::trim_out(tl, i, delta, lens[i]);
                if applied.abs() > 1e-6 {
                    moved += 1;
                }
            }
        });
        self.notify_user(if moved > 0 { t!("{moved} 个切点对齐到了节拍上", moved = moved) } else { t!("切点已经在节拍上了").to_string() }, false, cx);
        self.request_preview(cx);
    }

    /// 音效: one of AICut's own effects at the playhead, on a free audio track.
    pub fn add_sfx(&mut self, k: usize, cx: &mut Context<Self>) {
        let Some(tools) = self.tools.clone() else { return };
        let Some((_, len, _)) = crate::core::sfx::EFFECTS.get(k).copied() else { return };
        let dir = self.store.cache_dir.join("音效");
        let file = match crate::core::sfx::file(&tools, &dir, k) {
            Ok(f) => f,
            Err(e) => return self.notify_user(format!("{e:#}"), true, cx),
        };
        // one project asset per effect
        let existing = self.project.as_ref().and_then(|p| p.assets.iter().find(|a| a.path == file)).map(|a| a.id.clone());
        let aid = match existing {
            Some(id) => id,
            None => {
                let Ok(mut a) = media::new_asset(&file) else { return };
                a.has_audio = true;
                a.duration = len;
                let id = a.id.clone();
                self.edit_project(cx, |p| p.assets.push(a));
                self.kick_analysis(cx);
                id
            }
        };
        let at = self.ed.playhead;
        self.add_placed(false, aid, 0., len, at, None, cx);
    }

    /// 导入 LUT: a .cube file, copied into the project folder (「LUT」), on the selected clips.
    pub fn pick_lut(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("选择 LUT（.cube）").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |app, cx| {
                        let ok = std::fs::read_to_string(&path).ok().and_then(|t| crate::core::decode::read_cube(&t)).is_some();
                        if !ok {
                            return app.notify_user(t!("读不了这个 LUT：请选 .cube 格式的 3D LUT"), true, cx);
                        }
                        let Some(pid) = app.project.as_ref().map(|p| p.id.clone()) else { return };
                        let dir = app.store.project_dir(&pid).join("LUT");
                        let dest = dir.join(path.file_name().unwrap_or_default());
                        if std::fs::create_dir_all(&dir).and_then(|_| if dest != path { std::fs::copy(&path, &dest).map(|_| ()) } else { Ok(()) }).is_err() {
                            return app.notify_user(t!("LUT 复制不进项目文件夹"), true, cx);
                        }
                        app.set_look("LUT", cx, move |l| l.lut = Some(dest.clone()));
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// 封面: a frame of the cut (its time), a picture, or none.
    pub fn set_cover(&mut self, c: Option<crate::core::model::Cover>, cx: &mut Context<Self>) {
        self.edit_timeline(if c.is_some() { t!("设置封面") } else { t!("去掉封面") }, cx, |tl| tl.cover = c);
        cx.notify();
    }

    pub fn pick_cover_image(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("选择封面图片").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |app, cx| {
                        if kind_for_path(&path) != Some(AssetKind::Image) {
                            return app.notify_user(t!("请选一张图片（jpg、png、webp）"), true, cx);
                        }
                        app.set_cover(Some(crate::core::model::Cover::Image(path)), cx);
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// 联动 on / off.
    pub fn toggle_linked(&mut self, cx: &mut Context<Self>) {
        let on = self.timeline().is_some_and(|tl| tl.unlinked);
        self.edit_timeline(if on { t!("打开联动") } else { t!("关闭联动") }, cx, |tl| tl.unlinked = !tl.unlinked);
        self.notify_user(if on { t!("联动已打开：字幕、文字、画中画和声音跟随镜头") } else { t!("联动已关闭：移动主轨的镜头时，其他轨道不动") }, false, cx);
    }

    /// Put a piece of an asset on a 画中画 (`pip`) or 音频 track at `at` seconds: on `track` if it fits there,
    /// else on the first free track. Selected afterwards.
    pub fn add_placed(&mut self, pip: bool, asset_id: String, src_in: f64, src_out: f64, at: f64, track: Option<u8>, cx: &mut Context<Self>) {
        let Some(tl) = self.timeline() else { return };
        let total = tl.duration();
        if total <= 0. {
            return self.notify_user(t!("先在主轨放一个镜头"), true, cx);
        }
        let at = at.clamp(0., (total - 0.1).max(0.));
        let len = (src_out - src_in).min(total - at).max(0.2);
        let list = if pip { &tl.overlays } else { &tl.sounds };
        let probe = crate::core::model::Placed::new(&asset_id, 1, at, src_in, src_in + len);
        let track = match track {
            Some(tr) if tlops::fits(list, &probe.id, tr, at, len) => tr,
            _ => tlops::free_track(list, at, len, None),
        };
        let key = if pip { crate::core::model::pip_key(track) } else { crate::core::model::audio_key(track) };
        if self.track_locked(&key, cx) {
            return;
        }
        let mut item = probe;
        item.track = track;
        let mut idx = 0;
        self.edit_timeline(if pip { t!("添加画中画") } else { t!("添加声音") }, cx, |tl| {
            let list = if pip { &mut tl.overlays } else { &mut tl.sounds };
            list.push(item);
            idx = list.len() - 1;
        });
        self.pick_placed(pip, idx, cx);
        self.request_preview(cx);
    }

    pub fn pick_placed(&mut self, pip: bool, idx: usize, cx: &mut Context<Self>) {
        self.ed.clear_item_selection();
        self.ed.sel_placed = Some((pip, idx));
        self.ed.sel_more.clear();
        cx.notify();
    }

    pub fn delete_placed(&mut self, pip: bool, idx: usize, cx: &mut Context<Self>) {
        let Some(tr) = self.timeline().and_then(|tl| if pip { tl.overlays.get(idx) } else { tl.sounds.get(idx) }).map(|o| o.track) else { return };
        let key = if pip { crate::core::model::pip_key(tr) } else { crate::core::model::audio_key(tr) };
        if self.track_locked(&key, cx) {
            return;
        }
        self.edit_timeline(if pip { t!("删除画中画") } else { t!("删除声音") }, cx, |tl| {
            let list = if pip { &mut tl.overlays } else { &mut tl.sounds };
            if idx < list.len() {
                list.remove(idx);
            }
        });
        self.ed.sel_placed = None;
        self.request_preview(cx);
    }

    /// Change the selected 画中画 / sound (one undo step).
    pub fn set_placed(&mut self, label: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut crate::core::model::Placed)) {
        let Some((pip, idx)) = self.ed.sel_placed else { return };
        self.edit_timeline(label, cx, |tl| {
            let list = if pip { &mut tl.overlays } else { &mut tl.sounds };
            if let Some(o) = list.get_mut(idx) {
                f(o);
                o.look.speed = o.look.speed();
            }
        });
        self.request_preview(cx);
    }

    /// 分离音频: the selected clip's sound goes to an audio track (same time, same part, same speed) and the
    /// clip itself is muted, so its sound can be moved, cut or replaced on its own.
    pub fn detach_audio(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        let Some(p) = self.project.as_ref() else { return };
        let Some(c) = p.timeline.clips.get(i).cloned() else { return };
        let has = p.assets.iter().find(|a| a.id == c.asset_id).is_some_and(|a| a.has_audio && a.kind == AssetKind::Video);
        if !has || c.look.volume <= 0.001 {
            return self.notify_user(t!("这个镜头没有声音可以分离"), true, cx);
        }
        let start = tlops::starts(&p.timeline)[i];
        let track = tlops::free_track(&p.timeline.sounds, start, c.duration(), None);
        let mut s = crate::core::model::Placed::new(&c.asset_id, track, start, c.src_in, c.src_out);
        s.look.speed = c.look.speed;
        s.look.volume = c.look.volume;
        s.look.fade_in = c.look.fade_in;
        s.look.fade_out = c.look.fade_out;
        let mut idx = 0;
        self.edit_timeline(t!("分离音频"), cx, |tl| {
            tl.clips[i].look.volume = 0.;
            tl.sounds.push(s);
            idx = tl.sounds.len() - 1;
        });
        self.pick_placed(false, idx, cx);
        self.notify_user(t!("声音已分离到音频轨，镜头本身静音"), false, cx);
    }

    /// 镜像 the selected clips (what is shown flips left to right).
    pub fn mirror_clips(&mut self, cx: &mut Context<Self>) {
        self.set_look(t!("镜像"), cx, |l| l.mirror());
    }

    /// 旋转 the selected clips a quarter turn clockwise.
    pub fn turn_clips(&mut self, cx: &mut Context<Self>) {
        self.set_look(t!("旋转"), cx, |l| l.turn());
    }

    /// 向左裁剪 (Q) / 向右裁剪 (W): cut the clip under the playhead away before (or after) it; the rest closes up.
    pub fn trim_to_playhead(&mut self, left: bool, cx: &mut Context<Self>) {
        let t = self.ed.playhead;
        let Some(p) = self.project.as_ref() else { return };
        let tl = &p.timeline;
        let Some((i, off)) = tlops::clip_at(tl, t) else { return };
        if tl.clips[i].locked {
            self.notify_user(t!("这个镜头已锁定，先解锁才能裁剪"), true, cx);
            return;
        }
        let d = tl.clips[i].duration();
        if off < tlops::MIN_CLIP || d - off < tlops::MIN_CLIP {
            self.notify_user(t!("播放头离镜头边缘太近"), true, cx);
            return;
        }
        let len = tlops::source_len(p, &tl.clips[i].asset_id);
        let start = tlops::starts(tl)[i];
        self.edit_timeline(if left { t!("向左裁剪") } else { t!("向右裁剪") }, cx, |tl| {
            if left {
                tlops::trim_in(tl, i, off, len);
            } else {
                tlops::trim_out(tl, i, -(d - off), len);
            }
            tl.clips[i].by_ai = false;
        });
        self.select_clip(i, cx);
        // the playhead stays on the cut: the clip's new start (left) or its new end (right)
        self.set_playhead(if left { start } else { start + off - 0.001 }, cx);
    }

    /// 定格: the frame under the playhead becomes a 3-second still right there; the clip is split around it.
    /// The picture is saved in the project folder (「定格」) and joins the project's 素材.
    pub fn freeze_frame(&mut self, cx: &mut Context<Self>) {
        if self.ed.freezing {
            return;
        }
        let t = self.ed.playhead;
        let Some(p) = self.project.as_ref() else { return };
        let Some((i, src_t)) = tlops::source_time_at(&p.timeline, t) else {
            self.notify_user(t!("把播放头放到要定格的镜头上"), true, cx);
            return;
        };
        let clip = p.timeline.clips[i].clone();
        let Some(a) = p.assets.iter().find(|a| a.id == clip.asset_id).cloned() else { return };
        let Some(tools) = self.tools.clone() else {
            self.notify_user(t!("没有找到 FFmpeg"), true, cx);
            return;
        };
        let at = if a.kind == AssetKind::Video { src_t } else { 0. };
        let dir = self.store.project_dir(&p.id).join("定格");
        let stem = a.name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&a.name).to_string();
        let out = crate::core::render::unique_path(&dir, &format!("定格 {stem} {at:.1}s"), "png");
        let (pid, clip_id) = (p.id.clone(), clip.id.clone());
        self.ed.freezing = true;
        cx.notify();
        let job = cx.background_executor().spawn(async move { crate::core::render::still_frame(&tools, &a.path, at, &out).map(|_| out) });
        cx.spawn(async move |this, cx| {
            let r = job.await;
            this.update(cx, |app, cx| {
                app.ed.freezing = false;
                if app.project.as_ref().map(|p| p.id.as_str()) != Some(pid.as_str()) {
                    return;
                }
                let file = match r {
                    Ok(f) => f,
                    Err(e) => return app.notify_user(t!("定格失败：{e}", e = format!("{e:#}")), true, cx),
                };
                let Ok(asset) = media::new_asset(&file) else { return };
                let aid = asset.id.clone();
                app.edit_project(cx, |p| p.assets.push(asset));
                app.kick_analysis(cx);
                let mut at_idx = 0;
                app.edit_timeline(t!("定格"), cx, |tl| {
                    let Some(i) = tl.clips.iter().position(|c| c.id == clip_id) else { return };
                    let start = tlops::starts(tl)[i];
                    let off = t - start;
                    let d = tl.clips[i].duration();
                    // a still of the clip's picture: same framing and colour, played as it is
                    let mut look = tl.clips[i].look.clone();
                    look.speed = 1.;
                    look.motion = crate::core::model::Motion::None;
                    look.volume = 0.;
                    let still = crate::core::model::Clip { id: new_id("c"), asset_id: aid.clone(), src_in: 0., src_out: 3., locked: false, ai: false, by_ai: false, look, transition: None, reversed_from: None };
                    at_idx = if off < tlops::MIN_CLIP {
                        i
                    } else if d - off < tlops::MIN_CLIP {
                        i + 1
                    } else {
                        tlops::split(tl, t).unwrap_or(i + 1)
                    };
                    tl.clips.insert(at_idx, still);
                });
                app.select_clip(at_idx, cx);
                app.notify_user(t!("已定格 3 秒，可以拖它的边改长短"), false, cx);
            })
            .ok();
        })
        .detach();
    }

    /// 裁剪: the dialog on the selected clip's picture (at the playhead when it is in the clip, else its middle),
    /// mirrored and turned like the clip, with its current crop.
    pub fn open_crop(&mut self, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else {
            return self.notify_user(t!("先在时间线上选一个镜头"), true, cx);
        };
        let Some(p) = self.project.as_ref() else { return };
        let Some(clip) = p.timeline.clips.get(i).cloned() else { return };
        if clip.locked {
            return self.notify_user(t!("这个镜头已锁定，先解锁才能裁剪"), true, cx);
        }
        let Some(a) = p.assets.iter().find(|a| a.id == clip.asset_id).cloned() else { return };
        let s = tlops::starts(&p.timeline)[i];
        let d = clip.duration();
        let t = if self.ed.playhead >= s && self.ed.playhead < s + d { self.ed.playhead } else { s + d / 2. };
        let at = if a.kind == AssetKind::Video { clip.src_in + (t - s) * clip.look.speed() } else { 0. };
        self.stop_play(cx);
        self.ed.crop = Some(CropEdit { clip: i, rect: clip.look.crop_rect().unwrap_or([0., 0., 1., 1.]), ratio: None, frame: None, size: (0, 0), drag: None });
        self.open(crate::app::Overlay::Crop, cx);
        let mut look = clip.look.clone();
        look.crop = None;
        let pool = self.ed.decoders.clone();
        let path = a.path.clone();
        let job = cx.background_executor().spawn(async move {
            let f = pool.lock().map_err(|_| anyhow::anyhow!("decoder pool poisoned")).and_then(|mut p| p.frame_at(&path, at, 1280))?;
            let (mut bgra, w, h) = crate::core::decode::geometry(f.bgra, f.width, f.height, &look);
            crate::core::decode::apply_colour(&mut bgra, look.eq(), look.tint());
            crate::core::decode::apply_extras(&mut bgra, w, h, &look);
            anyhow::Ok(((w, h), bgra))
        });
        cx.spawn(async move |this, cx| {
            let r = job.await;
            this.update(cx, |app, cx| match r {
                Ok((size, bgra)) => {
                    if let (Some(img), Some(e)) = (render_image(size, bgra), app.ed.crop.as_mut().filter(|e| e.clip == i)) {
                        e.size = size;
                        if let Some(old) = e.frame.replace(img) {
                            crate::ui::release_image(old, cx);
                        }
                        cx.notify();
                    }
                }
                Err(e) => log::warn!("crop picture: {e:#}"),
            })
            .ok();
        })
        .detach();
    }

    /// The crop's shape: a pixel width ÷ height, or None for 自由. A new shape starts as the largest such
    /// rectangle in the middle.
    pub fn crop_ratio(&mut self, px_ratio: Option<f64>, cx: &mut Context<Self>) {
        let Some(e) = self.ed.crop.as_mut() else { return };
        e.ratio = px_ratio;
        if let Some(r) = px_ratio {
            e.rect = crate::core::crop::fit(crate::core::crop::share_ratio(r, e.size.0, e.size.1));
        }
        cx.notify();
    }

    pub fn crop_reset(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.ed.crop.as_mut() {
            e.rect = [0., 0., 1., 1.];
            e.ratio = None;
        }
        cx.notify();
    }

    /// Close the dialog; `apply` keeps the rectangle on the clip (the whole picture means no crop).
    pub fn close_crop(&mut self, apply: bool, cx: &mut Context<Self>) {
        let Some(mut e) = self.ed.crop.take() else { return };
        if let Some(f) = e.frame.take() {
            crate::ui::release_image(f, cx);
        }
        self.open(crate::app::Overlay::None, cx);
        if apply {
            let rect = crate::core::model::clamp_crop(e.rect);
            let keep = rect[2] < 0.999 || rect[3] < 0.999;
            self.edit_timeline(t!("裁剪"), cx, |tl| {
                if let Some(c) = tl.clips.get_mut(e.clip) {
                    c.look.crop = keep.then_some(rect);
                    c.by_ai = false;
                }
            });
            self.request_preview(cx);
        }
    }

    /// 倒放: the selected clip plays backwards. A reversed copy of its part of the file is made in the project
    /// folder (「倒放」); 倒放 again puts the original back.
    pub fn reverse_clip(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        let Some(p) = self.project.as_ref() else { return };
        let Some(clip) = p.timeline.clips.get(i).cloned() else { return };
        if clip.locked {
            self.notify_user(t!("这个镜头已锁定，先解锁才能倒放"), true, cx);
            return;
        }
        // already reversed: back to the original part of the file (a piece of a reversed clip maps back too)
        if let Some((orig, o_in, o_out)) = clip.reversed_from.clone() {
            let (a, b) = ((o_out - clip.src_out).max(o_in), (o_out - clip.src_in).min(o_out));
            self.edit_timeline(t!("取消倒放"), cx, |tl| {
                if let Some(c) = tl.clips.get_mut(i) {
                    c.asset_id = orig;
                    c.src_in = a;
                    c.src_out = b.max(a + tlops::MIN_CLIP);
                    c.reversed_from = None;
                }
            });
            self.request_preview(cx);
            return;
        }
        if self.ed.reversing.is_some() {
            self.notify_user(t!("正在倒放另一个镜头，稍等"), true, cx);
            return;
        }
        let Some(a) = p.assets.iter().find(|a| a.id == clip.asset_id).cloned() else { return };
        if a.kind != AssetKind::Video {
            self.notify_user(t!("图片不用倒放"), true, cx);
            return;
        }
        let Some(tools) = self.tools.clone() else {
            self.notify_user(t!("没有找到 FFmpeg"), true, cx);
            return;
        };
        let dir = self.store.project_dir(&p.id).join("倒放");
        let stem = a.name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&a.name).to_string();
        let out = crate::core::render::unique_path(&dir, &format!("倒放 {stem} {:.1}-{:.1}s", clip.src_in, clip.src_out), "mp4");
        if std::fs::create_dir_all(&dir).is_err() {
            return self.notify_user(t!("项目文件夹里建不了「倒放」文件夹"), true, cx);
        }
        let (pid, cid, orig) = (p.id.clone(), clip.id.clone(), (clip.asset_id.clone(), clip.src_in, clip.src_out));
        self.ed.reversing = Some((cid.clone(), 0.));
        cx.notify();
        let state = Arc::new(std::sync::Mutex::new(0f32));
        let st2 = state.clone();
        let (path, width, sound) = (a.path.clone(), a.width.max(640), a.has_audio);
        let (s_in, s_out) = (clip.src_in, clip.src_out);
        let job = cx.background_executor().spawn(async move {
            crate::core::render::reverse_range(&tools, &path, s_in, s_out, width, sound, &out, &|f| *st2.lock().unwrap() = f).map(|_| out)
        });
        // progress on the clip while it works
        let st3 = state.clone();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let go = this
                .update(cx, |app, cx| match app.ed.reversing.as_mut() {
                    Some(r) => {
                        r.1 = *st3.lock().unwrap();
                        cx.notify();
                        true
                    }
                    None => false,
                })
                .unwrap_or(false);
            if !go {
                break;
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let r = job.await;
            this.update(cx, |app, cx| {
                app.ed.reversing = None;
                if app.project.as_ref().map(|p| p.id.as_str()) != Some(pid.as_str()) {
                    return;
                }
                let file = match r {
                    Ok(f) => f,
                    Err(e) => return app.notify_user(format!("{e:#}"), true, cx),
                };
                let Ok(asset) = media::new_asset(&file) else { return };
                let aid = asset.id.clone();
                app.edit_project(cx, |p| p.assets.push(asset));
                app.kick_analysis(cx);
                let mut found = false;
                app.edit_timeline(t!("倒放"), cx, |tl| {
                    if let Some(c) = tl.clips.iter_mut().find(|c| c.id == cid) {
                        c.asset_id = aid.clone();
                        c.src_in = 0.;
                        c.src_out = orig.2 - orig.1;
                        c.reversed_from = Some(orig.clone());
                        c.by_ai = false;
                        found = true;
                    }
                });
                if found {
                    app.request_preview(cx);
                    app.notify_user(t!("已倒放；再点一次「倒放」恢复正常播放"), false, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// 花字: a ready-made look for a new text at the playhead.
    pub fn add_text_preset(&mut self, k: usize, cx: &mut Context<Self>) {
        let Some(&(_, style, colour, stroke, plate, shadow, font)) = TEXT_PRESETS.get(k) else { return };
        self.add_text(style, cx);
        let Some(i) = self.ed.sel_text else { return };
        // part of the same undo step as adding it
        self.edit_project(cx, |p| {
            if let Some(x) = p.timeline.texts.get_mut(i) {
                (x.color, x.stroke, x.plate, x.shadow, x.font) = (colour, stroke, plate, shadow, font);
            }
        });
        cx.notify();
    }

    /// 识别原声字幕: what is said in the main clips (from 素材库's AI analysis), as 字幕 at their times.
    pub fn captions_from_speech(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_ref() else { return };
        let tl = &p.timeline;
        let st = tlops::starts(tl);
        let mut caps = Vec::new();
        for (i, c) in tl.clips.iter().enumerate() {
            let Some(item) = p.assets.iter().find(|a| a.id == c.asset_id).and_then(|a| a.lib.as_deref()).and_then(|l| self.lib.get(l)) else { continue };
            let sp = c.look.speed();
            for l in item.transcript.iter().filter(|l| l.end > c.src_in && l.start < c.src_out && !l.text.trim().is_empty()) {
                let a = st[i] + (l.start.max(c.src_in) - c.src_in) / sp;
                let b = st[i] + (l.end.min(c.src_out) - c.src_in) / sp;
                if b - a > 0.2 {
                    caps.push(crate::core::model::Caption { id: new_id("cap"), start: a, end: b, text: l.text.trim().to_string() });
                }
            }
        }
        if caps.is_empty() {
            return self.notify_user(t!("未识别到原声，请先对素材执行「AI 切分」（需连接后端）"), true, cx);
        }
        let n = caps.len();
        self.edit_timeline(t!("识别原声字幕"), cx, |tl| tl.captions = caps);
        self.notify_user(t!("已生成 {n} 条字幕，点时间线上的字幕可以改字", n = n), false, cx);
    }

    /// 导入 SRT as the 字幕 (replacing them).
    pub fn import_srt(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("选择字幕文件（.srt）").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |app, cx| {
                        let raw = std::fs::read(&path).unwrap_or_default();
                        let text = String::from_utf8(raw.clone()).unwrap_or_else(|_| String::from_utf8_lossy(&raw).into_owned());
                        let cues = crate::core::render::parse_srt(&text);
                        if cues.is_empty() {
                            return app.notify_user(t!("这个文件里没有读到字幕（要 .srt 格式，UTF-8 编码）"), true, cx);
                        }
                        let n = cues.len();
                        let caps = cues.into_iter().map(|(a, b, t)| crate::core::model::Caption { id: new_id("cap"), start: a, end: b, text: t }).collect();
                        app.edit_timeline(t!("导入字幕"), cx, |tl| tl.captions = caps);
                        app.notify_user(t!("已导入 {n} 条字幕", n = n), false, cx);
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    pub fn clear_captions(&mut self, cx: &mut Context<Self>) {
        self.ed.sel_caption = None;
        self.edit_timeline(t!("清空字幕"), cx, |tl| tl.captions.clear());
    }

    pub fn pick_caption(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(c) = self.timeline().and_then(|t| t.captions.get(i)).cloned() else { return };
        self.ed.clear_item_selection();
        self.ed.sel_more.clear();
        self.ed.sel_caption = Some(i);
        let input = self.inputs().caption.clone();
        input.update(cx, |inp, cx| inp.set_text(c.text.clone(), cx));
        if self.ed.playhead < c.start || self.ed.playhead > c.end {
            self.stop_play(cx);
            self.ed.playhead = c.start + 0.05;
            self.request_preview(cx);
        }
        cx.notify();
    }

    /// Typing in the caption box (no undo step per keystroke).
    pub fn set_caption_text(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_caption else { return };
        if self.timeline().and_then(|t| t.captions.get(i)).is_none_or(|c| c.text == text) {
            return;
        }
        self.edit_project(cx, |p| {
            if let Some(c) = p.timeline.captions.get_mut(i) {
                c.text = text;
            }
        });
        cx.notify();
    }

    pub fn delete_caption(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_caption.take() else { return };
        self.edit_timeline(t!("删除字幕"), cx, |tl| {
            if i < tl.captions.len() {
                tl.captions.remove(i);
            }
        });
    }

    /// 「文字」: a new text item of `style` at the playhead, selected with its words ready to type.
    pub fn add_text(&mut self, style: crate::core::model::TextStyle, cx: &mut Context<Self>) {
        let at = self.ed.playhead;
        let total = self.timeline().map(|t| t.duration()).unwrap_or(0.);
        if total <= 0. {
            return;
        }
        let words = match style {
            crate::core::model::TextStyle::Title => t!("输入标题"),
            crate::core::model::TextStyle::Price => t!("到手价 ¥99"),
            crate::core::model::TextStyle::Point => t!("输入卖点"),
            crate::core::model::TextStyle::Plain => t!("输入文字"),
        };
        let mut item = crate::core::model::TextItem::new(style, at.min((total - 0.5).max(0.)), words);
        item.duration = item.duration.min(total - item.start).max(0.3);
        let mut idx = 0;
        self.edit_timeline(t!("添加文字"), cx, |tl| {
            tl.texts.push(item);
            idx = tl.texts.len() - 1;
        });
        self.pick_text(idx, cx);
    }

    pub fn pick_text(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(item) = self.timeline().and_then(|t| t.texts.get(i)).cloned() else { return };
        self.ed.clear_item_selection();
        self.ed.sel_more.clear();
        self.ed.sel_text = Some(i);
        let input = self.inputs().text_item.clone();
        input.update(cx, |inp, cx| inp.set_text(item.text.clone(), cx));
        if self.ed.playhead < item.start || self.ed.playhead > item.end() {
            self.stop_play(cx);
            self.ed.playhead = item.start + 0.05;
            self.request_preview(cx);
        }
        cx.notify();
    }

    /// Typing in the text box (one undo step per text item, not per keystroke).
    pub fn set_text_content(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_text else { return };
        if self.timeline().and_then(|t| t.texts.get(i)).is_none_or(|x| x.text == text) {
            return;
        }
        self.edit_project(cx, |p| {
            if let Some(x) = p.timeline.texts.get_mut(i) {
                x.text = text;
                x.by_ai = false;
            }
        });
        cx.notify();
    }

    /// Change the selected text item's style, position, size or colour as one undo step.
    pub fn set_text_prop(&mut self, label: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut crate::core::model::TextItem)) {
        let Some(i) = self.ed.sel_text else { return };
        self.edit_timeline(label, cx, |tl| {
            if let Some(x) = tl.texts.get_mut(i) {
                f(x);
                x.by_ai = false;
            }
        });
        self.ed.sel_text = Some(i);
        cx.notify();
    }

    /// Change how the narration subtitles look (whole video) as one undo step.
    pub fn set_subtitle(&mut self, label: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut crate::core::model::SubtitleStyle)) {
        self.edit_timeline(label, cx, |tl| f(&mut tl.subtitle));
    }

    pub fn delete_text(&mut self, cx: &mut Context<Self>) {
        if self.track_locked("text", cx) {
            return;
        }
        let Some(i) = self.ed.sel_text.take() else { return };
        self.edit_timeline(t!("删除文字"), cx, |tl| {
            if i < tl.texts.len() {
                tl.texts.remove(i);
            }
        });
    }

    /// Show the 转场 at the cut before clip `i` in the properties pane.
    pub fn pick_transition(&mut self, i: usize, cx: &mut Context<Self>) {
        self.ed.clear_item_selection();
        self.ed.sel_more.clear();
        self.ed.sel_transition = Some(i);
        if let Some(s) = self.timeline().map(|tl| tlops::starts(tl)[i]) {
            self.stop_play(cx);
            self.ed.playhead = (s - 0.4).max(0.);
            self.request_preview(cx);
        }
        cx.notify();
    }

    /// Set (or clear, None = 硬切) the 转场 into clip `i`; `all`: at every cut.
    pub fn set_transition(&mut self, i: usize, t: Option<crate::core::model::Transition>, all: bool, cx: &mut Context<Self>) {
        let label = match (t, all) {
            (None, _) => t!("去掉转场"),
            (Some(_), true) => t!("全部用这个转场"),
            (Some(_), false) => t!("设置转场"),
        };
        let keep = self.ed.sel_transition;
        self.edit_timeline(label, cx, |tl| {
            let n = tl.clips.len();
            for (j, c) in tl.clips.iter_mut().enumerate() {
                if j > 0 && j < n && (all || j == i) {
                    c.transition = t;
                }
            }
        });
        self.ed.sel_transition = keep;
        cx.notify();
    }

    /// 「保留」: the AI change on this clip is fine; drop its mark.
    pub fn keep_ai_clip(&mut self, i: usize, cx: &mut Context<Self>) {
        self.edit_project(cx, |p| {
            if let Some(c) = p.timeline.clips.get_mut(i) {
                c.by_ai = false;
            }
        });
        cx.notify();
    }

    pub fn keep_ai_line(&mut self, i: usize, cx: &mut Context<Self>) {
        self.edit_project(cx, |p| {
            if let Some(v) = p.timeline.voice.get_mut(i) {
                v.by_ai = false;
            }
        });
        cx.notify();
    }

    /// 「全部保留」: every AI change reviewed.
    pub fn keep_all_ai(&mut self, cx: &mut Context<Self>) {
        self.edit_project(cx, |p| {
            p.timeline.clips.iter_mut().for_each(|c| c.by_ai = false);
            p.timeline.voice.iter_mut().for_each(|v| v.by_ai = false);
        });
        cx.notify();
    }

    /// Trim the selected clip's in (`which_in`) or out point by `delta` seconds.
    pub fn nudge_trim(&mut self, which_in: bool, delta: f64, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        if self.selected_locked(cx) {
            return;
        }
        let Some(p) = self.project.as_ref() else { return };
        let len = tlops::source_len(p, &p.timeline.clips[i].asset_id);
        self.edit_timeline(t!("裁剪"), cx, |tl| {
            if which_in {
                tlops::trim_in(tl, i, delta, len);
            } else {
                tlops::trim_out(tl, i, delta, len);
            }
            tl.clips[i].by_ai = false;
        });
    }

    fn snap_tol(&self) -> f64 {
        if self.ed.snap_on {
            (SNAP_PX / self.ed.zoom) as f64
        } else {
            0.
        }
    }

    /// Mouse drag on the timeline. `x` is the window x of the pointer, `time` the timeline time under it.
    pub fn drag_to(&mut self, x: f32, y: f32, time: f64, cx: &mut Context<Self>) {
        let Some(drag) = self.ed.drag else { return };
        self.ed.drag_t = time;
        match drag {
            Drag::Zoom => {
                let (tx, tw) = self.ed.zoom_track.get();
                if tw > 0. {
                    self.zoom_to_fraction((x - tx) / tw, cx);
                }
            }
            Drag::Playhead => {
                // the playhead snaps to cuts and narration starts
                let pts = self.timeline().map(tlops::snap_points).unwrap_or_default();
                let t = tlops::snap(time, &pts, self.snap_tol());
                self.ed.snap_at = (t != time).then_some(t);
                self.set_playhead(t, cx);
            }
            Drag::TrimIn { clip, x0, orig } | Drag::TrimOut { clip, x0, orig } => {
                let is_in = matches!(drag, Drag::TrimIn { .. });
                let Some(p) = self.project.as_ref() else { return };
                let Some(c) = p.timeline.clips.get(clip) else { return };
                let len = tlops::source_len(p, &c.asset_id);
                let start = tlops::starts(&p.timeline)[clip];
                let mut delta = ((x - x0) / self.ed.zoom) as f64;
                // the out edge snaps to the playhead and narration (the in edge stays where the clip starts)
                self.ed.snap_at = None;
                if !is_in {
                    let mut pts: Vec<f64> = p.timeline.voice.iter().flat_map(|l| [l.start, l.start + l.duration]).collect();
                    pts.push(self.ed.playhead);
                    let edge = start + (orig.1 + delta - orig.0);
                    let snapped = tlops::snap(edge, &pts, self.snap_tol());
                    if snapped != edge {
                        delta += snapped - edge;
                        self.ed.snap_at = Some(snapped);
                    }
                }
                // History was recorded when the drag started; edit without recording again.
                let mut anchors = std::mem::take(&mut self.ed.trim_anchors);
                self.edit_project(cx, |p| {
                    let tl = &mut p.timeline;
                    tl.clips[clip].src_in = orig.0;
                    tl.clips[clip].src_out = orig.1;
                    if is_in {
                        // dragging the left edge right shortens the clip: the in point moves right
                        tlops::trim_in(tl, clip, delta, len);
                    } else {
                        tlops::trim_out(tl, clip, delta, len);
                    }
                    tl.clips[clip].by_ai = false;
                    tlops::relink(tl, &mut anchors);
                });
                self.ed.trim_anchors = anchors;
                // show the edge being trimmed
                let (s, d) = self.timeline().map(|tl| (tlops::starts(tl)[clip], tl.clips[clip].duration())).unwrap_or((0., 0.));
                self.ed.playhead = if is_in { s } else { s + (d - 1. / 30.).max(0.) };
                self.clamp_editor(cx);
            }
            Drag::Move { clip, x0, y0, grab, .. } => {
                if !matches!(drag, Drag::Move { moving: true, .. }) && (x - x0).abs() < 5. && (y - y0).abs() < 10. {
                    return;
                }
                self.ed.drag = Some(Drag::Move { clip, x0, y0, grab, moving: true });
                // up by a row or more: onto a 画中画 track (the main track keeps at least one clip)
                let up = ((y0 - y) / PIP_ROW).round() as i32;
                let (n, pips) = self.timeline().map(|tl| (tl.clips.len(), tl.pip_tracks())).unwrap_or((0, 0));
                if up >= 1 && n > 1 {
                    self.ed.drop_track = Some((up as u8).min(pips + 1));
                    self.ed.drop_at = None;
                } else {
                    self.ed.drop_track = None;
                    self.ed.drop_at = self.timeline().map(|tl| tlops::drop_index(tl, time));
                }
                cx.notify();
            }
            Drag::Text { idx, x0, orig, moving } | Drag::TextEnd { idx, x0, orig, moving } => {
                let is_end = matches!(drag, Drag::TextEnd { .. });
                if !moving && (x - x0).abs() < 4. {
                    return;
                }
                if !moving {
                    if let Some(tl) = self.timeline().cloned() {
                        self.ed.history.record(&tl, if is_end { t!("调整文字时长") } else { t!("移动文字") });
                    }
                }
                self.ed.drag = Some(if is_end { Drag::TextEnd { idx, x0, orig, moving: true } } else { Drag::Text { idx, x0, orig, moving: true } });
                let Some(tl) = self.timeline() else { return };
                let total = tl.duration();
                let mut pts = tlops::snap_points(tl);
                pts.push(self.ed.playhead);
                let delta = ((x - x0) / self.ed.zoom) as f64;
                let tol = self.snap_tol();
                let Some(item) = tl.texts.get(idx).cloned() else { return };
                let (start, dur) = if is_end {
                    let end = tlops::snap(item.start + orig + delta, &pts, tol);
                    self.ed.snap_at = (end != item.start + orig + delta).then_some(end);
                    (item.start, (end - item.start).clamp(0.3, (total - item.start).max(0.3)))
                } else {
                    let want = (orig + delta).clamp(0., (total - 0.3).max(0.));
                    let s = tlops::snap(want, &pts, tol);
                    self.ed.snap_at = (s != want).then_some(s);
                    (s, item.duration)
                };
                self.edit_project(cx, |p| {
                    if let Some(t) = p.timeline.texts.get_mut(idx) {
                        t.start = start;
                        t.duration = dur;
                        t.by_ai = false;
                    }
                });
                cx.notify();
            }
            Drag::Line { line, x0, orig, moving } => {
                if !moving && (x - x0).abs() < 5. {
                    return;
                }
                if !moving {
                    if let Some(tl) = self.timeline().cloned() {
                        self.ed.history.record(&tl, t!("移动旁白"));
                    }
                }
                self.ed.drag = Some(Drag::Line { line, x0, orig, moving: true });
                let Some(tl) = self.timeline() else { return };
                let total = tl.duration();
                let want = (orig + ((x - x0) / self.ed.zoom) as f64).clamp(0., (total - 0.2).max(0.));
                let mut pts = tlops::starts(tl);
                pts.push(self.ed.playhead);
                let start = tlops::snap(want, &pts, self.snap_tol());
                self.ed.snap_at = (start != want).then_some(start);
                self.edit_project(cx, |p| {
                    if let Some(v) = p.timeline.voice.get_mut(line) {
                        v.start = start;
                    }
                    p.timeline.voice.sort_by(|a, b| a.start.total_cmp(&b.start));
                });
                // keep the dragged line selected after the sort
                let id = self.timeline().and_then(|t| t.voice.iter().position(|v| (v.start - start).abs() < 1e-9));
                if let Some(li) = id {
                    self.ed.drag = Some(Drag::Line { line: li, x0, orig, moving: true });
                    self.ed.sel_line = Some(li);
                }
                cx.notify();
            }
            Drag::Placed { pip, idx, x0, y0, orig, moving } => {
                if !moving && (x - x0).abs() < 4. && (y - y0).abs() < 10. {
                    return;
                }
                if !moving {
                    if let Some(tl) = self.timeline().cloned() {
                        self.ed.history.record(&tl, if pip { t!("移动画中画") } else { t!("移动声音") });
                    }
                }
                self.ed.drag = Some(Drag::Placed { pip, idx, x0, y0, orig, moving: true });
                let Some(tl) = self.timeline().cloned() else { return };
                let tl = &tl;
                let total = tl.duration();
                let list = if pip { &tl.overlays } else { &tl.sounds };
                let Some(item) = list.get(idx).cloned() else { return };
                let len = item.duration();
                // rows: 画中画 tracks count up above the main track, 音频 tracks count down below it
                let rows = ((y - y0) / if pip { PIP_ROW } else { AUDIO_ROW }).round() as i32;
                // a 画中画 dragged down past track 1: onto the main track, between two clips (like 剪映)
                if pip && orig.1 as i32 - rows < 1 && !tl.track("main").locked {
                    self.ed.drop_main = true;
                    self.ed.drop_at = Some(tlops::drop_index(tl, time));
                    cx.notify();
                    return;
                }
                self.ed.drop_main = false;
                self.ed.drop_at = None;
                let max = if pip { tl.pip_tracks() } else { tl.audio_tracks() } as i32;
                let tr = (orig.1 as i32 + if pip { -rows } else { rows }).clamp(1, max + 1) as u8;
                // time: snaps (both ends) to cuts, the playhead and the other items on these tracks
                let mut pts = tlops::snap_points(tl);
                pts.push(self.ed.playhead);
                pts.extend(list.iter().filter(|o| o.id != item.id).flat_map(|o| [o.start, o.end()]));
                let want = (orig.0 + ((x - x0) / self.ed.zoom) as f64).clamp(0., (total - 0.1).max(0.));
                let tol = self.snap_tol();
                let mut start = tlops::snap(want, &pts, tol);
                if start == want {
                    let e = tlops::snap(want + len, &pts, tol);
                    if e != want + len {
                        start = (e - len).max(0.);
                    }
                }
                self.ed.snap_at = (start != want).then_some(start);
                // never on top of another item: stay on the track it is on if the new one is taken
                let tr = if tlops::fits(list, &item.id, tr, start, len) {
                    tr
                } else if tlops::fits(list, &item.id, item.track, start, len) {
                    item.track
                } else {
                    return;
                };
                self.edit_project(cx, |p| {
                    let list = if pip { &mut p.timeline.overlays } else { &mut p.timeline.sounds };
                    if let Some(o) = list.get_mut(idx) {
                        o.start = start;
                        o.track = tr;
                    }
                });
                cx.notify();
            }
            Drag::PlacedIn { pip, idx, x0, orig } | Drag::PlacedOut { pip, idx, x0, orig } => {
                let left = matches!(drag, Drag::PlacedIn { .. });
                let Some(p) = self.project.as_ref() else { return };
                let tl = &p.timeline;
                let total = tl.duration();
                let list = if pip { &tl.overlays } else { &tl.sounds };
                let Some(item) = list.get(idx).cloned() else { return };
                let sp = item.look.speed();
                let len_src = tlops::source_len(p, &item.asset_id);
                let delta = ((x - x0) / self.ed.zoom) as f64;
                let mut o = item.clone();
                if left {
                    // the left end: start and in point move together
                    let d = delta.max(-orig.0).max(-orig.1 / sp).min((o.src_out - orig.1) / sp - tlops::MIN_CLIP);
                    o.start = orig.0 + d;
                    o.src_in = orig.1 + d * sp;
                } else {
                    let max_out = len_src.min(o.src_in + (total - o.start).max(tlops::MIN_CLIP) * sp);
                    o.src_out = (orig.1 + delta * sp).clamp(o.src_in + tlops::MIN_CLIP * sp, max_out.max(o.src_in + tlops::MIN_CLIP * sp));
                }
                if !tlops::fits(list, &o.id, o.track, o.start, o.duration()) {
                    return;
                }
                self.edit_project(cx, |p| {
                    let list = if pip { &mut p.timeline.overlays } else { &mut p.timeline.sounds };
                    if let Some(it) = list.get_mut(idx) {
                        *it = o;
                    }
                });
                cx.notify();
            }
        }
    }

    pub fn start_drag(&mut self, d: Drag, cx: &mut Context<Self>) {
        self.stop_play(cx);
        if matches!(d, Drag::TrimIn { .. } | Drag::TrimOut { .. }) {
            self.ed.trim_anchors = self.timeline().filter(|tl| !tl.unlinked).map(tlops::anchors).unwrap_or_default();
        }
        if matches!(d, Drag::TrimIn { .. } | Drag::TrimOut { .. } | Drag::PlacedIn { .. } | Drag::PlacedOut { .. }) {
            if let Some(tl) = self.timeline().cloned() {
                self.ed.history.record(&tl, t!("裁剪"));
            }
        }
        self.ed.drag = Some(d);
        cx.notify();
    }

    pub fn end_drag(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.ed.drag.take() else { return };
        self.ed.snap_at = None;
        // a trim handle pressed and let go without moving: no undo step
        if let Drag::TrimIn { clip, orig, .. } | Drag::TrimOut { clip, orig, .. } = d {
            self.ed.trim_anchors.clear();
            if self.timeline().and_then(|t| t.clips.get(clip)).is_some_and(|c| c.src_in == orig.0 && c.src_out == orig.1) {
                self.ed.history.pop_last();
            }
        }
        if let Drag::PlacedIn { pip, idx, orig, .. } | Drag::PlacedOut { pip, idx, orig, .. } = d {
            let left = matches!(d, Drag::PlacedIn { .. });
            let same = self.timeline().and_then(|t| if pip { t.overlays.get(idx) } else { t.sounds.get(idx) }).is_some_and(|o| if left { o.start == orig.0 } else { o.src_out == orig.1 });
            if same {
                self.ed.history.pop_last();
            }
        }
        if matches!(d, Drag::Placed { .. } | Drag::PlacedIn { .. } | Drag::PlacedOut { .. }) {
            self.request_preview(cx);
        }
        if let Drag::Placed { pip: true, idx, moving: true, .. } = d {
            if std::mem::take(&mut self.ed.drop_main) {
                let at = self.ed.drop_at.unwrap_or(0);
                self.pip_to_main(idx, at, cx);
            }
        }
        if let (Drag::Move { clip, grab, moving: true, .. }, Some(track)) = (d, self.ed.drop_track.take()) {
            let start = (self.ed.drag_t - grab).max(0.);
            self.main_to_pip(clip, start, track, cx);
        } else if let Drag::Move { clip, moving: true, .. } = d {
            let to = self.ed.drop_at.take().unwrap_or(clip);
            if to != clip && to != clip + 1 {
                let mut at = clip;
                self.edit_timeline(t!("移动镜头"), cx, |tl| at = tlops::move_clip(tl, clip, to));
                self.ed.sel_more.clear();
                self.select_after_edit(at, cx);
            }
        }
        self.ed.drop_at = None;
        self.ed.drop_track = None;
        self.ed.drop_main = false;
        self.refresh_projects();
        cx.notify();
    }

    /// A main clip dragged up onto 画中画 track `track` (a new one past the last): it leaves the main track (the
    /// clips after it close up) and lies over the picture at `start`, full frame, with its look and sound.
    pub fn main_to_pip(&mut self, clip: usize, start: f64, track: u8, cx: &mut Context<Self>) {
        let Some(tl) = self.timeline() else { return };
        let Some(c) = tl.clips.get(clip).cloned() else { return };
        if tl.clips.len() < 2 || c.locked || tl.track("main").locked {
            return self.notify_user(t!("主轨道需至少保留一个片段"), true, cx);
        }
        let len = c.duration();
        // the same picture as on the main track: filling the frame (cut off at the sides) or all of it
        let scale = self
            .project
            .as_ref()
            .and_then(|p| {
                let a = p.assets.iter().find(|a| a.id == c.asset_id).filter(|a| a.width > 0 && a.height > 0)?;
                let (fw, fh) = p.brief.aspect.size_1080();
                let k = (a.width as f64 / a.height as f64) / (fw as f64 / fh as f64);
                Some(match c.look.fit {
                    crate::core::model::Fit::Fill => k.max(1.),
                    crate::core::model::Fit::Fit => k.min(1.),
                })
            })
            .unwrap_or(1.)
            .clamp(0.05, 4.);
        let mut idx = 0;
        self.edit_timeline(t!("移到画中画轨"), cx, |tl| {
            tl.clips.remove(clip);
            let total = tl.duration();
            let start = start.clamp(0., (total - 0.1).max(0.));
            // the asked track when it is free there, else the nearest free one above it
            let track = (track..=250).find(|&tr| tlops::fits(&tl.overlays, "", tr, start, len)).unwrap_or(track);
            tl.overlays.push(Placed { id: new_id("o"), asset_id: c.asset_id.clone(), track, start, src_in: c.src_in, src_out: c.src_out, look: c.look.clone(), x: 0.5, y: 0.5, scale });
            idx = tl.overlays.len() - 1;
        });
        log::info!("clip {clip} → 画中画 track {track} at {start:.2}");
        self.pick_placed(true, idx, cx);
    }

    /// A 画中画 dragged down onto the main track: it goes in at boundary `at`, with its look and sound.
    pub fn pip_to_main(&mut self, idx: usize, at: usize, cx: &mut Context<Self>) {
        let Some(o) = self.timeline().and_then(|tl| tl.overlays.get(idx)).cloned() else { return };
        let mut i = at;
        self.edit_timeline(t!("移到主轨"), cx, |tl| {
            tl.overlays.remove(idx);
            i = at.min(tl.clips.len());
            tl.clips.insert(i, Clip { id: new_id("c"), asset_id: o.asset_id.clone(), src_in: o.src_in, src_out: o.src_out, locked: false, ai: false, by_ai: false, look: o.look.clone(), transition: None, reversed_from: None });
        });
        log::info!("画中画 {idx} → main at {i}");
        self.ed.sel_placed = None;
        self.select_after_edit(i, cx);
    }

    /// Add a segment after the selected clip (or at the end of the timeline): the whole segment, as the user
    /// or the AI cut it (user: a long file must not come in as 30 s).
    pub fn add_segment(&mut self, asset_id: String, start: f64, end: f64, cx: &mut Context<Self>) {
        let after = self.ed.sel_clip.filter(|i| self.timeline().is_some_and(|tl| *i < tl.clips.len()));
        let b = end.max(start + tlops::MIN_CLIP);
        let mut idx = 0;
        self.edit_timeline(t!("添加片段"), cx, |tl| idx = tlops::insert(tl, after, &asset_id, start, b));
        self.select_clip(idx, cx);
        self.refresh_projects();
    }

    /// 素材页 「加入剪辑」: the segment goes to the end of the 剪辑 timeline.
    pub fn send_to_edit(&mut self, asset_id: String, start: f64, end: f64, cx: &mut Context<Self>) {
        let n = self.timeline().map(|tl| tl.clips.len()).unwrap_or(0);
        self.ed.sel_clip = n.checked_sub(1);
        self.add_segment(asset_id, start, end, cx);
        let n = self.timeline().map(|tl| tl.clips.len()).unwrap_or(0);
        self.notify_user(t!("已添加到时间线（共 {n} 个片段）", n = n), false, cx);
    }

    pub fn replace_selected(&mut self, asset_id: String, start: f64, end: f64, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_clip else { return };
        if self.selected_locked(cx) {
            return;
        }
        self.edit_timeline(t!("替换镜头"), cx, |tl| {
            tlops::replace(tl, i, &asset_id, start, end);
            tl.clips[i].by_ai = false;
        });
        self.select_clip(i, cx);
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(cur) = self.timeline().cloned() else { return };
        if let Some((prev, label)) = self.ed.history.undo(&cur) {
            self.restore_timeline(&cur, prev, cx);
            self.notify_user(t!("已撤销：{label}", label = label), false, cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(cur) = self.timeline().cloned() else { return };
        if let Some((next, label)) = self.ed.history.redo(&cur) {
            self.restore_timeline(&cur, next, cx);
            self.notify_user(t!("已重做：{label}", label = label), false, cx);
        }
    }

    fn restore_timeline(&mut self, current: &Timeline, restored: Timeline, cx: &mut Context<Self>) {
        self.ed.restore_selection(current, &restored);
        if let Some(inputs) = &self.inputs {
            if let Some(c) = self.ed.sel_caption.and_then(|i| restored.captions.get(i)) {
                inputs.caption.update(cx, |input, cx| input.set_text(c.text.clone(), cx));
            }
            if let Some(t) = self.ed.sel_text.and_then(|i| restored.texts.get(i)) {
                inputs.text_item.update(cx, |input, cx| input.set_text(t.text.clone(), cx));
            }
        }
        self.edit_project(cx, |p| p.timeline = restored);
        self.clamp_editor(cx);
        if !self.ed.voice_picked {
            self.pick_line_for_clip(cx);
        }
        self.sync_line_input(cx);
    }

    /// How far the timeline zooms: out to the whole of it in view (a 2-hour cut too), in to `ZOOM_MAX`.
    pub fn zoom_range(&self) -> (f32, f32) {
        let total = self.timeline().map(|t| t.duration()).unwrap_or(0.) as f32;
        let fit = if total > 0. { (self.ed.tl_view_w.get() - 40.).max(100.) / total } else { ZOOM_MIN };
        (fit.min(ZOOM_MIN).max(0.005), ZOOM_MAX)
    }

    pub fn zoom(&mut self, factor: f32, cx: &mut Context<Self>) {
        self.set_zoom(self.ed.zoom * factor, cx);
    }

    /// Zoom to `z` px/s (within `zoom_range`), keeping the playhead where it is on screen — or, when it is off
    /// screen, the middle of the view (like 剪映). Ctrl + wheel then puts the pointer's time back under it.
    pub fn set_zoom(&mut self, z: f32, cx: &mut Context<Self>) {
        let (lo, hi) = self.zoom_range();
        let old = self.ed.zoom.max(1e-6);
        let z = z.clamp(lo, hi);
        let off = -f32::from(self.ed.scroll.offset().x);
        let view = self.ed.tl_view_w.get();
        let ph = self.ed.playhead as f32 * old - off;
        let (t, sx) = if (0.0..=view).contains(&ph) { (self.ed.playhead as f32, ph) } else { ((off + view / 2.) / old, view / 2.) };
        self.ed.zoom = z;
        let y = self.ed.scroll.offset().y;
        self.ed.scroll.set_offset(point(px(-(t * z - sx).max(0.)), y));
        cx.notify();
    }

    /// The zoom as a share of the slider (logarithmic).
    pub fn zoom_fraction(&self) -> f32 {
        let (lo, hi) = self.zoom_range();
        ((self.ed.zoom / lo).ln() / (hi / lo).ln()).clamp(0., 1.)
    }

    pub fn zoom_to_fraction(&mut self, f: f32, cx: &mut Context<Self>) {
        let (lo, hi) = self.zoom_range();
        self.set_zoom(lo * (hi / lo).powf(f.clamp(0., 1.)), cx);
    }

    /// 适应: the whole cut fits the visible width.
    pub fn zoom_fit(&mut self, width: f32, cx: &mut Context<Self>) {
        let total = self.timeline().map(|t| t.duration()).unwrap_or(0.) as f32;
        if total > 0. {
            let (lo, hi) = self.zoom_range();
            self.ed.zoom = ((width - 40.) / total).clamp(lo, hi);
            let y = self.ed.scroll.offset().y;
            self.ed.scroll.set_offset(point(px(0.), y));
        }
        cx.notify();
    }

    pub fn toggle_snap(&mut self, cx: &mut Context<Self>) {
        self.ed.snap_on = !self.ed.snap_on;
        cx.notify();
    }

    /// 比例 under the player: a fixed ratio, or `None` for 原始 (the first clip on the main track decides).
    pub fn set_aspect(&mut self, aspect: Option<crate::core::model::Aspect>, cx: &mut Context<Self>) {
        self.ed.aspect_menu = false;
        self.edit_project(cx, |p| {
            p.brief.aspect_auto = aspect.is_none();
            if let Some(a) = aspect {
                p.brief.aspect = a;
            }
        });
        self.request_preview(cx);
    }

    pub fn toggle_aspect_menu(&mut self, cx: &mut Context<Self>) {
        let just_closed = self.ed.aspect_menu_closed.take().is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(250));
        self.ed.aspect_menu = !self.ed.aspect_menu && !just_closed;
        cx.notify();
    }

    pub fn close_aspect_menu(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.ed.aspect_menu) {
            self.ed.aspect_menu_closed = Some(std::time::Instant::now());
            cx.notify();
        }
    }

    /// The 配乐 picked on the timeline.
    pub fn select_music(&mut self, cx: &mut Context<Self>) {
        self.ed.clear_item_selection();
        self.ed.sel_more.clear();
        self.ed.sel_music = true;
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
        self.edit_timeline(t!("添加旁白"), cx, |tl| {
            tl.voice.push(VoiceLine { id: new_id("v"), start, text: String::new(), duration: 0., audio: None, by_ai: false });
            tl.voice.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
            idx = tl.voice.iter().position(|v| (v.start - start).abs() < 1e-9 && v.text.is_empty()).unwrap_or(0);
        });
        self.ed.sel_line = Some(idx);
        self.sync_line_input(cx);
    }

    pub fn delete_line(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_line else { return };
        self.ed.voice_picked = false;
        self.edit_timeline(t!("删除旁白"), cx, |tl| {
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
                v.by_ai = false; // typed by the user
            }
        });
    }

    /// 「AI 改短」: the backend rewrites the selected line to fit in `max_seconds`.
    pub fn shorten_line(&mut self, max_seconds: f64, cx: &mut Context<Self>) {
        let Some(i) = self.ed.sel_line else { return };
        let Some(text) = self.timeline().and_then(|t| t.voice.get(i)).map(|v| v.text.clone()) else { return };
        let crate::ai::Ai::Remote(remote) = self.ai() else {
            return self.notify_user(t!("AI 改短要先在「设置 · AI 与云端」里连接后端"), true, cx);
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
                        app.edit_project(cx, |p| {
                            if let Some(v) = p.timeline.voice.get_mut(i) {
                                v.by_ai = true;
                            }
                        });
                        if let Some(b) = before {
                            app.ed.history.record(&b, t!("AI 改短")); // 改短 can be undone
                        }
                        app.ed.sel_line = keep;
                        app.sync_line_input(cx);
                        app.notify_user(t!("已改短：{text}（约 {s} 秒）", text = resp.text, s = format!("{:.1}", resp.estimated_seconds)), false, cx);
                    }
                    Ok(_) => {}
                    Err(e) => app.notify_user(t!("AI 改短没有成功：{e}", e = e), true, cx),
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
            return self.notify_user(t!("配音要先在「设置 · AI 与云端」里连接后端"), true, cx);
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
                self.notify_user(t!("配音完成：{ok} 句。播放就能听到，导出时一起混进去", ok = ok), false, cx);
            } else {
                self.notify_user(t!("配音完成 {ok} 句，{failed} 句没成功：{why}", ok = ok, failed = job.failed.len(), why = job.failed.join(t!("；"))), true, cx);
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
            let bytes = base64::engine::general_purpose::STANDARD.decode(resp.audio_base64.as_bytes()).map_err(|e| t!("声音数据不对：{e}", e = e))?;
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
                crate::ui::release_image(old, cx);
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
        let look = self.timeline().and_then(|tl| tlops::clip_at(tl, self.ed.playhead).map(|(i, _)| tl.clips[i].look.clone())).unwrap_or_default();
        // 画中画 under the playhead on tracks that are shown: (id, file, source time, look)
        let pips: Vec<(String, PathBuf, f64, crate::core::model::ClipLook)> = self
            .project
            .as_ref()
            .map(|p| {
                let ph = self.ed.playhead;
                p.timeline
                    .overlays
                    .iter()
                    .filter(|o| ph >= o.start && ph < o.end() && !p.timeline.track(&crate::core::model::pip_key(o.track)).hidden)
                    .filter_map(|o| {
                        let a = p.assets.iter().find(|a| a.id == o.asset_id)?;
                        let at = if a.kind == AssetKind::Video { o.src_in + (ph - o.start) * o.look.speed() } else { 0. };
                        Some((o.id.clone(), a.path.clone(), at, o.look.clone()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.ed.preview_busy = true;
        enum Got {
            Decoded((u32, u32), Vec<u8>),
            Jpg(PathBuf),
        }
        let pool2 = pool.clone();
        let pip_job = cx.background_executor().spawn(async move {
            let mut out = Vec::new();
            for (id, path, t, look) in pips {
                let f = pool2.lock().map_err(|_| anyhow::anyhow!("decoder pool poisoned")).and_then(|mut p| p.frame_at(&path, t, 640));
                match f {
                    Ok(f) => {
                        let (mut bgra, w, h) = crate::core::decode::geometry(f.bgra, f.width, f.height, &look);
                        crate::core::decode::apply_colour(&mut bgra, look.eq(), look.tint());
                        crate::core::decode::apply_extras(&mut bgra, w, h, &look);
                        out.push((id, (w, h), bgra));
                    }
                    Err(e) => log::warn!("画中画 frame: {e:#}"),
                }
            }
            out
        });
        let job = cx.background_executor().spawn(async move {
            let decoded = pool.lock().map_err(|_| anyhow::anyhow!("decoder pool poisoned")).and_then(|mut p| p.frame_at(&src, at, 960));
            match decoded {
                Ok(f) => {
                    // 镜像 / 旋转 / 裁剪 and colour, as the export does them
                    let (mut bgra, w, h) = crate::core::decode::geometry(f.bgra, f.width, f.height, &look);
                    crate::core::decode::apply_colour(&mut bgra, look.eq(), look.tint());
                    crate::core::decode::apply_extras(&mut bgra, w, h, &look);
                    Ok(Got::Decoded((w, h), bgra))
                }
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
            let pip_frames = pip_job.await;
            this.update(cx, |app, cx| {
                app.ed.preview_busy = false;
                if app.ed.preview_want.is_none() {
                    let mut fresh = Vec::new();
                    for (id, size, bgra) in pip_frames {
                        if let Some(img) = render_image(size, bgra) {
                            fresh.push((id, img));
                        }
                    }
                    for (_, old) in std::mem::replace(&mut app.ed.scrub_pips, fresh) {
                        crate::ui::release_image(old, cx);
                    }
                }
                // only show it if nothing newer was asked for meanwhile; otherwise fetch the newer one
                if app.ed.preview_want.is_none() {
                    match r {
                        Ok(Got::Decoded(size, bgra)) => {
                            if let Some(img) = render_image(size, bgra) {
                                if let Some(old) = app.ed.scrub_frame.replace(img) {
                                    crate::ui::release_image(old, cx);
                                }
                            }
                            app.clear_play_frame(cx);
                        }
                        Ok(Got::Jpg(path)) => {
                            app.ed.preview = Some(path);
                            if let Some(old) = app.ed.scrub_frame.take() {
                                crate::ui::release_image(old, cx);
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
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("选择配乐").into()) });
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
            self.notify_user(t!("请选择音频文件（mp3、wav、m4a、aac、flac、ogg）"), true, cx);
            return;
        }
        let name = path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| t!("配乐").into());
        self.edit_timeline(t!("选择配乐"), cx, |tl| tl.music = Some(MusicTrack { name, path: Some(path), duck_db: 0., beats: Vec::new() }));
        self.notify_user(t!("已加入配乐，预览和导出都会带上"), false, cx);
    }

    pub fn remove_music(&mut self, cx: &mut Context<Self>) {
        self.edit_timeline(t!("移除配乐"), cx, |tl| tl.music = None);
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
            self.notify_user(t!("时间线是空的，先生成初剪或加几个镜头"), true, cx);
            return;
        }
        let Some(tools) = self.tools.clone() else {
            self.notify_user(t!("找不到 FFmpeg，无法播放"), true, cx);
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
            crate::ui::release_image(old, cx);
        }
    }

    fn play_tick(&mut self, gen: u64, cx: &mut Context<Self>) -> bool {
        if self.ed.play_gen != gen {
            return false;
        }
        let in_editor = self.page == crate::app::Page::Workspace && self.focus == crate::app::Focus::Edit && self.overlay == crate::app::Overlay::None;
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
                    crate::perf::frame();
                    if let Some(old) = self.ed.play_frame.replace(img) {
                        crate::ui::release_image(old, cx);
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
