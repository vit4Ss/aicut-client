//! Pieces shared by the four 剪映-style workflow screens: material tabs, pane headers, property tabs, timeline chrome.

use gpui::{div, prelude::*, px, Div, FontWeight, SharedString};

use crate::theme::Theme;
use crate::ui::icon;

/// Width of the track-header column on the left of every timeline.
pub const TRACK_HEAD: f32 = 116.;

pub const MATERIAL_TABS: [(&str, &str); 6] =
    [("film", "媒体"), ("music", "音频"), ("text", "文本"), ("transition", "转场"), ("filter2", "滤镜"), ("sparkles", "AI 补镜")];

/// The icon + label row at the top of the material panel (媒体 / 音频 / …).
pub fn material_tabs(active: usize, t: &Theme) -> Div {
    let mut row = div().h(px(58.)).flex_none().flex().px(px(8.)).border_b_1().border_color(t.line);
    for (i, (ic, name)) in MATERIAL_TABS.iter().enumerate() {
        let c = if i == active { t.accent } else { t.text3 };
        row = row.child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .text_size(px(12.))
                .text_color(c)
                .child(icon(ic, 19., c))
                .child(*name),
        );
    }
    row
}

/// 40px pane header: title on the left, grey note on the right.
pub fn pane_header(title: impl Into<SharedString>, note: impl Into<SharedString>, t: &Theme) -> Div {
    div()
        .h(px(40.))
        .flex_none()
        .px(px(14.))
        .flex()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(t.line)
        .text_size(px(12.))
        .text_color(t.text2)
        .child(title.into())
        .child(div().text_color(t.text3).child(note.into()))
}

/// Underlined tabs at the top of the properties pane.
pub fn prop_tabs(tabs: &[&str], active: usize, t: &Theme) -> Div {
    let mut row = div().h(px(40.)).flex_none().flex().gap(px(22.)).px(px(16.)).border_b_1().border_color(t.line);
    for (i, name) in tabs.iter().enumerate() {
        let on = i == active;
        let mut tab = div()
            .flex()
            .items_center()
            .text_size(px(13.))
            .text_color(if on { t.text } else { t.text3 })
            .border_b_2()
            .border_color(if on { t.accent } else { gpui::transparent_black().into() })
            .child(name.to_string());
        if on {
            tab = tab.font_weight(FontWeight::SEMIBOLD);
        }
        row = row.child(tab);
    }
    row
}

/// Grey square "icon button" used in timeline toolbars.
pub fn tool_icon(name: &str, on: bool, t: &Theme) -> Div {
    div()
        .size(px(30.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(name, 16., if on { t.accent } else { t.text2 }))
}

/// A track label in the timeline's left column, positioned absolutely.
pub fn track_head(icon_name: &str, label: &str, top: f32, height: f32, t: &Theme) -> Div {
    div()
        .absolute()
        .left_0()
        .top(px(top))
        .w(px(TRACK_HEAD - 8.))
        .h(px(height))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.))
        .text_color(t.text3)
        .child(icon(icon_name, 14., t.text3))
        .child(label.to_string())
}

/// Ruler labels + ticks across `width` px for `seconds`, one label every `step` seconds.
pub fn ruler(width: f32, seconds: f32, step: u32, minutes: bool, t: &Theme) -> Vec<Div> {
    let k = width / seconds;
    let mut out = Vec::new();
    let mut s = 0u32;
    while (s as f32) < seconds {
        let x = TRACK_HEAD + s as f32 * k;
        let text = if minutes { format!("{:02}:{:02}", s / 60, s % 60) } else { format!("00:{s:02}") };
        out.push(div().absolute().top(px(4.)).left(px(x + 4.)).text_size(px(12.)).text_color(t.text3).child(text));
        out.push(div().absolute().top(px(20.)).left(px(x)).w(px(1.)).h(px(5.)).bg(t.raised2));
        s += step;
    }
    out
}

/// The playhead: a 2px line with a small square handle.
pub fn playhead(x: f32, height: f32, t: &Theme) -> [Div; 2] {
    [
        div().absolute().top(px(8.)).left(px(x - 1.)).w(px(2.)).h(px(height - 8.)).rounded(px(1.)).bg(t.text),
        div().absolute().top(px(4.)).left(px(x - 6.)).size(px(12.)).rounded(px(3.)).bg(t.text),
    ]
}
