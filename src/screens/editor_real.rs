//! 03 初剪编辑台 for a real project: material panel / player (frame under the playhead) / clip & narration
//! properties on top, timeline below. Ripple edits with undo; drag the ruler to scrub, drag clip edges to trim.

use gpui::{actions, div, img, prelude::*, px, Context, Div, FontWeight, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, ScrollWheelEvent, Window};

use crate::app::AicutApp;
use crate::core::model::{Anim, Aspect, Asset, AssetKind, Clip, ClipLook, Filter, Fit, Motion, Project, SubtitleLook, SubtitleStyle, TextItem, TextStyle, Transition, TransitionKind};
use crate::core::preview::AudioStatus;
use crate::core::timeline as tlops;
use crate::editor_ops::{Drag, Pick};
use crate::screens::assets_real::input_box;
use crate::screens::panels::tool_icon;
use crate::theme::Theme;
use crate::ui::HoverFx as _;
use crate::ui::{badge, button, hint, icon, label, BtnKind, BtnSize};

actions!(editor, [DeleteClip, Undo, Redo, Split, JoinCut, PrevFrame, NextFrame, PrevClip, NextClip, PlayPause, CopyClips, PasteClips, DuplicateClips, SelectAllClips, ClearSelection, TrimLeft, TrimRight]);

pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys(bindings());
}

fn bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("delete", DeleteClip, Some("Editor")),
        KeyBinding::new("backspace", DeleteClip, Some("Editor")),
        KeyBinding::new("secondary-z", Undo, Some("Editor")),
        KeyBinding::new("secondary-shift-z", Redo, Some("Editor")),
        KeyBinding::new("secondary-y", Redo, Some("Editor")),
        KeyBinding::new("secondary-b", Split, Some("Editor")),
        KeyBinding::new("secondary-shift-b", JoinCut, Some("Editor")),
        KeyBinding::new("secondary-b", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("secondary-shift-b", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("left", PrevFrame, Some("Editor")),
        KeyBinding::new("right", NextFrame, Some("Editor")),
        KeyBinding::new("up", PrevClip, Some("Editor")),
        KeyBinding::new("down", NextClip, Some("Editor")),
        KeyBinding::new("space", PlayPause, Some("Editor")),
        KeyBinding::new("secondary-c", CopyClips, Some("Editor")),
        KeyBinding::new("secondary-v", PasteClips, Some("Editor")),
        KeyBinding::new("secondary-d", DuplicateClips, Some("Editor")),
        KeyBinding::new("secondary-a", SelectAllClips, Some("Editor")),
        KeyBinding::new("escape", ClearSelection, Some("Editor")),
        // 剪映's 向左裁剪 / 向右裁剪
        KeyBinding::new("q", TrimLeft, Some("Editor")),
        KeyBinding::new("w", TrimRight, Some("Editor")),
        KeyBinding::new("q", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("w", gpui::NoAction, Some("TextInput")),
        // the text input handles its own copy / paste / select all; Ctrl+D must not copy clips while typing
        KeyBinding::new("secondary-d", gpui::NoAction, Some("TextInput")),
        // typing a space in the narration box must not start playback
        KeyBinding::new("space", gpui::NoAction, Some("TextInput")),
    ]
}

/// A timeline tool button: icon with a tooltip.
fn tb(id: &'static str, ic: &'static str, tip: &'static str, t: &Theme) -> gpui::Stateful<Div> {
    div().id(id).cursor_pointer().tooltip(crate::ui::tip(tip)).hover_fx(6., t.hover_tint).child(tool_icon(ic, false, t))
}

/// Window x where the scrollable track area starts (page padding + header column).
/// Left edge of the timeline's track area inside its panel (padding + track heads).
const AREA_X: f32 = 16. + ED_HEAD;
const FRAME: f64 = 1. / 30.;

fn asset<'a>(p: &'a Project, id: &str) -> Option<&'a Asset> {
    p.assets.iter().find(|a| a.id == id)
}

fn fmt_tc(t: f64) -> String {
    let s = t.max(0.);
    let whole = s.floor() as u64;
    let frames = ((s - whole as f64) * 30.).floor() as u64;
    if whole >= 3600 {
        return format!("{}:{:02}:{:02}:{:02}", whole / 3600, whole / 60 % 60, whole % 60, frames.min(29));
    }
    format!("{:02}:{:02}:{:02}", whole / 60, whole % 60, frames.min(29))
}

/// The filmstrip picture for tile `k` of `n` across [src_in, src_out] (the poster when there is none).
fn strip_frame(a: &Asset, src_in: f64, src_out: f64, n: usize, k: usize) -> Option<std::path::PathBuf> {
    if a.filmstrip.is_empty() {
        return a.poster.clone();
    }
    let len = a.duration.max(0.1);
    let t = src_in + (src_out - src_in) * (k as f64 + 0.5) / n.max(1) as f64;
    let idx = ((t / len) * a.filmstrip.len() as f64).floor() as usize;
    Some(a.filmstrip[idx.min(a.filmstrip.len() - 1)].clone())
}

/// The tiles (index, x in the item) of an item `w` px wide starting at timeline x `x0`, `n` tiles across it,
/// that fall inside the visible stretch `vis` (timeline px): a 2-hour clip zoomed in is tens of thousands of
/// tiles, of which a few dozen show.
fn visible_tiles(x0: f32, w: f32, n: usize, vis: (f32, f32)) -> impl Iterator<Item = (usize, f32)> {
    let tw = w / n.max(1) as f32;
    let first = (((vis.0 - x0) / tw).floor().max(0.)) as usize;
    let last = ((((vis.1 - x0) / tw).ceil()).max(0.) as usize).min(n.saturating_sub(1));
    (first..=last).filter(move |_| n > 0 && x0 + w >= vis.0 && x0 <= vis.1).map(move |j| (j, j as f32 * tw))
}

// ---------------------------------------------------------------- material panel

/// Search results in the material panel: matching segments from this project or the whole library.
/// 「按画面找片段」 results (the 素材 tab shows them while searching): add after the selected clip, or replace it.
pub fn search_results(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let has_sel = app.ed.sel_clip.is_some();
    let mut list = div().flex().flex_col().gap(px(8.));
    if app.ed.hits.is_empty() {
        let none = if app.ed.search_whole { t!("素材库里没找到，换个说法试试") } else { t!("本项目里没找到，可以切到「整个素材库」") };
        return list.child(div().pt(px(30.)).flex().justify_center().child(hint(none, t)));
    }
    for (i, h) in app.ed.hits.iter().enumerate() {
        let Some(it) = app.lib.get(&h.id) else { continue };
        let seg = it.asset.segments.iter().find(|s| s.id == h.seg);
        let pic = seg.and_then(|s| s.thumb.clone()).or_else(|| it.asset.poster.clone());
        let label = seg.map(|s| if s.described() { s.description.clone() } else { crate::core::segments::shown_label(&s.label) }).unwrap_or_default();
        let mut cover = div().relative().w(px(112.)).h(px(64.)).flex_none().rounded(px(6.)).overflow_hidden().bg(t.raised2);
        if let Some(th) = pic {
            cover = cover.child(img(th).size_full().rounded(px(6.)).object_fit(ObjectFit::Cover)).child(crate::ui::corner_mask(6., 0., t.panel));
        }
        cover = cover.child(badge(format!("{:.1}s", h.duration())).absolute().right(px(4.)).bottom(px(4.)));
        let in_project = app.project.as_ref().is_some_and(|p| p.assets.iter().any(|a| a.lib.as_deref() == Some(h.id.as_str())));
        let actions = div()
            .flex()
            .gap(px(12.))
            .text_size(px(12.))
            .child(
                div()
                    .id(("ed-hit-add", i))
                    .cursor_pointer().hover_fx(6., t.hover_tint)
                    .text_color(t.accent)
                    .child(t!("+ 加入"))
                    .on_click(cx.listener(move |this, _, _, cx| this.ed_use_hit(i, false, cx))),
            )
            .when(has_sel, |d| {
                d.child(
                    div()
                        .id(("ed-hit-rep", i))
                        .cursor_pointer().hover_fx(6., t.hover_tint)
                        .text_color(t.text2)
                        .child(t!("替换"))
                        .on_click(cx.listener(move |this, _, _, cx| this.ed_use_hit(i, true, cx))),
                )
            })
            .when(!in_project, |d| d.child(div().text_color(t.text3).child(t!("来自素材库"))));
        list = list.child(
            div()
                .flex()
                .gap(px(10.))
                .child(cover)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(div().text_size(px(12.)).truncate().child(label))
                        .child(div().text_size(px(11.)).text_color(t.text3).truncate().child(h.why(&app.ed.search_q)))
                        .child(div().text_size(px(11.)).text_color(t.text3).truncate().child(it.title().to_string()))
                        .child(actions),
                ),
        );
    }
    list
}

/// 「给 N 句旁白配音」 in the toolbar: lines with words and no audio yet (needs the backend).
fn voice_all_button(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Option<gpui::Stateful<Div>> {
    if !app.ai().is_remote() {
        return None;
    }
    let tl = &app.project.as_ref()?.timeline;
    if let Some(j) = &app.ed.voicing {
        let done = j.total - j.queue.len();
        return Some(button("voice-all", &t!("正在配音 {done}/{total}…", done = done, total = j.total), Some("loader"), BtnKind::Ghost, BtnSize::Sm, t).opacity(0.7));
    }
    let ids: Vec<String> = tl.voice.iter().filter(|v| v.audio.is_none() && !v.text.trim().is_empty()).map(|v| v.id.clone()).collect();
    if ids.is_empty() {
        return None;
    }
    let price = app.online.pricing.as_ref().and_then(|p| p.quote("voice", ids.len() as f64)).filter(|c| *c > 0).map(|c| t!(" · 约 {c} 积分", c = c)).unwrap_or_default();
    Some(
        button("voice-all", &t!("给 {n} 句旁白配音{price}", n = ids.len(), price = price), Some("mic"), BtnKind::Ghost, BtnSize::Sm, t)
            .on_click(cx.listener(move |this, _, _, cx| this.voice_lines(ids.clone(), cx))),
    )
}

// ---------------------------------------------------------------- player

/// Widths of the material and properties panes: narrower on small windows so the player keeps room.
/// The player panel and the note for its strip. `area` is the panel's place on the page.
pub fn player_pane(app: &AicutApp, p: &Project, area: crate::core::layout::Rect, t: &Theme, cx: &mut Context<AicutApp>) -> (Div, String) {
    let tl = &p.timeline;
    let total = tl.duration();
    let (w, h) = p.brief.aspect.size_1080();
    // the stage fills the panel: strip, margins, controls 46
    let bw = (area.w - 32.).max(120.);
    let bh = (area.h - crate::dock::STRIP - 12. - 46. - 16.).max(90.);
    let k = (bw / w as f32).min(bh / h as f32);
    let mut frame = div().relative().w(px(w as f32 * k)).h(px(h as f32 * k)).bg(gpui::rgb(0x000000)).overflow_hidden().rounded(px(4.));
    if let Some(f) = &app.ed.play_frame {
        frame = frame.child(img(f.clone()).size_full().object_fit(ObjectFit::Fill));
    } else if let Some(f) = &app.ed.scrub_frame {
        // the source picture, framed like the export will frame it (fill / whole picture, zoom, position)
        let look = tlops::clip_at(tl, app.ed.playhead).map(|(i, _)| tl.clips[i].look.clone()).unwrap_or_default();
        frame = framed(frame, f.clone(), &look, (w as f32 * k, h as f32 * k));
    } else if let Some(f) = &app.ed.preview {
        // Fill the output frame like the export will (centre crop).
        frame = frame.child(img(f.clone()).size_full().object_fit(ObjectFit::Cover));
    }
    // paused: drag the picture to move it, its corner to zoom; 画中画 the same way (click one to pick it)
    let paused = app.ed.play_frame.is_none();
    let (fw, fh) = (w as f32 * k, h as f32 * k);
    let pip_sel = app.ed.sel_placed.filter(|s| s.0).map(|s| s.1);
    let handle = |id: &'static str| div().id(id).absolute().size(px(14.)).rounded(px(3.)).bg(gpui::rgb(0xffffff)).border_1().border_color(t.accent).cursor(gpui::CursorStyle::ResizeUpLeftDownRight);
    if paused {
        if let (Some(f), Some((ci, _))) = (&app.ed.scrub_frame, tlops::clip_at(tl, app.ed.playhead)) {
            let look = tl.clips[ci].look.clone();
            let sz = f.size(0);
            let (iw, ih) = (sz.width.0.max(1) as f32, sz.height.0.max(1) as f32);
            let z = look.zoom.clamp(1., 3.) as f32;
            let kk = match look.fit {
                Fit::Fill => (fw / iw).max(fh / ih) * z,
                Fit::Fit => (fw / iw).min(fh / ih) * z,
            };
            let over = (fw - iw * kk, fh - ih * kk);
            let (pan, zoom) = ((look.pan_x, look.pan_y), look.zoom);
            frame = frame.child(
                div()
                    .id("main-drag")
                    .absolute()
                    .inset_0()
                    .cursor(gpui::CursorStyle::OpenHand)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if this.timeline().is_some_and(|t| t.track("main").locked || t.clips.get(ci).is_some_and(|c| c.locked)) {
                            return;
                        }
                        this.select_clip_here(ci, cx);
                        this.start_player_drag(crate::editor_ops::PlayerDrag::MainPan { x0: f32::from(e.position.x), y0: f32::from(e.position.y), orig: pan, over }, cx);
                    })),
            );
            if pip_sel.is_none() && app.ed.sel_clip == Some(ci) {
                frame = frame.child(handle("main-zoom").right(px(2.)).bottom(px(2.)).on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let (x0, y0) = (f32::from(e.position.x), f32::from(e.position.y));
                    // the frame's centre: the handle sits at its bottom-right corner
                    let (c0, c1) = (x0 - fw / 2., y0 - fh / 2.);
                    this.start_player_drag(crate::editor_ops::PlayerDrag::MainZoom { cx: c0, cy: c1, d0: ((x0 - c0).powi(2) + (y0 - c1).powi(2)).sqrt(), orig: zoom }, cx);
                })));
            }
        }
        let mut shown: Vec<(usize, &crate::core::model::Placed)> = tl.overlays.iter().enumerate().filter(|(_, o)| app.ed.scrub_pips.iter().any(|(id, _)| id == &o.id)).collect();
        shown.sort_by_key(|(_, o)| o.track);
        for (idx, o) in shown {
            let Some((_, pic)) = app.ed.scrub_pips.iter().find(|(id, _)| id == &o.id) else { continue };
            let sz = pic.size(0);
            let (iw, ih) = (sz.width.0.max(1) as f32, sz.height.0.max(1) as f32);
            let pw = fw * o.scale.clamp(0.05, 4.) as f32;
            let ph = pw * ih / iw;
            let (l, tp) = (fw * o.x as f32 - pw / 2., fh * o.y as f32 - ph / 2.);
            let sel = pip_sel == Some(idx);
            let orig = (o.x, o.y);
            let scale = o.scale;
            let locked = tl.track(&crate::core::model::pip_key(o.track)).locked;
            frame = frame.child(img(pic.clone()).absolute().left(px(l)).top(px(tp)).w(px(pw)).h(px(ph)).opacity(o.look.opacity.clamp(0., 1.) as f32)).child(
                div()
                    .id(("pip-box", idx))
                    .absolute()
                    .left(px(l))
                    .top(px(tp))
                    .w(px(pw))
                    .h(px(ph))
                    .when(sel, |d| d.border_2().border_color(t.accent))
                    .cursor(gpui::CursorStyle::OpenHand)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.pick_placed(true, idx, cx);
                        if !locked {
                            this.start_player_drag(crate::editor_ops::PlayerDrag::PipMove { x0: f32::from(e.position.x), y0: f32::from(e.position.y), orig, frame: (fw, fh) }, cx);
                        }
                    })),
            );
            if sel && !locked {
                frame = frame.child(handle("pip-scale").left(px(l + pw - 8.)).top(px(tp + ph - 8.)).on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let (x0, y0) = (f32::from(e.position.x), f32::from(e.position.y));
                    let (c0, c1) = (x0 - pw / 2., y0 - ph / 2.);
                    this.start_player_drag(crate::editor_ops::PlayerDrag::PipScale { cx: c0, cy: c1, d0: ((x0 - c0).powi(2) + (y0 - c1).powi(2)).sqrt(), orig: scale }, cx);
                })));
            }
        }
    }
    // 文字轨 at the playhead (playback frames already have them burnt in)
    if app.ed.play_frame.is_none() {
        let (fw, fh) = (w as f32 * k, h as f32 * k);
        for item in tl.texts.iter().filter(|x| !tl.track("text").hidden && app.ed.playhead >= x.start && app.ed.playhead < x.end() && !x.text.trim().is_empty()) {
            frame = frame.child(text_overlay(item, (fw, fh), app.ed.sel_text.is_some_and(|s| tl.texts.get(s).is_some_and(|x| x.id == item.id)), t));
        }
    }
    // AI-generated shots are marked like the export marks them.
    if tlops::clip_at(tl, app.ed.playhead).is_some_and(|(i, _)| tl.clips[i].ai) {
        frame = frame.child(badge(t!("AI 生成")).absolute().right(px(6.)).top(px(6.)));
    }
    // Narration under the playhead shown as a subtitle, styled like the export (playback frames come without it).
    {
        let ph_now = app.ed.playhead;
        let spoken = tl.voice.iter().find(|v| ph_now >= v.start && ph_now <= v.start + v.duration.max(0.5)).map(|v| v.text.clone()).filter(|s| !s.is_empty());
        let said = tl.captions.iter().find(|c| ph_now >= c.start && ph_now < c.end).map(|c| c.text.clone());
        if let Some(text) = spoken.or(said) {
            if !text.is_empty() {
                let st = tl.subtitle;
                let fh = h as f32 * k;
                let size = (fh * 0.034 * st.scale.clamp(0.6, 1.8) as f32).max(9.);
                let mut sub = div().px(px(size * 0.33)).rounded(px(2.)).text_size(px(size)).line_height(px(size * 1.3)).font_weight(FontWeight::BOLD).child(text);
                sub = match st.look {
                    SubtitleLook::Plate => sub.bg(gpui::rgba(0x00000073)).text_color(gpui::rgb(0xffffff)),
                    SubtitleLook::Outline => sub.text_color(gpui::rgb(0xffffff)),
                    SubtitleLook::Yellow => sub.text_color(gpui::rgb(0xffd43b)),
                };
                frame = frame.child(div().absolute().left(px(8.)).right(px(8.)).top(px(fh * st.y.clamp(0.05, 0.92) as f32)).flex().justify_center().child(sub));
            }
        }
    }
    // 抖音's own text and button areas, to keep subtitles and price tags out of them
    if app.ed.safe_area {
        let (fw, fh) = (w as f32 * k, h as f32 * k);
        let zone = |l: f32, tp: f32, zw: f32, zh: f32, name: &'static str| {
            div()
                .absolute()
                .left(px(l))
                .top(px(tp))
                .w(px(zw))
                .h(px(zh))
                .bg(gpui::rgba(0xff3b3b26))
                .border_1()
                .border_color(gpui::rgba(0xff3b3b99))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.))
                .text_color(gpui::rgb(0xffffff))
                .child(name)
        };
        frame = frame.child(zone(0., fh * 0.8, fw, fh * 0.2, t!("抖音文案和购物车"))).child(zone(fw * 0.85, fh * 0.38, fw * 0.15, fh * 0.42, t!("按钮")));
    }
    let playing = app.is_playing();
    let play_hint = match app.ed.playing.as_ref() {
        Some(pb) if !pb.is_started() => Some(t!("准备播放…")),
        Some(pb) if pb.audio_status() == AudioStatus::Unavailable => Some(t!("没有可用的声音输出，静音播放")),
        _ => None,
    };
    // 比例 (like 剪映): 原始 follows the first clip on the main track, or a fixed ratio
    let mut ratio_menu = crate::ui::menu_panel(t).on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_aspect_menu(cx)));
    ratio_menu = ratio_menu.child(crate::ui::menu_item("ratio-auto", t!("原始"), p.brief.aspect_auto, t).on_click(cx.listener(|this, _, _, cx| this.set_aspect(None, cx))));
    for (a, word) in [(Aspect::Portrait, t!("竖屏")), (Aspect::Landscape, t!("横屏")), (Aspect::Square, t!("方形"))] {
        ratio_menu = ratio_menu.child(
            crate::ui::menu_item(gpui::SharedString::from(format!("ratio-{}", a.label())), format!("{} {word}", a.label()), !p.brief.aspect_auto && p.brief.aspect == a, t)
                .on_click(cx.listener(move |this, _, _, cx| this.set_aspect(Some(a), cx))),
        );
    }
    let ratio = div()
        .relative()
        .child(
            div()
                .id("ratio")
                .px(px(8.))
                .h(px(24.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .text_size(px(12.))
                .cursor_pointer()
                .hover_fx(6., t.hover_tint)
                .bg(if app.ed.aspect_menu { t.accent_soft } else { t.raised })
                .child(div().text_color(t.text3).child(t!("比例")))
                .child(div().text_color(t.text).child(if p.brief.aspect_auto { t!("原始 {r}", r = p.brief.aspect.label()) } else { p.brief.aspect.label().to_string() }))
                .child(icon("chev_down", 12., t.text3))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_aspect_menu(cx))),
        )
        .when(app.ed.aspect_menu, |d| d.child(gpui::deferred(div().absolute().bottom(px(30.)).right_0().child(ratio_menu))));
    let note = match app.ed.sel_clip.and_then(|i| tl.clips.get(i).map(|c| (i, c))) {
        Some((i, c)) => t!("镜头 {i} / {n} · {name}", i = i + 1, n = tl.clips.len(), name = asset(p, &c.asset_id).map(|a| a.name.as_str()).unwrap_or(t!("素材已移除"))),
        None => String::new(),
    };
    let body = div()
        .size_full()
        .flex()
        .flex_col()
        .bg(t.bg)
        .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
            if this.ed.pdrag.is_some() {
                this.player_drag_to(f32::from(e.position.x), f32::from(e.position.y), cx);
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_player_drag(cx)))
        .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_player_drag(cx)))
        .child(div().flex_1().mx(px(16.)).mt(px(12.)).rounded(px(8.)).bg(t.stage).flex().items_center().justify_center().overflow_hidden().child(frame))
        .child(
            div()
                .h(px(46.))
                .flex_none()
                .px(px(16.))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .text_size(px(12.))
                        .child(div().text_color(t.accent).font_weight(FontWeight::MEDIUM).child(fmt_tc(app.ed.playhead)))
                        .child(div().text_color(t.text3).child(format!(" / {}", fmt_tc(total)))),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .child(div().id("prev-clip").cursor_pointer().hover_fx(6., t.hover_tint).child(icon("skip_back", 15., t.text2)).on_click(cx.listener(|this, _, _, cx| step_clip(this, -1, cx))))
                        .child(div().id("prev-frame").cursor_pointer().hover_fx(6., t.hover_tint).child(icon("arrow_left", 15., t.text2)).on_click(cx.listener(|this, _, _, cx| {
                            let p = this.ed.playhead - FRAME;
                            this.set_playhead(p, cx)
                        })))
                        .child(
                            div()
                                .id("play")
                                .cursor_pointer().hover_fx(6., t.hover_tint)
                                .size(px(32.))
                                .rounded_full()
                                .bg(t.accent)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(if playing { "pause" } else { "play" }, 15., gpui::rgb(0xffffff)))
                                .tooltip(crate::ui::tip(t!("播放 / 暂停（空格）")))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    window.focus(&this.editor_focus);
                                    this.toggle_play(cx)
                                })),
                        )
                        .child(div().id("next-frame").cursor_pointer().hover_fx(6., t.hover_tint).child(icon("arrow_right", 15., t.text2)).on_click(cx.listener(|this, _, _, cx| {
                            let p = this.ed.playhead + FRAME;
                            this.set_playhead(p, cx)
                        })))
                        .child(div().id("next-clip").cursor_pointer().hover_fx(6., t.hover_tint).child(icon("skip_fwd", 15., t.text2)).on_click(cx.listener(|this, _, _, cx| step_clip(this, 1, cx)))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .when_some(play_hint, |d, h| d.child(div().min_w_0().overflow_hidden().child(hint(h, t))))
                        .child(ratio)
                        .child(
                            div()
                                .id("safe-area")
                                .px(px(8.))
                                .h(px(24.))
                                .flex()
                                .items_center()
                                .rounded(px(6.))
                                .text_size(px(12.))
                                .cursor_pointer().hover_fx(6., t.hover_tint)
                                .bg(if app.ed.safe_area { t.accent_soft } else { t.raised })
                                .text_color(if app.ed.safe_area { t.text } else { t.text2 })
                                .child(t!("安全区"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ed.safe_area = !this.ed.safe_area;
                                    cx.notify();
                                })),
                        ),
                ),
        );
    (body, note)
}

fn step_clip(app: &mut AicutApp, dir: i32, cx: &mut Context<AicutApp>) {
    let n = app.project.as_ref().map(|p| p.timeline.clips.len()).unwrap_or(0);
    if n == 0 {
        return;
    }
    let cur = app.ed.sel_clip.unwrap_or(0) as i32;
    let to = (cur + dir).clamp(0, n as i32 - 1) as usize;
    app.select_clip(to, cx);
}

// ---------------------------------------------------------------- properties

pub fn props_pane(app: &AicutApp, p: &Project, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let tl = &p.timeline;
    let base = div().size_full().flex().flex_col().child(clip_tabs(app, t, cx));
    if app.ed.sel_music {
        if let Some(m) = tl.music.as_ref() {
            return div().size_full().flex().flex_col().child(music_pane(m, t, cx));
        }
    }
    if let Some(k) = app.ed.sel_caption {
        if let Some(c) = tl.captions.get(k) {
            return div().size_full().flex().flex_col().child(caption_pane(app, c, window, t, cx));
        }
    }
    if let Some((pip, k)) = app.ed.sel_placed {
        if let Some(o) = if pip { tl.overlays.get(k) } else { tl.sounds.get(k) } {
            return div().size_full().flex().flex_col().child(placed_pane(p, pip, o, t, cx));
        }
    }
    if app.ed.prop_tab == 3 && app.ed.sel_text.is_none() && app.ed.sel_transition.is_none() {
        return base.child(subtitle_pane(app, tl.subtitle, t, cx));
    }
    let Some(i) = app.ed.sel_clip.filter(|i| *i < tl.clips.len()) else {
        return base.child(div().p(px(18.)).child(hint(t!("在时间线上选一个镜头"), t)));
    };
    if let Some(k) = app.ed.sel_text.filter(|k| *k < tl.texts.len()) {
        return base.child(text_pane(app, &tl.texts[k], window, t, cx));
    }
    if let Some(ti) = app.ed.sel_transition.filter(|ti| *ti > 0 && *ti < tl.clips.len()) {
        return base.child(transition_pane(p, ti, t, cx));
    }
    if app.ed.prop_tab > 0 {
        return base.child(look_pane(app, &tl.clips[i], t, cx));
    }
    let c = &tl.clips[i];
    let a = asset(p, &c.asset_id);
    let starts = tlops::starts(tl);
    let (c0, c1) = (starts[i], starts[i + 1]);
    let row = |k: &str, v: String| div().flex().justify_between().text_size(px(12.)).child(div().text_color(t.text3).child(k.to_string())).child(div().child(v));
    let nudge = |id: &'static str, label: &'static str, which_in: bool, delta: f64| {
        div()
            .id(id)
            .h(px(24.))
            .px(px(7.))
            .flex()
            .items_center()
            .rounded(px(5.))
            .bg(t.raised)
            .cursor_pointer().hover_fx(6., t.hover_tint)
            .text_size(px(12.))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.nudge_trim(which_in, delta, cx)))
    };
    let lock_note = div()
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(7.))
        .bg(t.raised)
        .text_size(px(12.))
        .text_color(t.text2)
        .child(icon(if c.locked { "lock" } else { "unlock" }, 13., t.text2))
        .child(if c.locked { t!("画面已锁定，旁白可编辑") } else { t!("画面未锁定，可以裁剪、替换或删除") });

    // Narration line for this clip.
    let line = app.ed.sel_line.and_then(|li| tl.voice.get(li));
    let voice_block = match line {
        Some(v) => {
            let end = v.start + v.duration;
            let fits = end <= c1 + 0.05;
            let color = if v.text.trim().is_empty() { t.text3 } else if fits { t.green } else { t.amber };
            let msg = if v.text.trim().is_empty() {
                t!("输入这句旁白").to_string()
            } else if fits && v.audio.is_some() {
                t!("已配音 {d} 秒，对得上画面", d = format!("{:.1}", v.duration))
            } else if fits {
                t!("约 {d} 秒，对得上画面", d = format!("{:.1}", v.duration))
            } else {
                t!("约 {d} 秒，旁白到 {end} 秒，超出镜头结尾 {over} 秒", d = format!("{:.1}", v.duration), end = format!("{:.1}", end), over = format!("{:.1}", end - c1))
            };
            let fill = ((v.duration / (c1 - v.start).max(0.1)) as f32).min(1.);
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(input_box(&app.inputs().line, 36., window, cx, t))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_size(px(12.))
                        .child(div().flex().items_center().gap(px(4.)).text_color(color).child(icon(if fits { "check" } else { "alert" }, 13., color)).child(msg))
                        .child(div().text_color(t.text3).child(t!("从 {s} 秒开始", s = format!("{:.1}", v.start)))),
                )
                .child(div().h(px(6.)).rounded(px(3.)).bg(t.raised2).child(div().h_full().w(gpui::relative(fill)).rounded(px(3.)).bg(color)))
                .child({
                    let room = (c1 - v.start).max(0.);
                    let remote = app.ai().is_remote();
                    let busy = app.ed.shortening.is_some();
                    let mut row = div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(button("del-line", t!("删除这句"), Some("trash"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.delete_line(cx))));
                    if v.by_ai {
                        row = row.child(
                            button("keep-line", t!("AI 写的 · 保留"), Some("sparkles"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(li) = this.ed.sel_line {
                                    this.keep_ai_line(li, cx);
                                }
                            })),
                        );
                    }
                    if remote && !v.text.trim().is_empty() {
                        let id = v.id.clone();
                        let voicing = app.ed.voicing.is_some();
                        let price = app.online.pricing.as_ref().and_then(|p| p.quote("voice", 1.)).filter(|c| *c > 0).map(|c| t!(" · {c} 积分", c = c)).unwrap_or_default();
                        let label = if voicing { t!("正在配音…").to_string() } else if v.audio.is_some() { t!("重新配音{price}", price = price) } else { t!("配音{price}", price = price) };
                        row = row.child(
                            button("voice-line", &label, Some(if voicing { "loader" } else { "mic" }), BtnKind::Secondary, BtnSize::Sm, t)
                                .when(voicing, |b| b.opacity(0.6))
                                .on_click(cx.listener(move |this, _, _, cx| this.voice_lines(vec![id.clone()], cx))),
                        );
                    }
                    if !fits && !v.text.trim().is_empty() && room >= 0.5 {
                        row = row.child(if remote {
                            button("shorten-line", &if busy { t!("正在改短…").to_string() } else { t!("AI 改短到 {d} 秒", d = format!("{:.1}", room)) }, Some(if busy { "loader" } else { "sparkles" }), BtnKind::Secondary, BtnSize::Sm, t)
                                .when(busy, |b| b.opacity(0.6))
                                .on_click(cx.listener(move |this, _, _, cx| this.shorten_line(room, cx)))
                        } else {
                            div().id("shorten-hint").child(hint(t!("连接后端后可以 AI 改短"), t))
                        });
                    }
                    row
                })
        }
        None => div()
            .flex()
            .items_center()
            .justify_between()
            .child(hint(t!("这个镜头没有旁白"), t))
            .child(button("add-line", t!("添加一句旁白"), Some("plus"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.add_line(cx)))),
    };

    base.child(
        div()
            .id("props-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(18.))
            .py(px(12.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_end()
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t!("镜头 {n}", n = i + 1)))
                    .child(hint(t!("{a}–{b} 秒 · {d} 秒", a = format!("{:.1}", c0), b = format!("{:.1}", c1), d = format!("{:.1}", c.duration())), t)),
            )
            .child(row(t!("来源"), a.map(|a| a.name.clone()).unwrap_or_else(|| t!("素材已移除").into())))
            .when(app.selected().len() > 1, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(12.))
                        .text_color(t.text2)
                        .child(t!("还选中了 {n} 个镜头", n = app.selected().len() - 1))
                        .child(button("multi-del", t!("一起删除"), Some("trash"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))))
                        .child(button("multi-dup", t!("复制一份"), Some("plus"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.duplicate(cx)))),
                )
            })
            .when(c.by_ai, |d| {
                d.child(
                    div()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(t.amber_soft)
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(12.))
                        .child(icon("sparkles", 13., t.amber))
                        .child(div().flex_1().min_w_0().child(t!("AI 选的镜头，看一下合不合适；改了它或点「保留」后标记消失")))
                        .child(button("keep-ai", t!("保留"), Some("check"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(move |this, _, _, cx| this.keep_ai_clip(i, cx)))),
                )
            })
            .child(lock_note)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(12.))
                    .child(div().text_color(t.text3).child(t!("入点 {v}", v = format!("{:.2}", c.src_in))))
                    .child(div().flex().gap(px(4.)).child(nudge("in-m1", "−1s", true, -1.)).child(nudge("in-m", "−0.1", true, -0.1)).child(nudge("in-p", "+0.1", true, 0.1)).child(nudge("in-p1", "+1s", true, 1.))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(12.))
                    .child(div().text_color(t.text3).child(t!("出点 {v}", v = format!("{:.2}", c.src_out))))
                    .child(div().flex().gap(px(4.)).child(nudge("out-m1", "−1s", false, -1.)).child(nudge("out-m", "−0.1", false, -0.1)).child(nudge("out-p", "+0.1", false, 0.1)).child(nudge("out-p1", "+1s", false, 1.))),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(button("mv-l", t!("前移"), Some("arrow_left"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.move_selected(-1, cx))))
                    .child(button("mv-r", t!("后移"), Some("arrow_right"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.move_selected(1, cx))))
                    .child(button("lock", if c.locked { t!("解锁") } else { t!("锁定") }, Some(if c.locked { "unlock" } else { "lock" }), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.toggle_lock(cx))))
                    .child(button("del-clip", t!("删除镜头"), Some("trash"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx)))),
            )
            .child(div().h(px(1.)).bg(t.line).my(px(2.)))
            .child(label(t!("旁白"), t))
            .child(voice_block),
    )
}

// ---------------------------------------------------------------- timeline

/// Width of the track heads of the 剪辑 timeline.
const ED_HEAD: f32 = 100.;
/// Space between rows.
const ROW_GAP: f32 = 4.;
/// The ruler's height.
const RULER: f32 = 30.;

/// A row of the 剪辑 timeline. Like 剪映, only rows with something on them are shown (texts and subtitles, the
/// 画中画 tracks, the main track, narration, music, the audio tracks); while a segment is dragged there is an
/// empty row above and below to start a new track.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lane {
    NewPip,
    Text(usize),
    Sub,
    Pip(u8),
    Main,
    Voice,
    Music,
    Audio(u8),
    NewAudio,
}

fn lane_h(l: Lane) -> f32 {
    match l {
        Lane::Main => crate::editor_ops::PIP_ROW - ROW_GAP,
        Lane::Pip(_) | Lane::NewPip => crate::editor_ops::PIP_ROW - ROW_GAP,
        Lane::Audio(_) | Lane::NewAudio | Lane::Music => crate::editor_ops::AUDIO_ROW - ROW_GAP,
        Lane::Voice => 28.,
        Lane::Text(_) | Lane::Sub => 26.,
    }
}

/// Ruler steps (seconds) with ≥ 90 px between labels, and its small ticks.
fn ruler_steps(z: f32) -> (f64, f64) {
    let majors = [5. / 30., 10. / 30., 0.5, 1., 2., 5., 10., 15., 30., 60., 120., 300., 600., 1200., 1800., 3600.];
    let major = majors.iter().copied().find(|s| s * z as f64 >= 90.).unwrap_or(7200.);
    let minor = if major < 1. { 1. / 30. * (major * 30. / 5.).max(1.) } else { major / 5. };
    (major, minor)
}

/// A ruler label: 「MM:SS」 on whole seconds, 「10f」 between them (frames at 30 fps).
fn ruler_label(t: f64) -> String {
    let whole = (t - t.round()).abs() < 1e-6;
    if whole {
        let s = t.round() as u32;
        if s >= 3600 {
            return format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
        }
        format!("{:02}:{:02}", s / 60, s % 60)
    } else {
        format!("{}f", ((t - t.floor()) * 30.).round() as u32)
    }
}

pub fn timeline_pane(app: &AicutApp, p: &Project, area: crate::core::layout::Rect, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let tl = &p.timeline;
    let z = app.ed.zoom;
    let total = tl.duration();
    // where the panel is: pointer x → time needs it
    app.ed.tl_x.set(area.x);
    let view_w = area.w - 32. - ED_HEAD;
    app.ed.tl_view_w.set(view_w);
    let width = (total as f32 * z + 120.).max(view_w);
    let x = |s: f64| s as f32 * z;
    // what is on screen (timeline px, with a margin): only that is drawn
    let off = -f32::from(app.ed.scroll.offset().x);
    let vis = (off - 400., off + view_w + 400.);
    let dragging = cx.has_active_drag();
    // a main clip or a 画中画 being moved: room for a new 画中画 track above
    let moving_video = matches!(app.ed.drag, Some(Drag::Move { moving: true, .. }) | Some(Drag::Placed { pip: true, moving: true, .. }));
    let starts = tlops::starts(tl);
    let main_locked = tl.track("main").locked;
    let sel_ring = t.text;

    // texts that overlap in time go on separate rows (up to 3)
    let text_row = {
        let mut order: Vec<usize> = (0..tl.texts.len()).collect();
        order.sort_by(|&a, &b| tl.texts[a].start.total_cmp(&tl.texts[b].start));
        let mut row_end: Vec<f64> = Vec::new();
        let mut row = vec![0usize; tl.texts.len()];
        for k in order {
            let x = &tl.texts[k];
            let r = row_end.iter().position(|&e| e <= x.start + 1e-6).unwrap_or_else(|| {
                row_end.push(f64::MIN);
                row_end.len() - 1
            });
            let r = r.min(2);
            row_end[r] = row_end[r].max(x.end());
            row[k] = r;
        }
        row
    };
    let text_rows = if tl.texts.is_empty() { 0 } else { text_row.iter().copied().max().unwrap_or(0) + 1 };

    // ---- rows, top to bottom; the main track a little above the middle when there is room
    let mut lanes: Vec<Lane> = (0..text_rows).map(Lane::Text).collect();
    if !tl.voice.is_empty() || !tl.captions.is_empty() {
        lanes.push(Lane::Sub);
    }
    lanes.extend((1..=tl.pip_tracks()).rev().map(Lane::Pip));
    lanes.push(Lane::Main);
    if !tl.voice.is_empty() {
        lanes.push(Lane::Voice);
    }
    if tl.music.is_some() {
        lanes.push(Lane::Music);
    }
    lanes.extend((1..=tl.audio_tracks()).map(Lane::Audio));
    let stack: f32 = lanes.iter().map(|l| lane_h(*l) + ROW_GAP).sum();
    let main_off: f32 = lanes.iter().take_while(|l| **l != Lane::Main).map(|l| lane_h(*l) + ROW_GAP).sum();
    let avail = (area.h - crate::dock::STRIP - 42. - RULER).max(60.);
    let mut top = RULER + if stack + 16. < avail { (avail * 0.42 - lane_h(Lane::Main) / 2. - main_off).max(10.) } else { 10. };
    // a new 画中画 row above while dragging: in the free space when there is some
    if (dragging || moving_video) && top - RULER < crate::editor_ops::PIP_ROW + 6. {
        top = RULER + crate::editor_ops::PIP_ROW + 6.;
    }
    let mut rows: Vec<(Lane, f32)> = Vec::new();
    let mut y = top;
    for l in &lanes {
        rows.push((*l, y));
        y += lane_h(*l) + ROW_GAP;
    }
    if dragging || moving_video {
        rows.insert(0, (Lane::NewPip, top - crate::editor_ops::PIP_ROW));
    }
    if dragging {
        rows.push((Lane::NewAudio, y));
        y += lane_h(Lane::NewAudio) + ROW_GAP;
    }
    let end = (y + 24.).max(avail + RULER);
    let lane_y = |l: Lane| rows.iter().find(|(r, _)| *r == l).map(|(_, y)| *y);
    let yv = lane_y(Lane::Main).unwrap_or(top);
    let hv = lane_h(Lane::Main);

    let mut content = div().relative().w(px(width)).h(px(end));
    // empty space: a click moves the playhead there and lets go of what was picked
    content = content.child(
        div()
            .id("tl-bg")
            .absolute()
            .left_0()
            .top(px(RULER))
            .w(px(width))
            .h(px(end - RULER))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
                let at = x_to_time(this, f32::from(e.position.x));
                this.ed.clear_item_selection();
                this.start_drag(Drag::Playhead, cx);
                this.set_playhead(at, cx);
            })),
    );
    // lane bands
    for (l, ly) in &rows {
        if matches!(l, Lane::NewPip | Lane::NewAudio) {
            continue;
        }
        content = content.child(div().absolute().left_0().top(px(*ly - 1.)).w(px(width)).h(px(lane_h(*l) + 2.)).bg(gpui::rgba(if *l == Lane::Main { 0xffffff0a } else { 0xffffff05 })));
    }
    // ruler: frames when zoomed in; click or drag to move the playhead
    let (major, minor) = ruler_steps(z);
    let mut ruler = div().id("ruler-hit").absolute().left_0().top_0().w(px(width)).h(px(RULER)).cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
        let t = x_to_time(this, f32::from(e.position.x));
        this.start_drag(Drag::Playhead, cx);
        this.set_playhead(t, cx);
    }));
    let n_minor = ((total.max(1.) + major) / minor).ceil() as usize;
    let first_tick = ((vis.0.max(0.) / z) as f64 / minor).floor() as usize;
    let last_tick = (((vis.1 / z) as f64 / minor).ceil() as usize).min(n_minor);
    for i in first_tick..=last_tick {
        let tt = i as f64 * minor;
        let is_major = ((tt / major) - (tt / major).round()).abs() < 1e-6;
        ruler = ruler.child(div().absolute().left(px(x(tt))).top(px(if is_major { RULER - 10. } else { RULER - 5. })).w(px(1.)).h(px(if is_major { 10. } else { 5. })).bg(if is_major { t.text3 } else { t.raised2 }));
        if is_major {
            ruler = ruler.child(div().absolute().left(px(x(tt) + 4.)).top(px(5.)).text_size(px(11.)).text_color(t.text3).child(ruler_label(tt)));
        }
    }
    content = content.child(ruler);

    // ---- texts
    for (k, item) in tl.texts.iter().enumerate() {
        let Some(ly) = lane_y(Lane::Text(text_row[k])) else { continue };
        let h = lane_h(Lane::Text(0));
        let w = ((item.duration as f32) * z - 2.).max(10.);
        let sel = app.ed.sel_text == Some(k);
        content = content
            .child(
                div()
                    .id(("text", k))
                    .absolute()
                    .left(px(x(item.start) + 1.))
                    .top(px(ly))
                    .w(px(w))
                    .h(px(h))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .cursor_pointer()
                    .bg(gpui::rgba(0xd9822b4d))
                    .border_1()
                    .border_color(if sel { sel_ring } else { gpui::rgba(0xd9822bcc) })
                    .when(sel, |d| d.border_2())
                    .text_size(px(11.))
                    .text_color(t.text)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.pick_text(k, cx);
                        if this.timeline().is_some_and(|t| t.track("text").locked) {
                            return;
                        }
                        let start = this.project.as_ref().and_then(|p| p.timeline.texts.get(k)).map(|x| x.start).unwrap_or(0.);
                        this.start_drag(Drag::Text { idx: k, x0: f32::from(e.position.x), orig: start, moving: false }, cx);
                    }))
                    .when(item.by_ai, |d| d.child(icon("sparkles", 10., t.amber)))
                    .child(icon("type", 10., t.text2))
                    .child(div().flex_1().min_w_0().truncate().child(item.text.clone())),
            )
            .when(sel, |d| {
                d.child(
                    div()
                        .id(("text-end", k))
                        .absolute()
                        .left(px(x(item.end()) - 5.))
                        .top(px(ly))
                        .w(px(6.))
                        .h(px(h))
                        .rounded(px(3.))
                        .bg(sel_ring)
                        .cursor(gpui::CursorStyle::ResizeLeftRight)
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let dur = this.project.as_ref().and_then(|p| p.timeline.texts.get(k)).map(|x| x.duration).unwrap_or(1.);
                            this.start_drag(Drag::TextEnd { idx: k, x0: f32::from(e.position.x), orig: dur, moving: false }, cx);
                        })),
                )
            });
    }
    // ---- subtitles: narration lines (blue) and 字幕 of the footage (teal)
    if let Some(ly) = lane_y(Lane::Sub) {
        let h = lane_h(Lane::Sub);
        for (li, v) in tl.voice.iter().enumerate() {
            let w = (v.duration.max(0.4) as f32 * z - 2.).max(8.);
            let sel = app.ed.sel_line == Some(li);
            let over = tlops::clip_at(tl, v.start).map(|(ci, _)| v.start + v.duration > starts[ci + 1] + 0.05).unwrap_or(false);
            content = content.child(
                div()
                    .id(("line", li))
                    .absolute()
                    .left(px(x(v.start) + 1.))
                    .top(px(ly))
                    .w(px(w))
                    .h(px(h))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .cursor_pointer()
                    .bg(if over { t.amber_soft } else { gpui::rgba(0x3b82f640) })
                    .border_1()
                    .border_color(if sel { sel_ring } else if over { t.amber } else { gpui::rgba(0x3b82f6cc) })
                    .text_size(px(11.))
                    .text_color(t.text)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let start = this.project.as_ref().and_then(|p| p.timeline.voice.get(li)).map(|v| v.start).unwrap_or(0.);
                        this.ed.clear_item_selection();
                        this.ed.voice_picked = true;
                        this.set_playhead(start + 0.05, cx);
                        this.ed.sel_line = Some(li);
                        this.sync_line_input(cx);
                        if this.timeline().is_some_and(|t| t.track("voice").locked) {
                            return;
                        }
                        this.start_drag(Drag::Line { line: li, x0: f32::from(e.position.x), orig: start, moving: false }, cx);
                    }))
                    .when(v.by_ai, |d| d.child(icon("sparkles", 10., t.amber)))
                    .child(icon("text", 10., t.text2))
                    .child(div().flex_1().min_w_0().truncate().child(if v.text.is_empty() { t!("（空）").to_string() } else { v.text.clone() })),
            );
        }
        for (k, c) in tl.captions.iter().enumerate() {
            let w = ((c.end - c.start).max(0.3) as f32 * z - 2.).max(8.);
            let sel = app.ed.sel_caption == Some(k);
            content = content.child(
                div()
                    .id(("caption", k))
                    .absolute()
                    .left(px(x(c.start) + 1.))
                    .top(px(ly))
                    .w(px(w))
                    .h(px(h))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .cursor_pointer()
                    .bg(gpui::rgba(0x14b8a640))
                    .border_1()
                    .border_color(if sel { sel_ring } else { gpui::rgba(0x14b8a6cc) })
                    .text_size(px(11.))
                    .text_color(t.text)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.pick_caption(k, cx);
                    }))
                    .child(icon("captions", 10., gpui::rgb(0x14b8a6)))
                    .child(div().flex_1().min_w_0().truncate().child(c.text.clone())),
            );
        }
    }
    // ---- main track: pictures, the sound's waveform under them, cut handles on the selected clip
    for (i, c) in tl.clips.iter().enumerate() {
        let a = asset(p, &c.asset_id);
        let cw = (c.duration() as f32 * z - 2.).max(4.);
        let sel = app.ed.sel_clip == Some(i) && app.ed.sel_placed.is_none() && app.ed.sel_text.is_none() && app.ed.sel_caption.is_none() && !app.ed.sel_music;
        let in_sel = sel || app.ed.sel_more.contains(&i);
        let moving = matches!(app.ed.drag, Some(Drag::Move { clip, moving: true, .. }) if clip == i);
        let sound = a.is_some_and(|a| a.has_audio && a.kind == AssetKind::Video) && c.look.volume > 0.001 && !tl.track("main").muted;
        let pic_h = if sound { hv - 16. } else { hv };
        let n = ((cw / (pic_h * 16. / 9.)).ceil() as usize).max(1);
        let mut clip = div()
            .id(("clip", i))
            .absolute()
            .left(px(x(starts[i]) + 1.))
            .top(px(yv))
            .w(px(cw))
            .h(px(hv))
            .flex()
            .flex_col()
            .rounded(px(5.))
            .overflow_hidden()
            .bg(gpui::rgb(0x1c3b3b))
            .cursor_pointer()
            .when(moving, |d| d.opacity(0.35))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let how = if e.modifiers.shift { Pick::Range } else if e.modifiers.secondary() { Pick::Toggle } else { Pick::One };
                this.pick_clip(i, how, cx);
                if how == Pick::One && !this.timeline().is_some_and(|t| t.track("main").locked) {
                    let (x0, y0) = (f32::from(e.position.x), f32::from(e.position.y));
                    let grab = this.timeline().map(|tl| x_to_time(this, x0) - tlops::starts(tl)[i]).unwrap_or(0.);
                    this.start_drag(Drag::Move { clip: i, x0, y0, grab, moving: false }, cx);
                }
            }));
        let mut pics = div().relative().w_full().h(px(pic_h)).flex_none().overflow_hidden();
        if let Some(a) = a {
            let tw = cw / n as f32;
            for (j, tx) in visible_tiles(x(starts[i]) + 1., cw, n, vis) {
                if let Some(f) = strip_frame(a, c.src_in, c.src_out, n, j) {
                    pics = pics.child(img(f).absolute().left(px(tx)).top_0().w(px(tw)).h(px(pic_h)).object_fit(ObjectFit::Cover));
                }
            }
        }
        clip = clip.child(pics);
        if sound {
            let mut wave = div().relative().w_full().h(px(16.)).bg(gpui::rgb(0x163232)).overflow_hidden();
            if let Some(wf) = a.and_then(|a| a.waveform.clone()) {
                let a = a.unwrap();
                let len = (c.src_out - c.src_in).max(0.01);
                let full = cw * (a.duration.max(len) / len) as f32;
                wave = wave.child(img(wf).absolute().top(px(1.)).left(px(-(c.src_in / a.duration.max(len)) as f32 * full)).w(px(full)).h(px(14.)).opacity(0.85));
            }
            clip = clip.child(wave);
        }
        let mut tag = badge(if cw > 110. { a.map(|a| a.name.clone()).unwrap_or_default() } else { format!("{}", i + 1) }).absolute().left(px(4.)).top(px(3.)).gap(px(3.));
        if c.locked {
            tag = tag.child(icon("lock", 10., gpui::rgb(0xffffff)));
        }
        clip = clip.child(tag);
        if cw > 60. {
            clip = clip.child(badge(format!("{:.1}s", c.duration())).absolute().right(px(4.)).top(px(3.)));
        }
        if c.ai {
            clip = clip.child(badge("AI").absolute().right(px(4.)).bottom(px(if sound { 18. } else { 3. })));
        }
        if c.by_ai {
            // placed by AI, not reviewed yet: a stripe on top and a sparkle
            clip = clip
                .child(div().absolute().left_0().right_0().top_0().h(px(3.)).bg(t.amber))
                .child(div().absolute().left(px(4.)).bottom(px(if sound { 18. } else { 4. })).size(px(16.)).rounded(px(4.)).bg(gpui::rgba(0x00000099)).flex().items_center().justify_center().child(icon("sparkles", 10., t.amber)));
        }
        if sel {
            clip = clip.child(div().absolute().inset_0().rounded(px(5.)).border_2().border_color(sel_ring));
        } else if in_sel {
            clip = clip.child(div().absolute().inset_0().rounded(px(5.)).bg(gpui::rgba(0xffffff1f)).border_2().border_color(gpui::rgba(0xffffffaa)));
        }
        content = content.child(clip);
        // trim grips on the selected, unlocked clip (白色, like 剪映)
        if sel && !c.locked && !main_locked {
            for (left, is_in) in [(x(starts[i]) - 1., true), (x(starts[i + 1]) - 7., false)] {
                content = content.child(
                    div()
                        .id(if is_in { "trim-in" } else { "trim-out" })
                        .absolute()
                        .left(px(left))
                        .top(px(yv))
                        .w(px(8.))
                        .h(px(hv))
                        .rounded(px(3.))
                        .bg(sel_ring)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(gpui::CursorStyle::ResizeLeftRight)
                        .child(div().w(px(2.)).h(px(14.)).rounded(px(1.)).bg(gpui::rgba(0x00000066)))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let x = f32::from(e.position.x);
                            let Some(c) = this.project.as_ref().and_then(|p| p.timeline.clips.get(i)) else { return };
                            let orig = (c.src_in, c.src_out);
                            this.start_drag(if is_in { Drag::TrimIn { clip: i, x0: x, orig } } else { Drag::TrimOut { clip: i, x0: x, orig } }, cx);
                        })),
                );
            }
        }
    }
    // 转场 buttons on the cuts
    for i in 1..tl.clips.len() {
        let tr = tl.clips[i].transition;
        let on = app.ed.sel_transition == Some(i);
        content = content.child(
            div()
                .id(("cut", i))
                .absolute()
                .left(px(x(starts[i]) - 9.))
                .top(px(yv + hv / 2. - 9.))
                .size(px(18.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .tooltip(crate::ui::tip(t!("转场与合并切点")))
                .border_1()
                .border_color(if on { sel_ring } else { gpui::rgba(0xffffff55) })
                .bg(if tr.is_some() { t.accent } else { gpui::rgba(0x000000aa) })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| this.pick_transition(i, cx)))
                .child(icon("transition", 10., gpui::rgb(0xffffff))),
        );
    }
    // ---- narration audio
    if let Some(ly) = lane_y(Lane::Voice) {
        for v in &tl.voice {
            let has = v.audio.as_ref().is_some_and(|f| f.is_file());
            content = content.child(
                div()
                    .absolute()
                    .left(px(x(v.start) + 1.))
                    .top(px(ly))
                    .w(px((v.duration.max(0.2) as f32 * z - 2.).max(4.)))
                    .h(px(lane_h(Lane::Voice)))
                    .rounded(px(4.))
                    .bg(if has { gpui::rgba(0x3b82f633) } else { gpui::rgba(0xffffff0d) })
                    .border_1()
                    .border_color(if has { gpui::rgba(0x3b82f699) } else { t.line })
                    .when(!has, |d| d.border_dashed())
                    .flex()
                    .items_center()
                    .px(px(6.))
                    .text_size(px(10.))
                    .text_color(t.text3)
                    .child(if has { div().h(px(3.)).w_full().rounded(px(2.)).bg(gpui::rgba(0x3b82f6cc)).into_any_element() } else { div().truncate().child(t!("未配音")).into_any_element() }),
            );
        }
    }
    // ---- 配乐: one clip under the whole cut; click it for 踩点 / 更换 / 移除
    if let (Some(ly), Some(m)) = (lane_y(Lane::Music), tl.music.as_ref()) {
        let h = lane_h(Lane::Music);
        let missing = m.path.as_ref().is_none_or(|f| !f.is_file());
        let mut el = div()
            .id("music-clip")
            .absolute()
            .left(px(1.))
            .top(px(ly))
            .w(px((x(total) - 2.).max(40.)))
            .h(px(h))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(4.))
            .overflow_hidden()
            .cursor_pointer()
            .bg(gpui::rgba(0x22c55e33))
            .border_1()
            .border_color(if app.ed.sel_music { sel_ring } else { gpui::rgba(0x22a85acc) })
            .when(app.ed.sel_music, |d| d.border_2())
            .text_size(px(11.))
            .text_color(t.text)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.select_music(cx);
            }))
            .child(icon("music", 11., gpui::rgb(0x22c55e)))
            .child(div().flex_none().max_w(px(220.)).truncate().child(m.name.clone()))
            .when(missing, |d| d.child(div().flex_none().text_color(t.amber).child(t!("文件找不到了"))));
        for (k, b) in m.beats.iter().enumerate().filter(|(_, b)| **b <= total) {
            el = el.child(div().id(("beat", k)).absolute().left(px(x(*b) - 2.)).bottom(px(2.)).size(px(4.)).rounded_full().bg(t.amber));
        }
        content = content.child(el);
    }
    // ---- 画中画 and 音频 tracks: drag to move (up / down changes the track), drag the ends of the selected one
    for pip in [true, false] {
        let list = if pip { &tl.overlays } else { &tl.sounds };
        for (k, o) in list.iter().enumerate() {
            let key = if pip { crate::core::model::pip_key(o.track) } else { crate::core::model::audio_key(o.track) };
            let st = tl.track(&key);
            let Some(ly) = lane_y(if pip { Lane::Pip(o.track) } else { Lane::Audio(o.track) }) else { continue };
            let ih = lane_h(if pip { Lane::Pip(1) } else { Lane::Audio(1) });
            let a = asset(p, &o.asset_id);
            let ow = (o.duration() as f32 * z - 2.).max(4.);
            let sel = app.ed.sel_placed == Some((pip, k));
            // 画中画 looks like a main clip (pictures, its sound under them), like 剪映's video tracks
            let (tint, line) = if pip { (gpui::rgb(0x1c3b3b).into(), gpui::rgba(0x00000000)) } else { (gpui::rgba(0x22c55e33), gpui::rgba(0x22a85acc)) };
            let going_main = pip && app.ed.drop_main && matches!(app.ed.drag, Some(Drag::Placed { pip: true, idx, moving: true, .. }) if idx == k);
            let mut el = div()
                .id(gpui::SharedString::from(format!("placed-{}-{k}", if pip { "pip" } else { "snd" })))
                .absolute()
                .left(px(x(o.start) + 1.))
                .top(px(ly))
                .w(px(ow))
                .h(px(ih))
                .flex()
                .when(pip, |d| d.flex_col())
                .rounded(px(if pip { 5. } else { 4. }))
                .overflow_hidden()
                .bg(tint)
                .when(!pip, |d| d.border_1().border_color(if sel { sel_ring } else { line }).when(sel, |d| d.border_2()))
                .cursor_pointer()
                .when(st.hidden || st.muted || going_main, |d| d.opacity(0.45))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.pick_placed(pip, k, cx);
                    let Some(tl) = this.timeline() else { return };
                    let list = if pip { &tl.overlays } else { &tl.sounds };
                    let Some(o) = list.get(k) else { return };
                    let key = if pip { crate::core::model::pip_key(o.track) } else { crate::core::model::audio_key(o.track) };
                    if tl.track(&key).locked {
                        return;
                    }
                    let orig = (o.start, o.track);
                    this.start_drag(Drag::Placed { pip, idx: k, x0: f32::from(e.position.x), y0: f32::from(e.position.y), orig, moving: false }, cx);
                }));
            if let Some(a) = a {
                if pip {
                    let sound = a.has_audio && a.kind == AssetKind::Video && o.look.volume > 0.001 && !st.muted;
                    let pic_h = if sound { ih - 16. } else { ih };
                    let n = ((ow / (pic_h * 16. / 9.)).ceil() as usize).max(1);
                    let mut pics = div().relative().w_full().h(px(pic_h)).flex_none().overflow_hidden();
                    let tw = ow / n as f32;
                    for (j, tx) in visible_tiles(x(o.start) + 1., ow, n, vis) {
                        if let Some(f) = strip_frame(a, o.src_in, o.src_out, n, j) {
                            let pic = img(f).absolute().left(px(tx)).top_0().w(px(tw)).h(px(pic_h)).object_fit(ObjectFit::Cover);
                            let pic = if j == 0 { pic.rounded_tl(px(5.)) } else { pic };
                            pics = pics.child(if j + 1 == n { pic.rounded_tr(px(5.)) } else { pic });
                        }
                    }
                    el = el.child(pics);
                    if sound {
                        let mut wave = div().relative().w_full().h(px(16.)).bg(gpui::rgb(0x163232)).overflow_hidden();
                        if let Some(wf) = a.waveform.clone() {
                            let len = (o.src_out - o.src_in).max(0.01);
                            let full = ow * (a.duration.max(len) / len) as f32;
                            wave = wave.child(img(wf).absolute().top(px(1.)).left(px(-(o.src_in / a.duration.max(len)) as f32 * full)).w(px(full)).h(px(14.)).opacity(0.85));
                        }
                        el = el.child(wave);
                    }
                    el = el.child(badge(if ow > 110. { a.name.clone() } else { String::new() }).absolute().left(px(4.)).top(px(3.)));
                    if ow > 60. {
                        el = el.child(badge(format!("{:.1}s", o.duration())).absolute().right(px(4.)).top(px(3.)));
                    }
                    if sel {
                        el = el.child(div().absolute().inset_0().rounded(px(5.)).border_2().border_color(sel_ring));
                    }
                } else {
                    if let Some(wf) = a.waveform.clone() {
                        let len = (o.src_out - o.src_in).max(0.01);
                        let full = ow * (a.duration.max(len) / len) as f32;
                        el = el.child(img(wf).absolute().top(px(6.)).left(px(-(o.src_in / a.duration.max(len)) as f32 * full)).w(px(full)).h(px(ih - 10.)).opacity(0.8));
                    }
                    el = el.child(badge(a.name.clone()).absolute().left(px(4.)).top(px(2.)));
                }
            }
            content = content.child(el);
            if sel && !st.locked {
                for left_end in [true, false] {
                    let hx = if left_end { x(o.start) - 1. } else { x(o.end()) - 7. };
                    content = content.child(
                        div()
                            .id(gpui::SharedString::from(format!("placed-trim-{}-{k}-{left_end}", if pip { "pip" } else { "snd" })))
                            .absolute()
                            .left(px(hx))
                            .top(px(ly))
                            .w(px(8.))
                            .h(px(ih))
                            .rounded(px(3.))
                            .bg(sel_ring)
                            .cursor(gpui::CursorStyle::ResizeLeftRight)
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let Some(o) = this.timeline().and_then(|tl| if pip { tl.overlays.get(k) } else { tl.sounds.get(k) }).cloned() else { return };
                                let x0 = f32::from(e.position.x);
                                this.start_drag(if left_end { Drag::PlacedIn { pip, idx: k, x0, orig: (o.start, o.src_in) } } else { Drag::PlacedOut { pip, idx: k, x0, orig: (o.start, o.src_out) } }, cx);
                            })),
                    );
                }
            }
        }
    }
    // ---- while a segment from the 素材 panel is dragged: the rows it can land on
    if dragging {
        for (l, ly) in rows.clone() {
            let (on, label) = match l {
                Lane::NewPip => (crate::editor_ops::DropOn::Pip(tl.pip_tracks() + 1), Some(t!("新建画中画轨道"))),
                Lane::Pip(tr) => (crate::editor_ops::DropOn::Pip(tr), None),
                Lane::Main => (crate::editor_ops::DropOn::Main, None),
                Lane::Audio(tr) => (crate::editor_ops::DropOn::Sound(tr), None),
                Lane::NewAudio => (crate::editor_ops::DropOn::Sound(tl.audio_tracks() + 1), Some(t!("新建音频轨道（仅音频）"))),
                _ => continue,
            };
            let accent = t.accent;
            content = content.child(
                div()
                    .id(gpui::SharedString::from(format!("drop-{l:?}")))
                    .absolute()
                    .left_0()
                    .top(px(ly))
                    .w(px(width))
                    .h(px(lane_h(l)))
                    .rounded(px(4.))
                    .when(label.is_some(), |d| d.border_1().border_dashed().border_color(t.line).flex().items_center().pl(px(10.)).text_size(px(11.)).text_color(t.text3).child(label.unwrap_or_default()))
                    .drag_over::<crate::editor_ops::SegDrag>(move |s, _, _, _| s.bg(gpui::Rgba { a: 0.16, ..accent }).border_1().border_color(accent))
                    .on_drop(cx.listener(move |this, d: &crate::editor_ops::SegDrag, window, cx| {
                        let t = x_to_time(this, f32::from(window.mouse_position().x));
                        this.drop_segment(d.clone(), on, t, cx);
                    })),
            );
        }
    }
    // a clip or 画中画 being moved between the main track and the 画中画 tracks: the new track's row, and where
    // it will land
    if moving_video {
        if let Some((_, ny)) = rows.iter().find(|(l, _)| *l == Lane::NewPip) {
            content = content.child(
                div().absolute().left_0().top(px(*ny)).w(px(width)).h(px(lane_h(Lane::NewPip))).rounded(px(4.)).border_1().border_dashed().border_color(t.line).flex().items_center().pl(px(10.)).text_size(px(11.)).text_color(t.text3).child(t!("新建画中画轨道")),
            );
        }
        if let (Some(Drag::Move { clip, grab, moving: true, .. }), Some(tr)) = (app.ed.drag, app.ed.drop_track) {
            let row = if tr > tl.pip_tracks() { rows.iter().find(|(l, _)| *l == Lane::NewPip).map(|r| r.1) } else { lane_y(Lane::Pip(tr)) };
            if let (Some(ry), Some(c)) = (row, tl.clips.get(clip)) {
                let gw = (c.duration() as f32 * z - 2.).max(4.);
                content = content.child(div().absolute().top(px(ry)).left(px(x((app.ed.drag_t - grab).max(0.)) + 1.)).w(px(gw)).h(px(lane_h(Lane::Pip(1)))).rounded(px(5.)).bg(t.accent_soft).border_2().border_color(t.accent).opacity(0.9));
            }
        }
        if let (Some(Drag::Placed { pip: true, moving: true, .. }), true, Some(at)) = (app.ed.drag, app.ed.drop_main, app.ed.drop_at) {
            content = content.child(div().absolute().top(px(yv - 6.)).left(px(x(starts[at.min(starts.len() - 1)]) - 2.)).w(px(4.)).h(px(hv + 12.)).rounded(px(2.)).bg(t.accent));
        }
    }
    // where a dragged clip will land, and the line something snapped to
    if let (Some(Drag::Move { clip, moving: true, .. }), Some(at)) = (app.ed.drag, app.ed.drop_at) {
        content = content.child(div().absolute().top(px(yv - 6.)).left(px(x(starts[at.min(starts.len() - 1)]) - 2.)).w(px(4.)).h(px(hv + 12.)).rounded(px(2.)).bg(t.accent));
        if let Some(c) = tl.clips.get(clip) {
            let gw = (c.duration() as f32 * z).clamp(24., 240.);
            content = content.child(div().absolute().top(px(yv + 10.)).left(px(x(app.ed.drag_t) - gw / 2.)).w(px(gw)).h(px(hv - 20.)).rounded(px(6.)).bg(t.accent_soft).border_2().border_color(t.accent).opacity(0.85));
        }
    }
    if let Some(sa) = app.ed.snap_at {
        content = content.child(div().absolute().top(px(RULER)).left(px(x(sa) - 0.5)).w(px(1.)).h(px(end - RULER)).bg(t.amber));
    }
    // playhead: a line with its handle on the ruler
    let ph = x(app.ed.playhead);
    content = content
        .child(div().absolute().top(px(RULER - 8.)).left(px(ph - 0.5)).w(px(1.)).h(px(end - RULER + 8.)).bg(t.text))
        .child(div().absolute().top(px(RULER - 16.)).left(px(ph - 6.)).w(px(12.)).h(px(12.)).rounded(px(3.)).bg(t.text));

    // ---- track heads
    let mut heads = div().relative().w(px(ED_HEAD)).flex_none().h(px(end));
    for (l, ly) in &rows {
        let h = lane_h(*l);
        let head = match *l {
            Lane::Text(0) => track_head("text".into(), "type", None, *ly, h, &[2, 1], tl, t, cx),
            Lane::Text(_) => track_head(String::new(), "type", None, *ly, h, &[], tl, t, cx),
            Lane::Sub => track_head(String::new(), "captions", None, *ly, h, &[], tl, t, cx),
            Lane::Pip(tr) => track_head(crate::core::model::pip_key(tr), "pip", Some(tr), *ly, h, &[2, 1, 0], tl, t, cx),
            Lane::Main => main_head(tl, *ly, h, t, cx),
            Lane::Voice => track_head("voice".into(), "mic", None, *ly, h, &[2, 0], tl, t, cx),
            Lane::Music => track_head("music".into(), "music", None, *ly, h, &[2, 0], tl, t, cx),
            Lane::Audio(tr) => track_head(crate::core::model::audio_key(tr), "headphones", Some(tr), *ly, h, &[2, 0], tl, t, cx),
            Lane::NewPip | Lane::NewAudio => continue,
        };
        heads = heads.child(head);
    }

    // ---- toolbar (剪映's layout: edit tools on the left, switches and zoom on the right)
    let can_undo = app.ed.history.can_undo();
    let can_redo = app.ed.history.can_redo();
    let ai_n = tlops::ai_marks(tl);
    let nsel = app.selected().len();
    let status = if let Some((_, f)) = &app.ed.reversing {
        Some(t!("正在倒放 {p}%…", p = (f * 100.) as u32))
    } else if app.ed.freezing {
        Some(t!("正在定格…").to_string())
    } else if nsel > 1 {
        Some(t!("选中 {nsel} 个镜头 · Delete 删除 · Esc 取消", nsel = nsel))
    } else {
        None
    };
    let sep = || div().w(px(1.)).h(px(16.)).mx(px(5.)).bg(t.line);
    let switch = |id: &'static str, ic: &'static str, on: bool, tip: &'static str| {
        div()
            .id(id)
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .tooltip(crate::ui::tip(tip))
            .hover_fx(6., t.hover_tint)
            .when(on, |d| d.bg(t.accent_soft))
            .child(icon(ic, 15., if on { t.accent } else { t.text3 }))
    };
    let toolbar = div()
        .h(px(40.))
        .flex_none()
        .px(px(12.))
        .flex()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(t.line)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(1.))
                .child(
                    div()
                        .id("tb-undo")
                        .cursor_pointer()
                        .tooltip(crate::ui::tip(match app.ed.history.undo_label() {
                            Some(l) => t!("撤销「{l}」（Ctrl+Z）", l = l),
                            None => t!("撤销（Ctrl+Z）").to_string(),
                        }))
                        .hover_fx(6., t.hover_tint)
                        .child(tool_icon("undo", false, t))
                        .when(!can_undo, |d| d.opacity(0.4))
                        .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                )
                .child(tb("tb-redo", "redo", t!("重做（Ctrl+Y）"), t).when(!can_redo, |d| d.opacity(0.4)).on_click(cx.listener(|this, _, _, cx| this.redo(cx))))
                .child(sep())
                .child(tb("tb-split", "scissors", t!("分割所选片段（Ctrl+B）"), t).on_click(cx.listener(|this, _, _, cx| this.split_at_playhead(cx))))
                .child(tb("tb-trim-l", "trim_left", t!("向左裁剪：去掉播放头左边（Q）"), t).on_click(cx.listener(|this, _, _, cx| this.trim_to_playhead(true, cx))))
                .child(tb("tb-trim-r", "trim_right", t!("向右裁剪：去掉播放头右边（W）"), t).on_click(cx.listener(|this, _, _, cx| this.trim_to_playhead(false, cx))))
                .child(tb("tb-del", "trash", t!("删除（Delete）"), t).on_click(cx.listener(|this, _, _, cx| this.delete_selected(cx))))
                .child(tb("tb-lock", "lock", t!("锁定 / 解锁镜头"), t).on_click(cx.listener(|this, _, _, cx| this.toggle_lock(cx))))
                .child(sep())
                .child(tb("tb-freeze", "freeze", t!("定格：播放头处的画面停 3 秒"), t).on_click(cx.listener(|this, _, _, cx| this.freeze_frame(cx))))
                .child(tb("tb-reverse", "reverse", t!("倒放（再点一次恢复）"), t).on_click(cx.listener(|this, _, _, cx| this.reverse_clip(cx))))
                .child(tb("tb-mirror", "flip", t!("镜像：左右翻转"), t).on_click(cx.listener(|this, _, _, cx| this.mirror_clips(cx))))
                .child(tb("tb-turn", "rotate", t!("旋转 90°"), t).on_click(cx.listener(|this, _, _, cx| this.turn_clips(cx))))
                .child(tb("tb-crop", "crop", t!("裁剪画面"), t).on_click(cx.listener(|this, _, window, cx| this.open_crop(window, cx))))
                .child(tb("tb-detach", "detach", t!("分离音频：声音放到音频轨，镜头本身静音"), t).on_click(cx.listener(|this, _, _, cx| this.detach_audio(cx))))
                .child(tb("tb-text", "type", t!("文字：在播放头处加一段字"), t).on_click(cx.listener(|this, _, _, cx| this.add_text(TextStyle::Title, cx))))
                .child(sep())
                .child(tb("regen-cut", "sparkles", if app.generating { t!("正在重新生成初剪…") } else { t!("重新生成初剪") }, t).on_click(cx.listener(|this, _, _, cx| this.generate_cut(cx))))
                .when_some(voice_all_button(app, t, cx), |d, b| d.child(b))
                .when(ai_n > 0, |d| {
                    d.child(
                        div()
                            .id("ai-review")
                            .ml(px(6.))
                            .h(px(24.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(12.))
                            .bg(t.amber_soft)
                            .text_size(px(12.))
                            .text_color(t.text)
                            .cursor_pointer()
                            .hover_fx(6., t.hover_tint)
                            .child(icon("sparkles", 12., t.amber))
                            .child(t!("AI 改了 {ai_n} 处", ai_n = ai_n))
                            .child(div().text_color(t.accent).child(t!("全部保留")))
                            .on_click(cx.listener(|this, _, _, cx| this.keep_all_ai(cx))),
                    )
                })
                .when_some(status, |d, s| d.child(hint(s, t).ml(px(8.)))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(switch("tb-snap", "magnet", app.ed.snap_on, if app.ed.snap_on { t!("自动吸附：开（拖动时贴到切点、节拍和播放头）") } else { t!("自动吸附：关") }).on_click(cx.listener(|this, _, _, cx| this.toggle_snap(cx))))
                .child(switch("tb-link", "link2", !tl.unlinked, if !tl.unlinked { t!("联动：开（字幕、文字、画中画和声音跟随镜头）") } else { t!("联动：关") }).on_click(cx.listener(|this, _, _, cx| this.toggle_linked(cx))))
                .child(sep())
                .child(tb("zoom-out", "zoom_out", t!("缩小（Ctrl + 滚轮）"), t).on_click(cx.listener(|this, _, _, cx| this.zoom(0.8, cx))))
                .child(ed_zoom_slider(app, t, cx))
                .child(tb("zoom-in", "zoom_in", t!("放大（Ctrl + 滚轮）"), t).on_click(cx.listener(|this, _, _, cx| this.zoom(1.25, cx))))
                .child(tb("zoom-fit", "fullscreen", t!("整条成片放进时间线"), t).on_click(cx.listener(move |this, _, _, cx| this.zoom_fit(view_w, cx)))),
        );

    div()
        .id("timeline-pane")
        .size_full()
        .flex()
        .flex_col()
        .bg(t.panel)
        // keyboard shortcuts work once the timeline has been clicked
        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, _| window.focus(&this.editor_focus)))
        // Ctrl + wheel zooms around the pointer — and only zooms: taken before the timeline's own scrolling sees
        // it (capture phase), so at the zoom limit it does not turn into scrolling
        .relative()
        .child(ctrl_wheel(cx, |this, x, dy, cx| {
            let t_at = x_to_time(this, x);
            this.zoom(if dy > 0. { 1.2 } else { 1. / 1.2 }, cx);
            let off = -(t_at as f32 * this.ed.zoom - (x - this.ed.tl_x.get() - AREA_X));
            let cur = this.ed.scroll.offset();
            this.ed.scroll.set_offset(gpui::point(px(off.min(0.)), cur.y));
        }))
        .child(toolbar)
        .child({
            // more rows than fit: the wheel scrolls up and down, Shift + wheel along the timeline
            let tall = end > avail + RULER + 2.;
            let mut rows_box = div().id("tl-rows").flex_1().min_h_0().px(px(16.)).flex();
            if tall {
                rows_box = rows_box.overflow_y_scroll().items_start();
            }
            let mut along = div().id("tl-scroll").flex_1().min_w_0().h(px(end)).overflow_x_scroll().track_scroll(&app.ed.scroll);
            if tall {
                along.style().restrict_scroll_to_axis = Some(true);
                along = along.on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
                    let d = e.delta.pixel_delta(px(20.));
                    if e.modifiers.shift && f32::from(d.x) == 0. && !(e.modifiers.secondary() || e.modifiers.control) {
                        let cur = this.ed.scroll.offset();
                        this.ed.scroll.set_offset(gpui::point((cur.x + d.y).min(px(0.)), cur.y));
                        cx.notify();
                    }
                }));
            }
            rows_box.child(heads).child(
                along.child(content),
            )
        })
}

/// An invisible layer over its parent that takes Ctrl + wheel there before anything inside it does (capture
/// phase) and hands it to `zoom` (pointer x, wheel delta): scroll areas inside never see it, so zooming past its
/// limit does not scroll them.
pub(crate) fn ctrl_wheel(cx: &mut Context<AicutApp>, zoom: impl Fn(&mut AicutApp, f32, f32, &mut Context<AicutApp>) + 'static) -> impl IntoElement {
    let me = cx.entity().downgrade();
    let zoom = std::rc::Rc::new(zoom);
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (me, zoom) = (me.clone(), zoom.clone());
            window.on_mouse_event(move |e: &ScrollWheelEvent, phase, _, cx| {
                if phase != gpui::DispatchPhase::Capture || !(e.modifiers.secondary() || e.modifiers.control) || !bounds.contains(&e.position) {
                    return;
                }
                cx.stop_propagation();
                let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                if dy != 0. {
                    me.update(cx, |this, cx| zoom(this, f32::from(e.position.x), dy, cx)).ok();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The timeline's zoom slider (logarithmic), like 剪映's.
fn ed_zoom_slider(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    const W: f32 = 110.;
    let f = app.zoom_fraction();
    let dragging = matches!(app.ed.drag, Some(Drag::Zoom));
    let accent = t.accent;
    div()
        .id("ed-zoom")
        .w(px(W))
        .h(px(24.))
        .mx(px(2.))
        .flex_none()
        .relative()
        .flex()
        .items_center()
        .cursor_pointer()
        .tooltip(crate::ui::tip(t!("拖动缩放时间线")))
        .child({
            gpui::canvas(
                {
                    let cell = app.ed.zoom_track.clone();
                    move |b, _, _| cell.set((f32::from(b.origin.x), f32::from(b.size.width)))
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        })
        .child(div().w_full().h(px(3.)).rounded(px(2.)).bg(t.raised2).child(div().h_full().w(px(W * f)).rounded(px(2.)).bg(accent)))
        .hover_anim(move |d, p| {
            let s = 11. + 2. * if dragging { 1. } else { p };
            d.child(div().absolute().top(px(12. - s / 2.)).left(px(W * f - s / 2.)).size(px(s)).rounded_full().bg(gpui::rgb(0xffffff)).border_2().border_color(accent))
        })
        .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
            let (tx, tw) = this.ed.zoom_track.get();
            if tw > 0. {
                this.zoom_to_fraction((f32::from(e.position.x) - tx) / tw, cx);
            }
            log::info!("zoom slider: {:.2} px/s", this.ed.zoom);
            this.start_drag(Drag::Zoom, cx);
            cx.stop_propagation();
        }))
}

/// The main track's head: its 封面 (click to choose), 静音 and 锁定.
fn main_head(tl: &crate::core::model::Timeline, top: f32, h: f32, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let cover: gpui::AnyElement = match &tl.cover {
        Some(crate::core::model::Cover::Image(p)) => img(p.clone()).size_full().object_fit(ObjectFit::Cover).into_any_element(),
        Some(crate::core::model::Cover::Frame(at)) => div().size_full().flex().items_center().justify_center().text_size(px(10.)).text_color(gpui::rgb(0xffffff)).child(format!("{at:.0}s")).into_any_element(),
        None => div().size_full().flex().flex_col().items_center().justify_center().text_size(px(10.)).text_color(t.text2).child(icon("image", 12., t.text2)).child(t!("封面")).into_any_element(),
    };
    let mut head = track_head("main".into(), "film", None, top, h, &[2, 0], tl, t, cx);
    head = head.child(
        div()
            .id("main-cover")
            .absolute()
            .left(px(6.))
            .top(px(5.))
            .w(px(40.))
            .h(px(h - 10.))
            .rounded(px(4.))
            .overflow_hidden()
            .bg(if tl.cover.is_some() { t.accent } else { t.raised })
            .border_1()
            .border_color(t.line)
            .cursor_pointer()
            .tooltip(crate::ui::tip(t!("封面")))
            .on_click(cx.listener(|this, _, _, cx| this.open(crate::app::Overlay::Cover, cx)))
            .child(cover),
    );
    head
}

/// A track's head on the left of the timeline: its icon (and number), and 静音 (0) / 隐藏 (1) / 锁定 (2)
/// switches for the whole track.
#[allow(clippy::too_many_arguments)]
fn track_head(key: String, ic: &'static str, n: Option<u8>, top: f32, h: f32, flags: &[u8], tl: &crate::core::model::Timeline, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let st = tl.track(&key);
    let mut head = div()
        .absolute()
        .left_0()
        .top(px(top))
        .w(px(ED_HEAD - 6.))
        .h(px(h))
        .pl(px(8.))
        .pr(px(2.))
        .flex()
        .items_center()
        .gap(px(2.))
        .when(key != "main", |d| d.child(icon(ic, 13., t.text3)).children(n.map(|n| div().text_size(px(10.)).text_color(t.text3).child(n.to_string()))))
        .child(div().flex_1());
    for &what in flags {
        let (on_icon, off_icon, off, tip) = match what {
            0 => ("volume", "volume_off", st.muted, if st.muted { t!("取消静音") } else { t!("静音整条轨道") }),
            1 => ("eye", "eye_off", st.hidden, if st.hidden { t!("显示这条轨道") } else { t!("隐藏整条轨道") }),
            _ => ("unlock", "lock", st.locked, if st.locked { t!("解锁") } else { t!("锁定整条轨道") }),
        };
        let k = key.clone();
        head = head.child(
            div()
                .id(gpui::SharedString::from(format!("trk-{key}-{what}")))
                .size(px(18.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .tooltip(crate::ui::tip(tip))
                .hover_fx(4., t.hover_tint)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_track(k.clone(), what, cx)))
                .child(icon(if off { off_icon } else { on_icon }, 12., if off { t.amber } else { t.text3 })),
        );
    }
    head
}


/// Window x → timeline seconds (accounts for horizontal scroll and zoom).
fn x_to_time(app: &AicutApp, x: f32) -> f64 {
    let scroll = f32::from(app.ed.scroll.offset().x);
    ((x - app.ed.tl_x.get() - AREA_X - scroll) / app.ed.zoom).max(0.) as f64
}

/// The timeline before anything is on it: add segments by hand, or let a first cut be made.
pub fn empty_timeline(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let accent = t.accent;
    div()
        .id("tl-empty")
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.))
        .m(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_dashed()
        .border_color(t.line)
        // a segment dragged from the 素材 panel starts the main track
        .drag_over::<crate::editor_ops::SegDrag>(move |s, _, _, _| s.bg(gpui::Rgba { a: 0.12, ..accent }).border_color(accent))
        .on_drop(cx.listener(|this, d: &crate::editor_ops::SegDrag, _, cx| this.drop_segment(d.clone(), crate::editor_ops::DropOn::Main, 0., cx)))
        .child(icon("film", 26., t.text3))
        .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(t!("把素材拖到这里，开始剪辑")))
        .child(hint(t!("也可以点素材片段上的「+」，或者让它先生成一版初剪"), t))
        .child(
            button("tl-gen", if app.generating { t!("正在生成…") } else { t!("生成初剪") }, Some("sparkles"), BtnKind::Secondary, BtnSize::Md, t)
                .on_click(cx.listener(|this, _, _, cx| this.generate_cut(cx))),
        )
}

/// The editor's keys (in the "Editor" key context) and its timeline drags, on the workspace page.
pub fn wire(el: gpui::Stateful<Div>, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    el.on_action(cx.listener(|this, _: &DeleteClip, _, cx| this.delete_selected(cx)))
    .on_action(cx.listener(|this, _: &Undo, _, cx| this.undo(cx)))
    .on_action(cx.listener(|this, _: &Redo, _, cx| this.redo(cx)))
    .on_action(cx.listener(|this, _: &Split, _, cx| this.split_at_playhead(cx)))
    .on_action(cx.listener(|this, _: &JoinCut, _, cx| this.join_selected_cut(cx)))
    .on_action(cx.listener(|this, _: &TrimLeft, _, cx| this.trim_to_playhead(true, cx)))
    .on_action(cx.listener(|this, _: &TrimRight, _, cx| this.trim_to_playhead(false, cx)))
    .on_action(cx.listener(|this, _: &PrevFrame, _, cx| {
        let p = this.ed.playhead - FRAME;
        this.set_playhead(p, cx)
    }))
    .on_action(cx.listener(|this, _: &NextFrame, _, cx| {
        let p = this.ed.playhead + FRAME;
        this.set_playhead(p, cx)
    }))
    .on_action(cx.listener(|this, _: &PrevClip, _, cx| step_clip(this, -1, cx)))
    .on_action(cx.listener(|this, _: &NextClip, _, cx| step_clip(this, 1, cx)))
    .on_action(cx.listener(|this, _: &PlayPause, _, cx| this.toggle_play(cx)))
    .on_action(cx.listener(|this, _: &CopyClips, _, cx| this.copy_selected(cx)))
    .on_action(cx.listener(|this, _: &PasteClips, _, cx| this.paste(cx)))
    .on_action(cx.listener(|this, _: &DuplicateClips, _, cx| this.duplicate(cx)))
    .on_action(cx.listener(|this, _: &SelectAllClips, _, cx| this.select_all(cx)))
    .on_action(cx.listener(|this, _: &ClearSelection, _, cx| {
        this.ed.clear_item_selection();
        this.ed.sel_more.clear();
        cx.notify();
    }))
    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
        if this.ed.drag.is_some() {
            let x = f32::from(e.position.x);
            let t = x_to_time(this, x);
            this.drag_to(x, f32::from(e.position.y), t, cx);
        }
    }))
    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx)))
    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{KeyContext, Keymap, Keystroke};

    #[test]
    fn space_plays_but_still_types_in_inputs() {
        let km = Keymap::new(bindings());
        let space = [Keystroke::parse("space").unwrap()];
        let editor = [KeyContext::parse("Editor").unwrap()];
        let (b, _) = km.bindings_for_input(&space, &editor);
        assert_eq!(b.len(), 1);
        assert!(b[0].action().partial_eq(&PlayPause));
        let in_input = [KeyContext::parse("Editor").unwrap(), KeyContext::parse("TextInput").unwrap()];
        let (b, _) = km.bindings_for_input(&space, &in_input);
        assert!(b.is_empty(), "space goes to the text input");
    }

    #[test]
    fn split_and_join_shortcuts_only_edit_with_timeline_focus() {
        let km = Keymap::new(bindings());
        let editor = [KeyContext::parse("Editor").unwrap()];
        let typing = [KeyContext::parse("Editor").unwrap(), KeyContext::parse("TextInput").unwrap()];
        for (keys, join) in [("secondary-b", false), ("secondary-shift-b", true)] {
            let keys = [Keystroke::parse(keys).unwrap()];
            let (bindings, _) = km.bindings_for_input(&keys, &editor);
            assert_eq!(bindings.len(), 1);
            assert!(if join { bindings[0].action().partial_eq(&JoinCut) } else { bindings[0].action().partial_eq(&Split) });
            assert!(km.bindings_for_input(&keys, &typing).0.is_empty());
        }
    }
}

fn clip_tabs(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut row = div().h(px(40.)).flex_none().flex().gap(px(22.)).px(px(16.)).border_b_1().border_color(t.line);
    for (k, name) in [t!("镜头与旁白"), t!("画面"), t!("速度与声音"), t!("字幕")].into_iter().enumerate() {
        let on = app.ed.prop_tab == k;
        row = row.child(
            div()
                .id(("prop-tab", k))
                .flex()
                .items_center()
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .text_size(px(13.))
                .text_color(if on { t.text } else { t.text3 })
                .border_b_2()
                .border_color(if on { t.accent } else { gpui::transparent_black().into() })
                .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.ed.prop_tab = k;
                    cx.notify();
                })),
        );
    }
    row
}

/// A row of choices for one clip setting; the current one is filled. `set` changes every selected clip.
fn look_chips<T: Copy + PartialEq + 'static>(
    id: &'static str,
    opts: &[(&'static str, T)],
    cur: T,
    label: &'static str,
    t: &Theme,
    cx: &mut Context<AicutApp>,
    set: fn(&mut ClipLook, T),
) -> Div {
    let mut r = div().flex().flex_wrap().gap(px(6.));
    for (k, (name, v)) in opts.iter().copied().enumerate() {
        let on = v == cur;
        r = r.child(
            div()
                .id((id, k))
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(12.))
                .cursor_pointer()
                .hover_fx(6., t.hover_tint)
                .border_1()
                .border_color(if on { t.accent } else { t.line })
                .bg(if on { t.accent_soft } else { t.raised })
                .text_color(if on { t.text } else { t.text2 })
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| this.set_look(label, cx, move |l| set(l, v)))),
        );
    }
    r
}

/// −  value  + for a -1…1 setting.
fn look_stepper(id: &'static str, cur: f64, label: &'static str, t: &Theme, cx: &mut Context<AicutApp>, set: fn(&mut ClipLook, f64)) -> Div {
    let step = |sid: &'static str, text: &'static str, d: f64| {
        div()
            .id(sid)
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .bg(t.raised)
            .cursor_pointer().hover_fx(6., t.hover_tint)
            .text_size(px(14.))
            .child(text)
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = ((cur + d) * 10.).round() / 10.;
                this.set_look(label, cx, move |l| set(l, next.clamp(-1., 1.)))
            }))
    };
    let _ = id;
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(step(match id { "bri" => "bri-m", "con" => "con-m", _ => "sat-m" }, "−", -0.1))
        .child(div().w(px(40.)).text_size(px(12.)).flex().justify_center().child(if cur.abs() < 0.05 { "0".to_string() } else { format!("{:+.0}", cur * 100.) }))
        .child(step(match id { "bri" => "bri-p", "con" => "con-p", _ => "sat-p" }, "+", 0.1))
}

/// The 画面 and 速度与声音 tabs for the selected clip(s).
fn look_pane(app: &AicutApp, c: &Clip, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let l = c.look.clone();
    let n = app.selected().len();
    let section = |title: &str| div().mt(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(title.to_string());
    let field = |name: &str, control: Div| div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.)).text_color(t.text3).child(name.to_string())).child(control);
    let mut body = div().id("look-scroll").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(12.)).px(px(18.)).py(px(12.));
    if n > 1 {
        body = body.child(hint(t!("改动会用到选中的 {n} 个镜头", n = n), t));
    }
    if app.ed.prop_tab == 1 {
        body = body
            .child(section(t!("画面")))
            .child(field(t!("方式"), look_chips("fit", &[(t!("填满画面"), Fit::Fill), (t!("完整显示"), Fit::Fit)], l.fit, t!("调整画面"), t, cx, |l, v| l.fit = v)))
            .child(hint(if l.fit == Fit::Fill { t!("横拍放进竖屏会裁掉两边，用「位置」选留哪一边；也可以在播放器里直接拖") } else { t!("整个画面都在，四周用背景补齐") }, t))
            .when(l.fit == Fit::Fit, |d| {
                d.child(field(
                    t!("背景"),
                    look_chips("bgfill", &[(t!("模糊"), crate::core::model::BgFill::Blur), (t!("黑色"), crate::core::model::BgFill::Black), (t!("白色"), crate::core::model::BgFill::White)], l.bg, t!("背景填充"), t, cx, |l, v| l.bg = v),
                ))
            })
            .child(field(t!("镜像 · 旋转 · 裁剪"), {
                let chip = |id: &'static str, ic: &'static str, label: String, on: bool| {
                    div()
                        .id(id)
                        .h(px(28.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .hover_fx(6., t.hover_tint)
                        .border_1()
                        .border_color(if on { t.accent } else { t.line })
                        .bg(if on { t.accent_soft } else { t.raised })
                        .text_color(if on { t.text } else { t.text2 })
                        .child(icon(ic, 13., if on { t.accent } else { t.text2 }))
                        .child(label)
                };
                let turned = l.turns % 4 != 0;
                let cropped = l.crop_rect().is_some();
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(chip("lk-mirror", "flip", t!("镜像").into(), l.flip).on_click(cx.listener(|this, _, _, cx| this.mirror_clips(cx))))
                    .child(chip("lk-turn", "rotate", if turned { t!("旋转 {n}°", n = l.turns % 4 * 90) } else { t!("旋转 90°").into() }, turned).on_click(cx.listener(|this, _, _, cx| this.turn_clips(cx))))
                    .child(chip("lk-crop", "crop", if cropped { t!("已裁剪").into() } else { t!("裁剪…").into() }, cropped).on_click(cx.listener(|this, _, window, cx| this.open_crop(window, cx))))
            }))
            .child(field(t!("放大"), look_chips("zoom", &[(t!("不放大"), 1.0), (t!("1.2 倍"), 1.2), (t!("1.5 倍"), 1.5), (t!("2 倍"), 2.0)], l.zoom, t!("放大画面"), t, cx, |l, v| l.zoom = v)))
            .child(field(t!("左右位置"), look_chips("panx", &[(t!("靠左"), -1.0), (t!("居中"), 0.0), (t!("靠右"), 1.0)], l.pan_x, t!("调整位置"), t, cx, |l, v| l.pan_x = v)))
            .child(field(t!("上下位置"), look_chips("pany", &[(t!("靠上"), -1.0), (t!("居中"), 0.0), (t!("靠下"), 1.0)], l.pan_y, t!("调整位置"), t, cx, |l, v| l.pan_y = v)))
            .child(field(
                t!("动效"),
                look_chips("motion", &[(t!("无"), Motion::None), (t!("推镜"), Motion::PushIn), (t!("拉镜"), Motion::PullOut), (t!("向左移"), Motion::PanLeft), (t!("向右移"), Motion::PanRight)], l.motion, t!("画面动效"), t, cx, |l, v| l.motion = v),
            ))
            .child(section(t!("调色")))
            .child(field(
                t!("滤镜"),
                look_chips("filter", &[(t!("原色"), Filter::None), (t!("明亮"), Filter::Bright), (t!("清新"), Filter::Fresh), (t!("暖色"), Filter::Warm), (t!("电影感"), Filter::Film)], l.filter, t!("滤镜"), t, cx, |l, v| l.filter = v),
            ))
            .child(div().flex().justify_between().items_center().text_size(px(12.)).child(t!("亮度")).child(look_stepper("bri", l.brightness, t!("调亮度"), t, cx, |l, v| l.brightness = v)))
            .child(div().flex().justify_between().items_center().text_size(px(12.)).child(t!("对比度")).child(look_stepper("con", l.contrast, t!("调对比度"), t, cx, |l, v| l.contrast = v)))
            .child(div().flex().justify_between().items_center().text_size(px(12.)).child(t!("饱和度")).child(look_stepper("sat", l.saturation, t!("调饱和度"), t, cx, |l, v| l.saturation = v)))
            .child(div().flex().justify_between().items_center().text_size(px(12.)).child(t!("色温（冷 − / 暖 +）")).child(look_stepper("temp", l.temp, t!("调色温"), t, cx, |l, v| l.temp = v)))
            .child(field(t!("锐化"), look_chips("sharp", &[(t!("无"), 0.0), (t!("轻"), 0.3), (t!("中"), 0.6), (t!("强"), 1.0)], l.sharpen, t!("锐化"), t, cx, |l, v| l.sharpen = v)))
            .child(field(t!("暗角"), look_chips("vig", &[(t!("无"), 0.0), (t!("轻"), 0.3), (t!("中"), 0.6), (t!("强"), 1.0)], l.vignette, t!("暗角"), t, cx, |l, v| l.vignette = v)))
            .child(field("LUT", {
                let name = l.lut.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(button("lut-pick", if name.is_some() { t!("换一个…") } else { t!("导入 LUT（.cube）…") }, Some("upload"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.pick_lut(cx))))
                    .when_some(name, |d, n| {
                        d.child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.text2).child(n))
                            .child(div().id("lut-x").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(icon("x", 13., t.text3)).on_click(cx.listener(|this, _, _, cx| this.set_look(t!("去掉 LUT"), cx, |l| l.lut = None))))
                    })
            }))
            .child(section(t!("动画")))
            .child(field(t!("入场"), look_chips("anim-in", &[(t!("无"), Anim::None), (t!("渐显"), Anim::Fade), (t!("向左"), Anim::Left), (t!("向右"), Anim::Right), (t!("向上"), Anim::Up), (t!("向下"), Anim::Down)], l.anim_in, t!("入场动画"), t, cx, |l, v| l.anim_in = v)))
            .child(field(t!("出场"), look_chips("anim-out", &[(t!("无"), Anim::None), (t!("渐隐"), Anim::Fade), (t!("向左"), Anim::Left), (t!("向右"), Anim::Right), (t!("向上"), Anim::Up), (t!("向下"), Anim::Down)], l.anim_out, t!("出场动画"), t, cx, |l, v| l.anim_out = v)))
            .child(field(t!("动画时长"), look_chips("anim-len", &[(t!("0.3 秒"), 0.3), (t!("0.5 秒"), 0.5), (t!("1 秒"), 1.0)], l.anim_len, t!("动画时长"), t, cx, |l, v| l.anim_len = v)))
            .child(hint(t!("动画在播放和导出时看得到；「向左」是画面往左移"), t));
    } else {
        let src = c.src_out - c.src_in;
        body = body
            .child(section(t!("速度")))
            .child(field(
                t!("播放速度"),
                look_chips("speed", &[("0.5×", 0.5), ("0.75×", 0.75), ("1×", 1.0), ("1.25×", 1.25), ("1.5×", 1.5), ("2×", 2.0), ("3×", 3.0)], l.speed(), t!("变速"), t, cx, |l, v| l.speed = v),
            ))
            .child(hint(t!("素材 {a} 秒，在成片里占 {b} 秒；声音跟着变速、不变调", a = format!("{:.1}", src), b = format!("{:.1}", c.duration())), t))
            .child(section(t!("声音")))
            .child(field(t!("原声"), look_chips("vol", &[(t!("静音"), 0.0), (t!("小声"), 0.5), (t!("原样"), 1.0), (t!("大声"), 1.5)], l.volume, t!("原声音量"), t, cx, |l, v| l.volume = v)))
            .child(field(t!("淡入"), look_chips("fin", &[(t!("无"), 0.0), (t!("0.3 秒"), 0.3), (t!("0.5 秒"), 0.5), (t!("1 秒"), 1.0)], l.fade_in, t!("淡入"), t, cx, |l, v| l.fade_in = v)))
            .child(field(t!("淡出"), look_chips("fout", &[(t!("无"), 0.0), (t!("0.3 秒"), 0.3), (t!("0.5 秒"), 0.5), (t!("1 秒"), 1.0)], l.fade_out, t!("淡出"), t, cx, |l, v| l.fade_out = v)))
            .child(field(t!("降噪"), look_chips("denoise", &[(t!("关"), false), (t!("开"), true)], l.denoise, t!("降噪"), t, cx, |l, v| l.denoise = v)))
            .child(hint(t!("旁白和配乐在说话时的音量由「配乐」轨控制；这里只管镜头自己的声音"), t));
    }
    if l != ClipLook::default() {
        body = body.child(
            div().mt(px(8.)).child(button("look-reset", t!("恢复默认"), Some("undo"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.set_look(t!("恢复默认"), cx, |l| *l = ClipLook::default())))),
        );
    }
    body
}

fn placed_chips<T: Copy + PartialEq + 'static>(
    id: &'static str,
    opts: &[(&'static str, T)],
    cur: T,
    label: &'static str,
    t: &Theme,
    cx: &mut Context<AicutApp>,
    set: fn(&mut crate::core::model::Placed, T),
) -> Div {
    let mut r = div().flex().flex_wrap().gap(px(6.));
    for (k, (name, v)) in opts.iter().copied().enumerate() {
        let on = v == cur;
        r = r.child(
            div()
                .id((id, k))
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(12.))
                .cursor_pointer()
                .hover_fx(6., t.hover_tint)
                .border_1()
                .border_color(if on { t.accent } else { t.line })
                .bg(if on { t.accent_soft } else { t.raised })
                .text_color(if on { t.text } else { t.text2 })
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| this.set_placed(label, cx, move |o| set(o, v)))),
        );
    }
    r
}

/// The properties of a 画中画 (position, size, 镜像 / 旋转, speed, sound) or of a sound on an 音频 track.
fn placed_pane(p: &Project, pip: bool, o: &crate::core::model::Placed, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let a = asset(p, &o.asset_id);
    let section = |title: &str| div().mt(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(title.to_string());
    let field = |name: &str, control: Div| div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.)).text_color(t.text3).child(name.to_string())).child(control);
    let near = |a: f64, b: f64| (a - b).abs() < 0.02;
    let mut body = div()
        .id("placed-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(18.))
        .py(px(14.))
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(format!("{} {}", if pip { t!("画中画") } else { t!("音频") }, o.track)))
                .child(hint(t!("{a}–{b} 秒 · {d} 秒", a = format!("{:.1}", o.start), b = format!("{:.1}", o.end()), d = format!("{:.1}", o.duration())), t)),
        )
        .child(div().text_size(px(12.)).text_color(t.text2).truncate().child(a.map(|a| a.name.clone()).unwrap_or_else(|| t!("素材已移除").into())));
    if pip {
        let at = |x: f64, y: f64| near(o.x, x) && near(o.y, y);
        let spot = if at(0.25, 0.25) { 1 } else if at(0.75, 0.25) { 2 } else if at(0.25, 0.75) { 3 } else if at(0.75, 0.75) { 4 } else if at(0.5, 0.5) { 5 } else { 0 };
        body = body
            .child(section(t!("位置和大小")))
            .child(field(
                t!("位置"),
                placed_chips("pp-spot", &[(t!("左上"), 1), (t!("右上"), 2), (t!("左下"), 3), (t!("右下"), 4), (t!("居中"), 5)], spot, t!("移动画中画"), t, cx, |o, v| {
                    (o.x, o.y) = match v {
                        1 => (0.25, 0.25),
                        2 => (0.75, 0.25),
                        3 => (0.25, 0.75),
                        4 => (0.75, 0.75),
                        _ => (0.5, 0.5),
                    }
                }),
            ))
            .child(field(
                t!("微调"),
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(placed_chips("pp-l", &[(t!("← 左移"), -0.05)], 0., t!("移动画中画"), t, cx, |o, v| o.x = (o.x + v).clamp(-0.5, 1.5)))
                    .child(placed_chips("pp-r", &[(t!("右移 →"), 0.05)], 0., t!("移动画中画"), t, cx, |o, v| o.x = (o.x + v).clamp(-0.5, 1.5)))
                    .child(placed_chips("pp-u", &[(t!("↑ 上移"), -0.05)], 0., t!("移动画中画"), t, cx, |o, v| o.y = (o.y + v).clamp(-0.5, 1.5)))
                    .child(placed_chips("pp-d", &[(t!("下移 ↓"), 0.05)], 0., t!("移动画中画"), t, cx, |o, v| o.y = (o.y + v).clamp(-0.5, 1.5))),
            ))
            .child(field(t!("大小（占画面宽度）"), placed_chips("pp-size", &[("25%", 0.25), ("33%", 0.33), ("50%", 0.5), ("75%", 0.75), ("100%", 1.0)], o.scale, t!("调整画中画大小"), t, cx, |o, v| o.scale = v)))
            .child(field(t!("不透明度"), placed_chips("pp-opacity", &[("100%", 1.0), ("75%", 0.75), ("50%", 0.5), ("25%", 0.25)], o.look.opacity, t!("不透明度"), t, cx, |o, v| o.look.opacity = v)))
            .child(hint(t!("也可以在播放器里直接拖画中画移动、拖右下角改大小"), t))
            .child(field(
                t!("镜像 · 旋转"),
                div()
                    .flex()
                    .gap(px(6.))
                    .child(placed_chips("pp-mirror", &[(t!("镜像"), true)], o.look.flip, t!("镜像"), t, cx, |o, _| o.look.mirror()))
                    .child(placed_chips("pp-turn", &[(t!("旋转 90°"), true)], o.look.turns % 4 != 0, t!("旋转"), t, cx, |o, _| o.look.turn())),
            ))
            .child(field(t!("入场"), placed_chips("pp-in", &[(t!("无"), Anim::None), (t!("渐显"), Anim::Fade), (t!("向左"), Anim::Left), (t!("向右"), Anim::Right), (t!("向上"), Anim::Up), (t!("向下"), Anim::Down)], o.look.anim_in, t!("入场动画"), t, cx, |o, v| o.look.anim_in = v)))
            .child(field(t!("出场"), placed_chips("pp-out", &[(t!("无"), Anim::None), (t!("渐隐"), Anim::Fade), (t!("向左"), Anim::Left), (t!("向右"), Anim::Right), (t!("向上"), Anim::Up), (t!("向下"), Anim::Down)], o.look.anim_out, t!("出场动画"), t, cx, |o, v| o.look.anim_out = v)))
            .child(field(
                t!("滤镜"),
                placed_chips("pp-filter", &[(t!("原色"), Filter::None), (t!("明亮"), Filter::Bright), (t!("清新"), Filter::Fresh), (t!("暖色"), Filter::Warm), (t!("电影感"), Filter::Film)], o.look.filter, t!("滤镜"), t, cx, |o, v| o.look.filter = v),
            ));
    }
    body = body
        .child(section(if pip { t!("速度与声音") } else { t!("声音") }))
        .child(field(t!("音量"), placed_chips("pp-vol", &[(t!("静音"), 0.0), (t!("小声"), 0.5), (t!("原样"), 1.0), (t!("大声"), 1.5)], o.look.volume, t!("音量"), t, cx, |o, v| o.look.volume = v)))
        .child(field(t!("淡入"), placed_chips("pp-fin", &[(t!("无"), 0.0), (t!("0.5 秒"), 0.5), (t!("1 秒"), 1.0), (t!("2 秒"), 2.0)], o.look.fade_in, t!("淡入"), t, cx, |o, v| o.look.fade_in = v)))
        .child(field(t!("淡出"), placed_chips("pp-fout", &[(t!("无"), 0.0), (t!("0.5 秒"), 0.5), (t!("1 秒"), 1.0), (t!("2 秒"), 2.0)], o.look.fade_out, t!("淡出"), t, cx, |o, v| o.look.fade_out = v)))
        .child(field(t!("降噪"), placed_chips("pp-denoise", &[(t!("关"), false), (t!("开"), true)], o.look.denoise, t!("降噪"), t, cx, |o, v| o.look.denoise = v)))
        .child(field(t!("速度"), placed_chips("pp-speed", &[("0.5×", 0.5), ("1×", 1.0), ("1.5×", 1.5), ("2×", 2.0)], o.look.speed(), t!("变速"), t, cx, |o, v| o.look.speed = v)))
        .child(hint(if pip { t!("拖时间线上的画中画左右移动，上下拖换轨道；高轨道盖住低轨道") } else { t!("拖动换位置，上下拖换轨道；拖两端裁剪") }, t))
        .child(
            div().mt(px(6.)).child(
                button("pp-del", if pip { t!("删除画中画") } else { t!("删除这段声音") }, Some("trash"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some((pip, k)) = this.ed.sel_placed {
                        this.delete_placed(pip, k, cx);
                    }
                })),
            ),
        );
    body
}

/// Place a source picture in an output frame of `size` the way the export's filtergraph does.
fn framed(frame: Div, img_src: std::sync::Arc<gpui::RenderImage>, look: &ClipLook, size: (f32, f32)) -> Div {
    let sz = img_src.size(0);
    let (iw, ih) = (sz.width.0.max(1) as f32, sz.height.0.max(1) as f32);
    let (fw, fh) = size;
    let z = look.zoom.clamp(1., 3.) as f32;
    let (px_, py_) = (((look.pan_x.clamp(-1., 1.) + 1.) / 2.) as f32, ((look.pan_y.clamp(-1., 1.) + 1.) / 2.) as f32);
    let place = |k: f32| {
        let (w, h) = (iw * k, ih * k);
        img(img_src.clone()).absolute().left(px((fw - w) * px_)).top(px((fh - h) * py_)).w(px(w)).h(px(h))
    };
    match look.fit {
        Fit::Fill => frame.child(place((fw / iw).max(fh / ih) * z)),
        Fit::Fit => match look.bg {
            crate::core::model::BgFill::Black => frame.bg(gpui::rgb(0x000000)).child(place((fw / iw).min(fh / ih) * z)),
            crate::core::model::BgFill::White => frame.bg(gpui::rgb(0xffffff)).child(place((fw / iw).min(fh / ih) * z)),
            // the export blurs a filled copy behind the picture; dimmed here
            crate::core::model::BgFill::Blur => frame.child(img(img_src.clone()).size_full().object_fit(ObjectFit::Cover).opacity(0.45)).child(place((fw / iw).min(fh / ih) * z)),
        },
    }
}

/// 转场 at the cut before clip `i`.
fn transition_pane(p: &Project, i: usize, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let tl = &p.timeline;
    let cur = tl.clips[i].transition;
    let kind = cur.map(|c| c.kind);
    let dur = cur.map(|c| c.dur).unwrap_or(0.5);
    let ov = crate::core::render::overlaps(p);
    let chip = |id: (&'static str, usize), name: &'static str, on: bool| {
        div()
            .id(id)
            .h(px(28.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .text_size(px(12.))
            .cursor_pointer()
            .hover_fx(6., t.hover_tint)
            .border_1()
            .border_color(if on { t.accent } else { t.line })
            .bg(if on { t.accent_soft } else { t.raised })
            .text_color(if on { t.text } else { t.text2 })
            .child(name)
    };
    let mut kinds = div().flex().flex_wrap().gap(px(6.)).child(chip(("tr-k", 0), t!("硬切"), kind.is_none()).on_click(cx.listener(move |this, _, _, cx| this.set_transition(i, None, false, cx))));
    for (n, k) in [TransitionKind::Dissolve, TransitionKind::FlashWhite, TransitionKind::FadeBlack, TransitionKind::Slide].into_iter().enumerate() {
        kinds = kinds.child(chip(("tr-k", n + 1), k.label(), kind == Some(k)).on_click(cx.listener(move |this, _, _, cx| this.set_transition(i, Some(Transition { kind: k, dur }), false, cx))));
    }
    let mut durs = div().flex().flex_wrap().gap(px(6.));
    for (n, d) in [0.3, 0.5, 0.8, 1.0].into_iter().enumerate() {
        let on = kind.is_some() && (dur - d).abs() < 1e-6;
        let mut c = chip(("tr-d", n), [t!("0.3 秒"), t!("0.5 秒"), t!("0.8 秒"), t!("1 秒")][n], on);
        if let Some(k) = kind {
            c = c.on_click(cx.listener(move |this, _, _, cx| this.set_transition(i, Some(Transition { kind: k, dur: d }), false, cx)));
        } else {
            c = c.opacity(0.5);
        }
        durs = durs.child(c);
    }
    let note = match cur {
        None => t!("两个镜头直接切换").to_string(),
        Some(c) if c.kind.overlaps() && ov[i] < 0.1 => t!("两边没有多余的素材可借，导出时按硬切处理；把前一个镜头的出点往前收一点、或后一个的入点往后放一点就行").to_string(),
        Some(c) if c.kind.overlaps() && ov[i] + 1e-6 < c.dur => t!("两边可借的素材不够，实际 {d} 秒", d = format!("{:.1}", ov[i])),
        Some(c) if c.kind.overlaps() => t!("两个画面在切点前后各借一点素材重叠，成片总长不变").to_string(),
        Some(_) => t!("切点前后各一半时间经过这个颜色，成片总长不变").to_string(),
    };
    let mut body = div()
        .id("tr-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(18.))
        .py(px(12.))
        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t!("镜头 {a} → {b} 的转场", a = i, b = i + 1)))
        .child(div().child(button("tr-join", t!("合并连续镜头"), None, BtnKind::Secondary, BtnSize::Sm, t)
            .on_click(cx.listener(move |this, _, _, cx| this.join_at_cut(i, cx)))))
        .child(div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.)).text_color(t.text3).child(t!("样式"))).child(kinds))
        .child(div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.)).text_color(t.text3).child(t!("时长"))).child(durs))
        .child(hint(note, t));
    if let Some(c) = cur {
        body = body.child(
            div().flex().gap(px(8.)).child(button("tr-all", t!("所有切点都用这个"), Some("transition"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(move |this, _, _, cx| this.set_transition(i, Some(c), true, cx)))),
        );
    }
    body.child(
        div().mt(px(6.)).child(button("tr-back", t!("回到镜头属性"), Some("arrow_left"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| {
            this.ed.sel_transition = None;
            cx.notify();
        }))),
    )
}

/// A text item drawn over the player like the export draws it (size from the frame height).
fn text_overlay(item: &TextItem, frame: (f32, f32), selected: bool, t: &Theme) -> Div {
    let (fw, fh) = frame;
    let plate = item.plate_colour();
    let base = (fh as f64 * item.style.size() * item.scale.clamp(0.4, 3.)).max(6.);
    let (lines, size) = crate::core::render::fit_text(&item.text, fw as f64 * if plate.is_some() { 0.82 } else { 0.9 }, base);
    let size = (size as f32).max(5.);
    let mut label = div()
        .flex()
        .flex_col()
        .items_center()
        .px(px(if plate.is_some() { size * 0.35 } else { 0. }))
        .py(px(if plate.is_some() { size * 0.2 } else { 0. }))
        .rounded(px(2.))
        .text_size(px(size))
        .line_height(px(size * 1.25))
        .font_weight(FontWeight::BOLD)
        .font_family(item.font.family())
        .text_color(gpui::rgb(item.text_color()))
        .children(lines.into_iter().map(|l| div().child(l)));
    if let Some(pc) = plate {
        label = label.bg(gpui::rgb(pc));
    }
    if selected {
        label = label.border_1().border_color(t.accent);
    }
    // centred on (x, y): a full-width row at y, shifted by x
    let dx = (item.x.clamp(0., 1.) as f32 - 0.5) * fw * 2.;
    div()
        .absolute()
        .left(px(dx.min(0.)))
        .right(px((-dx).min(0.)))
        .top(px(fh * item.y.clamp(0., 1.) as f32 - size * 0.8))
        .flex()
        .justify_center()
        .child(label)
}

/// 文字 properties: words, style, size, colour, position, length.
fn text_pane(app: &AicutApp, item: &TextItem, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let chip = |id: (&'static str, usize), name: &'static str, on: bool| {
        div()
            .id(id)
            .h(px(28.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .text_size(px(12.))
            .cursor_pointer()
            .hover_fx(6., t.hover_tint)
            .border_1()
            .border_color(if on { t.accent } else { t.line })
            .bg(if on { t.accent_soft } else { t.raised })
            .text_color(if on { t.text } else { t.text2 })
            .child(name)
    };
    let field = |name: &str, control: Div| div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.)).text_color(t.text3).child(name.to_string())).child(control);
    let mut styles = div().flex().flex_wrap().gap(px(6.));
    for (n, st) in [TextStyle::Title, TextStyle::Price, TextStyle::Point, TextStyle::Plain].into_iter().enumerate() {
        styles = styles.child(chip(("tx-st", n), st.label(), item.style == st).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("文字样式"), cx, |x| x.style = st))));
    }
    let mut sizes = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("小"), 0.75), (t!("中"), 1.0), (t!("大"), 1.35), (t!("特大"), 1.8)].into_iter().enumerate() {
        sizes = sizes.child(chip(("tx-sz", n), name, (item.scale - v).abs() < 1e-6).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("文字大小"), cx, |x| x.scale = v))));
    }
    let mut colours = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("默认"), None), (t!("白"), Some(0xffffff)), (t!("黄"), Some(0xffd43b)), (t!("红"), Some(0xe5322d)), (t!("黑"), Some(0x1a1a1a))].into_iter().enumerate() {
        colours = colours.child(chip(("tx-col", n), name, item.color == v).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("文字颜色"), cx, |x| x.color = v))));
    }
    let mut fonts = div().flex().flex_wrap().gap(px(6.));
    for (n, f) in crate::core::model::TextFont::ALL.into_iter().enumerate() {
        fonts = fonts.child(chip(("tx-font", n), f.label(), item.font == f).font_family(f.family()).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("字体"), cx, |x| x.font = f))));
    }
    let mut strokes = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("默认"), None), (t!("无"), Some((0x000000, 0.))), (t!("黑"), Some((0x000000, 0.1))), (t!("白"), Some((0xffffff, 0.1))), (t!("红"), Some((0xe5322d, 0.12))), (t!("粗黑"), Some((0x000000, 0.18)))].into_iter().enumerate() {
        strokes = strokes.child(chip(("tx-stroke", n), name, item.stroke == v).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("描边"), cx, |x| x.stroke = v))));
    }
    let mut plates = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("默认"), None), (t!("无"), Some(None)), (t!("红"), Some(Some(0xe5322d))), (t!("黄"), Some(Some(0xffd43b))), (t!("黑"), Some(Some(0x111111))), (t!("白"), Some(Some(0xffffff)))].into_iter().enumerate() {
        plates = plates.child(chip(("tx-plate", n), name, item.plate == v).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("底色"), cx, |x| x.plate = v))));
    }
    let shadow = chip(("tx-shadow", 0), t!("阴影"), item.shadow).on_click(cx.listener(|this, _, _, cx| this.set_text_prop(t!("阴影"), cx, |x| x.shadow = !x.shadow)));
    use crate::core::model::TextAnim as TA;
    let mut ins = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("无"), TA::None), (t!("渐显"), TA::Fade), (t!("打字机"), TA::Type), (t!("向左"), TA::Left), (t!("向右"), TA::Right), (t!("向上"), TA::Up), (t!("向下"), TA::Down)].into_iter().enumerate() {
        ins = ins.child(chip(("tx-in", n), name, item.anim_in == v).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("文字入场"), cx, |x| x.anim_in = v))));
    }
    let mut outs = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("无"), TA::None), (t!("渐隐"), TA::Fade), (t!("向左"), TA::Left), (t!("向右"), TA::Right), (t!("向上"), TA::Up), (t!("向下"), TA::Down)].into_iter().enumerate() {
        outs = outs.child(chip(("tx-out", n), name, item.anim_out == v).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("文字出场"), cx, |x| x.anim_out = v))));
    }
    let mut alens = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("0.3 秒"), 0.3), (t!("0.5 秒"), 0.5), (t!("1 秒"), 1.0), (t!("1.5 秒"), 1.5)].into_iter().enumerate() {
        alens = alens.child(chip(("tx-alen", n), name, (item.anim_len - v).abs() < 1e-6).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("动画时长"), cx, |x| x.anim_len = v))));
    }
    let mut ys = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("顶部"), 0.12), (t!("偏上"), 0.25), (t!("中间"), 0.5), (t!("偏下"), 0.66), (t!("底部"), 0.85)].into_iter().enumerate() {
        ys = ys.child(chip(("tx-y", n), name, (item.y - v).abs() < 1e-6).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("文字位置"), cx, |x| x.y = v))));
    }
    let mut xs = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("靠左"), 0.3), (t!("居中"), 0.5), (t!("靠右"), 0.7)].into_iter().enumerate() {
        xs = xs.child(chip(("tx-x", n), name, (item.x - v).abs() < 1e-6).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("文字位置"), cx, |x| x.x = v))));
    }
    let mut durs = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("1 秒"), 1.0), (t!("2 秒"), 2.0), (t!("3 秒"), 3.0), (t!("5 秒"), 5.0)].into_iter().enumerate() {
        durs = durs.child(chip(("tx-d", n), name, (item.duration - v).abs() < 1e-6).on_click(cx.listener(move |this, _, _, cx| this.set_text_prop(t!("调整文字时长"), cx, |x| x.duration = v))));
    }
    div()
        .id("tx-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(18.))
        .py(px(12.))
        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t!("文字 · {a}–{b} 秒", a = format!("{:.1}", item.start), b = format!("{:.1}", item.end()))))
        .child(input_box(&app.inputs().text_item, 36., window, cx, t))
        .child(field(t!("样式"), styles))
        .child(field(t!("字体"), fonts))
        .child(field(t!("大小"), sizes))
        .child(field(t!("颜色"), colours))
        .child(field(t!("描边"), strokes))
        .child(field(t!("底色"), plates))
        .child(field(t!("效果"), div().flex().gap(px(6.)).child(shadow)))
        .child(field(t!("入场动画"), ins))
        .child(field(t!("出场动画"), outs))
        .child(field(t!("动画时长"), alens))
        .child(field(t!("上下位置"), ys))
        .child(field(t!("左右位置"), xs))
        .child(field(t!("显示多久"), durs))
        .child(hint(t!("在时间线上拖动文字块改开始时间，拖右边的手柄改长短；Delete 删除"), t))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(button("tx-del", t!("删除文字"), Some("trash"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.delete_text(cx))))
                .child(button("tx-back", t!("回到镜头属性"), Some("arrow_left"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| {
                    this.ed.sel_text = None;
                    cx.notify();
                }))),
        )
}

/// The 配乐: 踩点 and 按节拍对齐镜头, 更换, 移除.
fn music_pane(m: &crate::core::model::MusicTrack, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    div()
        .id("music-pane")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(18.))
        .py(px(14.))
        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t!("配乐")))
        .child(div().text_size(px(13.)).text_color(t.text2).truncate().child(m.name.clone()))
        .child(hint(t!("铺满整条成片，有人说话时自动压低；请确认有使用授权"), t))
        .child(div().mt(px(4.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(t!("踩点")))
        .child(hint(if m.beats.is_empty() { t!("自动找出音乐的节拍，拖镜头边缘时会吸附到节拍上").to_string() } else { t!("已找到 {n} 个节拍点（时间线上的黄点）", n = m.beats.len()) }, t))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .child(button("mu-beats", if m.beats.is_empty() { t!("踩点") } else { t!("重新踩点") }, Some("music"), BtnKind::Primary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.detect_beats(cx))))
                .when(!m.beats.is_empty(), |d| d.child(button("mu-align", t!("按节拍对齐镜头"), Some("scissors"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.align_to_beats(cx))))),
        )
        .child(
            div()
                .mt(px(6.))
                .flex()
                .gap(px(8.))
                .child(button("mu-change", t!("更换配乐…"), Some("upload"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.pick_music(cx))))
                .child(button("mu-remove", t!("移除配乐"), Some("trash"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| {
                    this.ed.sel_music = false;
                    this.remove_music(cx)
                }))),
        )
}

/// One 字幕 (caption): its words, its time, delete.
fn caption_pane(app: &AicutApp, c: &crate::core::model::Caption, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    div()
        .id("cap-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(18.))
        .py(px(14.))
        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t!("字幕 · {a}–{b} 秒", a = format!("{:.1}", c.start), b = format!("{:.1}", c.end))))
        .child(input_box(&app.inputs().caption, 36., window, cx, t))
        .child(hint(t!("改错字直接在上面改；字幕的样式在「字幕」标签里统一设置，和旁白字幕一样"), t))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(button("cap-del", t!("删除这条字幕"), Some("trash"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.delete_caption(cx))))
                .child(button("cap-back", t!("回到镜头属性"), Some("arrow_left"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| {
                    this.ed.sel_caption = None;
                    cx.notify();
                }))),
        )
}

/// 字幕: how the narration subtitles look in the whole video, and the platform's safe area.
fn subtitle_pane(app: &AicutApp, st: SubtitleStyle, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let chip = |id: (&'static str, usize), name: &'static str, on: bool| {
        div()
            .id(id)
            .h(px(28.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .text_size(px(12.))
            .cursor_pointer()
            .hover_fx(6., t.hover_tint)
            .border_1()
            .border_color(if on { t.accent } else { t.line })
            .bg(if on { t.accent_soft } else { t.raised })
            .text_color(if on { t.text } else { t.text2 })
            .child(name)
    };
    let field = |name: &str, control: Div| div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.)).text_color(t.text3).child(name.to_string())).child(control);
    let mut looks = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("黑底白字"), SubtitleLook::Plate), (t!("描边白字"), SubtitleLook::Outline), (t!("黄字描边"), SubtitleLook::Yellow)].into_iter().enumerate() {
        looks = looks.child(chip(("sub-look", n), name, st.look == v).on_click(cx.listener(move |this, _, _, cx| this.set_subtitle(t!("字幕样式"), cx, |s| s.look = v))));
    }
    let mut sizes = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("小"), 0.85), (t!("中"), 1.0), (t!("大"), 1.25)].into_iter().enumerate() {
        sizes = sizes.child(chip(("sub-size", n), name, (st.scale - v).abs() < 1e-6).on_click(cx.listener(move |this, _, _, cx| this.set_subtitle(t!("字幕大小"), cx, |s| s.scale = v))));
    }
    let mut ys = div().flex().flex_wrap().gap(px(6.));
    for (n, (name, v)) in [(t!("偏上"), 0.62), (t!("偏下（默认）"), 0.74)].into_iter().enumerate() {
        ys = ys.child(chip(("sub-y", n), name, (st.y - v).abs() < 1e-6).on_click(cx.listener(move |this, _, _, cx| this.set_subtitle(t!("字幕位置"), cx, |s| s.y = v))));
    }
    div()
        .id("sub-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(18.))
        .py(px(12.))
        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t!("字幕（整条视频）")))
        .child(hint(t!("字幕来自旁白，导出时画进画面，也可以在导出窗口里只导出 SRT"), t))
        .child(field(t!("样式"), looks))
        .child(field(t!("大小"), sizes))
        .child(field(t!("位置"), ys))
        .child(
            div()
                .id("sub-safe")
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .text_size(px(12.))
                .child(div().flex().flex_col().gap(px(4.)).child(t!("显示安全区")).child(hint(t!("抖音底部约 20% 是文案和购物车，右侧是点赞评论按钮；字幕和价格贴别放进去"), t)))
                .child(div().px(px(10.)).h(px(26.)).flex().items_center().rounded(px(6.)).bg(if app.ed.safe_area { t.accent } else { t.raised }).text_color(if app.ed.safe_area { gpui::rgb(0xffffff).into() } else { t.text2 }).child(if app.ed.safe_area { t!("开") } else { t!("关") }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ed.safe_area = !this.ed.safe_area;
                    cx.notify();
                })),
        )
}

// ---------------------------------------------------------------- 裁剪

const CROP_W: f32 = 760.;
const CROP_H: f32 = 596.;
const CROP_PAD: f32 = 24.;
/// The picture area: below the 52 px header, 420 px high.
const CROP_TOP: f32 = 64.;
const CROP_BOX_H: f32 = 420.;

/// The dialog's top-left in the window (it is centred) and the picture's place in it: left, top, width, height
/// relative to the dialog.
fn crop_geometry(window: &Window, size: (u32, u32)) -> ((f32, f32), (f32, f32, f32, f32)) {
    let vs = window.viewport_size();
    let origin = ((f32::from(vs.width) - CROP_W) / 2., (f32::from(vs.height) - CROP_H) / 2.);
    let bw = CROP_W - 2. * CROP_PAD;
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let k = (bw / w).min(CROP_BOX_H / h);
    let (dw, dh) = (w * k, h * k);
    (origin, (CROP_PAD + (bw - dw) / 2., CROP_TOP + (CROP_BOX_H - dh) / 2., dw, dh))
}

/// The 裁剪 dialog: the clip's picture with the crop rectangle — drag its corners or edges to resize, its middle
/// to move; shapes 自由 / 原始 / 9:16 / 16:9 / 1:1 / 4:3 / 3:4.
pub fn crop_dialog(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let Some(e) = app.ed.crop.as_ref() else { return div() };
    let (_, (lx, ly, dw, dh)) = crop_geometry(window, e.size);
    let [x, y, w, h] = e.rect;
    let (rx, ry, rw, rh) = (lx + x as f32 * dw, ly + y as f32 * dh, w as f32 * dw, h as f32 * dh);
    let start_drag = |handle: u8| {
        cx.listener(move |this: &mut AicutApp, ev: &MouseDownEvent, _, cx| {
            if let Some(e) = this.ed.crop.as_mut() {
                e.drag = Some(crate::editor_ops::CropDrag { handle, x0: f32::from(ev.position.x), y0: f32::from(ev.position.y), start: e.rect });
            }
            cx.stop_propagation();
            cx.notify();
        })
    };
    let mut modal = div()
        .id("crop-dialog")
        .occlude()
        .relative()
        .w(px(CROP_W))
        .h(px(CROP_H))
        .bg(t.pop_bg)
        .border_1()
        .border_color(t.pop_line)
        .rounded(px(14.))
        .shadow_lg()
        .overflow_hidden()
        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
            let Some(e) = this.ed.crop.as_mut() else { return };
            let Some(d) = e.drag else { return };
            let (_, (_, _, dw, dh)) = crop_geometry(window, e.size);
            let dx = (f32::from(ev.position.x) - d.x0) / dw.max(1.);
            let dy = (f32::from(ev.position.y) - d.y0) / dh.max(1.);
            let k = e.ratio.map(|r| crate::core::crop::share_ratio(r, e.size.0, e.size.1));
            e.rect = crate::core::crop::drag(d.start, d.handle, dx as f64, dy as f64, k);
            cx.notify();
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(e) = this.ed.crop.as_mut() {
                e.drag = None;
            }
            cx.notify();
        }))
        .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(e) = this.ed.crop.as_mut() {
                e.drag = None;
            }
            cx.notify();
        }))
        .child(
            div()
                .h(px(52.))
                .px(px(20.))
                .flex()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(t.pop_line)
                .child(div().flex().items_baseline().gap(px(10.)).child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(t!("裁剪"))).child(hint(t!("拖四角或四边调整，拖中间移动"), t)))
                .child(div().id("crop-x").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(icon("x", 18., t.text3)).on_click(cx.listener(|this, _, _, cx| this.close_crop(false, cx)))),
        )
        .child(div().absolute().left(px(CROP_PAD)).top(px(CROP_TOP)).w(px(CROP_W - 2. * CROP_PAD)).h(px(CROP_BOX_H)).rounded(px(6.)).bg(t.stage));
    match &e.frame {
        Some(f) => {
            modal = modal.child(img(f.clone()).absolute().left(px(lx)).top(px(ly)).w(px(dw)).h(px(dh)));
            // dim what is cut away
            let shade = gpui::rgba(0x0000008c);
            for (l, tp, ww, hh) in [(lx, ly, dw, ry - ly), (lx, ry + rh, dw, ly + dh - ry - rh), (lx, ry, rx - lx, rh), (rx + rw, ry, lx + dw - rx - rw, rh)] {
                if ww > 0.5 && hh > 0.5 {
                    modal = modal.child(div().absolute().left(px(l)).top(px(tp)).w(px(ww)).h(px(hh)).bg(shade));
                }
            }
            // the rectangle with thirds; its middle moves it
            let line = gpui::rgba(0xffffff66);
            modal = modal.child(
                div()
                    .id("crop-rect")
                    .absolute()
                    .left(px(rx))
                    .top(px(ry))
                    .w(px(rw))
                    .h(px(rh))
                    .border_2()
                    .border_color(gpui::rgb(0xffffff))
                    .cursor(gpui::CursorStyle::OpenHand)
                    .on_mouse_down(MouseButton::Left, start_drag(8))
                    .child(div().absolute().left(px(rw / 3.)).top_0().bottom_0().w(px(1.)).bg(line))
                    .child(div().absolute().left(px(rw * 2. / 3.)).top_0().bottom_0().w(px(1.)).bg(line))
                    .child(div().absolute().top(px(rh / 3.)).left_0().right_0().h(px(1.)).bg(line))
                    .child(div().absolute().top(px(rh * 2. / 3.)).left_0().right_0().h(px(1.)).bg(line)),
            );
            let handles: [(u8, f32, f32, gpui::CursorStyle); 8] = [
                (0, rx, ry, gpui::CursorStyle::ResizeUpLeftDownRight),
                (1, rx + rw, ry, gpui::CursorStyle::ResizeUpRightDownLeft),
                (2, rx + rw, ry + rh, gpui::CursorStyle::ResizeUpLeftDownRight),
                (3, rx, ry + rh, gpui::CursorStyle::ResizeUpRightDownLeft),
                (4, rx + rw / 2., ry, gpui::CursorStyle::ResizeUpDown),
                (5, rx + rw, ry + rh / 2., gpui::CursorStyle::ResizeLeftRight),
                (6, rx + rw / 2., ry + rh, gpui::CursorStyle::ResizeUpDown),
                (7, rx, ry + rh / 2., gpui::CursorStyle::ResizeLeftRight),
            ];
            for (hid, hx, hy, cur) in handles {
                modal = modal.child(
                    div()
                        .id(("crop-h", hid as usize))
                        .absolute()
                        .left(px(hx - 10.))
                        .top(px(hy - 10.))
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(cur)
                        .on_mouse_down(MouseButton::Left, start_drag(hid))
                        .child(div().size(px(10.)).rounded(px(2.)).bg(gpui::rgb(0xffffff)).border_1().border_color(gpui::rgba(0x00000080))),
                );
            }
        }
        None => {
            modal = modal.child(div().absolute().left(px(CROP_PAD)).top(px(CROP_TOP)).w(px(CROP_W - 2. * CROP_PAD)).h(px(CROP_BOX_H)).flex().items_center().justify_center().child(hint(t!("正在取画面…"), t)));
        }
    }
    // shapes, then the buttons
    let own = (e.size.0 > 0 && e.size.1 > 0).then(|| e.size.0 as f64 / e.size.1 as f64);
    let shapes: Vec<(&'static str, Option<f64>)> = vec![(t!("自由"), None), (t!("原始"), own), ("9:16", Some(9. / 16.)), ("16:9", Some(16. / 9.)), ("1:1", Some(1.)), ("4:3", Some(4. / 3.)), ("3:4", Some(3. / 4.))];
    let mut chips = div().flex().gap(px(6.));
    for (k, (name, r)) in shapes.into_iter().enumerate() {
        let on = match (e.ratio, r) {
            (None, None) => true,
            (Some(a), Some(b)) => (a - b).abs() < 1e-6,
            _ => false,
        };
        chips = chips.child(
            div()
                .id(("crop-shape", k))
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(12.))
                .cursor_pointer()
                .hover_fx(6., t.hover_tint)
                .border_1()
                .border_color(if on { t.accent } else { t.pop_line })
                .bg(if on { t.accent_soft } else { t.pop_ctl })
                .text_color(if on { t.text } else { t.text2 })
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| this.crop_ratio(r, cx))),
        );
    }
    modal = modal.child(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(88.))
            .px(px(CROP_PAD))
            .flex()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(t.pop_line)
            .child(chips)
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(button("crop-reset", t!("重置"), Some("undo"), BtnKind::Ghost, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.crop_reset(cx))))
                    .child(button("crop-cancel", t!("取消"), None, BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl).on_click(cx.listener(|this, _, _, cx| this.close_crop(false, cx))))
                    .child(button("crop-ok", t!("确定"), None, BtnKind::Primary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.close_crop(true, cx)))),
            ),
    );
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(t.dim)
        .child(div().id("crop-backdrop").absolute().inset_0().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
        .child(modal)
}


// ---------------------------------------------------------------- 封面

/// 封面: the frame under the playhead, a picture, or none. Saved with the export as 「名字_封面.jpg」 and embedded.
pub fn cover_dialog(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let Some(tl) = app.timeline() else { return div() };
    let cur = tl.cover.clone();
    let ph = app.ed.playhead;
    let preview: gpui::AnyElement = match &cur {
        Some(crate::core::model::Cover::Image(path)) => img(path.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element(),
        Some(crate::core::model::Cover::Frame(at)) if (at - ph).abs() < 0.05 && app.ed.scrub_frame.is_some() => {
            // framed like the cut: the output's shape, the clip's fill / zoom / position
            let (ow, oh) = app.project.as_ref().map(|p| crate::core::render::frame_size(p, crate::core::render::Resolution::P1080)).unwrap_or((1080, 1920));
            let (fh, fw) = (220., 220. * ow as f32 / oh.max(1) as f32);
            let look = tlops::clip_at(tl, *at).map(|(i, _)| tl.clips[i].look.clone()).unwrap_or_default();
            let frame = div().relative().w(px(fw)).h(px(fh)).overflow_hidden().bg(gpui::rgb(0x000000));
            div().size_full().flex().items_center().justify_center().child(framed(frame, app.ed.scrub_frame.clone().unwrap(), &look, (fw, fh))).into_any_element()
        }
        Some(crate::core::model::Cover::Frame(at)) => div().size_full().flex().items_center().justify_center().child(hint(t!("成片第 {at} 秒的画面（导出时取，带文字）", at = format!("{at:.1}")), t)).into_any_element(),
        None => div().size_full().flex().items_center().justify_center().child(hint(t!("还没有封面：平台会用视频的第一帧"), t)).into_any_element(),
    };
    let modal = div()
        .id("cover-dialog")
        .occlude()
        .w(px(460.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .p(px(20.))
        .bg(t.pop_bg)
        .border_1()
        .border_color(t.pop_line)
        .rounded(px(14.))
        .shadow_lg()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(t!("封面")))
                .child(div().id("cover-x").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(icon("x", 18., t.text3)).on_click(cx.listener(|this, _, _, cx| this.open(crate::app::Overlay::None, cx)))),
        )
        .child(div().h(px(220.)).rounded(px(8.)).bg(t.stage).overflow_hidden().child(preview))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .child(button("cover-frame", &t!("用播放头处的画面（{ph} 秒）", ph = format!("{ph:.1}")), Some("film"), BtnKind::Primary, BtnSize::Md, t).on_click(cx.listener(move |this, _, _, cx| this.set_cover(Some(crate::core::model::Cover::Frame(ph)), cx))))
                .child(button("cover-image", t!("选本地图片…"), Some("image"), BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl).on_click(cx.listener(|this, _, _, cx| this.pick_cover_image(cx))))
                .when(cur.is_some(), |d| d.child(button("cover-none", t!("不设封面"), None, BtnKind::Ghost, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.set_cover(None, cx))))),
        )
        .child(hint(t!("先把播放头移到想要的画面再点；导出时封面存成「名字_封面.jpg」放在成片旁边，也写进视频文件"), t));
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(t.dim)
        .child(div().id("cover-backdrop").absolute().inset_0().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.open(crate::app::Overlay::None, cx))))
        .child(modal)
}
