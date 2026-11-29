//! Pieces shared by the workflow screens: timeline chrome.

use gpui::{div, prelude::*, px, Div};

use crate::theme::Theme;
use crate::ui::icon;

/// Width of the track-header column on the left of every timeline.
pub const TRACK_HEAD: f32 = 116.;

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

/// The playhead: a 2px line with a small square handle.
pub fn playhead(x: f32, height: f32, t: &Theme) -> [Div; 2] {
    [
        div().absolute().top(px(8.)).left(px(x - 1.)).w(px(2.)).h(px(height - 8.)).rounded(px(1.)).bg(t.text),
        div().absolute().top(px(4.)).left(px(x - 6.)).size(px(12.)).rounded(px(3.)).bg(t.text),
    ]
}
