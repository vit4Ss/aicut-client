//! Dispatch for the four workflow steps. A real project uses real data where it is built already;
//! steps not yet connected show the demo with a banner that says so.

use gpui::{div, prelude::*, px, Context, Div, FontWeight, Window};

use crate::app::{AicutApp, Step};
use crate::theme::Theme;
use crate::ui::icon;

pub fn render(app: &AicutApp, step: Step, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    if app.project.is_some() && step == Step::Assets {
        return crate::screens::assets_real::render(app, window, t, cx);
    }
    if app.project.is_some() && step == Step::Reference {
        return div().size_full().child(crate::screens::reference_real::render(app, window, t, cx));
    }
    if app.project.is_some() && step == Step::Editor {
        return div().size_full().child(crate::screens::editor_real::render(app, window, t, cx));
    }
    if app.project.is_some() && step == Step::Export {
        return crate::screens::export_real::render(app, window, t, cx);
    }
    let page = match step {
        Step::Assets => crate::screens::assets_page::render(app, t, cx),
        Step::Reference => crate::screens::reference_page::render(app, t, cx),
        Step::Editor => crate::screens::editor_page::render(app, t, cx),
        Step::Export => crate::screens::export_page::render(app, t, cx),
    };
    let Some(p) = app.project.as_ref() else { return page };
    let cut = if p.timeline.clips.is_empty() {
        "还没有生成初剪".to_string()
    } else {
        format!("「{}」的初剪已生成：{} 个镜头，共 {:.1} 秒", p.name, p.timeline.clips.len(), p.timeline.duration())
    };
    div().size_full().flex().flex_col().child(
        div()
            .h(px(34.))
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .bg(t.amber_soft)
            .border_b_1()
            .border_color(t.line)
            .text_size(px(12.))
            .child(icon("info", 14., t.amber))
            .child(div().font_weight(FontWeight::MEDIUM).child(cut))
            .child(div().text_color(t.text2).child("· 这一步下一版接入真实数据，下面先用示例项目演示效果")),
    ).child(div().flex_1().min_h_0().overflow_hidden().child(page))
}
