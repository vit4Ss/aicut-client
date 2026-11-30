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
    let tint = if kind == BtnKind::Primary { gpui::rgba(0xffffff26) } else { t.hover_tint };
    let label = label.into();
    // the highlight goes under the label, and the icon grows a little with it
    el.hover_anim(move |mut el, p| {
        el = el.hover_overlay(radius, tint, p);
        if let Some(name) = icon_name {
            el = el.child(icon(name, isz, fg).with_transformation(gpui::Transformation::scale(gpui::size(1. + 0.12 * p, 1. + 0.12 * p))));
        }
        el.child(label)
    })
}

struct HoverAnim {
    on: bool,
    at: std::time::Instant,
    /// Progress when the pointer last arrived or left, so a quick in-out reverses smoothly.
    from: f32,
}

thread_local! {
    /// Hover state of the elements that animate it, by element id.
    static HOVER: std::cell::RefCell<std::collections::HashMap<ElementId, HoverAnim>> = Default::default();
}

const HOVER_MS: f32 = 160.;

/// How far the element's hover animation is: 0 resting, 1 fully hovered (eased), and whether it is still moving.
pub fn hover_progress(key: &ElementId) -> (f32, bool) {
    HOVER.with(|m| match m.borrow().get(key) {
        None => (0., false),
        Some(h) => {
            let k = (h.at.elapsed().as_secs_f32() * 1000. / HOVER_MS).min(1.);
            let eased = 1. - (1. - k).powi(3);
            let target = if h.on { 1. } else { 0. };
            (h.from + (target - h.from) * eased, k < 1.)
        }
    })
}

/// Records a hover change; false when nothing changed.
fn set_hovered(key: &ElementId, on: bool) -> bool {
    let (now, _) = hover_progress(key);
    HOVER.with(|m| {
        let mut m = m.borrow_mut();
        if m.get(key).is_some_and(|h| h.on == on) || (!on && !m.contains_key(key)) {
            return false;
        }
        m.insert(key.clone(), HoverAnim { on, at: std::time::Instant::now(), from: now });
        true
    })
}

/// A two-state animation keyed like the hover ones (e.g. the side bar folding): progress toward `on`, eased over
/// 160 ms, and whether it is still moving. The first call starts settled.
pub fn transition(key: &ElementId, on: bool) -> (f32, bool) {
    let known = HOVER.with(|m| m.borrow().contains_key(key));
    if !known {
        HOVER.with(|m| m.borrow_mut().insert(key.clone(), HoverAnim { on, at: std::time::Instant::now() - std::time::Duration::from_secs(1), from: on as u8 as f32 }));
    } else {
        set_hovered(key, on);
    }
    hover_progress(key)
}

/// An invisible element that keeps frames coming while an animation runs.
pub fn ticker() -> impl IntoElement {
    gpui::canvas(|_, window, _| window.request_animation_frame(), |_, _, _, _| {}).absolute().size_0()
}

fn is_hovered(key: &ElementId) -> bool {
    HOVER.with(|m| m.borrow().get(key).is_some_and(|h| h.on))
}

/// Animated hover (GPUI's own `.hover()` styles switch at once). Needs an element id; one per element.
pub trait HoverFx: Sized {
    /// Builds the element with its hover progress `p` (0 resting … 1 hovered, eased over 160 ms) so any style
    /// can follow the pointer: colour, lift, shadow, zoom.
    fn hover_anim(self, f: impl FnOnce(Self, f32) -> Self) -> Self;

    /// A soft highlight over the element that fades in and out with the pointer.
    fn hover_fx(self, radius: f32, tint: gpui::Rgba) -> Self {
        self.hover_anim(move |el, p| el.hover_overlay(radius, tint, p))
    }

    /// A card that lifts toward the pointer: rises 3 px, casts a shadow and gets a ring (`ring` colour).
    /// The card's content must fill it (explicit widths): the shadow shows through any gap.
    fn hover_lift(self, radius: f32, ring: gpui::Rgba) -> Self {
        self.hover_anim(move |el, p| el.lift_by(radius, ring, p))
    }

    fn hover_overlay(self, radius: f32, tint: gpui::Rgba, p: f32) -> Self;
    fn lift_by(self, radius: f32, ring: gpui::Rgba, p: f32) -> Self;
}

impl HoverFx for Stateful<Div> {
    fn hover_anim(mut self, f: impl FnOnce(Self, f32) -> Self) -> Self {
        let Some(key) = self.interactivity().element_id.clone() else { return f(self, 0.) };
        let (p, moving) = hover_progress(&key);
        let k = key.clone();
        if self.style().position.is_none() {
            self = self.relative(); // the overlays below are placed against it
        }
        self = self.on_hover(move |h, window, _| {
            if set_hovered(&k, *h) {
                window.refresh();
            }
        });
        self = f(self, p);
        if moving || p > 0. {
            // Keeps frames coming while it animates, and lets go when the pointer is no longer there (an element
            // can disappear under the pointer, e.g. after a click, and come back later).
            self = self.child(
                gpui::canvas(
                    move |bounds, window, _| {
                        if is_hovered(&key) && !bounds.contains(&window.mouse_position()) {
                            set_hovered(&key, false);
                            window.request_animation_frame();
                        } else if moving {
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }
        self
    }

    fn hover_overlay(self, radius: f32, tint: gpui::Rgba, p: f32) -> Self {
        if p <= 0. {
            return self;
        }
        let tint = gpui::Rgba { a: tint.a * p, ..tint };
        self.child(div().absolute().top_0().left_0().size_full().rounded(px(radius)).bg(tint))
    }

    fn lift_by(mut self, radius: f32, ring: gpui::Rgba, p: f32) -> Self {
        if self.style().position != Some(gpui::Position::Absolute) {
            self = self.relative().top(px(-3. * p));
        }
        let el = self.rounded(px(radius));
        if p <= 0. {
            return el;
        }
        el.shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., 0.30 * p),
            offset: gpui::point(px(0.), px(10. * p)),
            blur_radius: px(26. * p),
            spread_radius: px(-6.),
        }])
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded(px(radius))
                .border_2()
                .border_color(gpui::Rgba { a: ring.a * p, ..ring }),
        )
    }
}

/// Free a picture that may still be on screen (a replaced video frame, still or thumbnail).
/// The window is marked for redrawing first: when nothing changed, GPUI presents the last drawn scene again
/// (for a second after any input), and that scene must never point at a freed atlas texture — on Windows
/// that is a panic in directx_atlas.rs. Marked dirty, the window draws a new scene before presenting.
/// Rounded corners for a picture in a rounded box. GPUI clips children to the box's rectangle, not its rounded
/// corners, and a picture filling a box of another shape is drawn larger than the box (cropped), so its own
/// corners are not where the box's are: the square corners showed. This frame in the colour behind the box
/// (`behind`) covers them — put it after the picture in the box, which must be `relative` and
/// `overflow_hidden`, with corners of `radius` and a border of `border` px.
pub fn corner_mask(radius: f32, border: f32, behind: gpui::Rgba) -> gpui::Div {
    use gpui::{div, px, Styled};
    let w = radius.max(1.);
    let o = -(w + border);
    div().absolute().top(px(o)).left(px(o)).right(px(o)).bottom(px(o)).rounded(px(radius + w)).border(px(w)).border_color(behind)
}

pub fn release_image<T: 'static>(old: std::sync::Arc<gpui::RenderImage>, cx: &mut gpui::Context<T>) {
    cx.notify();
    cx.defer(move |cx| cx.drop_image(old, None));
}

/// Mixes `a` toward `b` by `p` (0 = a, 1 = b).
pub fn mix(a: Rgba, b: Rgba, p: f32) -> Rgba {
    let p = p.clamp(0., 1.);
    Rgba { r: a.r + (b.r - a.r) * p, g: a.g + (b.g - a.g) * p, b: a.b + (b.b - a.b) * p, a: a.a + (b.a - a.a) * p }
}

/// A small dark label shown next to an element on hover (`.tooltip(ui::tip("…"))`).
pub struct Tip(SharedString);

impl gpui::Render for Tip {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().px(px(8.)).py(px(4.)).rounded(px(6.)).bg(gpui::rgba(0x1f1f1fee)).text_color(gpui::rgb(0xffffff)).text_size(px(12.)).child(self.0.clone())
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut gpui::Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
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

