//! The open project on one page. Left: 素材 / 参考片 / 宣传任务 tabs. Centre: the player, which shows 原片
//! (the selected footage, with its 片段条 to cut it into segments), 成片 (the cut) or 参考片. Right: what is
//! selected (segment, clip or reference shot). Bottom: the one timeline, like 剪映 (分镜对照 beside it when
//! there is a reference). Clicking footage on the left shows it as 原片; pressing on the timeline or 成片 goes
//! back to the cut. 导出 is a dialog over this page.

use gpui::{div, prelude::*, px, AnyElement, Context, FontWeight, MouseButton, SharedString, Window};

use crate::app::{AicutApp, Focus, HomeTab, Page, SideTab};
use crate::dock::{PageKind, Panel};
use crate::theme::Theme;
use crate::ui::HoverFx as _;
use crate::ui::{button, hint, BtnKind, BtnSize};

/// A row of tabs for a panel's strip: (id, label, on, what a click does).
type TabAction = fn(&mut AicutApp, &mut Context<AicutApp>);

fn tab_row(items: Vec<(&'static str, SharedString, bool, TabAction)>, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Div {
    let mut row = div().flex_none().flex().items_center().gap(px(2.));
    for (id, label, on, act) in items {
        row = row.child(
            div()
                .id(id)
                .h(px(22.))
                .px(px(9.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .text_size(px(12.))
                .whitespace_nowrap()
                .cursor_pointer()
                .when(on, |d| d.bg(t.raised).text_color(t.text).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.text_color(t.text3).hover_fx(5., t.hover_tint))
                // a click on a tab, not the start of dragging the panel
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| act(this, cx)))
                .child(label),
        );
    }
    row
}

pub fn render(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> AnyElement {
    let Some(p) = app.project.clone() else {
        // every way in opens a project first; this is only a safety net
        return div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(hint(t!("没有打开的项目"), t))
            .child(button("wf-home", t!("回到首页"), None, BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.go(Page::Home(HomeTab::Home), cx))))
            .into_any_element();
    };
    let page = PageKind::Workspace;
    let reference = p.reference.clone().filter(|r| !r.shots.is_empty());
    let focus = match (app.focus, &reference) {
        (Focus::Reference, None) => Focus::Edit,
        (f, _) => f,
    };

    // ---- left: 素材 / 参考片 / 宣传任务
    let side_body: AnyElement = match app.side_tab {
        SideTab::Assets => crate::screens::assets_real::material_pane(app, &p, window, t, cx).into_any_element(),
        SideTab::Reference => match &reference {
            Some(r) => crate::screens::reference_real::fill_pane(app, &p, r, t, cx).0.into_any_element(),
            None => crate::screens::reference_real::import_pane(app, &p, window, t, cx).into_any_element(),
        },
        SideTab::Brief => crate::screens::assets_real::brief_pane(app, &p, window, t, cx).into_any_element(),
        SideTab::Audio => crate::screens::side_tabs::audio_pane(app, &p, t, cx).into_any_element(),
        SideTab::Text => crate::screens::side_tabs::text_pane(&p, t, cx).into_any_element(),
        SideTab::Transition => crate::screens::side_tabs::transitions_pane(app, &p, t, cx).into_any_element(),
        SideTab::Filter => crate::screens::side_tabs::filters_pane(app, &p, t, cx).into_any_element(),
    };
    let side_tabs = tab_row(
        vec![
            ("side-assets", t!("素材").into(), app.side_tab == SideTab::Assets, |a, cx| a.set_side_tab(SideTab::Assets, cx)),
            ("side-audio", t!("音频").into(), app.side_tab == SideTab::Audio, |a, cx| a.set_side_tab(SideTab::Audio, cx)),
            ("side-text", t!("文本").into(), app.side_tab == SideTab::Text, |a, cx| a.set_side_tab(SideTab::Text, cx)),
            ("side-trans", t!("转场").into(), app.side_tab == SideTab::Transition, |a, cx| a.set_side_tab(SideTab::Transition, cx)),
            ("side-filter", t!("滤镜").into(), app.side_tab == SideTab::Filter, |a, cx| a.set_side_tab(SideTab::Filter, cx)),
            ("side-ref", t!("参考片").into(), app.side_tab == SideTab::Reference, |a, cx| a.set_side_tab(SideTab::Reference, cx)),
            ("side-brief", t!("宣传任务").into(), app.side_tab == SideTab::Brief, |a, cx| a.set_side_tab(SideTab::Brief, cx)),
        ],
        t,
        cx,
    );
    let side_title = match app.side_tab {
        SideTab::Assets => t!("素材"),
        SideTab::Audio => t!("音频"),
        SideTab::Text => t!("文本"),
        SideTab::Transition => t!("转场"),
        SideTab::Filter => t!("滤镜"),
        SideTab::Reference => t!("参考片"),
        SideTab::Brief => t!("宣传任务"),
    };
    let side = Panel::new("side", side_title, "film", side_body).tabs(side_tabs);

    // ---- centre: the player (原片 / 成片 / 参考片)
    let area = app.panel_rect(page, "player", window);
    let (player, player_note): (AnyElement, String) = match (focus, &reference) {
        (Focus::Source, _) => {
            let (d, n) = crate::screens::assets_real::player_pane(app, &p, area, t, cx);
            (d.into_any_element(), n)
        }
        (Focus::Reference, Some(r)) => (crate::screens::reference_real::ref_player(app, r, area, t, cx).into_any_element(), String::new()),
        _ => {
            let (d, n) = crate::screens::editor_real::player_pane(app, &p, area, t, cx);
            (d.into_any_element(), n)
        }
    };
    let mut views: Vec<(&'static str, SharedString, bool, TabAction)> = vec![
        ("view-source", t!("原片").into(), focus == Focus::Source, |a, cx| a.work(Focus::Source, cx)),
        ("view-edit", t!("成片").into(), focus == Focus::Edit, |a, cx| a.work(Focus::Edit, cx)),
    ];
    if reference.is_some() {
        views.push(("view-ref", t!("参考片").into(), focus == Focus::Reference, |a, cx| a.work(Focus::Reference, cx)));
    }
    let center = Panel::new("player", t!("播放器"), "play", player).note(player_note).tabs(tab_row(views, t, cx));

    // ---- right: what is selected
    let inspect = match (focus, &reference) {
        (Focus::Source, _) => Panel::new("inspect", t!("片段"), "film", crate::screens::assets_real::segment_pane(app, &p, t, cx)),
        (Focus::Reference, Some(r)) => Panel::new("inspect", t!("镜头与节奏"), "clock", crate::screens::reference_real::shot_props(app, &p, r, t, cx)),
        _ => Panel::new("inspect", t!("属性"), "wand", crate::screens::editor_real::props_pane(app, &p, window, t, cx)),
    };

    // ---- bottom: the timeline that goes with the player
    let tl_area = app.panel_rect(page, "timeline", window);
    let (timeline, tl_note): (AnyElement, String) = match (focus, &reference) {
        (Focus::Reference, Some(r)) => (crate::screens::reference_real::compare_timeline(app, &p, r, tl_area, t, cx).into_any_element(), String::new()),
        _ => {
            let tl = if p.timeline.clips.is_empty() {
                crate::screens::editor_real::empty_timeline(app, t, cx).into_any_element()
            } else {
                crate::screens::editor_real::timeline_pane(app, &p, tl_area, t, cx).into_any_element()
            };
            // pressing on the timeline while the player shows 原片 brings the cut back (剪映's player follows
            // what was last touched); the press then does what it does on the timeline
            let tl = div()
                .size_full()
                .when(focus == Focus::Source, |d| d.capture_any_mouse_down(cx.listener(|this, _, _, cx| this.work(Focus::Edit, cx))))
                .child(tl)
                .into_any_element();
            (tl, String::new())
        }
    };
    let mut bottom = Panel::new("timeline", t!("时间线"), "scissors", timeline).note(tl_note);
    if reference.is_some() {
        let tl_tabs: Vec<(&'static str, SharedString, bool, TabAction)> = vec![
            ("tl-edit", t!("时间线").into(), focus != Focus::Reference, |a, cx| a.work(Focus::Edit, cx)),
            ("tl-ref", t!("分镜对照").into(), focus == Focus::Reference, |a, cx| a.work(Focus::Reference, cx)),
        ];
        bottom = bottom.tabs(tab_row(tl_tabs, t, cx));
    }

    // the keys go to what the player shows: Space plays it, S cuts it, arrows step through it
    let el = crate::dock::render(app, page, vec![side, center, inspect, bottom], window, t, cx)
        .key_context(match focus {
            Focus::Edit => "Editor",
            Focus::Source => "Source",
            Focus::Reference => "Reference",
        })
        .track_focus(&app.editor_focus)
        // clicks give the page the keyboard (an input clicked inside takes it back right after)
        .capture_any_mouse_down(cx.listener(|this, _, window, _| window.focus(&this.editor_focus)));
    let el = crate::screens::editor_real::wire(el, cx);
    let el = crate::screens::assets_real::wire(el, cx);
    crate::screens::reference_real::wire(el, cx).into_any_element()
}
