//! 01 素材与宣传任务 for a real project: imported files, their analysis progress, segments from shot detection,
//! search, the brief form (saved with the project) and the source timeline of the selected file.

use gpui::{div, img, prelude::*, px, relative, Context, Div, Entity, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, ScrollWheelEvent, Window};

use crate::app::{AicutApp, Focus};
use crate::core::model::{fmt_duration, Aspect, Asset, AssetKind, AssetStatus, Project, Segment};
use crate::screens::panels::playhead;
use crate::theme::Theme;
use crate::ui::HoverFx as _;
use crate::ui::{badge, button, hint, icon, label, BtnKind, BtnSize};
use crate::widgets::text_input::TextInput;

gpui::actions!(source, [SrcPlay, SrcSplit, SrcBack, SrcFwd, SrcBackBig, SrcFwdBig, SrcZoomIn, SrcZoomOut]);

/// Keys on the 素材 page (context "Source"): Space plays, S cuts at the playhead, ← → step a frame (Shift: 1 s).
pub fn bind_keys(cx: &mut gpui::App) {
    use gpui::KeyBinding;
    cx.bind_keys([
        KeyBinding::new("space", SrcPlay, Some("Source")),
        KeyBinding::new("s", SrcSplit, Some("Source")),
        KeyBinding::new("left", SrcBack, Some("Source")),
        KeyBinding::new("right", SrcFwd, Some("Source")),
        KeyBinding::new("shift-left", SrcBackBig, Some("Source")),
        KeyBinding::new("shift-right", SrcFwdBig, Some("Source")),
        KeyBinding::new("=", SrcZoomIn, Some("Source")),
        KeyBinding::new("+", SrcZoomIn, Some("Source")),
        KeyBinding::new("-", SrcZoomOut, Some("Source")),
        // typing in the search box or the brief must not play or cut
        KeyBinding::new("s", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("shift-left", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("shift-right", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("=", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("+", gpui::NoAction, Some("TextInput")),
        KeyBinding::new("-", gpui::NoAction, Some("TextInput")),
    ]);
}


/// A themed box around a TextInput; the border turns blue while it has focus.
pub fn input_box(input: &Entity<TextInput>, h: f32, window: &Window, cx: &gpui::App, t: &Theme) -> Div {
    let focused = input.read(cx).is_focused(window);
    div()
        .h(px(h))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .bg(t.raised)
        .border_1()
        .border_color(if focused { t.accent } else { gpui::transparent_black().into() })
        .text_size(px(13.))
        .child(input.clone())
}

/// `preparing`: how far its pictures and waveform are when they are being made now (the file is usable).
fn status_line(a: &Asset, preparing: Option<f32>, t: &Theme) -> Div {
    let row = div().flex().items_center().gap(px(4.)).text_size(px(12.)).text_color(t.text3);
    match &a.status {
        AssetStatus::Queued => row.child(t!("等待分析")),
        AssetStatus::Analyzing(p) => row.child(t!("分析中 {n}%", n = (p * 100.) as u32)),
        AssetStatus::Ready => {
            let what = match a.kind {
                AssetKind::Video => t!("{n} 段 · {d}", n = a.segments.len(), d = fmt_duration(a.duration)),
                AssetKind::Image => t!("图片").into(),
                AssetKind::Audio => t!("音频 · {d}", d = fmt_duration(a.duration)),
            };
            let row = row.child(div().size(px(6.)).rounded_full().bg(t.green)).child(what);
            match preparing {
                Some(p) => row.child(t!("· 生成缩略图 {n}%", n = (p * 100.) as u32)),
                None if a.details_pending => row.child(t!("· 等待生成缩略图")),
                None => row,
            }
        }
        AssetStatus::Error(_) => row.text_color(t.amber).child(t!("分析失败")),
    }
}

fn thumb_of(a: &Asset) -> Option<std::path::PathBuf> {
    a.poster.clone().or_else(|| a.filmstrip.first().cloned())
}

fn file_list(app: &AicutApp, p: &Project, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let total: usize = p.assets.iter().map(|a| a.segments.len()).sum();
    let mut col = div()
        .w(px(150.))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(2.))
        .p(px(8.))
        .border_r_1()
        .border_color(t.line)
        .child(
            div()
                .id("all-files")
                .h(px(32.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .when(app.sel_asset.is_none(), |d| d.bg(t.raised))
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sel_asset = None;
                    cx.notify();
                }))
                .child(t!("全部素材"))
                .child(div().text_color(t.text3).font_weight(FontWeight::NORMAL).child(t!("{total} 段", total = total))),
        );
    let mut rows = div().id("file-rows").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.));
    for a in &p.assets {
        let on = app.sel_asset.as_deref() == Some(&a.id);
        let id = a.id.clone();
        let thumb: Div = match thumb_of(a) {
            Some(path) => div().size(px(28.)).flex_none().rounded(px(5.)).overflow_hidden().child(img(path).size_full().rounded(px(5.)).object_fit(ObjectFit::Cover)),
            None => div()
                .size(px(28.))
                .flex_none()
                .rounded(px(5.))
                .bg(t.raised2)
                .flex()
                .items_center()
                .justify_center()
                .child(icon(if a.kind == AssetKind::Audio { "music" } else { "film" }, 14., t.text3)),
        };
        let mut info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(div().text_size(px(12.)).truncate().child(a.name.clone()))
            .child(status_line(a, app.lib.preparing.as_ref().filter(|(id, _)| a.lib.as_deref() == Some(id.as_str())).map(|(_, p)| *p), t));
        if let AssetStatus::Analyzing(pr) = a.status {
            info = info.child(div().mt(px(3.)).h(px(2.)).rounded(px(1.)).bg(t.raised2).child(div().h_full().w(relative(pr)).rounded(px(1.)).bg(t.accent)));
        }
        let menu_on = app.overlay == crate::app::Overlay::AssetMenu && app.asset_menu.as_ref().is_some_and(|(id, _)| id == &a.id);
        let (mid, mname) = (a.id.clone(), a.name.clone());
        let mut row = div()
            .id(gpui::SharedString::from(format!("asset-{}", a.id)))
            .min_h(px(44.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_color(if on { t.text } else { t.text2 })
            .hover_fx(7., t.hover_tint)
            // right-click: 打开原文件 / 在文件夹中显示 / 重新分析 / 移除
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    log::info!("asset menu: {mname}");
                    this.asset_menu = Some((mid.clone(), e.position));
                    this.open(crate::app::Overlay::AssetMenu, cx);
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.sel_asset.as_deref() == Some(id.as_str()) {
                    this.sel_asset = None;
                    cx.notify();
                    return;
                }
                this.sel_asset = Some(id.clone());
                // the file goes into the player as 原片 (its first segment, or the one already picked in it)
                let seg = this.project.as_ref().and_then(|p| p.assets.iter().find(|a| a.id == id)).and_then(|a| {
                    a.segments.iter().find(|s| this.sel_segment.as_deref() == Some(s.id.as_str())).or(a.segments.first()).map(|s| s.id.clone())
                });
                match seg {
                    Some(sid) => this.show_source(&sid, cx),
                    None => cx.notify(),
                }
            }))
            .child(thumb)
            .child(info);
        if on || menu_on {
            row = row.bg(t.raised);
        }
        rows = rows.child(row);
        if on {
            if let AssetStatus::Error(e) = &a.status {
                rows = rows.child(div().px(px(8.)).pb(px(6.)).text_size(px(12.)).text_color(t.amber).child(e.clone()));
            }
        }
    }
    col = col.child(rows);
    col.child(
        button("from-lib", t!("从素材库添加"), Some("film"), BtnKind::Secondary, BtnSize::Sm, t)
            .w_full()
            .mt(px(6.))
            .on_click(cx.listener(|this, _, _, cx| this.go_library(cx))),
    )
    .child(
        button("import", t!("导入素材"), Some("plus"), BtnKind::Secondary, BtnSize::Sm, t)
            .w_full()
            .on_click(cx.listener(|this, _, _, cx| this.pick_files(cx))),
    )
}

/// Segments shown in the grid: of the selected file, or of all files.
pub fn visible_segments<'a>(app: &AicutApp, p: &'a Project) -> Vec<(&'a Asset, &'a Segment)> {
    p.assets
        .iter()
        .filter(|a| app.sel_asset.as_ref().is_none_or(|id| &a.id == id))
        .filter(|a| a.kind != AssetKind::Audio)
        .flat_map(|a| a.segments.iter().map(move |s| (a, s)))
        .collect()
}

fn empty_state(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let tools_msg = app.tools_error.clone();
    div()
        .flex_1()
        .m(px(14.))
        .rounded(px(12.))
        .border_2()
        .border_dashed()
        .border_color(t.raised2)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.))
        .child(icon("upload", 32., t.text3))
        .child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).child(t!("将视频、图片拖到此处导入")))
        .child(hint(t!("支持 MP4、MOV、MKV、JPG、PNG、MP3 等格式"), t))
        .child(button("import-big", t!("选择文件导入"), Some("folder_plus"), BtnKind::Primary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.pick_files(cx))))
        .when_some(tools_msg, |d, m| d.child(div().max_w(px(420.)).text_center().text_size(px(12.)).text_color(t.amber).child(m)))
}

/// 项目素材 / 提取的片段, and a way to the 素材库's prompt search: words when the panel is wide enough,
/// otherwise just the icon (with a tooltip). `width` is the panel's.
fn asset_tabs(app: &AicutApp, p: &Project, width: f32, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut row = div().h(px(44.)).flex_none().px(px(14.)).flex().items_end().gap(px(20.)).overflow_hidden().whitespace_nowrap().border_b_1().border_color(t.line);
    for (i, label) in [t!("项目素材 {n}", n = p.assets.len()), t!("提取的片段 {n}", n = p.extracts.len())].into_iter().enumerate() {
        let on = app.asset_tab == i;
        row = row.child(
            div()
                .id(("asset-tab", i))
                .pb(px(10.))
                .text_size(px(13.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .border_b_2()
                .border_color(if on { t.accent } else { gpui::transparent_black().into() })
                .text_color(if on { t.text } else { t.text3 })
                .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.asset_tab = i;
                    cx.notify();
                })),
        );
    }
    let words = width >= 400.;
    row.child(div().flex_1().min_w_0()).child(
        div()
            .id("tab-lib")
            .flex_none()
            .mb(px(6.))
            .h(px(26.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .text_size(px(12.))
            .text_color(t.accent)
            .whitespace_nowrap()
            .cursor_pointer()
            .tooltip(crate::ui::tip(t!("去素材库，按提示词找片段")))
            .hover_fx(6., t.hover_tint)
            .child(icon("search", 14., t.accent))
            .when(words, |d| d.child(t!("按提示词找片段")))
            .on_click(cx.listener(|this, _, _, cx| this.go_library(cx))),
    )
}

/// 提取的片段: ranges taken from the 素材库, grouped by the prompt they were found with.
fn extracts_body(app: &AicutApp, p: &Project, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut body = div().id("x-list").flex_1().min_h_0().overflow_y_scroll().px(px(14.)).py(px(10.)).flex().flex_col().gap(px(12.));
    if p.extracts.is_empty() {
        return div().flex_1().flex().flex_col().items_center().justify_center().gap(px(10.)).child(icon("scissors", 28., t.text3)).child(div().text_size(px(14.)).child(t!("还没有提取的片段"))).child(hint(t!("在素材库输入「杯口冒热气的特写，3 秒以内」这样的话，勾选搜到的片段，点「提取到项目」"), t)).child(
            button("x-go-lib", t!("去素材库"), Some("film"), BtnKind::Primary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.go_library(cx))),
        );
    }
    let mut prompts: Vec<String> = Vec::new();
    for x in &p.extracts {
        if !prompts.contains(&x.prompt) {
            prompts.push(x.prompt.clone());
        }
    }
    for pr in prompts {
        let xs: Vec<_> = p.extracts.iter().filter(|x| x.prompt == pr).collect();
        body = body.child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(t.text3).child(icon("search", 12., t.text3)).child(if pr.is_empty() { t!("手动添加").to_string() } else { t!("「{pr}」 · {n} 段", pr = pr, n = xs.len()) }));
        let mut grid = div().flex().flex_wrap().gap(px(10.));
        for x in xs {
            let a = p.assets.iter().find(|a| a.id == x.asset_id);
            let mid = (x.start + x.end) / 2.;
            let seg = a.and_then(|a| a.segments.iter().find(|s| s.start <= mid && s.end >= mid));
            let thumb = seg.and_then(|s| s.thumb.clone()).or_else(|| a.and_then(|a| a.poster.clone()));
            let unconfirmed = a.and_then(|a| a.lib.as_deref()).and_then(|l| app.lib.get(l)).is_some_and(|it| it.license == crate::core::library::License::Unconfirmed);
            let sel = seg.is_some_and(|s| app.sel_segment.as_deref() == Some(s.id.as_str()));
            let mut cover = div().relative().w(px(172.)).h(px(100.)).rounded(px(6.)).overflow_hidden().bg(t.raised2).border_2().border_color(if sel { t.accent } else { gpui::transparent_black().into() });
            if let Some(th) = thumb {
                cover = cover
                    .child(img(th).size_full().object_fit(ObjectFit::Cover))
                    .child(crate::ui::corner_mask(4., 0., if sel { t.accent } else { t.raised2 }))
                    .child(crate::ui::corner_mask(6., 2., t.panel));
            }
            cover = cover.child(badge(t!("{d} 秒", d = format!("{:.1}", x.duration()))).absolute().right(px(5.)).bottom(px(5.)));
            if unconfirmed {
                cover = cover.child(crate::ui::tag(t!("未确认授权"), gpui::rgb(0xffffff), gpui::rgba(0xb87800e6)).absolute().left(px(5.)).bottom(px(5.)));
            }
            let (sid, xid) = (seg.map(|s| s.id.clone()), x.id.clone());
            grid = grid.child(
                div()
                    .id(gpui::SharedString::from(format!("x-{}", x.id)))
                    .w(px(172.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .cursor_pointer().hover_fx(6., t.hover_tint)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match sid.clone() {
                            Some(id) => this.show_source(&id, cx),
                            None => this.sel_segment = None,
                        }
                        cx.notify();
                    }))
                    .child(cover)
                    .child(div().text_size(px(12.)).truncate().child(if x.label.is_empty() { a.map(|a| a.name.clone()).unwrap_or_default() } else { x.label.clone() }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(hint(format!("{} · {}–{}", a.map(|a| short_name(&a.name)).unwrap_or_default(), fmt_sec(x.start), fmt_sec(x.end)), t).truncate())
                            .child(div().id(gpui::SharedString::from(format!("x-rm-{}", x.id))).cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(icon("x", 12., t.text3)).on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.remove_extract(&xid, cx)
                            }))),
                    ),
            );
        }
        body = body.child(grid);
    }
    div().flex_1().min_h_0().flex().flex_col().child(body).child(div().px(px(14.)).pb(px(10.)).child(hint(t!("生成初剪时，提取的片段会优先用上"), t)))
}

/// The 素材 tab: the project's files and their segments (click one to see it as 原片, 「+」 puts it in the cut),
/// 提取的片段, and 「按画面找片段」 over the project or the whole 素材库.
pub fn material_pane(app: &AicutApp, p: &Project, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let width = app.panel_rect(crate::dock::PageKind::Workspace, "side", window).w;
    let base = div().size_full().flex().flex_col().child(asset_tabs(app, p, width, t, cx));
    if app.asset_tab == 1 {
        return base.child(extracts_body(app, p, t, cx));
    }
    if p.assets.is_empty() {
        return base.child(empty_state(app, t, cx));
    }
    let segs = visible_segments(app, p);
    let mut grid = div().flex().flex_wrap().gap(px(10.));
    for (a, s) in &segs {
        let sel = app.sel_segment.as_deref() == Some(&s.id);
        let pinned = p.pinned.contains(&s.id);
        let sid = s.id.clone();
        let mut cover = div().relative().w(px(128.)).h(px(80.)).rounded(px(6.)).overflow_hidden().bg(t.raised2).border_2().border_color(if sel {
            t.accent
        } else {
            gpui::transparent_black().into()
        });
        if let Some(th) = &s.thumb {
            cover = cover
                .child(img(th.clone()).size_full().object_fit(ObjectFit::Cover))
                .child(crate::ui::corner_mask(4., 0., if sel { t.accent } else { t.raised2 }))
                .child(crate::ui::corner_mask(6., 2., t.panel));
        }
        cover = cover.child(badge(format!("{:.1}s", s.duration())).absolute().right(px(5.)).bottom(px(5.)));
        if pinned {
            cover = cover.child(badge(t!("必用")).absolute().left(px(5.)).top(px(5.)).gap(px(3.)).child(icon("pin", 11., gpui::rgb(0xffffff))));
        }
        // 加入剪辑: after the selected clip while looking at the cut, else at the end of the 剪辑 timeline
        let (aid, st, en) = (a.id.clone(), s.start, s.end);
        let editing = app.focus == Focus::Edit;
        if editing && app.ed.sel_clip.is_some() {
            let aid2 = aid.clone();
            cover = cover.child(
                div()
                    .id(gpui::SharedString::from(format!("seg-rep-{}", s.id)))
                    .absolute()
                    .right(px(33.))
                    .top(px(5.))
                    .size(px(24.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::rgba(0x000000a0))
                    .cursor_pointer()
                    .tooltip(crate::ui::tip(t!("替换选中的镜头")))
                    .hover_anim(|d, p| d.bg(crate::ui::mix(gpui::rgba(0x000000a0), t.accent, p)).child(icon("swap", 13. + 2. * p, gpui::rgb(0xffffff))))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| this.replace_selected(aid2.clone(), st, en, cx))),
            );
        }
        cover = cover.child(
            div()
                .id(gpui::SharedString::from(format!("seg-add-{}", s.id)))
                .absolute()
                .right(px(5.))
                .top(px(5.))
                .size(px(24.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x000000a0))
                .cursor_pointer()
                .tooltip(crate::ui::tip(if editing { t!("加到选中镜头后面") } else { t!("加入时间线") }))
                .hover_anim(|d, p| d.bg(crate::ui::mix(gpui::rgba(0x000000a0), t.accent, p)).child(icon("plus", 14. + 2. * p, gpui::rgb(0xffffff))))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.focus == Focus::Edit {
                        this.add_segment(aid.clone(), st, en, cx)
                    } else {
                        this.send_to_edit(aid.clone(), st, en, cx)
                    }
                })),
        );
        grid = grid.child(
            div()
                .id(gpui::SharedString::from(format!("seg-{}", s.id)))
                .w(px(128.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .on_click(cx.listener(move |this, _, _, cx| this.show_source(&sid, cx)))
                // drag onto the timeline: the main track, a 画中画 track above it or an 音频 track below
                .on_drag(
                    crate::editor_ops::SegDrag { asset_id: a.id.clone(), start: s.start, end: s.end, label: crate::core::segments::shown_label(&s.label).into(), thumb: s.thumb.clone() },
                    {
                        let (bg, fg) = (t.pop_bg, t.text);
                        move |d: &crate::editor_ops::SegDrag, _, _, cx: &mut gpui::App| cx.new(|_| crate::editor_ops::SegGhost { label: d.label.clone(), thumb: d.thumb.clone(), bg, fg })
                    },
                )
                .child(cover)
                .child(div().text_size(px(12.)).truncate().text_color(if sel { t.text } else { t.text2 }).child(crate::core::segments::shown_label(&s.label)))
                .child(hint(format!("{} · {}–{}", short_name(&a.name), fmt_sec(s.start), fmt_sec(s.end)), t).truncate()),
        );
    }
    let searching = !app.ed.search.is_empty();
    let count = if searching { t!("找到 {n} 段", n = app.ed.hits.len()) } else { t!("{n} 个片段", n = segs.len()) };
    let scope = app.sel_asset.as_ref().and_then(|id| p.assets.iter().find(|a| &a.id == id)).map(|a| a.name.clone()).unwrap_or_else(|| t!("全部素材").into());
    let chip = |id: &'static str, label: &'static str, on: bool| {
        div()
            .id(id)
            .h(px(24.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .text_size(px(12.))
            .cursor_pointer()
            .hover_fx(6., t.hover_tint)
            .bg(if on { t.accent } else { t.raised })
            .text_color(if on { gpui::rgb(0xffffff).into() } else { t.text2 })
            .child(label)
    };
    let body = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(10.))
        .px(px(14.))
        .py(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon("search", 15., t.text2))
                .child(input_box(&app.inputs().ed_search, 34., window, cx, t).flex_1()),
        )
        .when(searching, |d| {
            d.child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(chip("ed-scope-p", t!("本项目"), !app.ed.search_whole).on_click(cx.listener(|this, _, _, cx| this.ed_search_scope(false, cx))))
                    .child(chip("ed-scope-l", t!("整个素材库"), app.ed.search_whole).on_click(cx.listener(|this, _, _, cx| this.ed_search_scope(true, cx)))),
            )
        })
        .child(div().flex().justify_between().text_size(px(12.)).child(div().text_color(t.text2).child(count)).when(!searching, |d| d.child(div().text_color(t.text3).truncate().child(scope))))
        .child(div().id("seg-grid").flex_1().min_h_0().overflow_y_scroll().child(if searching { crate::screens::editor_real::search_results(app, t, cx) } else { grid }))
        .when(segs.is_empty() && !searching, |d| d.child(hint(t!("片段会在分析完成后出现在这里"), t)));
    base.child(div().flex_1().min_h_0().flex().child(file_list(app, p, t, cx)).child(body))
}

fn short_name(name: &str) -> String {
    let stem = name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name);
    if stem.chars().count() > 8 { format!("{}…", stem.chars().take(8).collect::<String>()) } else { stem.to_string() }
}

fn fmt_sec(s: f64) -> String {
    format!("{:02}:{:04.1}", (s / 60.).floor() as u32, s % 60.)
}

pub fn selected<'a>(app: &AicutApp, p: &'a Project) -> Option<(&'a Asset, &'a Segment)> {
    let id = app.sel_segment.as_ref()?;
    p.assets.iter().find_map(|a| a.segments.iter().find(|s| &s.id == id).map(|s| (a, s)))
}

fn fmt_tc(t: f64) -> String {
    let t = t.max(0.);
    let h = (t / 3600.) as u32;
    let m = ((t % 3600.) / 60.) as u32;
    let sec = t % 60.;
    if h > 0 {
        format!("{h}:{m:02}:{sec:05.2}")
    } else {
        format!("{m:02}:{sec:05.2}")
    }
}

/// 原片回看 and the note for its strip: the picture at the playhead from the file itself (not a thumbnail),
/// played with sound. `area` is the panel's place on the page.
/// The 原片 player (剪映's 素材预览): the picture, the 片段条 of the whole file, play controls, the segment tools.
pub fn player_pane(app: &AicutApp, p: &Project, area: crate::core::layout::Rect, t: &Theme, cx: &mut Context<AicutApp>) -> (Div, String) {
    let sel = selected(app, p);
    // the file, its picture and sound, and how it is cut, in the panel's title
    let note = sel
        .map(|(a, _)| {
            let spec = match a.kind {
                AssetKind::Video if a.fps > 0. => format!("{}×{} · {:.0} fps", a.width, a.height, a.fps),
                AssetKind::Image => t!("{w}×{h} · 图片", w = a.width, h = a.height),
                AssetKind::Audio => t!("音频").into(),
                _ => format!("{}×{}", a.width, a.height),
            };
            let cut = if a.kind == AssetKind::Video && a.cut_by == crate::core::model::CutBy::Whole { t!("整条，还没切分").to_string() } else { t!("{how} · {n} 段", how = a.cut_by.label(), n = a.segments.len()) };
            format!("{} · {} · {spec}{} · {cut}", a.name, fmt_duration(a.duration), if a.has_audio { t!(" · 有声音") } else { "" })
        })
        .unwrap_or_default();
    let mut stage = div().flex_1().mx(px(14.)).mt(px(12.)).rounded(px(8.)).bg(t.stage).flex().items_center().justify_center().overflow_hidden();
    let mut controls = div().h(px(44.)).flex_none().px(px(16.)).flex().items_center().justify_between();
    let bar = segment_bar(app, p, area, t, cx);
    match sel {
        Some((a, s)) => {
            let (w, h) = if a.width > 0 && a.height > 0 { (a.width as f32, a.height as f32) } else { (16., 9.) };
            // the picture fills the stage: panel minus its strip, margins, the 片段条 with its tools and the controls
            let (bw, bh) = ((area.w - 44.).max(120.), (area.h - crate::dock::STRIP - 12. - 8. - SEG_BAR_H - 44. - 4.).max(80.));
            let k = (bw / w).min(bh / h);
            let mut frame = div().relative().w(px(w * k)).h(px(h * k)).overflow_hidden().bg(gpui::rgb(0x000000));
            let picture: gpui::AnyElement = if let Some(f) = app.src.play_frame.clone().filter(|_| app.src_is_playing()) {
                img(f).size_full().object_fit(ObjectFit::Contain).into_any_element()
            } else if let Some(f) = app.src.still.clone().filter(|_| app.src.asset.as_deref() == Some(a.id.as_str())) {
                img(f).size_full().object_fit(ObjectFit::Contain).into_any_element()
            } else if let Some(f) = app.src.still_file.clone().filter(|_| app.src.asset.as_deref() == Some(a.id.as_str())) {
                img(f).size_full().object_fit(ObjectFit::Contain).into_any_element()
            } else if let Some(th) = s.thumb.clone().or_else(|| a.poster.clone()) {
                img(th).size_full().object_fit(ObjectFit::Contain).into_any_element()
            } else {
                div().into_any_element()
            };
            frame = frame.child(picture);
            frame = frame.child(badge(format!("{} · {} – {}", crate::core::segments::shown_label(&s.label), fmt_sec(s.start), fmt_sec(s.end))).absolute().left(px(8.)).top(px(8.)));
            stage = stage.child(frame);
            let path = a.path.clone();
            let sid = s.id.clone();
            let pinned = p.pinned.contains(&s.id);
            let playing = app.src_is_playing();
            let video = a.kind == AssetKind::Video;
            let ctl = |id: &'static str, ic: &'static str, tip: &'static str| {
                div().id(id).size(px(28.)).flex().items_center().justify_center().rounded(px(6.)).cursor_pointer().tooltip(crate::ui::tip(tip)).hover_fx(6., t.hover_tint).child(icon(ic, 15., t.text2))
            };
            controls = controls
                .child(div().w(px(150.)).text_size(px(12.)).child(div().flex().gap(px(4.)).child(div().text_color(t.accent).child(fmt_tc(app.src.playhead))).child(div().text_color(t.text3).child(format!("/ {}", fmt_tc(a.duration))))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(ctl("src-prev-seg", "skip_back", t!("上一段开头")).on_click(cx.listener(|this, _, _, cx| this.src_jump(-1, cx))))
                        .child(ctl("src-prev", "arrow_left", t!("后退一帧（←，Shift 一秒）")).on_click(cx.listener(|this, _, _, cx| this.src_step(-1., false, cx))))
                        .child(
                            div()
                                .id("src-play")
                                .size(px(34.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(if video { t.accent } else { t.raised2 })
                                .when(video, |d| d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.src_toggle_play(cx))))
                                .tooltip(crate::ui::tip(if video { t!("播放 / 暂停（空格）") } else { t!("图片和音频不能在这里播放") }))
                                .hover_fx(17., gpui::rgba(0xffffff26))
                                .child(icon(if playing { "pause" } else { "play" }, 15., gpui::rgb(0xffffff))),
                        )
                        .child(ctl("src-next", "arrow_right", t!("前进一帧（→，Shift 一秒）")).on_click(cx.listener(|this, _, _, cx| this.src_step(1., false, cx))))
                        .child(ctl("src-next-seg", "skip_fwd", t!("下一段开头")).on_click(cx.listener(|this, _, _, cx| this.src_jump(1, cx)))),
                )
                .child(
                    div()
                        .w(px(150.))
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            button(
                                "pin",
                                if pinned { t!("必用镜头") } else { t!("设为必用") },
                                Some(if pinned { "check" } else { "pin" }),
                                if pinned { BtnKind::Outline } else { BtnKind::Secondary },
                                BtnSize::Sm,
                                t,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_pin(&sid, cx))),
                        )
                        .child(ctl("open-src", "external", t!("用系统播放器打开原文件")).on_click(move |_, _, cx| cx.open_with_system(&path))),
                );
        }
        None => {
            stage = stage.child(hint(t!("选一个素材或片段在这里查看"), t));
        }
    }
    let mut pane = div().size_full().flex().flex_col().bg(t.bg).child(stage);
    match bar {
        Some((strip, tools)) => pane = pane.child(div().h(px(8.))).child(strip).child(controls).child(tools),
        None => pane = pane.child(controls),
    }
    (follow_src_drag(pane, cx), note)
}

/// The 片段条 under the 原片 picture with its tools row (see [`segment_bar`]).
const SEG_BAR_H: f32 = 85. + 32.;

fn chip_toggle(id: String, text: &str, on: bool, t: &Theme) -> gpui::Stateful<Div> {
    div()
        .id(gpui::SharedString::from(id))
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .cursor_pointer().hover_fx(6., t.hover_tint)
        .text_size(px(12.))
        .bg(if on { t.accent_soft } else { t.raised })
        .text_color(if on { t.accent } else { t.text2 })
        .child(text.to_string())
}

pub fn brief_pane(app: &AicutApp, p: &Project, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let b = &p.brief;
    let field = |name: &str, body: Div| div().flex().flex_col().gap(px(6.)).child(label(name.to_string(), t)).child(body);
    let mut points = div().flex().flex_wrap().gap(px(6.));
    for (i, sp) in b.selling_points.iter().enumerate() {
        points = points.child(
            div()
                .h(px(28.))
                .pl(px(10.))
                .pr(px(6.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .bg(t.raised)
                .text_size(px(12.))
                .child(sp.clone())
                .child(
                    div()
                        .id(("rm-point", i))
                        .cursor_pointer().hover_fx(6., t.hover_tint)
                        .child(icon("x", 12., t.text3))
                        .on_click(cx.listener(move |this, _, _, cx| this.edit_project(cx, |p| {
                            if i < p.brief.selling_points.len() {
                                p.brief.selling_points.remove(i);
                            }
                        }))),
                ),
        );
    }
    let mut platforms = div().flex().gap(px(6.));
    for name in ["抖音", "TikTok", "视频号", "小红书"] {
        let on = b.platforms.iter().any(|x| x == name);
        // the name is kept (and sent to the AI) in Chinese; only what is shown is translated
        let shown = match name {
            "抖音" => t!("抖音"),
            "视频号" => t!("视频号"),
            "小红书" => t!("小红书"),
            other => other,
        };
        platforms = platforms.child(chip_toggle(format!("pf-{name}"), shown, on, t).on_click(cx.listener(move |this, _, _, cx| {
            this.edit_project(cx, |p| {
                if let Some(i) = p.brief.platforms.iter().position(|x| x == name) {
                    p.brief.platforms.remove(i);
                } else {
                    p.brief.platforms.push(name.to_string());
                }
            })
        })));
    }
    let mut durations = div().flex().gap(px(6.));
    for d in [15u32, 30, 60] {
        durations = durations.child(chip_toggle(format!("dur-{d}"), &t!("{d} 秒", d = d), b.duration == d, t).on_click(cx.listener(move |this, _, _, cx| this.edit_project(cx, |p| p.brief.duration = d))));
    }
    // 原始 = the shape of the first clip on the main track (the same choice as 比例 under the player)
    let mut aspects = div().flex().gap(px(6.)).child(chip_toggle("asp-auto".into(), t!("原始"), b.aspect_auto, t).on_click(cx.listener(|this, _, _, cx| this.set_aspect(None, cx))));
    for a in Aspect::ALL {
        aspects = aspects.child(chip_toggle(format!("asp-{}", a.label()), a.label(), !b.aspect_auto && b.aspect == a, t).on_click(cx.listener(move |this, _, _, cx| this.set_aspect(Some(a), cx))));
    }
    let ready = p.assets.iter().any(|a| a.is_ready());
    let n_segs: usize = p.assets.iter().map(|a| a.segments.len()).sum();
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .id("brief-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(12.))
                .px(px(18.))
                .pt(px(12.))
                .pb(px(8.))
                .child(field(t!("卖什么"), input_box(&app.inputs().product, 34., window, cx, t)))
                .child(field(t!("想突出什么"), div().flex().flex_col().gap(px(6.)).child(points).child(input_box(&app.inputs().point, 30., window, cx, t))))
                .child(field(t!("拍给谁看"), input_box(&app.inputs().audience, 34., window, cx, t)))
                .child(field(t!("发布到"), platforms))
                .child(div().flex().gap(px(16.)).child(field(t!("时长"), durations)).child(field(t!("画幅"), aspects))),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(18.))
                .pb(px(14.))
                .pt(px(6.))
                .child(
                    button("gen-cut", if app.generating { t!("正在生成初剪…") } else { t!("生成初剪") }, Some(if app.generating { "loader" } else { "sparkles" }), BtnKind::Primary, BtnSize::Lg, t)
                        .w_full()
                        .when(!ready || app.generating, |b| b.opacity(0.5))
                        .on_click(cx.listener(|this, _, _, cx| this.generate_cut(cx))),
                )
                .child(
                    button("prompt-cut", t!("按提示词出初剪"), Some("type"), BtnKind::Secondary, BtnSize::Md, t)
                        .w_full()
                        .on_click(cx.listener(|this, _, window, cx| this.open_prompt_cut(window, cx))),
                )
                .child(
                    button("remix", t!("用参考片复刻"), Some("film"), BtnKind::Secondary, BtnSize::Md, t)
                        .w_full()
                        .on_click(cx.listener(|this, _, _, cx| this.work(Focus::Reference, cx))),
                )
                .when(app.panel_rect(crate::dock::PageKind::Workspace, "side", window).h >= 640., |d| d.child(
                    hint(
                        if ready && app.ai().is_remote() {
                            t!("由 AICut 后端从 {n_segs} 个片段里选镜头、写旁白，目标 {d} 秒", n_segs = n_segs, d = b.duration)
                        } else if ready {
                            t!("未连接后端，用本地规则：必用镜头优先，从 {n_segs} 个片段里凑满 {d} 秒", n_segs = n_segs, d = b.duration)
                        } else {
                            t!("导入素材并分析完成后可以生成初剪").into()
                        },
                        t,
                    )
                    .text_center(),
                )),
        )
}

/// The 片段条 under the 原片 player (like 剪映's one timeline, the file being looked at is not a second
/// timeline): the whole file of the selected segment with its segments and pictures. Click or drag anywhere to
/// move the playhead, drag the bars between segments to move a cut (they snap to picture changes and the
/// playhead), Ctrl + wheel zooms. `area`: the player panel (the strip is as wide).
/// Returns the strip and its tools row (cut, merge, …, zoom); the drags on the strip are followed by
/// [`follow_src_drag`] on the whole player.
pub fn segment_bar(app: &AicutApp, p: &Project, panel: crate::core::layout::Rect, t: &Theme, cx: &mut Context<AicutApp>) -> Option<(Div, Div)> {
    use crate::source_ops::SrcDrag;
    let (a, sel) = selected(app, p)?;
    let len = a.duration.max(0.1);
    const PAD: f32 = 14.;
    let view_w = (panel.w - 2. * PAD).max(120.);
    let fit = view_w as f64 / len;
    let k = if app.src.zoom > 0. { app.src.zoom as f64 } else { fit };
    app.src.tl_x.set(panel.x + PAD);
    app.src.tl_w.set(panel.w);
    app.src.tl_k.set(k);
    let width = (len * k) as f32;
    let x = |s: f64| (s * k) as f32;
    // only what is on screen is drawn (long files at high zoom are hundreds of thousands of pixels wide)
    let off = -f32::from(app.src.scroll.offset().x);
    let (vis0, vis1) = (((off - 200.) as f64 / k).max(0.), ((off + view_w + 200.) as f64 / k).min(len));
    // rows: the ruler, the segments, the pictures
    let (yr, ys, yf) = (0., 17., 41.);
    let (hs, hf) = (22., 38.);
    let end_y = yf + hf + 2.;

    // segments as drawn: a boundary being dragged shows where it would go
    let mut bounds: Vec<(f64, f64)> = a.segments.iter().map(|s| (s.start, s.end)).collect();
    if let Some(SrcDrag::Boundary { i, t: bt }) = app.src.drag {
        if i + 1 < bounds.len() {
            bounds[i].1 = bt;
            bounds[i + 1].0 = bt;
        }
    }

    let mut content = div().relative().w(px(width)).h(px(end_y));
    // ruler
    let step = ruler_step_k(k);
    let mut sec = ((vis0 / step).floor() * step).max(0.);
    while sec <= vis1 {
        content = content
            .child(div().absolute().top(px(yr)).left(px(x(sec) + 4.)).text_size(px(10.)).text_color(t.text3).child(fmt_ruler(sec, step)))
            .child(div().absolute().top(px(yr + 10.)).left(px(x(sec))).w(px(1.)).h(px(5.)).bg(t.raised2));
        sec += step;
    }
    // picture changes found on import: where cuts snap
    for c in a.cuts.iter().filter(|c| **c >= vis0 && **c <= vis1) {
        content = content.child(div().absolute().top(px(yr + 11.)).left(px(x(*c) - 2.)).w(px(4.)).h(px(5.)).rounded(px(1.)).bg(t.amber));
    }
    // segments
    for (i, seg) in a.segments.iter().enumerate() {
        let (s0, s1) = bounds[i];
        if s1 < vis0 || s0 > vis1 {
            continue;
        }
        let w = (x(s1) - x(s0) - 2.).max(2.);
        let on = seg.id == sel.id;
        content = content.child(
            div()
                .absolute()
                .left(px(x(s0) + 1.))
                .top(px(ys))
                .w(px(w))
                .h(px(hs))
                .px(px(6.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .overflow_hidden()
                .text_size(px(11.))
                .bg(if on { t.accent } else { t.raised })
                .text_color(if on { gpui::rgb(0xffffff) } else { t.text2 })
                .when(seg.thumb.is_none() && a.segments.len() > 1, |d| d.opacity(0.8))
                .child(div().truncate().child(if w > 40. { crate::core::segments::shown_label(&seg.label) } else { String::new() })),
        );
    }
    // the bars between segments: drag to move the cut
    for i in 0..a.segments.len().saturating_sub(1) {
        let bx = x(bounds[i].1);
        if (bounds[i].1) < vis0 || bounds[i].1 > vis1 {
            continue;
        }
        let dragging = matches!(app.src.drag, Some(SrcDrag::Boundary { i: j, .. }) if j == i);
        content = content.child(
            div()
                .id(("src-cut", i))
                .absolute()
                .left(px(bx - 5.))
                .top(px(ys - 2.))
                .w(px(10.))
                .h(px(hs + 4.))
                .flex()
                .justify_center()
                .cursor(gpui::CursorStyle::ResizeLeftRight)
                .tooltip(crate::ui::tip(t!("拖动改切点（会吸到画面变化处）")))
                .hover_anim(move |d, p| {
                    let p = if dragging { 1. } else { p };
                    d.child(div().w(px(2. + 2. * p)).h_full().rounded(px(2.)).bg(crate::ui::mix(t.text3, t.accent, p)))
                })
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    let t0 = this.src_asset().and_then(|a| a.segments.get(i).map(|s| s.end)).unwrap_or(0.);
                    this.src.drag = Some(SrcDrag::Boundary { i, t: t0 });
                    cx.stop_propagation();
                    cx.notify();
                })),
        );
    }
    // picture: kept keyframe pictures (long files) or the filmstrip, one tile per ~16:9 slot on screen
    let tile = (hf * if a.height > 0 { a.width as f32 / a.height as f32 } else { 16. / 9. }).clamp(36., 160.);
    let kf = app.src.keyframes(&app.store.asset_cache(a.lib.as_deref().unwrap_or(&a.id)));
    let mut strip = div().absolute().left_0().top(px(yf)).w(px(width)).h(px(hf)).rounded(px(6.)).overflow_hidden().bg(t.raised);
    let first = ((vis0 as f32 * k as f32) / tile).floor() as i64;
    let last = ((vis1 as f32 * k as f32) / tile).ceil() as i64;
    for j in first.max(0)..=last {
        let tx = j as f32 * tile;
        if tx >= width {
            break;
        }
        let at = ((tx + tile / 2.) as f64 / k).min(len);
        let pic = if !kf.is_empty() {
            kf.iter().min_by(|p, q| (p.0 - at).abs().total_cmp(&(q.0 - at).abs())).map(|(_, f)| f.clone())
        } else if !a.filmstrip.is_empty() {
            let n = a.filmstrip.len();
            a.filmstrip.get(((at / len) * n as f64).floor().clamp(0., (n - 1) as f64) as usize).cloned()
        } else {
            a.poster.clone()
        };
        if let Some(f) = pic {
            let tile_img = img(f).absolute().left(px(tx)).top_0().w(px(tile.min(width - tx))).h(px(hf)).object_fit(ObjectFit::Cover);
            // the strip's rounded ends (GPUI clips to rectangles)
            let tile_img = if tx <= 0. { tile_img.rounded_l(px(6.)) } else { tile_img };
            let tile_img = if tx + tile >= width { tile_img.rounded_r(px(6.)) } else { tile_img };
            strip = strip.child(tile_img);
        }
    }
    content = content.child(strip).child(
        div().absolute().left(px(x(bounds.get(a.segments.iter().position(|s| s.id == sel.id).unwrap_or(0)).map(|b| b.0).unwrap_or(sel.start)))).top(px(yf)).w(px(((sel.end - sel.start) * k) as f32)).h(px(hf)).rounded(px(4.)).border_2().border_color(t.accent),
    );
    for d in playhead(x(app.src.playhead), end_y, t) {
        content = content.child(d);
    }

    let scroller = div()
        .id("src-tl")
        .flex_1()
        .min_w_0()
        .h(px(end_y + 4.))
        .overflow_x_scroll()
        .track_scroll(&app.src.scroll)
        // the plain wheel scrolls the file sideways (Ctrl + wheel zooms: see ctrl_wheel below)
        .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
            if e.modifiers.secondary() || e.modifiers.control {
                return;
            }
            let d = e.delta.pixel_delta(px(20.));
            let (dx, dy) = (f32::from(d.x), f32::from(d.y));
            cx.stop_propagation();
            let by = if dx.abs() > dy.abs() { dx } else { dy };
            this.src_scroll_by(-by * 2., cx);
        }))
        // press anywhere on the tracks: the playhead goes there; keep dragging to scrub
        .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
            let t = this.src.x_to_time(f32::from(e.position.x));
            this.src.drag = Some(SrcDrag::Playhead);
            this.src_seek(t, cx);
        }))
        .child(content);

    // toolbar
    let tool = |id: &'static str, ic: &'static str, label: String, tip: gpui::SharedString, enabled: bool| {
        div()
            .id(id)
            .h(px(28.))
            .px(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .rounded(px(6.))
            .text_size(px(12.))
            .text_color(if enabled { t.text2 } else { t.text3 })
            .when(!enabled, |d| d.opacity(0.5))
            .when(enabled, |d| d.cursor_pointer())
            .tooltip(crate::ui::tip(tip))
            .hover_fx(6., t.hover_tint)
            .child(icon(ic, 14., if enabled { t.text2 } else { t.text3 }))
            .when(!label.is_empty(), |d| d.child(label))
    };
    let cut_ok = a.kind == AssetKind::Video && segops_can_split(a, app.src.playhead);
    let sel_i = a.segments.iter().position(|s| s.id == sel.id).unwrap_or(0);
    let can_merge = sel_i + 1 < a.segments.len();
    let remote = app.ai().is_remote();
    let lib_id = a.lib.clone();
    let mut bar = div().h(px(32.)).flex_none().px(px(PAD - 6.)).flex().items_center().gap(px(2.)).overflow_hidden();
    let auto_tip: gpui::SharedString = t!("按镜头自动分割（{n} 处画面变化）", n = a.cuts.len()).into();
    let video = a.kind == AssetKind::Video;
    bar = bar
        .child(tool("src-split", "scissors", String::new(), t!("在播放头处切开（S）").into(), cut_ok).when(cut_ok, |d| d.on_click(cx.listener(|this, _, _, cx| this.src_split(cx)))))
        .child(tool("src-merge", "minus", String::new(), t!("与下一片段合并").into(), can_merge).when(can_merge, |d| d.on_click(cx.listener(|this, _, _, cx| this.src_merge_next(cx)))))
        .child(tool("src-auto", "wand", String::new(), auto_tip, video).when(video, |d| d.on_click(cx.listener(|this, _, _, cx| this.src_auto_split(cx)))))
        .child(tool("src-whole", "refresh", String::new(), t!("恢复整条（清除全部分割）").into(), a.segments.len() > 1).when(a.segments.len() > 1, |d| d.on_click(cx.listener(|this, _, _, cx| this.src_reset_whole(cx)))))
        .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(t.line));
    let (sel_aid, sel_s, sel_e) = (a.id.clone(), sel.start, sel.end);
    bar = bar
        .child(
            tool("src-to-edit", "plus", t!("加入剪辑").into(), t!("将选中片段添加到时间线末尾").into(), true)
                .text_color(t.accent)
                .on_click(cx.listener(move |this, _, _, cx| this.send_to_edit(sel_aid.clone(), sel_s, sel_e, cx))),
        )
        .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(t.line));
    let ai_tip = if remote { t!("AI 看完整条素材，决定在哪里切、每段是什么（会扣积分，先报价）") } else { t!("要先连接 AICut 后端（设置 · AI 与云端）") };
    let ai_btn = tool("src-ai", "sparkles", t!("AI 切分").into(), ai_tip.into(), remote && lib_id.is_some());
    bar = bar.child(match lib_id.filter(|_| remote) {
        Some(id) => ai_btn.text_color(t.accent).on_click(cx.listener(move |this, _, _, cx| this.ask_analyze(vec![id.clone()], cx))),
        None => ai_btn,
    });
    bar = bar
        .child(div().flex_1())
        .child(tool("src-zoom-out", "zoom_out", String::new(), t!("缩小（- 或 Ctrl + 滚轮）").into(), true).on_click(cx.listener(|this, _, _, cx| this.src_zoom(0.5, None, cx))))
        .when(panel.w > 560., |d| d.child(zoom_slider(app, t, cx)))
        .child(tool("src-zoom-in", "zoom_in", String::new(), t!("放大（= 或 Ctrl + 滚轮）").into(), true).on_click(cx.listener(|this, _, _, cx| this.src_zoom(2., None, cx))))
        .child(tool("src-fit", "fullscreen", String::new(), t!("适应宽度").into(), app.src.zoom > 0.).on_click(cx.listener(|this, _, _, cx| {
            this.src.zoom = 0.;
            let y = this.src.scroll.offset().y;
            this.src.scroll.set_offset(gpui::point(px(0.), y));
            cx.notify();
        })));

    // Ctrl + wheel zooms around the pointer, and only zooms (taken before the strip scrolls)
    let wheel = crate::screens::editor_real::ctrl_wheel(cx, |this, x, dy, cx| this.src_zoom(if dy > 0. { 1.25 } else { 1. / 1.25 }, Some(x), cx));
    Some((div().relative().px(px(PAD)).flex().child(scroller).child(wheel), bar))
}

/// Follow the 片段条's drags (playhead, a cut, the zoom knob) over `el` — the whole player, so the pointer may
/// leave the strip while dragging.
pub fn follow_src_drag(el: Div, cx: &mut Context<AicutApp>) -> Div {
    use crate::source_ops::SrcDrag;
    el        .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
            let Some(d) = this.src.drag else { return };
            let x = f32::from(e.position.x);
            match d {
                SrcDrag::Playhead => {
                    let t = this.src.x_to_time(x);
                    this.src_seek(t, cx);
                }
                SrcDrag::Zoom => {
                    let (tx, tw) = this.src.zoom_track.get();
                    if tw > 0. {
                        this.src_zoom_fraction_to((x - tx) / tw, cx);
                    }
                }
                SrcDrag::Boundary { i, .. } => {
                    let Some(a) = this.src_asset() else { return };
                    let raw = this.src.x_to_time(x);
                    // snap to picture changes and the playhead within 8 px
                    let mut points = a.cuts.clone();
                    points.push(this.src.playhead);
                    let tol = 8. / this.src.tl_k.get().max(1e-6);
                    let mut t = crate::core::segments::snap(raw, &points, tol);
                    if let Some((lo, hi)) = crate::core::segments::boundary_range(&a.segments, i) {
                        t = t.clamp(lo, hi.max(lo));
                    }
                    this.src.drag = Some(SrcDrag::Boundary { i, t });
                    cx.notify();
                }
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| end_src_drag(this, cx)))
        .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| end_src_drag(this, cx)))

}

/// The zoom slider between 缩小 and 放大: 「整条」 at the left, the closest (a few px per frame) at the right.
fn zoom_slider(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    const W: f32 = 120.;
    let f = app.src_zoom_fraction();
    let track = app.src.zoom_track.clone();
    let dragging = matches!(app.src.drag, Some(crate::source_ops::SrcDrag::Zoom));
    div()
        .id("src-zoom")
        .w(px(W))
        .h(px(24.))
        .flex_none()
        .relative()
        .flex()
        .items_center()
        .cursor_pointer()
        .tooltip(crate::ui::tip(t!("拖动缩放时间线")))
        .child(gpui::canvas(move |b, _, _| track.set((f32::from(b.origin.x), f32::from(b.size.width))), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
        .child(div().w_full().h(px(4.)).rounded(px(2.)).bg(t.raised2).child(div().h_full().w(px(W * f)).rounded(px(2.)).bg(t.accent)))
        .hover_anim(move |d, p| {
            let s = 12. + 2. * if dragging { 1. } else { p };
            d.child(div().absolute().top(px(12. - s / 2.)).left(px(W * f - s / 2.)).size(px(s)).rounded_full().bg(gpui::rgb(0xffffff)).border_2().border_color(t.accent))
        })
        .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
            let (tx, tw) = this.src.zoom_track.get();
            if tw > 0. {
                this.src_zoom_fraction_to((f32::from(e.position.x) - tx) / tw, cx);
            }
            this.src.drag = Some(crate::source_ops::SrcDrag::Zoom);
            cx.stop_propagation();
        }))
}

fn end_src_drag(this: &mut AicutApp, cx: &mut Context<AicutApp>) {
    match this.src.drag.take() {
        Some(crate::source_ops::SrcDrag::Boundary { i, t }) => this.src_move_boundary(i, t, cx),
        Some(_) => cx.notify(),
        None => {}
    }
}

fn segops_can_split(a: &Asset, t: f64) -> bool {
    crate::core::segments::index_at(&a.segments, t).is_some_and(|i| {
        let s = &a.segments[i];
        t - s.start >= crate::core::segments::MIN_LEN && s.end - t >= crate::core::segments::MIN_LEN
    })
}

/// Ruler step (seconds) that keeps labels about 80 px apart at `k` px per second.
fn ruler_step_k(k: f64) -> f64 {
    [0.5, 1., 2., 5., 10., 15., 30., 60., 120., 300., 600., 900., 1800., 3600.].into_iter().find(|s| s * k >= 80.).unwrap_or(3600.)
}

fn fmt_ruler(t: f64, step: f64) -> String {
    let h = (t / 3600.) as u32;
    let m = ((t % 3600.) / 60.) as u32;
    let s = t % 60.;
    match (h, step < 1.) {
        (0, true) => format!("{m:02}:{s:04.1}"),
        (0, false) => format!("{m:02}:{:02}", s as u32),
        (_, _) => format!("{h}:{m:02}:{:02}", s as u32),
    }
}

/// The right-click menu of a file in the 素材 tab, at the pointer (kept inside the window). Any click
/// outside closes it.
pub fn asset_menu(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let Some((id, at)) = app.asset_menu.clone() else { return div() };
    let Some(a) = app.project.as_ref().and_then(|p| p.assets.iter().find(|a| a.id == id)).cloned() else { return div() };
    let item = |iid: &'static str, ic: &'static str, label: &'static str| {
        div()
            .id(iid)
            .h(px(32.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(6.))
            .text_size(px(13.))
            .whitespace_nowrap()
            .cursor_pointer()
            .hover_anim(move |d, p| d.hover_overlay(6., t.hover_tint, p).child(icon(ic, 15., crate::ui::mix(t.text2, t.text, p))).child(label))
    };
    let close = |this: &mut AicutApp, cx: &mut Context<AicutApp>| {
        this.asset_menu = None;
        this.open(crate::app::Overlay::None, cx);
    };
    let failed = matches!(a.status, AssetStatus::Error(_));
    let (p_open, p_reveal, id_r, id_x) = (a.path.clone(), a.path.clone(), a.id.clone(), a.id.clone());
    let mut menu = div()
        .id("asset-menu")
        .occlude()
        .w(px(200.))
        .p(px(6.))
        .flex()
        .flex_col()
        .bg(t.pop_bg)
        .border_1()
        .border_color(t.pop_line)
        .rounded(px(10.))
        .shadow_lg()
        .child(div().px(px(10.)).pt(px(4.)).pb(px(6.)).text_size(px(12.)).text_color(t.text3).truncate().child(a.name.clone()))
        .child(item("am-open", "external", t!("打开原文件")).on_click(cx.listener(move |this, _, _, cx| {
            close(this, cx);
            cx.open_with_system(&p_open);
        })))
        .child(item("am-reveal", "folder_open", t!("在文件夹中显示")).on_click(cx.listener(move |this, _, _, cx| {
            close(this, cx);
            cx.reveal_path(&p_reveal);
        })));
    if failed {
        menu = menu.child(item("am-retry", "refresh", t!("重新分析")).on_click(cx.listener(move |this, _, _, cx| {
            close(this, cx);
            this.retry_asset(&id_r, cx);
        })));
    }
    menu = menu.child(div().h(px(1.)).my(px(5.)).bg(t.pop_line)).child(item("am-remove", "trash", t!("从项目移除")).on_click(cx.listener(move |this, _, _, cx| {
        close(this, cx);
        this.remove_asset(&id_x, cx);
    })));
    // at the pointer, kept inside the window
    let vs = window.viewport_size();
    let h = if failed { 186. } else { 152. };
    let x = f32::from(at.x).min(f32::from(vs.width) - 208.).max(4.);
    let y = f32::from(at.y).min(f32::from(vs.height) - h - 8.).max(4.);
    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .id("asset-menu-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| close(this, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| close(this, cx))),
        )
        .child(div().absolute().left(px(x)).top(px(y)).child(menu))
}

/// The 原片 keys (in the "Source" key context) on the workspace page.
pub fn wire(el: gpui::Stateful<Div>, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    el.on_action(cx.listener(|this, _: &SrcPlay, _, cx| this.src_toggle_play(cx)))
        .on_action(cx.listener(|this, _: &SrcSplit, _, cx| this.src_split(cx)))
        .on_action(cx.listener(|this, _: &SrcBack, _, cx| this.src_step(-1., false, cx)))
        .on_action(cx.listener(|this, _: &SrcFwd, _, cx| this.src_step(1., false, cx)))
        .on_action(cx.listener(|this, _: &SrcBackBig, _, cx| this.src_step(-1., true, cx)))
        .on_action(cx.listener(|this, _: &SrcFwdBig, _, cx| this.src_step(1., true, cx)))
        .on_action(cx.listener(|this, _: &SrcZoomIn, _, cx| this.src_zoom(2., None, cx)))
        .on_action(cx.listener(|this, _: &SrcZoomOut, _, cx| this.src_zoom(0.5, None, cx)))
}

/// The right panel while looking at 原片: what the selected segment is, and what to do with it.
pub fn segment_pane(app: &AicutApp, p: &Project, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::AnyElement {
    let Some((a, s)) = selected(app, p) else {
        return div().size_full().flex().items_center().justify_center().p(px(20.)).child(hint(t!("点左边的素材或片段，在这里看它的信息"), t)).into_any_element();
    };
    let row = |k: &'static str, v: String| {
        div().flex().gap(px(10.)).text_size(px(12.)).child(div().w(px(56.)).flex_none().text_color(t.text3).child(k)).child(div().flex_1().min_w_0().text_color(t.text2).child(v))
    };
    let mut col = div()
        .id("seg-info")
        .size_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(10.))
        .px(px(16.))
        .py(px(14.))
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(px(8.))
                .child(div().min_w_0().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(crate::core::segments::shown_label(&s.label)))
                .child(div().flex_none().text_size(px(12.)).text_color(t.text3).child(t!("{a}–{b} · {d} 秒", a = fmt_sec(s.start), b = fmt_sec(s.end), d = format!("{:.1}", s.duration())))),
        )
        .child(row(t!("来源"), a.name.clone()));
    if !s.description.is_empty() {
        col = col.child(div().text_size(px(13.)).text_color(t.text).child(s.description.clone()));
    }
    if !s.tags.is_empty() {
        let mut tags = div().flex().flex_wrap().gap(px(6.));
        for tag in &s.tags {
            tags = tags.child(div().px(px(8.)).py(px(2.)).rounded(px(5.)).bg(t.raised).text_size(px(12.)).text_color(t.text2).child(tag.clone()));
        }
        col = col.child(tags);
    }
    for (k, v) in [(t!("景别"), &s.shot), (t!("运镜"), &s.camera), (t!("人物"), &s.people), (t!("画面文字"), &s.ocr), (t!("水印"), &s.watermark), (t!("画质"), &s.quality), (t!("适合"), &s.use_hint), (t!("说的话"), &s.transcript)] {
        if !v.is_empty() {
            col = col.child(row(k, v.clone()));
        }
    }
    if s.description.is_empty() && a.kind == AssetKind::Video {
        col = col.child(hint(t!("暂无 AI 描述。使用播放器下方的「AI 切分」可自动分割片段并生成描述"), t));
    }
    let (aid, st, en, sid) = (a.id.clone(), s.start, s.end, s.id.clone());
    let pinned = p.pinned.contains(&s.id);
    col.child(
        div()
            .pt(px(4.))
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(button("seg-to-edit", t!("加入剪辑"), Some("plus"), BtnKind::Primary, BtnSize::Sm, t).on_click(cx.listener(move |this, _, _, cx| this.send_to_edit(aid.clone(), st, en, cx))))
            .child(
                button("seg-pin", if pinned { t!("必用镜头") } else { t!("设为必用") }, Some(if pinned { "check" } else { "pin" }), if pinned { BtnKind::Outline } else { BtnKind::Secondary }, BtnSize::Sm, t)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_pin(&sid, cx))),
            ),
    )
    .into_any_element()
}
