//! 首页 shell: left navigation + main area (首页 content now; other tabs follow in later versions).

use gpui::{div, img, prelude::*, px, Context, Div, FontWeight, MouseButton, ObjectFit, Rgba, Window};

use crate::core::model::{fmt_duration, friendly_time, ProjectSummary};

use crate::app::{AicutApp, HomeTab, Overlay, Page, SettingsCat, Step};
use crate::assets::image;
use crate::theme::Theme;
use crate::ui::HoverFx as _;
use crate::ui::{badge, button, hint, icon, BtnKind, BtnSize};


fn greeting() -> &'static str {
    use chrono::Timelike;
    match chrono::Local::now().hour() {
        0..=4 => "夜深了",
        5..=10 => "早上好",
        11..=12 => "中午好",
        13..=17 => "下午好",
        _ => "晚上好",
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

fn nav_item(
    id: &'static str,
    icon_name: &'static str,
    label: &'static str,
    on: bool,
    t: &Theme,
) -> gpui::Stateful<Div> {
    let (bg, fg) = if on { (Some(t.raised), t.text) } else { (None, t.text2) };
    let mut d = div()
        .id(id)
        .h(px(40.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(8.))
        .text_size(px(14.))
        .text_color(fg)
        .cursor_pointer()
        .hover_fx(7., t.hover_tint)
        .child(icon(icon_name, 17., fg))
        .child(label);
    if let Some(bg) = bg {
        d = d.bg(bg).font_weight(FontWeight::MEDIUM);
    }
    d
}

fn sidebar(app: &AicutApp, tab: HomeTab, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let account = div()
        .id("account")
        .flex()
        .items_center()
        .gap(px(10.))
        .p(px(10.))
        .mb(px(10.))
        .rounded(px(10.))
        .cursor_pointer()
        .when(app.overlay == Overlay::AvatarMenu, |d| d.bg(t.raised))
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
                .child(div().font_weight(FontWeight::MEDIUM).whitespace_nowrap().text_ellipsis().child(account_name(app)))
                .child(hint(account_line(app), t).whitespace_nowrap().text_ellipsis()),
        )
        .child(icon("chev_down", 14., t.text3));

    // 参考片库, 品牌资料 and 帮助与反馈 come back when they are built (no placeholder pages).
    let items = [("nav-home", "grid", HomeTab::Home), ("nav-projects", "folder_open", HomeTab::Projects), ("nav-library", "film", HomeTab::Library)];
    let mut nav = div().flex().flex_col().gap(px(4.));
    for (id, ic, target) in items {
        nav = nav.child(
            nav_item(id, ic, target.title(), tab == target, t)
                .on_click(cx.listener(move |this, _, _, cx| this.go(Page::Home(target), cx))),
        );
    }
    div()
        .w(px(232.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(t.panel)
        .border_r_1()
        .border_color(t.line)
        .px(px(12.))
        .py(px(14.))
        .child(account)
        .child(nav)
        .child(div().flex_1())
        .child(
            nav_item("nav-settings", "cpu", "设置", matches!(app.overlay, Overlay::Settings(_)), t)
                .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::General), cx))),
        )
}

/// Name shown for the account: the backend's, or a note that there is none.
fn account_name(app: &AicutApp) -> String {
    match (&app.online.account, app.ai().is_remote()) {
        (Some(a), _) => a.name.clone(),
        (None, true) => "AICut 后端".into(),
        (None, false) => "未连接后端".into(),
    }
}

fn account_line(app: &AicutApp) -> String {
    match (&app.online.account, app.ai().is_remote()) {
        (Some(a), _) if a.plan.is_empty() => format!("积分 {}", a.credits),
        (Some(a), _) => format!("{} · 积分 {}", a.plan, a.credits),
        (None, true) => "正在读取账户…".into(),
        (None, false) => "AI 功能要先连接后端".into(),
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
    let (bg, fg, sub_c, tile): (Rgba, Rgba, Rgba, Rgba) = if primary {
        (t.accent, gpui::rgb(0xffffff), gpui::rgba(0xffffffd1), gpui::rgba(0xffffff2e))
    } else {
        (t.panel, t.text, t.text2, t.raised)
    };
    div()
        .id(id)
        .flex_1()
        .h(px(148.))
        .rounded(px(14.))
        .p(px(24.))
        .flex()
        .items_center()
        .gap(px(20.))
        .bg(bg)
        .cursor_pointer()
        .child(
            div()
                .size(px(56.))
                .flex_none()
                .rounded(px(14.))
                .bg(tile)
                .flex()
                .items_center()
                .justify_center()
                .child(icon(icon_name, 26., fg)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_size(px(19.)).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(title))
                .child(div().text_size(px(13.)).text_color(sub_c).child(sub)),
        )
}

/// One project card. `None` summary = the built-in demo project.
pub fn project_card(app: &AicutApp, s: Option<&ProjectSummary>, width: Option<f32>, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let id = s.map(|s| s.id.clone()).unwrap_or_else(|| "demo".into());
    let mut cover = div().relative().h(px(300.)).rounded(px(10.)).overflow_hidden().bg(t.raised);
    let (name, meta, tag) = match s {
        Some(s) => {
            if let Some(c) = &s.cover {
                cover = cover.child(img(c.clone()).size_full().object_fit(ObjectFit::Cover));
            } else {
                cover = cover.child(div().size_full().flex().items_center().justify_center().child(icon("film", 28., t.text3)));
            }
            let tag = if s.duration > 0. { "已有初剪" } else if s.asset_count > 0 { "素材已导入" } else { "空项目" };
            (s.name.clone(), format!("{} · {} 个素材 · {}", s.aspect.label(), s.asset_count, friendly_time(&s.modified)), tag)
        }
        None => {
            cover = cover.child(image("pack_v.jpg").size_full().object_fit(ObjectFit::Cover));
            ("示例项目 · RIDGE 随行咖啡套装".to_string(), "看看完整流程做出来的效果".to_string(), "示例")
        }
    };
    cover = cover.child(badge(tag).absolute().top(px(8.)).left(px(8.)));
    if let Some(s) = s {
        if s.duration > 0. {
            cover = cover.child(badge(fmt_duration(s.duration)).absolute().bottom(px(8.)).right(px(8.)));
        }
    }
    let renaming = s.is_some_and(|s| app.renaming.as_deref() == Some(s.id.as_str()));
    let title: Div = if renaming {
        crate::screens::assets_real::input_box(&app.inputs().rename, 30., window, cx, t)
    } else {
        div().font_weight(FontWeight::MEDIUM).text_size(px(14.)).truncate().child(name)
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
                .id(gpui::SharedString::from(format!("proj-open-{id}")))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if open_id == "demo" {
                        this.open_demo(Step::Editor, cx)
                    } else {
                        this.open_project(&open_id, cx)
                    }
                }))
                .child(cover),
        )
        .child(title)
        .child(hint(meta, t).truncate());
    card = match width {
        Some(w) => card.w(px(w)).flex_none(),
        None => card.flex_1(),
    };
    card
}

fn home_main(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut grid = div().flex().gap(px(16.)).items_start();
    let shown: Vec<&ProjectSummary> = app.projects.iter().take(5).collect();
    for s in &shown {
        grid = grid.child(project_card(app, Some(s), Some(173.), window, t, cx));
    }
    grid = grid.child(project_card(app, None, Some(173.), window, t, cx));
    let count = app.projects.len();
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(28.))
        .px(px(40.))
        .py(px(32.))
        .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(format!("{}，今天做哪条宣传片？", greeting())))
        .child(
            div()
                .flex()
                .gap(px(16.))
                .child(
                    start_card("start-new", "plus", "新建宣传片", "导入素材、写下卖点，剪出一版可以修改的初剪", true, t)
                        .on_click(cx.listener(|this, _, _, cx| this.new_project(cx))),
                )
                .child(
                    start_card("start-remix", "film", "复刻热门视频", "粘贴抖音 / TikTok 链接，照它的节奏用你的素材重做", false, t)
                        .on_click(cx.listener(|this, _, _, cx| this.new_project_at(Step::Reference, cx))),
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
                                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("最近项目"))
                                .child(hint(format!("{count} 个"), t)),
                        )
                        .child(
                            div()
                                .id("all-projects")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(12.))
                                .text_color(t.text2)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.go(Page::Home(HomeTab::Projects), cx)))
                                .child("全部项目")
                                .child(icon("chev_right", 14., t.text2)),
                        ),
                )
                .child(grid),
        )
}

/// 我的项目: every saved project with open / rename / delete.
fn projects_page(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut grid = div().flex().flex_wrap().gap(px(16.));
    for s in &app.projects {
        let (rid, did) = (s.id.clone(), s.id.clone());
        grid = grid.child(
            project_card(app, Some(s), Some(184.), window, t, cx).child(
                div()
                    .flex()
                    .gap(px(14.))
                    .text_size(px(12.))
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("rename-{rid}")))
                            .cursor_pointer()
                            .text_color(t.accent)
                            .child("重命名")
                            .on_click(cx.listener(move |this, _, window, cx| this.start_rename(&rid, window, cx))),
                    )
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("delete-{did}")))
                            .cursor_pointer()
                            .text_color(t.text3)
                            .child("删除")
                            .on_click(cx.listener(move |this, _, window, cx| this.confirm_delete(did.clone(), window, cx))),
                    ),
            ),
        );
    }
    grid = grid.child(project_card(app, None, Some(184.), window, t, cx));
    let dir = app.store.projects_dir.clone();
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
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(12.))
                        .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child("我的项目"))
                        .child(hint(format!("{} 个", app.projects.len()), t)),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(button("open-projects-dir", "打开项目文件夹", Some("folder_open"), BtnKind::Secondary, BtnSize::Md, t).on_click(move |_, _, cx| {
                            std::fs::create_dir_all(&dir).ok();
                            cx.open_with_system(&dir)
                        }))
                        .child(button("new-proj", "新建宣传片", Some("plus"), BtnKind::Primary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.new_project(cx)))),
                ),
        )
        .child(hint(format!("项目保存在 {}", app.store.projects_dir.display()), t))
        .child(grid);
    div().flex_1().min_w_0().child(page)
}

pub fn render(app: &AicutApp, tab: HomeTab, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let main = match tab {
        HomeTab::Home => home_main(app, window, t, cx),
        HomeTab::Projects => projects_page(app, window, t, cx),
        HomeTab::Library => crate::screens::library::render(app, window, t, cx),
    };
    div().size_full().flex().child(sidebar(app, tab, t, cx)).child(main)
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
            sub = format!("{sub} · {e} 到期");
        }
    }
    let card: Div = match &acc {
        Some(a) => {
            let price = app.online.pricing.as_ref().and_then(|p| p.quote("analyze", 1.)).map(|c| format!("AI 分析素材约 {c} 积分 / 分钟")).unwrap_or_default();
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(14.))
                .rounded(px(12.))
                .bg(card_bg)
                .child(div().text_size(px(12.)).text_color(t.text2).child("AI 积分"))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(10.))
                        .child(div().text_size(px(24.)).font_weight(FontWeight::SEMIBOLD).child(format!("{}", a.credits)))
                        .when(a.frozen > 0, |d| d.child(hint(format!("另有 {} 冻结中", a.frozen), t))),
                )
                .when(!price.is_empty(), |d| d.child(hint(price, t)))
                .child(hint("积分由管理员在后台调整", t))
        }
        None => div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .rounded(px(12.))
            .bg(card_bg)
            .child(div().text_size(px(13.)).text_color(t.text2).child(if app.ai().is_remote() { "正在读取账户和积分…" } else { "AI 分析、链接导入、关键词搜索都需要先连接 AICut 后端。" }))
            .when(!app.ai().is_remote(), |d| {
                d.child(
                    button("acc-connect", "连接后端", Some("link"), BtnKind::Primary, BtnSize::Sm, t)
                        .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::Ai), cx))),
                )
            }),
    };
    let popover = div()
        .id("avatar-menu")
        .occlude()
        .absolute()
        .left(px(16.))
        .top(px(112.))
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
                .child(item("m-tasks", "list", "任务中心").on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Tasks, cx))))
                .child(
                    item("m-backend", "link", "AI 与云端")
                        .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::Ai), cx))),
                )
                .child(
                    item("m-settings", "cpu", "设置")
                        .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::General), cx))),
                ),
        );

    // Transparent backdrop below the title bar; clicking it closes the menu.
    div()
        .absolute()
        .top(px(44.))
        .left_0()
        .size_full()
        .child(
            div()
                .id("avatar-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.open(Overlay::None, cx))),
        )
        .child(popover.top(px(68.)))
}
