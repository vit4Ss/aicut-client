//! 首页 shell: left navigation + main area (首页 content now; other tabs follow in later versions).

use gpui::{div, img, prelude::*, px, Context, CursorStyle, Div, ExternalPaths, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Rgba, SharedString, Window};

use crate::core::model::{fmt_duration, friendly_time, ProjectSummary};

use crate::app::{AicutApp, HomeTab, Overlay, Page, SettingsCat};
use crate::theme::Theme;
use crate::ui::HoverFx as _;
use crate::ui::{badge, button, hint, icon, BtnKind, BtnSize};


fn greeting() -> &'static str {
    use chrono::Timelike;
    match chrono::Local::now().hour() {
        0..=4 => t!("夜深了"),
        5..=10 => t!("早上好"),
        11..=12 => t!("中午好"),
        13..=17 => t!("下午好"),
        _ => t!("晚上好"),
    }
}

/// The account's first character (a person icon when there is no account yet).
pub fn avatar(app: &AicutApp, size: f32) -> Div {
    let d = div()
        .size(px(size))
        .flex_none()
        .rounded_full()
        .bg(gpui::rgb(0x2b2622))
        .text_color(gpui::rgb(0xf3e9df))
        .text_size(px(size * 0.42))
        .font_weight(FontWeight::EXTRA_BOLD)
        .flex()
        .items_center()
        .justify_center();
    match app.online.account.as_ref().and_then(|a| a.name.trim().chars().next()) {
        Some(c) => d.child(c.to_uppercase().to_string()),
        None => d.child(icon("user", size * 0.45, gpui::rgb(0xf3e9df))),
    }
}

/// A side bar entry. `fold` 0…1: how far the bar is folded to icons (the label fades and is clipped away).
fn nav_item(
    id: &'static str,
    icon_name: &'static str,
    label: &'static str,
    on: bool,
    fold: f32,
    t: &Theme,
) -> gpui::Stateful<Div> {
    let (bg, fg) = if on { (Some(t.raised), t.text) } else { (None, t.text2) };
    let mut d = div()
        .id(id)
        .h(px(40.))
        .pl(px(12. + 2. * fold))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(8.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(14.))
        .text_color(fg)
        .cursor_pointer()
        .when(fold > 0.5, |d| d.tooltip(crate::ui::tip(label)))
        .hover_anim(move |d, p| {
            // highlight fades in, the icon grows a little and the text brightens
            let c = crate::ui::mix(fg, t.text, p);
            d.hover_overlay(7., t.hover_tint, p)
                .text_color(c)
                .child(icon(icon_name, 17., c).with_transformation(gpui::Transformation::scale(gpui::size(1. + 0.15 * p, 1. + 0.15 * p))))
                .child(div().pl(px(2. * p)).opacity(1. - fold).child(label))
        });
    if let Some(bg) = bg {
        d = d.bg(bg).font_weight(FontWeight::MEDIUM);
    }
    d
}

/// Width of the 首页 side bar, open and folded to icons.
const SIDEBAR_W: f32 = 232.;
const SIDEBAR_FOLDED: f32 = 66.;
/// Dragging the side bar's edge: the narrowest and widest it opens to; let go narrower than `FOLD_AT` and it
/// folds to icons.
const SIDEBAR_MIN: f32 = 184.;
const SIDEBAR_MAX: f32 = 360.;
const FOLD_AT: f32 = 125.;

/// The side bar's width when open: as dragged by its edge, or the default.
fn open_width(app: &AicutApp) -> f32 {
    app.settings.ui.sidebar_w.map_or(SIDEBAR_W, |w| w.clamp(SIDEBAR_MIN, SIDEBAR_MAX))
}

/// The side bar's width now (folded or open), for pages that lay out the rest of the window.
pub fn sidebar_width(app: &AicutApp) -> f32 {
    if app.settings.ui.sidebar_folded {
        SIDEBAR_FOLDED
    } else {
        open_width(app)
    }
}

fn drag_sidebar(app: &mut AicutApp, x: f32, cx: &mut Context<AicutApp>) {
    let Some((start, origin)) = app.sidebar_drag else { return };
    let raw = start + x - origin;
    let ui = &mut app.settings.ui;
    ui.sidebar_folded = raw < FOLD_AT;
    if !ui.sidebar_folded {
        ui.sidebar_w = Some(raw.clamp(SIDEBAR_MIN, SIDEBAR_MAX));
    }
    cx.notify();
}

fn end_sidebar_drag(app: &mut AicutApp, cx: &mut Context<AicutApp>) {
    if app.sidebar_drag.take().is_some() {
        log::info!("sidebar: width {:.0} folded {}", open_width(app), app.settings.ui.sidebar_folded);
        app.persist_settings();
        cx.notify();
    }
}

fn sidebar(app: &AicutApp, tab: HomeTab, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let (fold, moving) = crate::ui::transition(&gpui::ElementId::Name("sidebar-fold".into()), app.settings.ui.sidebar_folded);
    let open = open_width(app);
    let width = open + (SIDEBAR_FOLDED - open) * fold;
    let account = div()
        .id("account")
        .flex()
        .items_center()
        .gap(px(10.))
        .p(px(7. - 2. * fold))
        .mb(px(4.))
        .rounded(px(10.))
        .overflow_hidden()
        .whitespace_nowrap()
        .cursor_pointer()
        .when(app.overlay == Overlay::AvatarMenu, |d| d.bg(t.raised))
        .when(fold > 0.5 && app.overlay != Overlay::AvatarMenu, |d| d.tooltip(crate::ui::tip(account_name(app))))
        .hover_fx(7., t.hover_tint)
        .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::AvatarMenu, cx)))
        .child(avatar(app, 36.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .opacity(1. - fold)
                .child(div().font_weight(FontWeight::MEDIUM).whitespace_nowrap().text_ellipsis().child(account_name(app)))
                .child(hint(account_line(app), t).whitespace_nowrap().text_ellipsis()),
        )
        .child(div().opacity(1. - fold).child(icon("chev_up", 14., t.text3)));

    // 参考片库, 品牌资料 and 帮助与反馈 come back when they are built (no placeholder pages).
    let items = [("nav-home", "grid", HomeTab::Home), ("nav-projects", "folder_open", HomeTab::Projects), ("nav-library", "film", HomeTab::Library)];
    let mut nav = div().flex().flex_col().gap(px(4.));
    for (id, ic, target) in items {
        nav = nav.child(
            nav_item(id, ic, target.title(), tab == target, fold, t)
                .on_click(cx.listener(move |this, _, _, cx| this.go(Page::Home(target), cx))),
        );
    }
    let folded = app.settings.ui.sidebar_folded;
    let toggle = div()
        .id("sidebar-toggle")
        .size(px(32.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .cursor_pointer()
        .tooltip(crate::ui::tip(if folded { t!("展开侧边栏") } else { t!("收起侧边栏") }))
        .hover_anim(|d, p| {
            d.hover_overlay(8., t.hover_tint, p)
                .child(icon("sidebar", 17., crate::ui::mix(t.text3, t.text, p)).with_transformation(gpui::Transformation::scale(gpui::size(1. + 0.12 * p, 1. + 0.12 * p))))
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.settings.ui.sidebar_folded = !this.settings.ui.sidebar_folded;
            this.persist_settings();
            cx.notify();
        }));
    let bar = div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(t.panel)
        .border_r_1()
        .border_color(t.line)
        .px(px(12. - 2. * fold))
        .py(px(12.))
        .when(moving, |d| d.relative().child(crate::ui::ticker()))
        // the fold button sits at the top: right-aligned when open, in the middle when folded
        .child(div().h(px(36.)).mb(px(8.)).flex().items_center().justify_end().pr(px(4. + 3. * fold)).child(toggle))
        .child(nav)
        .child(div().flex_1())
        .child(account)
        .child(
            nav_item("nav-settings", "cpu", t!("设置"), matches!(app.overlay, Overlay::Settings(_)), fold, t)
                .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::General), cx))),
        );
    // the line on its right: drag it to make the bar wider or narrower (far enough left, it folds to icons);
    // a double-click puts it back to the default width
    let dragging = app.sidebar_drag.is_some();
    let (accent, idle) = (t.accent, t.line);
    let edge = div()
        .id("sidebar-edge")
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(-3.))
        .w(px(7.))
        .flex()
        .justify_center()
        .cursor(CursorStyle::ResizeLeftRight)
        .tooltip(crate::ui::tip(t!("拖动调整宽度，双击恢复默认")))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                if e.click_count >= 2 {
                    this.sidebar_drag = None;
                    this.settings.ui.sidebar_w = None;
                    this.settings.ui.sidebar_folded = false;
                    log::info!("sidebar: width reset");
                    this.persist_settings();
                } else {
                    this.sidebar_drag = Some((width, f32::from(e.position.x)));
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .hover_anim(move |d, p| {
            let p = if dragging { 1. } else { p };
            d.when(p > 0.01, |d| d.child(div().w(px(1. + 2. * p)).h_full().bg(crate::ui::mix(idle, accent, p))))
        });
    div().relative().w(px(width)).h_full().flex_none().child(bar).child(edge)
}

/// Name shown for the account: the backend's, or a note that there is none.
fn account_name(app: &AicutApp) -> String {
    match (&app.online.account, app.ai().is_remote()) {
        (Some(a), _) => a.name.clone(),
        (None, true) => t!("AICut 后端").into(),
        (None, false) => t!("未连接后端").into(),
    }
}

fn account_line(app: &AicutApp) -> String {
    match (&app.online.account, app.ai().is_remote()) {
        (Some(a), _) if a.plan.is_empty() => t!("积分 {n}", n = a.credits),
        (Some(a), _) => t!("{plan} · 积分 {n}", plan = a.plan, n = a.credits),
        (None, true) => t!("正在读取账户…").into(),
        (None, false) => t!("连接后端以启用 AI 功能").into(),
    }
}

fn start_card(
    id: &'static str,
    icon_name: &'static str,
    title: &'static str,
    sub: &'static str,
    primary: bool,
    t: &Theme,
) -> gpui::Stateful<Div> {
    let (bg, bg_hover, fg, sub_c, tile): (Rgba, Rgba, Rgba, Rgba, Rgba) = if primary {
        (t.accent, crate::ui::mix(t.accent, gpui::rgb(0xffffff), 0.10), gpui::rgb(0xffffff), gpui::rgba(0xffffffd1), gpui::rgba(0xffffff2e))
    } else {
        (t.panel, t.raised, t.text, t.text2, t.raised)
    };
    let ring = if primary { gpui::rgba(0xffffff59) } else { Rgba { a: 0.55, ..t.accent } };
    div()
        .id(id)
        .flex_1()
        // narrow windows: the subtitle wraps instead of pushing the second card out of the window
        .min_w_0()
        .h(px(148.))
        .rounded(px(14.))
        .p(px(24.))
        .flex()
        .items_center()
        .gap(px(20.))
        .cursor_pointer()
        .hover_anim(move |d, p| {
            d.bg(crate::ui::mix(bg, bg_hover, p))
                .lift_by(14., ring, p)
                .child(
                    div()
                        .size(px(56.))
                        .flex_none()
                        .rounded(px(14.))
                        .bg(tile)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(icon_name, 26., fg).with_transformation(gpui::Transformation::scale(gpui::size(1. + 0.14 * p, 1. + 0.14 * p)))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(title))
                        .child(div().text_size(px(13.)).text_color(sub_c).child(sub)),
                )
                // an arrow slides in from the left as the pointer arrives
                .child(div().flex_none().w(px(22.)).pl(px(8. * (1. - p))).opacity(p).child(icon("chev_right", 20., fg)))
        })
}

/// One project card.
pub fn project_card(app: &AicutApp, s: &ProjectSummary, width: Option<f32>, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let id = s.id.clone();
    let key = gpui::ElementId::Name(format!("proj-open-{id}").into());
    let (p, _) = crate::ui::hover_progress(&key);
    // the picture zooms in a little under the pointer
    let zoom = |e: gpui::AnyElement| div().absolute().top(px(-8. * p)).bottom(px(-8. * p)).left(px(-6. * p)).right(px(-6. * p)).child(e);
    // explicit full width: the hover overlays added to the card must not shrink it to its content
    let mut cover = div().relative().w_full().h(px(300.)).rounded(px(10.)).overflow_hidden().bg(t.raised);
    if let Some(c) = &s.cover {
        // GPUI clips to rectangles: a mask in the page colour keeps the corners round (also while zoomed)
        cover = cover.child(zoom(img(c.clone()).size_full().object_fit(ObjectFit::Cover).into_any_element())).child(crate::ui::corner_mask(10., 0., t.bg));
    } else {
        cover = cover.child(div().size_full().flex().items_center().justify_center().child(icon("film", 28. + 4. * p, crate::ui::mix(t.text3, t.text2, p))));
    }
    let tag = if s.duration > 0. { t!("已有初剪") } else if s.asset_count > 0 { t!("素材已导入") } else { t!("空项目") };
    let meta = if s.missing { t!("原来在 {dir}", dir = s.dir.display()) } else { t!("{aspect} · {n} 个素材 · {time}", aspect = s.aspect.label(), n = s.asset_count, time = friendly_time(&s.modified)) };
    let name = s.name.clone();
    cover = cover.child(badge(tag).absolute().top(px(8.)).left(px(8.)));
    if s.missing {
        cover = cover.child(
            div()
                .absolute()
                .inset_0()
                .bg(gpui::rgba(0x000000a6))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_color(gpui::rgb(0xffffff))
                .text_size(px(12.))
                .child(icon("alert", 22., t.amber))
                .child(t!("找不到项目文件夹"))
                .child(div().text_color(gpui::rgba(0xffffffb3)).child(t!("点一下重新找到它"))),
        );
    }
    if s.duration > 0. {
        cover = cover.child(badge(fmt_duration(s.duration)).absolute().bottom(px(8.)).right(px(8.)));
    }
    let renaming = app.renaming.as_deref() == Some(s.id.as_str());
    let title: Div = if renaming {
        crate::screens::assets_real::input_box(&app.inputs().rename, 30., window, cx, t)
    } else {
        div().font_weight(FontWeight::MEDIUM).text_size(px(14.)).truncate().text_color(crate::ui::mix(t.text, t.accent, p)).child(name)
    };
    let open_id = id.clone();
    let mut card = div()
        .id(gpui::SharedString::from(format!("proj-{id}")))
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(7.))
        .child(
            div()
                .id(key)
                .w_full()
                .flex()
                .flex_col()
                .rounded(px(10.))
                .cursor_pointer()
                .child(cover)
                // after the cover, so the ring is drawn over the picture
                .hover_lift(10., Rgba { a: 0.6, ..t.accent })
                .on_click(cx.listener(move |this, _, window, cx| this.open_or_find(&open_id, window, cx))),
        )
        .child(title)
        .child(hint(meta, t).truncate());
    card = match width {
        Some(w) => card.w(px(w)).flex_none(),
        None => card.flex_1(),
    };
    card
}

/// Where the project cards go while there are none: fills the space below, takes footage dropped on it (or
/// picked) for a new 宣传片, and shows the three steps of making one.
fn no_projects(id: &'static str, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let (accent, soft) = (t.accent, t.accent_soft);
    let step = |n: &'static str, title: &'static str, sub: &'static str| {
        div()
            .w(px(200.))
            .flex()
            .items_start()
            .gap(px(10.))
            .child(
                div()
                    .size(px(22.))
                    .flex_none()
                    .rounded_full()
                    .bg(t.raised)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text2)
                    .child(n),
            )
            .child(div().min_w_0().flex().flex_col().gap(px(3.)).child(div().text_size(px(13.)).text_color(t.text).child(title)).child(hint(sub, t)))
    };
    let arrow = || div().pt(px(4.)).child(icon("chev_right", 14., t.text3));
    div()
        .id(id)
        .flex_1()
        .min_h(px(270.))
        .w_full()
        .px(px(24.))
        .py(px(12.))
        .rounded(px(14.))
        .border_2()
        .border_dashed()
        .border_color(t.raised2)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        // footage dragged over it: the zone lights up; dropped, it becomes a new project
        .drag_over::<ExternalPaths>(move |s, _, _, _| s.border_color(accent).bg(soft))
        .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.new_project_with_files(paths.paths().to_vec(), cx)))
        .child(div().size(px(52.)).rounded_full().bg(t.raised).flex().items_center().justify_center().child(icon("upload", 24., t.text2)))
        .child(div().mt(px(14.)).text_size(px(15.)).font_weight(FontWeight::MEDIUM).child(t!("暂无项目")))
        .child(div().mt(px(6.)).child(hint(t!("将视频、图片、音频或文件夹拖到此处，新建项目并导入"), t)))
        .child(
            div().mt(px(18.)).child(
                button(SharedString::from(format!("{id}-pick")), t!("导入素材"), Some("folder_plus"), BtnKind::Outline, BtnSize::Md, t)
                    .on_click(cx.listener(|this, _, _, cx| this.pick_files_for_new_project(cx))),
            ),
        )
        .child(
            div()
                .mt(px(28.))
                .pt(px(20.))
                .border_t_1()
                .border_color(t.line)
                .flex()
                .items_start()
                .gap(px(14.))
                .child(step("1", t!("导入素材"), t!("视频、图片、音频")))
                .child(arrow())
                .child(step("2", t!("填写卖点，生成初剪"), t!("AI 匹配镜头、文案与配乐")))
                .child(arrow())
                .child(step("3", t!("精剪并导出"), t!("在时间线上调整后导出"))),
        )
}

fn home_main(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut grid = div().flex().gap(px(16.)).items_start();
    let shown: Vec<&ProjectSummary> = app.projects.iter().take(5).collect();
    for s in &shown {
        grid = grid.child(project_card(app, s, Some(173.), window, t, cx));
    }
    let empty = app.projects.is_empty();
    let count = app.projects.len();
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(28.))
        .px(px(40.))
        .py(px(32.))
        .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(t!("{greeting}，今天做哪条宣传片？", greeting = greeting())))
        .child(
            div()
                .flex()
                .gap(px(16.))
                .child(
                    start_card("start-new", "plus", t!("新建宣传片"), t!("导入素材并填写卖点，生成可编辑的初剪"), true, t)
                        .on_click(cx.listener(|this, _, _, cx| this.new_project(cx))),
                )
                .child(
                    start_card("start-remix", "film", t!("复刻热门视频"), t!("粘贴抖音 / TikTok 链接，按原视频节奏复刻"), false, t)
                        .on_click(cx.listener(|this, _, _, cx| this.new_project_at(crate::app::Focus::Reference, cx))),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .gap(px(10.))
                                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(t!("最近项目")))
                                .child(hint(t!("{count} 个", count = count), t)),
                        )
                        .child(
                            div().flex().items_center().gap(px(18.)).child(
                                div()
                                    .id("home-open-project")
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(px(12.))
                                    .text_color(t.text2)
                                    .cursor_pointer()
                                    .hover_anim(|d, p| d.text_color(crate::ui::mix(t.text2, t.text, p)))
                                    .on_click(cx.listener(|this, _, _, cx| this.open_project_dialog(cx)))
                                    .child(icon("folder_open", 14., t.text2))
                                    .child(t!("打开项目")),
                            ).child(
                            div()
                                .id("all-projects")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(12.))
                                .text_color(t.text2)
                                .cursor_pointer()
                                .hover_anim(|d, p| {
                                    d.text_color(crate::ui::mix(t.text2, t.text, p))
                                        .child(t!("全部项目"))
                                        .child(div().pl(px(3. * p)).child(icon("chev_right", 14., crate::ui::mix(t.text2, t.text, p))))
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.go(Page::Home(HomeTab::Projects), cx))),
                            ),
                        ),
                )
                .when(empty, |d| d.flex_1().min_h_0().child(no_projects("home-drop", t, cx)))
                .when(!empty, |d| d.child(grid)),
        )
}

/// 我的项目: the projects this computer knows (each one a folder anywhere), with open / rename / delete.
fn projects_page(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let link = |id: gpui::SharedString, text: &'static str, color: Rgba| {
        div().id(id).cursor_pointer().text_color(color).hover_anim(move |d, p| d.text_color(crate::ui::mix(color, t.text, p * 0.6))).child(text)
    };
    let mut grid = div().flex().flex_wrap().gap(px(18.));
    for s in &app.projects {
        let (rid, did, dir) = (s.id.clone(), s.id.clone(), s.dir.clone());
        let mut actions = div().flex().gap(px(14.)).text_size(px(12.));
        if !s.missing {
            actions = actions
                .child(link(format!("rename-{rid}").into(), t!("重命名"), t.accent).on_click(cx.listener(move |this, _, window, cx| this.start_rename(&rid, window, cx))))
                .child(link(format!("reveal-{}", s.id).into(), t!("打开文件夹"), t.text2).on_click(move |_, _, cx| cx.open_with_system(&dir)));
        }
        actions = actions.child(
            link(format!("delete-{did}").into(), if s.missing { t!("从列表移除") } else { t!("删除") }, t.text3)
                .on_click(cx.listener(move |this, _, window, cx| this.confirm_delete(did.clone(), window, cx))),
        );
        let place = if s.missing { None } else { Some(hint(s.dir.display().to_string(), t).truncate()) };
        grid = grid.child(project_card(app, s, Some(184.), window, t, cx).children(place).child(actions));
    }
    let empty = app.projects.is_empty();
    let page = div()
        .id("projects-page")
        .size_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(18.))
        .px(px(36.))
        .py(px(28.))
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(24.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .gap(px(12.))
                                .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(t!("我的项目")))
                                .child(hint(t!("{count} 个", count = app.projects.len()), t)),
                        )
                        .child(hint(t!("每个项目是一个文件夹，放在哪里都可以。拷到别的电脑上，用「打开项目」就能接着剪。"), t)),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(8.))
                        .child(button("open-project", t!("打开项目"), Some("folder_open"), BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.open_project_dialog(cx))))
                        .child(button("new-proj", t!("新建宣传片"), Some("plus"), BtnKind::Primary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.new_project(cx)))),
                ),
        )
        .when(empty, |d| d.child(no_projects("projects-drop", t, cx)))
        .when(!empty, |d| d.child(grid));
    div().flex_1().min_w_0().child(page)
}

/// 新建宣传片: the project's name and the folder its own folder goes in (like saving a new document).
pub fn new_project_dialog(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let name = app.inputs().new_name.read(cx).text().trim().to_string();
    let folder = app.np.parent.join(if name.is_empty() { "…" } else { name.as_str() });
    let field = |label: &'static str, body: Div| div().flex().flex_col().gap(px(8.)).child(crate::ui::label(label, t)).child(body);
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(field(t!("项目名称"), crate::screens::assets_real::input_box(&app.inputs().new_name, 38., window, cx, t)))
        .child(field(
            t!("保存位置"),
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(38.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(8.))
                        .bg(t.raised)
                        .text_size(px(13.))
                        .child(icon("folder_open", 15., t.text3))
                        .child(div().min_w_0().truncate().child(app.np.parent.display().to_string())),
                )
                .child(button("np-parent", t!("更改…"), None, BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.choose_new_project_parent(cx)))),
        ))
        .child(
            div()
                .p(px(12.))
                .rounded(px(8.))
                .bg(t.accent_soft)
                .flex()
                .items_start()
                .gap(px(8.))
                .text_size(px(12.))
                .text_color(t.text2)
                .child(icon("folder_open", 15., t.accent))
                .child(div().flex_1().min_w_0().child(t!("会新建文件夹 {folder}，项目文件、配音、AI 补镜和导出的成片都放在里面。", folder = folder.display()))),
        );
    if let Some(e) = &app.np.error {
        body = body.child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(t.amber).child(icon("alert", 14., t.amber)).child(e.clone()));
    }
    let foot = div()
        .w_full()
        .flex()
        .justify_end()
        .gap(px(10.))
        .child(button("np-cancel", t!("取消"), None, BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::None, cx))))
        .child(button("np-create", t!("创建"), None, BtnKind::Primary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.create_from_dialog(cx))));
    crate::screens::online::dialog("new-project", t!("新建宣传片"), 520., body, foot, t, cx)
}

pub fn render(app: &AicutApp, tab: HomeTab, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let main = match tab {
        HomeTab::Home => home_main(app, window, t, cx),
        HomeTab::Projects => projects_page(app, window, t, cx),
        HomeTab::Library => crate::screens::library::render(app, window, t, cx),
    };
    div()
        .size_full()
        .relative()
        .flex()
        .child(sidebar(app, tab, t, cx))
        .child(main)
        // while the side bar's edge is dragged: a cover over the page follows the pointer (and keeps the cursor)
        .when(app.sidebar_drag.is_some(), |d| {
            d.child(
                div()
                    .id("sidebar-drag")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                        if e.pressed_button == Some(MouseButton::Left) {
                            drag_sidebar(this, f32::from(e.position.x), cx)
                        } else {
                            end_sidebar_drag(this, cx)
                        }
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| end_sidebar_drag(this, cx)))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| end_sidebar_drag(this, cx))),
            )
        })
}

/// One row of a title bar menu: icon, label, and the shortcut on the right; greyed out when `enabled` is false.
fn menu_item(id: impl Into<gpui::ElementId>, ic: &'static str, label: SharedString, keys: Option<&'static str>, enabled: bool, t: &Theme) -> gpui::Stateful<Div> {
    let d = div()
        .id(id)
        .h(px(32.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(7.))
        .text_size(px(13.))
        .whitespace_nowrap();
    if !enabled {
        return d
            .text_color(t.text3)
            .child(icon(ic, 15., t.text3))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .children(keys.map(|k| div().text_size(px(12.)).child(k)));
    }
    d.cursor_pointer().hover_anim(move |d, p| {
        d.hover_overlay(7., t.hover_tint, p)
            .child(icon(ic, 15., crate::ui::mix(t.text2, t.text, p)).with_transformation(gpui::Transformation::scale(gpui::size(1. + 0.12 * p, 1. + 0.12 * p))))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .children(keys.map(|k| div().text_size(px(12.)).text_color(t.text3).child(k)))
    })
}

/// A title bar menu: the popover at `left` / `right` with a cover under it that closes it on a click outside
/// (the title bar's own button toggles it).
fn title_menu(id: &'static str, menu: gpui::Stateful<Div>, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    div()
        .absolute()
        .top(px(44.))
        .left_0()
        .right_0()
        .bottom_0()
        .child(div().id(id).absolute().inset_0().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.open(Overlay::None, cx))))
        .child(
            menu.occlude()
                .absolute()
                .top(px(4.))
                .p(px(6.))
                .flex()
                .flex_col()
                .bg(t.pop_bg)
                .border_1()
                .border_color(t.pop_line)
                .rounded(px(12.))
                .shadow_lg(),
        )
}

/// 菜单 in the project's title bar (like 剪映's): the project, files in and out, undo, settings.
pub fn project_menu(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let sep = || div().h(px(1.)).my(px(5.)).mx(px(4.)).bg(t.pop_line);
    let Some(p) = app.project.as_ref() else { return div() };
    let (pid, dir) = (p.id.clone(), app.store.project_dir(&p.id));
    let close = |this: &mut AicutApp| this.overlay = Overlay::None;
    let history = &app.ed.history;
    let undo = match history.undo_label() {
        Some(l) => SharedString::from(t!("撤销「{l}」", l = l)),
        None => t!("撤销").into(),
    };
    let mut menu = div()
        .id("project-menu")
        .left(px(104.))
        .w(px(300.))
        .child(
            div()
                .px(px(10.))
                .pt(px(6.))
                .pb(px(8.))
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).truncate().child(p.name.clone()))
                .child(hint(dir.display().to_string(), t).truncate()),
        )
        .child(menu_item("pm-home", "grid", t!("回到首页").into(), None, true, t).on_click(cx.listener(|this, _, _, cx| this.go(Page::Home(HomeTab::Home), cx))))
        .child(sep())
        .child(menu_item("pm-new", "plus", t!("新建宣传片…").into(), None, true, t).on_click(cx.listener(|this, _, _, cx| this.new_project(cx))))
        .child(menu_item("pm-open", "folder_plus", t!("打开项目…").into(), None, true, t).on_click(cx.listener(move |this, _, _, cx| {
            close(this);
            this.open_project_dialog(cx);
        })));
    for s in app.projects.iter().filter(|s| s.id != p.id && !s.missing).take(3) {
        let id = s.id.clone();
        menu = menu.child(menu_item(SharedString::from(format!("pm-open-{}", s.id)), "film", s.name.clone().into(), None, true, t).on_click(cx.listener(move |this, _, window, cx| {
            close(this);
            this.open_or_find(&id, window, cx);
        })));
    }
    menu = menu
        .child(sep())
        .child(menu_item("pm-import", "upload", t!("导入素材…").into(), None, true, t).on_click(cx.listener(move |this, _, _, cx| {
            close(this);
            this.pick_files(cx);
        })))
        .child(menu_item("pm-srt", "captions", t!("导入字幕（SRT）…").into(), None, true, t).on_click(cx.listener(move |this, _, _, cx| {
            close(this);
            this.import_srt(cx);
        })))
        .child(menu_item("pm-export", "download", t!("导出…").into(), None, true, t).on_click(cx.listener(move |this, _, _, cx| {
            close(this);
            this.open_export(cx);
        })))
        .child(sep())
        .child(menu_item("pm-undo", "undo", undo, Some("Ctrl+Z"), history.can_undo(), t).on_click(cx.listener(move |this, _, _, cx| {
            close(this);
            this.undo(cx);
        })))
        .child(menu_item("pm-redo", "redo", t!("重做").into(), Some("Ctrl+Y"), history.can_redo(), t).on_click(cx.listener(move |this, _, _, cx| {
            close(this);
            this.redo(cx);
        })))
        .child(sep())
        .child(menu_item("pm-rename", "pencil", t!("重命名项目").into(), None, true, t).on_click(cx.listener(move |this, _, window, cx| {
            close(this);
            this.start_rename(&pid, window, cx);
        })))
        .child(menu_item("pm-folder", "folder_open", t!("打开项目文件夹").into(), None, true, t).on_click(cx.listener(move |this, _, _, cx| {
            this.open(Overlay::None, cx);
            cx.open_with_system(&dir);
        })))
        .child(sep())
        .child(menu_item("pm-keys", "keyboard", t!("快捷键").into(), None, true, t).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::Keys), cx))))
        .child(menu_item("pm-settings", "cpu", t!("设置").into(), None, true, t).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::General), cx))));
    title_menu("project-menu-backdrop", menu, t, cx)
}

/// 布局 in the project's title bar: show or hide the side panels and the timeline (a hidden one folds to a strip
/// that opens again with a click), and put the panels back where they started.
pub fn layout_menu(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    use crate::core::layout::Slot;
    use crate::dock::PageKind;
    let pk = PageKind::Workspace;
    let l = app.layout(pk);
    let mut menu = div().id("layout-menu").right(px(284.)).w(px(220.)).child(div().px(px(10.)).pt(px(4.)).pb(px(4.)).child(hint(t!("面板"), t)));
    for (key, label) in [("side", t!("素材面板")), ("inspect", t!("属性面板")), ("timeline", t!("时间线"))] {
        // the panel in the middle cannot fold (the player usually is there)
        let slot = l.slot_of(key).filter(|s| *s != Slot::Center);
        let shown = slot.is_none_or(|s| !l.is_folded(s));
        let row = div()
            .id(SharedString::from(format!("lm-{key}")))
            .h(px(32.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(7.))
            .text_size(px(13.))
            .child(div().w(px(15.)).child(if shown { icon("check", 15., t.accent).into_any_element() } else { div().into_any_element() }))
            .child(label);
        menu = menu.child(match slot {
            Some(s) => row.cursor_pointer().hover_fx(7., t.hover_tint).on_click(cx.listener(move |this, _, _, cx| {
                log::info!("layout menu: {key} {}", if shown { "hidden" } else { "shown" });
                this.fold_panel(pk, s, cx);
            })),
            None => row.text_color(t.text3),
        });
    }
    let changed = app.layout_changed(pk);
    menu = menu.child(div().h(px(1.)).my(px(5.)).mx(px(4.)).bg(t.pop_line)).child(
        menu_item("lm-reset", "refresh", t!("恢复默认布局").into(), None, changed, t).on_click(cx.listener(move |this, _, _, cx| {
            this.overlay = Overlay::None;
            this.reset_layout(pk, cx);
        })),
    );
    title_menu("layout-menu-backdrop", menu, t, cx)
}

/// The account popover opened from the avatar (design: 06 首页 · 头像菜单).
pub fn avatar_menu(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let item = |id: &'static str, ic: &'static str, label: &'static str| {
        div()
            .id(id)
            .h(px(40.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(8.))
            .text_size(px(14.))
            .cursor_pointer()
            .hover_fx(7., t.hover_tint)
            .child(icon(ic, 17., t.text2))
            .child(label)
    };
    let card_bg = if t.mode == crate::theme::ThemeMode::Dark { gpui::rgb(0x161616) } else { t.raised };
    let acc = app.online.account.clone();
    let mut sub = String::new();
    if let Some(a) = &acc {
        sub = a.plan.clone();
        if let Some(e) = a.plan_expires.as_deref().filter(|e| !e.is_empty()) {
            sub = t!("{sub} · {e} 到期", sub = sub, e = e);
        }
    }
    let card: Div = match &acc {
        Some(a) => {
            let price = app.online.pricing.as_ref().and_then(|p| p.quote("analyze", 1.)).map(|c| t!("AI 分析素材约 {c} 积分 / 分钟", c = c)).unwrap_or_default();
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(14.))
                .rounded(px(12.))
                .bg(card_bg)
                .child(div().text_size(px(12.)).text_color(t.text2).child(t!("AI 积分")))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(10.))
                        .child(div().text_size(px(24.)).font_weight(FontWeight::SEMIBOLD).child(format!("{}", a.credits)))
                        .when(a.frozen > 0, |d| d.child(hint(t!("另有 {n} 冻结中", n = a.frozen), t))),
                )
                .when(!price.is_empty(), |d| d.child(hint(price, t)))
                .child(hint(t!("积分由管理员在后台调整"), t))
        }
        None => div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .rounded(px(12.))
            .bg(card_bg)
            .child(div().text_size(px(13.)).text_color(t.text2).child(if app.ai().is_remote() { t!("正在读取账户和积分…") } else { t!("AI 分析、链接导入、关键词搜索都需要先连接 AICut 后端。") }))
            .when(!app.ai().is_remote(), |d| {
                d.child(
                    button("acc-connect", t!("连接后端"), Some("link"), BtnKind::Primary, BtnSize::Sm, t)
                        .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::Ai), cx))),
                )
            }),
    };
    let left = if app.settings.ui.sidebar_folded { SIDEBAR_FOLDED + 8. } else { 12. };
    let popover = div()
        .id("avatar-menu")
        .occlude()
        .absolute()
        .left(px(left))
        .w(px(340.))
        .p(px(18.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .bg(t.pop_bg)
        .border_1()
        .border_color(t.pop_line)
        .rounded(px(16.))
        .shadow_lg()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(avatar(app, 52.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).truncate().child(account_name(app)))
                        .when(!sub.is_empty(), |d| d.child(hint(sub.clone(), t))),
                ),
        )
        .child(card)
        .child(
            div()
                .flex()
                .flex_col()
                .child(item("m-tasks", "list", t!("任务中心")).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Tasks, cx))))
                .child(
                    item("m-backend", "link", t!("AI 与云端"))
                        .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::Ai), cx))),
                )
                .child(
                    item("m-settings", "cpu", t!("设置"))
                        .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::General), cx))),
                ),
        );

    // Transparent backdrop below the title bar; clicking it closes the menu.
    // the account sits at the bottom of the side bar, above 设置: the menu opens upward from there
    let bottom = if app.settings.ui.sidebar_folded { 64. } else { 112. };
    div()
        .absolute()
        .top(px(44.))
        .left_0()
        .right_0()
        .bottom_0()
        .child(
            div()
                .id("avatar-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.open(Overlay::None, cx))),
        )
        .child(popover.bottom(px(bottom)))
}
