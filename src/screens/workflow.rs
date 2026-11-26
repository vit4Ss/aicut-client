//! The four workflow screens. Version 0.1 ships the navigation only; each screen is built out next.

use gpui::{div, prelude::*, px, Context, Div, FontWeight};

use crate::app::{AicutApp, HomeTab, Page, Step};
use crate::theme::Theme;
use crate::ui::{button, BtnKind, BtnSize};

pub fn render(app: &AicutApp, step: Step, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    match step {
        Step::Assets => return crate::screens::assets_page::render(app, t, cx),
        Step::Reference => return crate::screens::reference_page::render(app, t, cx),
        Step::Editor => return crate::screens::editor_page::render(app, t, cx),
        _ => {}
    }
    let idx = step as usize;
    let prev = Step::ALL.get(idx.wrapping_sub(2)).copied();
    let next = Step::ALL.get(idx).copied();
    let mut actions = div().flex().gap(px(8.)).child(
        button("wf-home", "返回首页", Some("arrow_left"), BtnKind::Ghost, BtnSize::Md, t)
            .on_click(cx.listener(|this, _, _, cx| this.go(Page::Home(HomeTab::Home), cx))),
    );
    if let Some(p) = prev {
        actions = actions.child(
            button("wf-prev", format!("上一步：{}", p.title()), None, BtnKind::Secondary, BtnSize::Md, t)
                .on_click(cx.listener(move |this, _, _, cx| this.go(Page::Workflow(p), cx))),
        );
    }
    if let Some(n) = next {
        actions = actions.child(
            button("wf-next", format!("下一步：{}", n.title()), None, BtnKind::Primary, BtnSize::Md, t)
                .child(crate::ui::icon("arrow_right", 15., t.on_accent))
                .on_click(cx.listener(move |this, _, _, cx| this.go(Page::Workflow(n), cx))),
        );
    }
    div().size_full().flex().items_center().justify_center().child(
        div()
            .w(px(560.))
            .p(px(28.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .rounded(px(14.))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(step.title()))
            .child(div().text_color(t.text2).child(
                "这个页面会按 Pixso「AICut 界面设计 v2」逐个实现。这一版先验证窗口、标题栏、步骤切换和深浅主题在 Windows 上的效果。",
            ))
            .child(actions),
    )
}
