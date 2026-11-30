//! 素材库 page (首页导航「素材库」, docs/产品设计.md 6.0.1): prompt search box + 添加素材 on top, filters on the
//! left (来源 / 我的文件夹 / 状态), the item grid or the search results in the middle, details of the selected
//! item or result on the right, bulk actions at the bottom when items are ticked.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{deferred, div, img, prelude::*, px, relative, Context, Div, FontWeight, ObjectFit, SharedString, Window};

use crate::app::AicutApp;
use crate::core::library::{AiState, Filter, LibItem, License, Source};
use crate::core::model::{fmt_duration, AssetKind, AssetStatus, Segment};
use crate::core::search::Hit;
use crate::library_ops::{LibMenu, Sort};
use crate::screens::assets_real::input_box;
use crate::theme::Theme;
use crate::ui::HoverFx as _;
use crate::ui::{badge, button, checkbox, hint, icon, menu_item, menu_panel, soft, tag, BtnKind, BtnSize};

const FILTER_W: f32 = 184.;
pub const DETAIL_W: f32 = 352.;

pub fn fmt_secs(s: f64) -> String {
    let m = (s / 60.).floor() as u64;
    format!("{:02}:{:04.1}", m, s - m as f64 * 60.)
}

pub fn license_tag(l: &License, t: &Theme) -> Div {
    match l {
        License::Unconfirmed => tag(l.label(), t.amber, soft(t.amber, 0.16)),
        License::Commercial { .. } | License::Authorized { .. } | License::MyWork => tag(l.label(), t.green, soft(t.green, 0.14)),
        License::Own => tag(l.label(), t.text2, t.raised2),
    }
}

/// Status line under a card / in the detail panel.
fn status_text(it: &LibItem, used: usize, t: &Theme) -> Div {
    let row = div().flex().items_center().gap(px(4.)).text_size(px(12.)).text_color(t.text3).truncate();
    if it.missing {
        return row.text_color(t.amber).child(t!("文件找不到了"));
    }
    match &it.asset.status {
        AssetStatus::Queued => return row.child(t!("等待读取")),
        AssetStatus::Analyzing(p) => return row.text_color(t.accent).child(t!("读取中 {p}%", p = (p * 100.) as u32)),
        AssetStatus::Error(_) => return row.text_color(t.amber).child(t!("读不了这个文件")),
        AssetStatus::Ready => {}
    }
    match &it.ai {
        AiState::Queued => return row.text_color(t.accent).child(t!("AI 分析排队中")),
        AiState::Running(p) => return row.text_color(t.accent).child(t!("AI 分析中 {p}%", p = (p * 100.) as u32)),
        _ => {}
    }
    let mut parts = Vec::new();
    match it.asset.kind {
        AssetKind::Video => parts.push(t!("{n} 段", n = it.asset.segments.len())),
        AssetKind::Image => parts.push(t!("图片").into()),
        AssetKind::Audio => parts.push(t!("音频").into()),
    }
    if used > 0 {
        parts.push(t!("{used} 个项目在用", used = used));
    }
    if !it.analyzed() && it.asset.kind != AssetKind::Audio {
        parts.push(t!("未分析").into());
    }
    row.child(parts.join(" · "))
}

fn poster(it: &LibItem, t: &Theme) -> Div {
    // inside the card's 2 px border (8 px corners): 6 px corners of its own, GPUI clips to rectangles
    let d = div().size_full().rounded(px(6.)).bg(t.raised2);
    match it.asset.poster.clone().or_else(|| it.asset.filmstrip.first().cloned()) {
        Some(p) => d.child(img(p).size_full().rounded(px(6.)).object_fit(ObjectFit::Cover)),
        None => d.flex().items_center().justify_center().child(icon(
            match it.asset.kind {
                AssetKind::Audio => "music",
                _ => "film",
            },
            26.,
            t.text3,
        )),
    }
}

fn usage(app: &AicutApp) -> HashMap<String, usize> {
    let mut m = HashMap::new();
    for p in &app.projects {
        for l in &p.libs {
            *m.entry(l.clone()).or_insert(0) += 1;
        }
    }
    m
}

// ---------------------------------------------------------------- header

fn header(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let count = app.lib.items().len();
    let searching = !app.lib.query.is_empty();
    let scope = match &app.lib.filter {
        Filter::All => t!("全部素材").to_string(),
        f => t!("当前：{name}", name = filter_name(app, f)),
    };
    let input = &app.inputs().lib_search;
    let focused = input.read(cx).is_focused(window);
    let mut search = div()
        .h(px(40.))
        .flex_1()
        .min_w_0()
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(8.))
        .bg(t.raised)
        .border_1()
        .border_color(if focused { t.accent } else { gpui::transparent_black().into() })
        .text_size(px(13.))
        .child(icon("search", 16., t.text3))
        .child(div().flex_1().min_w_0().child(input.clone()));
    if searching {
        search = search.child(
            div()
                .id("lib-clear")
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .child(icon("x", 14., t.text3))
                .on_click(cx.listener(|this, _, _, cx| this.lib_clear_search(cx))),
        );
    }
    search = search.child(div().px(px(8.)).h(px(26.)).flex().items_center().rounded(px(6.)).bg(t.raised2).text_size(px(12.)).text_color(t.text2).child(t!("范围：{scope}", scope = scope)));

    let add_open = app.lib.menu == LibMenu::Add;
    let add = div()
        .relative()
        .child(
            button("lib-add", t!("添加素材"), Some("plus"), BtnKind::Primary, BtnSize::Md, t)
                .h(px(40.))
                .child(icon("chev_down", 14., t.on_accent))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.lib.toggle_menu(LibMenu::Add);
                    cx.notify();
                })),
        )
        .when(add_open, |d| {
            d.child(deferred(
                div().absolute().top(px(46.)).right_0().child(
                    menu_panel(t)
                        .w(px(220.))
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.lib.close_menu();
                            cx.notify();
                        }))
                        .child(add_item("add-files", "folder_plus", t!("本地文件"), t!("视频、图片、音频"), t).on_click(cx.listener(|this, _, _, cx| {
                            this.lib.menu = LibMenu::None;
                            this.lib_pick(false, false, cx);
                        })))
                        .child(add_item("add-folder", "folder_open", t!("整个文件夹"), t!("包括子文件夹里的"), t).on_click(cx.listener(|this, _, _, cx| {
                            this.lib.menu = LibMenu::None;
                            this.lib_pick(true, false, cx);
                        })))
                        .child(add_item("add-link", "link", t!("抖音链接"), t!("粘贴一条或多条分享文本"), t).on_click(cx.listener(|this, _, _, cx| this.open_link_import(cx))))
                        .child(add_item("add-find", "search", t!("关键词搜索"), t!("搜抖音、搜正版素材库"), t).on_click(cx.listener(|this, _, _, cx| this.open_find(false, cx)))),
                ),
            ))
        });

    div()
        .h(px(80.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(24.))
        .px(px(24.))
        .border_b_1()
        .border_color(t.line)
        .child(
            div()
                .w(px(FILTER_W - 24.))
                .flex_none()
                .flex()
                .items_end()
                .gap(px(8.))
                .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).child(t!("素材库")))
                .child(div().pb(px(3.)).text_size(px(13.)).text_color(t.text3).child(t!("{count} 条", count = count))),
        )
        .child(search)
        .child(add)
}

fn add_item(id: &'static str, ic: &'static str, title: &'static str, sub: &'static str, t: &Theme) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .px(px(10.))
        .py(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover_fx(7., t.hover_tint)
        .child(icon(ic, 16., t.text2))
        .child(div().flex().flex_col().child(div().text_size(px(13.)).child(title)).child(hint(sub, t)))
}

fn filter_name(app: &AicutApp, f: &Filter) -> String {
    match f {
        Filter::All => t!("全部").into(),
        Filter::Source(s) => s.label().into(),
        Filter::Folder(id) => app.lib.lib.as_ref().and_then(|l| l.folders.iter().find(|x| &x.id == id)).map(|x| x.name.clone()).unwrap_or_default(),
        Filter::Unanalyzed => t!("未分析").into(),
        Filter::Analyzing => t!("分析中").into(),
        Filter::Unconfirmed => t!("未确认授权").into(),
        Filter::Missing => t!("文件找不到了").into(),
    }
}

// ---------------------------------------------------------------- left column

fn filter_column(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let Some(lib) = app.lib.lib.as_ref() else { return div().w(px(FILTER_W)) };
    let row = |id: SharedString, label: String, n: usize, ic: Option<&'static str>, f: Filter, cx: &mut Context<AicutApp>| {
        let on = app.lib.filter == f;
        div()
            .id(id)
            .h(px(32.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(if on { t.text } else { t.text2 })
            .when(on, |d| d.bg(t.raised).font_weight(FontWeight::MEDIUM))
            .hover_fx(7., t.hover_tint)
            .when_some(ic, |d, ic| d.child(icon(ic, 15., t.text3)))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(div().text_size(px(12.)).text_color(t.text3).child(n.to_string()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.lib.filter = f.clone();
                this.lib.checked.clear();
                this.run_lib_search();
                cx.notify();
            }))
    };
    let section = |title: &'static str| div().pt(px(14.)).pb(px(6.)).px(px(10.)).text_size(px(12.)).text_color(t.text3).child(title);

    let mut col = div().id("lib-filters").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.));
    col = col.child(section(t!("来源"))).child(row("f-all".into(), t!("全部").into(), lib.items.len(), None, Filter::All, cx));
    for s in Source::ALL {
        let f = Filter::Source(s);
        col = col.child(row(SharedString::from(format!("f-{}", s.badge())), s.label().into(), lib.count(&f), None, f, cx));
    }
    col = col.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .pr(px(6.))
            .child(section(t!("我的文件夹")))
            .child(
                div()
                    .id("folder-new")
                    .mt(px(8.))
                    .cursor_pointer().hover_fx(6., t.hover_tint)
                    .child(icon("plus", 15., t.text3))
                    .on_click(cx.listener(|this, _, window, cx| this.lib_new_folder(window, cx))),
            ),
    );
    for f in &lib.folders {
        if app.lib.renaming_folder.as_deref() == Some(f.id.as_str()) {
            col = col.child(input_box(&app.inputs().folder_name, 32., window, cx, t));
            continue;
        }
        let filter = Filter::Folder(f.id.clone());
        let on = app.lib.filter == filter;
        let (rid, did) = (f.id.clone(), f.id.clone());
        let mut r = row(SharedString::from(format!("f-{}", f.id)), f.name.clone(), lib.count(&filter), Some("folder_open"), filter, cx);
        if on {
            r = r.child(
                div()
                    .id(SharedString::from(format!("fr-{}", f.id)))
                    .cursor_pointer().hover_fx(6., t.hover_tint)
                    .child(icon("type", 13., t.text3))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.start_folder_rename(&rid, window, cx)
                    })),
            )
            .child(
                div()
                    .id(SharedString::from(format!("fd-{}", f.id)))
                    .cursor_pointer().hover_fx(6., t.hover_tint)
                    .child(icon("trash", 13., t.text3))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.lib_delete_folder(&did, window, cx)
                    })),
            );
        }
        col = col.child(r);
    }
    if lib.folders.is_empty() {
        col = col.child(div().px(px(10.)).py(px(4.)).child(hint(t!("点 + 新建，把素材分组放"), t)));
    }
    col = col.child(section(t!("状态")));
    for (label, f) in [(t!("未分析"), Filter::Unanalyzed), (t!("分析中"), Filter::Analyzing), (t!("未确认授权"), Filter::Unconfirmed), (t!("文件找不到了"), Filter::Missing)] {
        let n = lib.count(&f);
        if n == 0 && f == Filter::Missing && app.lib.filter != f {
            continue;
        }
        col = col.child(row(SharedString::from(format!("f-st-{label}")), label.into(), n, None, f, cx));
    }

    let bytes = lib.download_bytes();
    let foot = div()
        .flex_none()
        .pt(px(12.))
        .border_t_1()
        .border_color(t.line)
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(px(12.))
                .child(div().text_color(t.text2).child(t!("下载占用")))
                .child(div().text_color(t.text3).child(human_bytes(bytes))),
        )
        .child(
            div()
                .id("lib-open-dir")
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .text_size(px(12.))
                .text_color(t.text3)
                .child(t!("本地文件原地引用，不复制；下载的放在 {dir}", dir = short_dir(&lib.root)))
                .on_click({
                    let root = lib.root.clone();
                    move |_, _, cx| cx.open_with_system(&root)
                }),
        );
    div()
        .w(px(FILTER_W))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .px(px(10.))
        .pb(px(14.))
        .border_r_1()
        .border_color(t.line)
        .child(col)
        .child(foot)
}

pub fn human_bytes(b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else if b > 0. {
        format!("{:.0} KB", (b / 1e3).max(1.))
    } else {
        "0".into()
    }
}

fn short_dir(p: &std::path::Path) -> String {
    let parts: Vec<String> = p.components().rev().take(3).map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    parts.into_iter().rev().collect::<Vec<_>>().join("\\")
}

// ---------------------------------------------------------------- grid

fn grid_toolbar(app: &AicutApp, shown: usize, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let sort_open = app.lib.menu == LibMenu::Sort;
    let mut sort_menu = menu_panel(t).on_mouse_down_out(cx.listener(|this, _, _, cx| {
        this.lib.close_menu();
        cx.notify();
    }));
    for s in Sort::ALL {
        sort_menu = sort_menu.child(menu_item(SharedString::from(format!("sort-{}", s.label())), s.label(), app.lib.sort == s, t).on_click(cx.listener(move |this, _, _, cx| {
            this.lib.sort = s;
            this.lib.menu = LibMenu::None;
            cx.notify();
        })));
    }
    let all_checked = shown > 0 && app.lib.checked.len() >= shown;
    div()
        .h(px(44.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .id("check-all")
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .child(checkbox(all_checked, 16., t))
                .child(div().text_size(px(13.)).text_color(t.text2).child(t!("{name} · {shown} 条", name = filter_name(app, &app.lib.filter), shown = shown)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if all_checked {
                        this.lib.checked.clear();
                    } else {
                        this.lib.checked = this.lib.visible().iter().map(|i| i.id().to_string()).collect();
                    }
                    cx.notify();
                })),
        )
        .child(div().flex_1())
        .child(
            div()
                .relative()
                .child(
                    button("lib-sort", app.lib.sort.label(), None, BtnKind::Secondary, BtnSize::Sm, t)
                        .child(icon("chev_down", 12., t.text3))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.lib.toggle_menu(LibMenu::Sort);
                            cx.notify();
                        })),
                )
                .when(sort_open, |d| d.child(deferred(div().absolute().top(px(32.)).right_0().child(sort_menu)))),
        )
}

fn card(app: &AicutApp, it: &LibItem, w: f32, used: usize, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let id = it.id().to_string();
    let on = app.lib.sel.as_deref() == Some(id.as_str());
    let checked = app.lib.checked.iter().any(|c| *c == id);
    let h = (w * 0.66).round();
    let mut cover = div()
        .relative()
        .w_full()
        .h(px(h))
        .rounded(px(8.))
        .overflow_hidden()
        .border_2()
        .border_color(if on { t.accent } else { gpui::transparent_black().into() })
        .child(poster(it, t))
        .child(crate::ui::corner_mask(6., 0., if on { t.accent } else { t.bg }))
        .child(crate::ui::corner_mask(8., 2., t.bg))
        .child(badge(it.source.badge()).absolute().top(px(6.)).left(px(6.)));
    if it.asset.duration > 0. && it.asset.kind != AssetKind::Image {
        cover = cover.child(badge(fmt_duration(it.asset.duration)).absolute().bottom(px(6.)).right(px(6.)));
    }
    if it.license == License::Unconfirmed {
        cover = cover.child(tag(t!("未确认授权"), gpui::rgb(0xffffff), gpui::rgba(0xb87800e6)).absolute().bottom(px(6.)).left(px(6.)));
    }
    if let AssetStatus::Analyzing(p) = it.asset.status {
        cover = cover.child(div().absolute().bottom_0().left_0().right_0().h(px(3.)).bg(gpui::rgba(0x00000066)).child(div().h_full().w(relative(p)).bg(t.accent)));
    }
    let cid = id.clone();
    let check = div()
        .id(SharedString::from(format!("chk-{id}")))
        .absolute()
        .top(px(6.))
        .right(px(6.))
        .p(px(2.))
        .cursor_pointer().hover_fx(6., t.hover_tint)
        .child(checkbox(checked, 18., t))
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.lib_toggle_check(&cid, cx);
        }));
    let group = SharedString::from(format!("card-{id}"));
    cover = cover.child(if checked || !app.lib.checked.is_empty() { check } else { check.invisible().group_hover(group.clone(), |s| s.visible()) });
    let sid = id.clone();
    div()
        .id(SharedString::from(format!("item-{id}")))
        .group(group)
        .w(px(w))
        .flex()
        .flex_col()
        .gap(px(6.))
        .cursor_pointer().hover_fx(6., t.hover_tint)
        .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
            if e.modifiers().control || e.modifiers().platform {
                this.lib_toggle_check(&sid, cx);
            } else {
                this.lib_select(&sid, cx);
            }
        }))
        .child(cover)
        .child(div().text_size(px(13.)).truncate().child(it.title().to_string()))
        .child(status_text(it, used, t))
}

/// The cards, one row of `cols` per list item: only the rows on screen are built, so a library of
/// thousands of items scrolls as smoothly as a small one.
fn grid(app: &AicutApp, main_w: f32, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let n = app.lib.visible().len();
    let gap = 14.;
    let cols = ((main_w + gap) / (176. + gap)).floor().max(2.) as usize;
    let w = ((main_w - gap * (cols as f32 - 1.)) / cols as f32).floor();
    let body = if n == 0 {
        div().flex_1().pt(px(60.)).flex().justify_center().child(hint(
            match app.lib.filter {
                Filter::Folder(_) => t!("文件夹是空的。勾选素材，在底部点「移到文件夹」"),
                _ => t!("这里没有素材"),
            },
            t,
        ))
    } else {
        div().flex_1().min_h_0().flex().flex_col().child(
            gpui::uniform_list(
                "lib-grid",
                n.div_ceil(cols),
                cx.processor(move |this: &mut AicutApp, rows: std::ops::Range<usize>, _window, cx| {
                    let t = Theme::of(this.mode);
                    let used = usage(this);
                    let app: &AicutApp = this;
                    let vis = app.lib.visible();
                    rows.map(|r| {
                        let mut row = div().w_full().flex().gap(px(gap)).pb(px(gap));
                        for it in vis.iter().skip(r * cols).take(cols) {
                            row = row.child(card(app, it, w, used.get(it.id()).copied().unwrap_or(0), &t, cx));
                        }
                        row
                    })
                    .collect::<Vec<_>>()
                }),
            )
            .flex_1()
            .pb(px(90.)),
        )
    };
    div().flex_1().min_w_0().h_full().flex().flex_col().px(px(20.)).child(grid_toolbar(app, n, t, cx)).child(body)
}

// ---------------------------------------------------------------- empty library

fn empty_state(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let entry = |id: &'static str, ic: &'static str, title: &'static str, sub: &'static str| {
        div()
            .id(id)
            .w(px(196.))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(10.))
            .bg(t.raised)
            .cursor_pointer()
            .hover_fx(7., t.hover_tint)
            .child(icon(ic, 22., t.text2))
            .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(title))
            .child(hint(sub, t))
    };
    let importing = app.lib.importing > 0;
    div().flex_1().flex().items_center().justify_center().p(px(40.)).child(
        div()
            .w(px(920.))
            .py(px(48.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(14.))
            .rounded(px(16.))
            .border_2()
            .border_dashed()
            .border_color(t.raised2)
            .child(icon("upload", 34., t.text3))
            .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(if importing { t!("正在导入…") } else { t!("把视频、图片或整个文件夹拖到这里") }))
            .child(hint(t!("所有项目共用这个素材库。本地文件原地引用，不复制；同一个文件不会重复导入"), t))
            .child(
                div()
                    .mt(px(12.))
                    .flex()
                    .gap(px(14.))
                    .child(entry("empty-files", "folder_plus", t!("本地文件"), t!("选几个视频、图片或音频")).on_click(cx.listener(|this, _, _, cx| this.lib_pick(false, false, cx))))
                    .child(entry("empty-folder", "folder_open", t!("整个文件夹"), t!("包括子文件夹里的")).on_click(cx.listener(|this, _, _, cx| this.lib_pick(true, false, cx))))
                    .child(entry("empty-link", "link", t!("抖音链接"), t!("粘贴分享文本，下载到本机")).on_click(cx.listener(|this, _, _, cx| this.open_link_import(cx))))
                    .child(entry("empty-find", "search", t!("关键词搜索"), t!("搜抖音、搜正版素材库")).on_click(cx.listener(|this, _, _, cx| this.open_find(false, cx)))),
            ),
    )
}

// ---------------------------------------------------------------- preview

/// The detail panel's picture: the live preview while this range plays, else `still`, with a play button and
/// the time.
fn stage_view(app: &AicutApp, id: &str, start: f64, end: f64, still: Option<PathBuf>, h: f32, label: Option<String>, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let playing_here = app.lib.play_range.as_ref().is_some_and(|(i, a, b)| i == id && (*a - start).abs() < 1e-6 && (*b - end).abs() < 1e-6);
    let live = app.lib.playing.is_some() && playing_here;
    let mut stage = div().relative().w_full().h(px(h)).flex_none().rounded(px(10.)).overflow_hidden().bg(t.stage);
    match (&app.lib.play_frame, still) {
        (Some(f), _) if playing_here => stage = stage.child(img(f.clone()).size_full().object_fit(ObjectFit::Contain)),
        (_, Some(p)) => stage = stage.child(img(p).size_full().object_fit(ObjectFit::Contain)),
        _ => stage = stage.flex().items_center().justify_center().child(icon("film", 30., t.text3)),
    }
    if let Some(l) = label {
        stage = stage.child(badge(l).absolute().top(px(8.)).left(px(8.)));
    }
    let pos = if playing_here { app.lib.play_pos } else { start };
    let frac = if end > start { ((pos - start) / (end - start)).clamp(0., 1.) as f32 } else { 0. };
    let (pid, a, b) = (id.to_string(), start, end);
    stage.child(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(34.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .bg(gpui::rgba(0x00000080))
            .child(
                div()
                    .id("lib-play")
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover_fx(7., t.hover_tint)
                    .child(icon(if live { "pause" } else { "play" }, 14., gpui::rgb(0xffffff)))
                    .on_click(cx.listener(move |this, _, _, cx| this.lib_play(&pid, a, b, cx))),
            )
            .child(div().text_size(px(12.)).text_color(gpui::rgb(0xffffff)).child(format!("{} / {}", fmt_secs(pos), fmt_secs(end))))
            .child(div().flex_1().h(px(3.)).rounded(px(2.)).bg(gpui::rgba(0xffffff40)).child(div().h_full().w(relative(frac)).rounded(px(2.)).bg(gpui::rgb(0xffffff)))),
    )
}

// ---------------------------------------------------------------- detail panel

fn info_row(k: &'static str, v: impl Into<SharedString>, t: &Theme) -> Div {
    div()
        .flex()
        .gap(px(12.))
        .text_size(px(12.))
        .child(div().w(px(64.)).flex_none().text_color(t.text3).child(k))
        .child(div().flex_1().min_w_0().text_color(t.text2).child(v.into()))
}

fn seg_row(app: &AicutApp, it: &LibItem, s: &Segment, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let on = app.lib.sel_seg.as_deref() == Some(s.id.as_str());
    let sid = s.id.clone();
    let thumb = match &s.thumb {
        Some(p) => div().w(px(64.)).h(px(40.)).flex_none().rounded(px(5.)).overflow_hidden().child(img(p.clone()).size_full().rounded(px(5.)).object_fit(ObjectFit::Cover)),
        None => div().w(px(64.)).h(px(40.)).flex_none().rounded(px(5.)).bg(t.raised2),
    };
    let title = if s.described() { s.description.clone() } else { crate::core::segments::shown_label(&s.label) };
    let mut tags = div().flex().flex_wrap().gap(px(4.));
    for tg in s.shot.split(' ').filter(|x| !x.is_empty()).chain(s.tags.iter().map(|x| x.as_str())).take(4) {
        tags = tags.child(tag(tg.to_string(), t.text2, t.raised2));
    }
    let _ = it;
    div()
        .id(SharedString::from(format!("seg-{}", s.id)))
        .p(px(6.))
        .flex()
        .gap(px(10.))
        .rounded(px(8.))
        .cursor_pointer()
        .when(on, |d| d.bg(t.raised))
        .hover_fx(7., t.hover_tint)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.lib_stop(cx);
            this.lib.sel_seg = Some(sid.clone());
            cx.notify();
        }))
        .child(thumb)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().text_size(px(12.)).text_color(t.text3).child(format!("{}–{}", fmt_secs(s.start), fmt_secs(s.end))))
                .child(div().text_size(px(13.)).line_clamp(2).child(title))
                .child(tags),
        )
}

fn license_menu(app: &AicutApp, bulk: bool, current: Option<&License>, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let ids: Vec<String> = if bulk { app.lib.checked.clone() } else { app.lib.sel.clone().into_iter().collect() };
    let mut m = menu_panel(t).w(px(200.)).on_mouse_down_out(cx.listener(|this, _, _, cx| {
        this.lib.close_menu();
        cx.notify();
    }));
    for (i, l) in [License::Own, License::MyWork, License::Authorized { note: String::new() }, License::Unconfirmed].into_iter().enumerate() {
        let on = current.is_some_and(|c| std::mem::discriminant(c) == std::mem::discriminant(&l));
        let ids = ids.clone();
        let label = match &l {
            License::Own => t!("自有（我自己拍的）"),
            License::MyWork => t!("我自己的作品（网上的）"),
            License::Authorized { .. } => t!("已获授权"),
            _ => t!("未确认"),
        };
        m = m.child(menu_item(("lic", i), label, on, t).on_click(cx.listener(move |this, _, _, cx| this.lib_set_license(&ids, l.clone(), cx))));
    }
    m.child(div().px(px(10.)).py(px(6.)).child(hint(t!("正版素材库的素材保持「可商用」"), t)))
}

fn detail(app: &AicutApp, it: &LibItem, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let used = usage(app).get(it.id()).copied().unwrap_or(0);
    let seg = app.lib.sel_seg.as_deref().and_then(|s| it.asset.segments.iter().find(|x| x.id == s));
    // preview: the selected segment (or the whole file), its frame until it plays
    let pic = seg.and_then(|s| s.thumb.clone()).or_else(|| it.asset.poster.clone());
    let (a0, b0) = seg.map(|s| (s.start, s.end)).unwrap_or((0., it.asset.duration));
    let label = seg.map(|s| {
        let n = it.asset.segments.iter().position(|x| x.id == s.id).unwrap_or(0) + 1;
        t!("片段 {n} · {a}–{b}", n = n, a = fmt_secs(s.start), b = fmt_secs(s.end))
    });
    let stage = if it.asset.kind == AssetKind::Image {
        let mut s = div().relative().w_full().h(px(190.)).flex_none().rounded(px(10.)).overflow_hidden().bg(t.stage);
        if let Some(p) = pic {
            s = s.child(img(p).size_full().object_fit(ObjectFit::Contain));
        }
        s
    } else {
        stage_view(app, it.id(), a0, b0, pic, 190., label, t, cx)
    };

    let a = &it.asset;
    let mut meta = vec![fmt_duration(a.duration)];
    if a.width > 0 {
        meta.push(format!("{}×{}", a.width, a.height));
    }
    meta.push(it.source.label().into());
    meta.push(t!("{date}导入", date = it.imported.format(t!("%-m月%-d日"))));
    if used > 0 {
        meta.push(t!("{used} 个项目在用", used = used));
    }

    let lic_open = app.lib.menu == (LibMenu::License { bulk: false });
    let license = div()
        .relative()
        .flex()
        .items_center()
        .gap(px(10.))
        .text_size(px(12.))
        .child(div().text_color(t.text3).child(t!("授权")))
        .child(license_tag(&it.license, t))
        .child(div().flex_1())
        .when(!matches!(it.license, License::Commercial { .. }), |d| {
            d.child(div().id("lic-edit").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_color(t.accent).child(t!("修改")).on_click(cx.listener(|this, _, _, cx| {
                this.lib.toggle_menu(LibMenu::License { bulk: false });
                cx.notify();
            })))
        })
        .when(lic_open, |d| d.child(deferred(div().absolute().top(px(24.)).right_0().child(license_menu(app, false, Some(&it.license), t, cx)))));

    let mut body = div().flex().flex_col().gap(px(10.));
    body = body.child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(it.title().to_string())).child(hint(meta.join(" · "), t)).child(license);
    if !it.origin.author.is_empty() {
        body = body.child(info_row(t!("作者"), format!("@{}", it.origin.author), t));
    }
    if let License::Commercial { name, .. } = &it.license {
        body = body.child(info_row(t!("许可"), name.clone(), t));
    }
    if it.missing {
        let rid = it.id().to_string();
        body = body.child(
            div()
                .p(px(10.))
                .rounded(px(8.))
                .bg(t.amber_soft)
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .child(icon("alert", 14., t.amber))
                .child(div().flex_1().text_color(t.text2).child(t!("文件找不到了：{path}", path = a.path.display())))
                .child(div().id("relocate").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_color(t.accent).child(t!("重新定位")).on_click(cx.listener(move |this, _, _, cx| this.lib_relocate(&rid, cx)))),
        );
    } else if let AssetStatus::Error(e) = &a.status {
        let rid = it.id().to_string();
        body = body.child(
            div()
                .p(px(10.))
                .rounded(px(8.))
                .bg(t.amber_soft)
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .child(icon("alert", 14., t.amber))
                .child(div().flex_1().text_color(t.text2).child(e.clone()))
                .child(div().id("reread").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_color(t.accent).child(t!("重新读取")).on_click(cx.listener(move |this, _, _, cx| this.lib_retry(&rid, cx)))),
        );
    }
    if it.asset.kind != AssetKind::Audio && it.asset.is_ready() && !it.analyzed() {
        let aid = it.id().to_string();
        let mut bx = div().p(px(12.)).rounded(px(8.)).bg(t.raised).flex().flex_col().gap(px(8.)).child(
            div().flex().items_center().gap(px(6.)).text_size(px(12.)).child(icon("sparkles", 13., t.text2)).child(t!("AI 分析")).child(div().flex_1()).child(hint(
                match &it.ai {
                    AiState::Queued => t!("排队中").to_string(),
                    AiState::Running(p) => t!("分析中 {p}%", p = (p * 100.) as u32),
                    AiState::Failed(_) => t!("没有成功").into(),
                    _ => t!("未分析").into(),
                },
                t,
            )),
        );
        match &it.ai {
            AiState::Queued | AiState::Running(_) => {
                let p = if let AiState::Running(p) = it.ai { p } else { 0. };
                bx = bx.child(div().h(px(3.)).rounded(px(2.)).bg(t.raised2).child(div().h_full().w(relative(p.max(0.02))).rounded(px(2.)).bg(t.accent)));
            }
            st => {
                if let AiState::Failed(e) = st {
                    bx = bx.child(div().text_size(px(12.)).text_color(t.amber).child(e.clone()));
                } else {
                    bx = bx.child(div().text_size(px(12.)).text_color(t.text3).child(t!("分析后能按画面搜到，还会写出每段在拍什么、说了什么")));
                }
                bx = bx.child(
                    button("detail-ai", app.analyze_label(&[aid.clone()]), Some("sparkles"), BtnKind::Outline, BtnSize::Sm, t)
                        .on_click(cx.listener(move |this, _, _, cx| this.ask_analyze(vec![aid.clone()], cx))),
                );
            }
        }
        body = body.child(bx);
    }
    if !it.summary.is_empty() {
        body = body.child(
            div()
                .p(px(12.))
                .rounded(px(8.))
                .bg(t.raised)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).child(icon("sparkles", 13., t.text2)).child(t!("AI 分析")).child(div().flex_1()).child(hint(
                    if it.ai_credits > 0 { t!("已分析 · 用了 {n} 积分", n = it.ai_credits) } else { t!("已分析").into() },
                    t,
                )))
                .child(div().text_size(px(12.)).text_color(t.text2).child(it.summary.clone())),
        );
    }

    // tabs
    let tabs = [t!("片段 {n}", n = a.segments.len()), t!("口播 {n}", n = it.transcript.len()), t!("信息").into()];
    let mut tabbar = div().flex().gap(px(18.)).border_b_1().border_color(t.line);
    for (i, label) in tabs.into_iter().enumerate() {
        let on = app.lib.tab == i;
        tabbar = tabbar.child(
            div()
                .id(("lib-tab", i))
                .pb(px(8.))
                .text_size(px(13.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .border_b_2()
                .border_color(if on { t.accent } else { gpui::transparent_black().into() })
                .text_color(if on { t.text } else { t.text3 })
                .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.lib.tab = i;
                    cx.notify();
                })),
        );
    }
    let mut list = div().id("lib-detail-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(2.)).pt(px(6.));
    match app.lib.tab {
        0 => {
            for s in &a.segments {
                list = list.child(seg_row(app, it, s, t, cx));
            }
            if a.segments.is_empty() {
                list = list.child(hint(if a.is_ready() { t!("没有切出片段") } else { t!("读完文件后按镜头切片段") }, t));
            }
        }
        1 => {
            for l in &it.transcript {
                list = list.child(
                    div()
                        .py(px(6.))
                        .flex()
                        .gap(px(10.))
                        .text_size(px(12.))
                        .child(div().w(px(56.)).flex_none().text_color(t.text3).child(fmt_secs(l.start)))
                        .child(div().flex_1().text_color(t.text2).child(l.text.clone())),
                );
            }
            if it.transcript.is_empty() {
                list = list.child(hint(if it.analyzed() { t!("这条素材里没有人说话") } else { t!("AI 分析后会写出说了什么，带时间") }, t));
            }
        }
        _ => {
            list = list
                .gap(px(8.))
                .child(info_row(t!("文件"), a.path.display().to_string(), t))
                .child(info_row(t!("大小"), human_bytes(a.size_bytes), t))
                .child(info_row(t!("帧率"), if a.fps > 0. { format!("{:.2} fps", a.fps) } else { "—".into() }, t))
                .child(info_row(t!("声音"), if a.has_audio { t!("有") } else { t!("没有") }, t));
            if !it.origin.link.is_empty() {
                list = list.child(info_row(t!("原链接"), it.origin.link.clone(), t));
            }
        }
    }

    let (pid, rid, did) = (it.id().to_string(), a.path.clone(), it.id().to_string());
    let link = it.origin.link.clone();
    let add_open = app.lib.menu == (LibMenu::AddToProject { bulk: false });
    let foot = div()
        .flex_none()
        .pt(px(12.))
        .flex()
        .gap(px(8.))
        .child(
            div()
                .relative()
                .flex_1()
                .child(
                    button("lib-add-proj", t!("加入项目"), Some("plus"), BtnKind::Primary, BtnSize::Md, t)
                        .w_full()
                        .h(px(38.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.lib.toggle_menu(LibMenu::AddToProject { bulk: false });
                            cx.notify();
                        })),
                )
                .when(add_open, |d| d.child(deferred(div().absolute().bottom(px(44.)).left_0().child(project_menu(app, ProjAction::Add(vec![pid.clone()]), t, cx))))),
        )
        .child(
            button("lib-reveal", "", Some("folder_open"), BtnKind::Secondary, BtnSize::Md, t)
                .h(px(38.))
                .on_click(move |_, _, cx| cx.reveal_path(&rid)),
        )
        .when(!link.is_empty(), |d| d.child(button("lib-link", "", Some("external"), BtnKind::Secondary, BtnSize::Md, t).h(px(38.)).on_click(move |_, _, cx| cx.open_url(&link))))
        .child(
            button("lib-del", "", Some("trash"), BtnKind::Secondary, BtnSize::Md, t)
                .h(px(38.))
                .on_click(cx.listener(move |this, _, window, cx| this.lib_delete(vec![did.clone()], window, cx))),
        );

    div()
        .w(px(DETAIL_W))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(16.))
        .border_l_1()
        .border_color(t.line)
        .child(stage)
        .child(body)
        .child(tabbar)
        .child(list)
        .child(foot)
}

/// What picking a project in the menu does.
#[derive(Clone)]
pub enum ProjAction {
    /// 加入项目: these library items.
    Add(Vec<String>),
    /// 提取到项目: these search results.
    Extract(Vec<Hit>),
}

pub fn run_proj_action(this: &mut AicutApp, a: &ProjAction, project: Option<String>, new: bool, cx: &mut Context<AicutApp>) {
    this.lib.menu = LibMenu::None;
    if new {
        // asks for a name and a place first; the dialog runs this again with the new project
        this.ask_new_project(crate::project_ops::AfterCreate::Lib(a.clone()), cx);
        return;
    }
    match (a, project) {
        (ProjAction::Add(ids), None) => {
            let pid = this.project.as_ref().map(|p| p.id.clone()).unwrap_or_default();
            this.add_to_other_project(&pid, ids, cx)
        }
        (ProjAction::Add(ids), Some(pid)) => this.add_to_other_project(&pid, ids, cx),
        (ProjAction::Extract(h), pid) => this.extract_hits(h.clone(), pid, cx),
    }
}

/// The open project, a new project, or one of the recent ones.
fn project_menu(app: &AicutApp, action: ProjAction, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut m = menu_panel(t).w(px(240.)).max_h(px(320.)).on_mouse_down_out(cx.listener(|this, _, _, cx| {
        this.lib.close_menu();
        cx.notify();
    }));
    let a = action.clone();
    m = m.child(menu_item("proj-new", t!("新建项目"), false, t).on_click(cx.listener(move |this, _, _, cx| run_proj_action(this, &a, None, true, cx))));
    if let Some(p) = &app.project {
        let a = action.clone();
        m = m.child(menu_item("proj-open", t!("当前项目：{name}", name = p.name), false, t).on_click(cx.listener(move |this, _, _, cx| run_proj_action(this, &a, None, false, cx))));
    }
    let mut list = div().id("proj-list").max_h(px(240.)).overflow_y_scroll().flex().flex_col();
    for s in app.projects.iter().filter(|s| !s.missing && app.project.as_ref().is_none_or(|p| p.id != s.id)).take(20) {
        let (pid, a) = (s.id.clone(), action.clone());
        list = list.child(menu_item(SharedString::from(format!("proj-{}", s.id)), s.name.clone(), false, t).on_click(cx.listener(move |this, _, _, cx| run_proj_action(this, &a, Some(pid.clone()), false, cx))));
    }
    m.child(list)
}

// ---------------------------------------------------------------- bulk bar

fn bulk_bar(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let n = app.lib.checked.len();
    let ids = app.lib.checked.clone();
    let menu_at = |open: bool, menu: Div| -> Div { div().relative().when(open, |d| d.child(deferred(div().absolute().bottom(px(44.)).left_0().child(menu)))) };
    let lic = menu_at(app.lib.menu == (LibMenu::License { bulk: true }), license_menu(app, true, None, t, cx)).child(
        button("bulk-lic", t!("设置授权"), None, BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| {
            this.lib.toggle_menu(LibMenu::License { bulk: true });
            cx.notify();
        })),
    );
    let mut folders = menu_panel(t).on_mouse_down_out(cx.listener(|this, _, _, cx| {
        this.lib.close_menu();
        cx.notify();
    }));
    if let Some(lib) = &app.lib.lib {
        for f in &lib.folders {
            let (fid, ids) = (f.id.clone(), ids.clone());
            folders = folders.child(menu_item(SharedString::from(format!("mv-{}", f.id)), f.name.clone(), false, t).on_click(cx.listener(move |this, _, _, cx| this.lib_move_to_folder(&ids, &fid, cx))));
        }
        if lib.folders.is_empty() {
            folders = folders.child(div().p(px(10.)).child(hint(t!("还没有文件夹，先在左边点 + 新建"), t)));
        }
    }
    let mv = menu_at(app.lib.menu == LibMenu::MoveTo, folders).child(button("bulk-mv", t!("移到文件夹"), None, BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| {
        this.lib.toggle_menu(LibMenu::MoveTo);
        cx.notify();
    })));
    let in_folder = match &app.lib.filter {
        Filter::Folder(f) => Some(f.clone()),
        _ => None,
    };
    let add = menu_at(app.lib.menu == (LibMenu::AddToProject { bulk: true }), project_menu(app, ProjAction::Add(ids.clone()), t, cx)).child(
        button("bulk-add", t!("加入项目（{n}）", n = n), Some("plus"), BtnKind::Primary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| {
            this.lib.toggle_menu(LibMenu::AddToProject { bulk: true });
            cx.notify();
        })),
    );
    let del_ids = ids.clone();
    let rm_ids = ids.clone();
    let can_ai = app.analyzable(&ids);
    let ai_label = app.analyze_label(&can_ai);
    div()
        .absolute()
        .bottom(px(16.))
        .left(px(20.))
        .right(px(20.))
        .h(px(56.))
        .px(px(16.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(12.))
        .bg(t.pop_bg)
        .border_1()
        .border_color(t.pop_line)
        .shadow_lg()
        .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(t!("已选 {n} 条", n = n)))
        .child(div().id("bulk-clear").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_size(px(12.)).text_color(t.text3).child(t!("取消选择")).on_click(cx.listener(|this, _, _, cx| {
            this.lib.checked.clear();
            cx.notify();
        })))
        .child(div().flex_1())
        .when_some(in_folder, |d, f| {
            d.child(button("bulk-out", t!("移出文件夹"), None, BtnKind::Ghost, BtnSize::Md, t).on_click(cx.listener(move |this, _, _, cx| this.lib_remove_from_folder(&rm_ids, &f, cx))))
        })
        .child(button("bulk-del", t!("删除"), None, BtnKind::Ghost, BtnSize::Md, t).on_click(cx.listener(move |this, _, window, cx| this.lib_delete(del_ids.clone(), window, cx))))
        .when(!can_ai.is_empty(), |d| {
            d.child(button("bulk-ai", ai_label, Some("sparkles"), BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(move |this, _, _, cx| this.ask_analyze(can_ai.clone(), cx))))
        })
        .child(lic)
        .child(mv)
        .child(add)
}

// ---------------------------------------------------------------- search results

fn hit_frames(it: &LibItem, h: &Hit) -> Vec<PathBuf> {
    let a = &it.asset;
    let n = a.filmstrip.len();
    let mut v: Vec<PathBuf> = Vec::new();
    if n > 0 && a.duration > 0. {
        for (i, f) in a.filmstrip.iter().enumerate() {
            let at = a.duration * (i as f64 + 0.5) / n as f64;
            if at >= h.start - 0.5 && at <= h.end + 0.5 {
                v.push(f.clone());
            }
        }
    }
    if let Some(th) = a.segments.iter().find(|s| s.id == h.seg).and_then(|s| s.thumb.clone()) {
        if v.is_empty() {
            v.push(th);
        }
    }
    while !v.is_empty() && v.len() < 3 {
        v.push(v[v.len() - 1].clone());
    }
    if v.len() > 3 {
        let k = v.len();
        v = vec![v[0].clone(), v[k / 2].clone(), v[k - 1].clone()];
    }
    v
}

fn results(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let st = &app.lib;
    let mut chips = div().flex().items_center().gap(px(8.)).text_size(px(12.));
    let conds = st.q.chips();
    if !conds.is_empty() {
        chips = chips.child(div().text_color(t.text3).child(t!("识别到")));
        for c in conds {
            chips = chips.child(tag(c, t.accent, t.accent_soft));
        }
    }
    let unanalyzed_ids: Vec<String> = app.analyzable(&app.lib_unanalyzed_in_scope().iter().map(|i| i.id().to_string()).collect::<Vec<_>>());
    let unanalyzed = unanalyzed_ids.len();
    let mut top = div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(10.))
        .pt(px(12.))
        .pb(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(13.))
                .child(div().text_color(t.text2).child(t!("找到 {n} 个片段", n = st.hits.len())))
                .child(hint(t!("· 按画面、口播和标签匹配，最像的在前"), t)),
        )
        .child(chips);
    if unanalyzed > 0 {
        top = top.child(
            div()
                .px(px(12.))
                .py(px(9.))
                .rounded(px(8.))
                .bg(t.raised)
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .text_color(t.text2)
                .child(icon("info", 14., t.text3))
                .child(div().flex_1().child(t!("还有 {n} 条素材没做 AI 分析，分析后才能按画面搜到", n = unanalyzed)))
                .child(button("hits-ai", app.analyze_label(&unanalyzed_ids), Some("sparkles"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(move |this, _, _, cx| this.ask_analyze(unanalyzed_ids.clone(), cx)))),
        );
    }
    let mut list = div().id("lib-hits").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(8.)).pb(px(90.));
    for (i, h) in st.hits.iter().enumerate() {
        let Some(it) = st.get(&h.id) else { continue };
        let on = st.sel_hit == Some(i);
        let checked = st.hit_checked.iter().any(|(a, b)| *a == h.id && *b == h.seg);
        let mut frames = div().flex().gap(px(2.)).rounded(px(6.)).overflow_hidden().flex_none();
        let pics = hit_frames(it, h);
        let last = pics.len().saturating_sub(1);
        for (j, f) in pics.into_iter().enumerate() {
            // the strip's rounded ends (GPUI clips to rectangles)
            let pic = img(f).size_full().object_fit(ObjectFit::Cover);
            let pic = if j == 0 { pic.rounded_l(px(6.)) } else { pic };
            frames = frames.child(div().w(px(52.)).h(px(44.)).child(if j == last { pic.rounded_r(px(6.)) } else { pic }));
        }
        let mut why = div().flex().flex_wrap().gap(px(6.));
        for (k, v) in h.reasons.iter().take(3) {
            why = why.child(
                div()
                    .h(px(22.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(4.))
                    .bg(t.raised2)
                    .text_size(px(12.))
                    .child(div().text_color(t.text3).child(crate::core::search::reason_label(k).to_string()))
                    .child(div().text_color(t.text).child(v.clone())),
            );
        }
        let mut src = vec![it.source.label().to_string()];
        if !it.origin.author.is_empty() {
            src.push(format!("@{}", it.origin.author));
        }
        list = list.child(
            div()
                .id(("hit", i))
                .p(px(10.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(10.))
                .border_1()
                .border_color(if on { t.accent } else { t.line })
                .when(on, |d| d.bg(t.accent_soft))
                .cursor_pointer()
                .hover_fx(7., t.hover_tint)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.lib.sel_hit != Some(i) {
                        this.lib_stop(cx);
                    }
                    this.lib.sel_hit = Some(i);
                    cx.notify();
                }))
                .child(div().id(("hit-chk", i)).p(px(4.)).child(checkbox(checked, 18., t)).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.lib_toggle_hit(i, cx);
                })))
                .child(frames)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).truncate().child(it.title().to_string()))
                                .child(hint(src.join(" · "), t)),
                        )
                        .child(why),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .child(div().text_color(t.text2).child(format!("{}–{}", fmt_secs(h.start), fmt_secs(h.end))))
                        .child(div().flex().items_center().gap(px(6.)).child(div().text_color(t.text3).child(t!("{d} 秒", d = format!("{:.1}", h.duration())))).child(license_tag(&it.license, t))),
                ),
        );
    }
    if st.hits.is_empty() {
        list = list.child(div().pt(px(50.)).flex().flex_col().items_center().gap(px(6.)).child(div().text_size(px(14.)).child(t!("没找到合适的片段"))).child(hint(
            if unanalyzed > 0 { t!("换个说法；或者先对素材做 AI 分析，分析后才能按画面找到") } else { t!("换个说法试试，比如少写几个条件") },
            t,
        )));
    }
    let picked = app.picked_hits(false);
    let mut col = div().flex_1().min_w_0().h_full().relative().flex().flex_col().px(px(20.)).child(top).child(list);
    if !picked.is_empty() {
        let secs: f64 = picked.iter().map(|h| h.duration()).sum();
        let (p1, p2) = (picked.clone(), picked.clone());
        let open = app.lib.menu == (LibMenu::Extract { bulk: true });
        col = col.child(
            div()
                .absolute()
                .bottom(px(16.))
                .left(px(20.))
                .right(px(20.))
                .h(px(56.))
                .px(px(16.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(12.))
                .bg(t.pop_bg)
                .border_1()
                .border_color(t.pop_line)
                .shadow_lg()
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(t!("已选 {n} 段", n = picked.len())))
                .child(hint(t!("共 {secs} 秒", secs = format!("{secs:.1}")), t))
                .child(div().id("hits-clear").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_size(px(12.)).text_color(t.text3).child(t!("取消选择")).on_click(cx.listener(|this, _, _, cx| {
                    this.lib.hit_checked.clear();
                    cx.notify();
                })))
                .child(div().flex_1())
                .child(button("hits-export", t!("导出为文件"), Some("download"), BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(move |this, _, _, cx| this.export_hits(p1.clone(), cx))))
                .child(
                    div()
                        .relative()
                        .child(button("hits-extract", t!("提取到项目（{n} 段）", n = p2.len()), Some("plus"), BtnKind::Primary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| {
                            this.lib.toggle_menu(LibMenu::Extract { bulk: true });
                            cx.notify();
                        })))
                        .when(open, |d| d.child(deferred(div().absolute().bottom(px(44.)).right_0().child(project_menu(app, ProjAction::Extract(p2.clone()), t, cx))))),
                ),
        );
    }
    col
}

/// A strip of the file around the result: the AI's segment shaded, the chosen in/out in the theme colour
/// with a handle at each end to drag (0.1 s steps). Letting go plays the new cut.
fn trim_bar(app: &AicutApp, h: &Hit, seg: Option<(f64, f64)>, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let dragging = app.lib.hit_drag;
    let (va, vb) = dragging.map(|d| d.view).unwrap_or_else(|| app.hit_view(h));
    let span = (vb - va).max(0.01);
    let fx = |x: f64| ((x - va) / span).clamp(0., 1.) as f32;
    let handle = |id: &'static str, start: bool, at: f64, cx: &mut Context<AicutApp>| {
        let active = dragging.is_some_and(|d| d.start == start);
        div()
            .id(id)
            .absolute()
            .top(px(4.))
            .left(relative(fx(at)))
            .ml(px(-6.))
            .w(px(12.))
            .h(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .bg(t.accent)
            .when(active, |d| d.shadow_md())
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .child(div().w(px(2.)).h(px(12.)).rounded(px(1.)).bg(gpui::rgba(0xffffffcc)))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.hit_drag_start(start, cx);
            }))
    };
    let mut bar = div()
        .relative()
        .w_full()
        .h(px(36.))
        .child(div().absolute().left_0().right_0().top(px(10.)).h(px(16.)).rounded(px(4.)).bg(t.raised));
    if let Some((s0, s1)) = seg {
        bar = bar.child(div().absolute().top(px(10.)).h(px(16.)).left(relative(fx(s0))).w(relative(fx(s1) - fx(s0))).bg(t.raised2));
    }
    bar = bar
        .child(
            div()
                .absolute()
                .top(px(10.))
                .h(px(16.))
                .left(relative(fx(h.start)))
                .w(relative(fx(h.end) - fx(h.start)))
                .bg(soft(t.accent, 0.35))
                .border_t_2()
                .border_b_2()
                .border_color(t.accent),
        )
        .child(handle("trim-in", true, h.start, cx))
        .child(handle("trim-out", false, h.end, cx));
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(bar)
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(px(11.))
                .text_color(t.text3)
                .child(fmt_secs(va))
                .child(if dragging.is_some() { t!("松手后播放新的起止").to_string() } else { t!("拖两端的把手调整起止，浅色是 AI 切出的片段").to_string() })
                .child(fmt_secs(vb)),
        )
}

fn hit_detail(app: &AicutApp, h: &Hit, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let Some(it) = app.lib.get(&h.id) else { return div() };
    let seg = it.asset.segments.iter().find(|s| s.id == h.seg);
    let pic = seg.and_then(|s| s.thumb.clone()).or_else(|| it.asset.poster.clone());
    let stage = stage_view(app, &h.id, h.start, h.end, pic, 260., Some(t!("只播这一段").into()), t, cx);
    let desc = seg.map(|s| if s.described() { s.description.clone() } else { crate::core::segments::shown_label(&s.label) }).unwrap_or_default();
    let open_id = h.id.clone();
    let seg_id = h.seg.clone();
    let mut src = it.title().to_string();
    if !it.origin.author.is_empty() {
        src = format!("{src} · @{}", it.origin.author);
    }
    let mut lic = div()
        .p(px(12.))
        .rounded(px(8.))
        .bg(t.raised)
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().flex().items_center().gap(px(8.)).text_size(px(12.)).child(div().flex_1().truncate().text_color(t.text2).child(src)).child(license_tag(&it.license, t)));
    if it.license == License::Unconfirmed {
        lic = lic.child(div().text_size(px(12.)).text_color(t.text3).child(t!("可以提取和剪辑。导出前需要确认「是我自己的作品 / 已获授权」，或者换掉这一段。")));
    }
    let nudge = |id: &'static str, label: &'static str, start: bool, d: f64, cx: &mut Context<AicutApp>| {
        div()
            .id(id)
            .h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(px(5.))
            .bg(t.raised)
            .text_size(px(12.))
            .cursor_pointer()
            .hover_fx(7., t.hover_tint)
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.nudge_hit(start, d, cx)))
    };
    let range = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(12.))
                .child(div().text_color(t.text3).child(t!("起止")))
                .child(div().text_color(t.text).child(t!("{a}–{b} · {d} 秒", a = fmt_secs(h.start), b = fmt_secs(h.end), d = format!("{:.1}", h.duration()))))
                .child(div().id("hit-reset").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_color(t.accent).child(t!("恢复 AI 建议")).on_click(cx.listener(|this, _, _, cx| this.reset_hit(cx)))),
        )
        .child(trim_bar(app, h, seg.map(|s| (s.start, s.end)), t, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(hint(t!("起点"), t))
                .child(nudge("in-m", t!("−0.5 秒"), true, -0.5, cx))
                .child(nudge("in-p", t!("+0.5 秒"), true, 0.5, cx))
                .child(div().flex_1())
                .child(hint(t!("终点"), t))
                .child(nudge("out-m", t!("−0.5 秒"), false, -0.5, cx))
                .child(nudge("out-p", t!("+0.5 秒"), false, 0.5, cx)),
        );
    let one = h.clone();
    let extract_open = app.lib.menu == (LibMenu::Extract { bulk: false });
    div()
        .w(px(DETAIL_W))
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(16.))
        .border_l_1()
        .border_color(t.line)
        .child(stage)
        .child(range)
        .child(div().text_size(px(13.)).child(desc))
        .child(div().text_size(px(12.)).text_color(t.text3).child(t!("为什么匹配")))
        .child(div().text_size(px(13.)).text_color(t.text2).child(h.why(&app.lib.q)))
        .child(lic)
        .child(div().flex_1())
        .child(
            div().flex().gap(px(8.)).child(
                button("hit-open", t!("打开整条素材"), None, BtnKind::Secondary, BtnSize::Md, t).flex_1().h(px(38.)).on_click(cx.listener(move |this, _, _, cx| {
                    this.lib.sel = Some(open_id.clone());
                    this.lib.sel_seg = Some(seg_id.clone());
                    this.lib.tab = 0;
                    this.lib_clear_search(cx);
                })),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .child(button("hit-extract", t!("只提取这一段"), Some("plus"), BtnKind::Secondary, BtnSize::Md, t).w_full().h(px(38.)).on_click(cx.listener(|this, _, _, cx| {
                        this.lib.toggle_menu(LibMenu::Extract { bulk: false });
                        cx.notify();
                    })))
                    .when(extract_open, |d| d.child(deferred(div().absolute().bottom(px(44.)).right_0().child(project_menu(app, ProjAction::Extract(vec![one.clone()]), t, cx))))),
            ),
        )
}

// ---------------------------------------------------------------- page

pub fn render(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let Some(_) = app.lib.lib.as_ref() else {
        return div().flex_1().flex().items_center().justify_center().child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .child(icon("alert", 28., t.amber))
                .child(div().text_size(px(15.)).child(t!("素材库打不开")))
                .child(hint(app.lib.error.clone().unwrap_or_default(), t)),
        );
    };
    let empty = app.lib.items().is_empty();
    let searching = app.lib.searching();
    // prices on the AI 分析 buttons (refreshed at most every 5 minutes)
    if app.online.pricing.is_none() && app.online.pricing_at.is_none() && app.ai().is_remote() {
        cx.defer_in(window, |this, _, cx| this.ensure_pricing(cx));
    }
    let vw = f32::from(window.viewport_size().width);
    let sel_item = app.lib.sel.as_deref().and_then(|id| app.lib.get(id));
    let sel_hit = app.lib.sel_hit.and_then(|i| app.lib.hits.get(i));
    let has_detail = if searching { sel_hit.is_some() } else { sel_item.is_some() };
    let main_w = vw - crate::screens::home::sidebar_width(app) - FILTER_W - 40. - if has_detail { DETAIL_W } else { 0. };

    let mut row = div().flex_1().min_h_0().flex().relative();
    if empty {
        row = row.child(empty_state(app, t, cx));
    } else {
        row = row.child(filter_column(app, window, t, cx));
        if searching {
            row = row.child(results(app, t, cx));
            if let Some(h) = sel_hit {
                row = row.child(hit_detail(app, h, t, cx));
            }
        } else {
            row = row.child(grid(app, main_w, t, cx));
            if let Some(it) = sel_item {
                row = row.child(detail(app, it, t, cx));
            }
        }
    }
    let mut page = div().flex_1().min_w_0().h_full().flex().flex_col().child(header(app, window, t, cx)).child(row);
    if app.lib.hit_drag.is_some() {
        page = page
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, window, cx| {
                let w = f32::from(window.viewport_size().width);
                this.hit_drag_move(f32::from(e.position.x), w, cx);
            }))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.hit_drag_end(cx)))
            .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.hit_drag_end(cx)));
    }
    if !searching && !app.lib.checked.is_empty() {
        page = page.relative().child(div().absolute().left(px(FILTER_W)).right(px(if has_detail { DETAIL_W } else { 0. })).bottom_0().h(px(90.)).child(bulk_bar(app, t, cx)));
    }
    page
}
