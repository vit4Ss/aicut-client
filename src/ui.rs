//! Small shared building blocks so every screen draws buttons, icons and labels the same way.

use gpui::{
    div, prelude::*, px, svg, Div, ElementId, FontWeight, Hsla, Rgba, SharedString, Stateful, Svg,
};

use crate::theme::Theme;

pub fn icon(name: &str, size: f32, color: impl Into<Hsla>) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

/// The AICut logo tile: orange square with three slanted strokes.
pub fn logo(size: f32) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(size * 0.25))
        .bg(gpui::rgb(0xf5691e))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .text_color(gpui::rgb(0xffffff))
                .text_size(px(size * 0.5))
                .font_weight(FontWeight::BOLD)
                .child("///"),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum BtnKind {
    Primary,
    Secondary,
    Ghost,
    /// Accent-coloured outline, for a secondary action that still commits something.
    Outline,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum BtnSize {
    Sm,
    Md,
    Lg,
}

/// A button. `icon` is an optional leading icon name from `assets/icons`.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon_name: Option<&str>,
    kind: BtnKind,
    size: BtnSize,
    t: &Theme,
) -> Stateful<Div> {
    let (h, pad, fs, radius, isz) = match size {
        BtnSize::Sm => (28., 10., 12., 7., 14.),
        BtnSize::Md => (34., 14., 13., 8., 15.),
        BtnSize::Lg => (46., 16., 15., 10., 17.),
    };
    let (bg, fg, hover_bg, border) = match kind {
        BtnKind::Primary => (Some(t.accent), t.on_accent, Some(lighten(t.accent)), None),
        BtnKind::Secondary => (Some(t.raised), t.text, Some(t.raised2), None),
        BtnKind::Ghost => (None, t.text2, Some(t.raised), None),
        BtnKind::Outline => (None, t.accent, Some(t.accent_soft), Some(t.accent)),
    };
    let mut el = div()
        .id(id)
        .h(px(h))
        .px(px(pad))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(radius))
        .text_size(px(fs))
        .font_weight(if kind == BtnKind::Primary { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(fg)
        .cursor_pointer();
    if let Some(bg) = bg {
        el = el.bg(bg);
    }
    if let Some(b) = border {
        el = el.border_1().border_color(b);
    }
    if let Some(hb) = hover_bg {
        el = el.hover(move |s| s.bg(hb));
    }
    if let Some(name) = icon_name {
        el = el.child(icon(name, isz, fg));
    }
    el.child(label.into())
}

fn lighten(c: Rgba) -> Rgba {
    Rgba { r: (c.r + 0.06).min(1.), g: (c.g + 0.06).min(1.), b: (c.b + 0.06).min(1.), a: c.a }
}

/// A small grey section label ("卖什么", "外观" …).
pub fn label(text: impl Into<SharedString>, t: &Theme) -> Div {
    div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.text2).child(text.into())
}

/// Tertiary hint text, 12px.
pub fn hint(text: impl Into<SharedString>, t: &Theme) -> Div {
    div().text_size(px(12.)).text_color(t.text3).child(text.into())
}

pub fn hairline(t: &Theme) -> Div {
    div().h(px(1.)).w_full().flex_none().bg(t.line)
}

/// A dark translucent badge drawn over images ("编辑中", "00:15").
pub fn badge(text: impl Into<SharedString>) -> Div {
    div()
        .px(px(7.))
        .h(px(20.))
        .flex()
        .items_center()
        .rounded(px(5.))
        .bg(gpui::rgba(0x00000099))
        .text_color(gpui::rgb(0xffffff))
        .text_size(px(12.))
        .child(text.into())
}
