//! Dispatch for the four workflow steps of the open project.

use gpui::{div, prelude::*, px, Context, Div, Window};

use crate::app::{AicutApp, HomeTab, Page, Step};
use crate::theme::Theme;
use crate::ui::{button, hint, BtnKind, BtnSize};

pub fn render(app: &AicutApp, step: Step, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    if app.project.is_none() {
        // every way into a step opens a project first; this is only a safety net
        return div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(hint("没有打开的项目", t))
            .child(button("wf-home", "回到首页", None, BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.go(Page::Home(HomeTab::Home), cx))));
    }
    let page = match step {
        Step::Assets => crate::screens::assets_real::render(app, window, t, cx).into_any_element(),
        Step::Reference => crate::screens::reference_real::render(app, window, t, cx),
        Step::Editor => crate::screens::editor_real::render(app, window, t, cx).into_any_element(),
        Step::Export => crate::screens::export_real::render(app, window, t, cx).into_any_element(),
    };
    div().size_full().child(page)
}
