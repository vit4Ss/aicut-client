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
    let _ = hover_bg;
    if let Some(name) = icon_name {
        el = el.child(icon(name, isz, fg));
    }
    el.child(label.into()).hover_fx(radius, if kind == BtnKind::Primary { gpui::rgba(0xffffff26) } else { t.hover_tint })
}

thread_local! {
    /// Which elements are under the pointer (by element id), for HoverFx.
    static HOVERED: std::cell::RefCell<std::collections::HashMap<gpui::ElementId, bool>> = Default::default();
}

/// Animated hover. GPUI's own `.hover()` styles switch at once; this lays a soft highlight over the element that
/// fades in when the pointer arrives and out when it leaves (180 ms). Needs an element id.
pub trait HoverFx: Sized {
    fn hover_fx(self, radius: f32, tint: gpui::Rgba) -> Self;
}

impl HoverFx for Stateful<Div> {
    fn hover_fx(mut self, radius: f32, tint: gpui::Rgba) -> Self {
        use gpui::{Animation, AnimationExt as _};
        let Some(key) = self.interactivity().element_id.clone() else { return self };
        let state = HOVERED.with(|m| m.borrow().get(&key).copied());
        let k = key.clone();
        self = self.relative().on_hover(move |h, window, _| {
            let changed = HOVERED.with(|m| m.borrow_mut().insert(k.clone(), *h)) != Some(*h);
            if changed {
                window.refresh();
            }
        });
        if let Some(on) = state {
            let anim = gpui::ElementId::Name(format!("hfx:{key:?}:{}", on as u8).into());
            self = self.child(
                div().absolute().top_0().left_0().size_full().rounded(px(radius)).bg(tint).with_animation(
                    anim,
                    Animation::new(std::time::Duration::from_millis(180)).with_easing(gpui::ease_in_out),
                    move |d, t| d.opacity(if on { t } else { 1. - t }),
                ),
            );
        }
        self
    }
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

/// A square check box (multi-select on cards and result rows).
pub fn checkbox(on: bool, size: f32, t: &Theme) -> Div {
    let d = div().size(px(size)).flex_none().rounded(px(4.)).flex().items_center().justify_center();
    if on {
        d.bg(t.accent).child(icon("check", size - 5., t.on_accent))
    } else {
        d.border_1().border_color(t.text3).bg(soft(t.panel, 0.7))
    }
}

/// A small rounded label with a tinted background (授权 / 状态 tags).
pub fn tag(text: impl Into<SharedString>, fg: Rgba, bg: Rgba) -> Div {
    div().h(px(20.)).px(px(6.)).flex().flex_none().items_center().rounded(px(4.)).bg(bg).text_color(fg).text_size(px(12.)).child(text.into())
}

/// Soft background of a colour, for tags.
pub fn soft(c: Rgba, alpha: f32) -> Rgba {
    Rgba { a: alpha, ..c }
}

/// The floating panel of a dropdown menu. Put it inside `gpui::deferred(...)` so it paints on top.
pub fn menu_panel(t: &Theme) -> Div {
    div()
        .min_w(px(160.))
        .p(px(4.))
        .flex()
        .flex_col()
        .bg(t.pop_bg)
        .border_1()
        .border_color(t.pop_line)
        .rounded(px(10.))
        .shadow_lg()
}

pub fn menu_item(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, t: &Theme) -> Stateful<Div> {
    let mut d = div()
        .id(id)
        .h(px(32.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(6.))
        .text_size(px(13.))
        .cursor_pointer()
        .hover(|s| s.bg(t.pop_ctl))
        .child(div().flex_1().child(label.into()));
    if on {
        d = d.text_color(t.accent).child(icon("check", 14., t.accent));
    }
    d
}

/// Height of a project page's upper area (players and side panels) for this window: `base` was designed for a
/// 900 px tall window; it grows and shrinks with the window, leaving the timeline below at least ~220 px.
pub fn top_h(window: &gpui::Window, base: f32) -> f32 {
    let vh = f32::from(window.viewport_size().height);
    (base * vh / 900.).clamp(300., (vh - 44. - 56. - 220.).max(300.)).min(base * 1.35)
}
