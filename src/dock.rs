//! The project's workspace as panels the user can rearrange (core/layout.rs has the rules):
//! - each panel has a title strip; drag it onto another panel and the two swap places,
//! - drag the bars between panels to resize them,
//! - side and bottom panels fold to a thin bar (the arrow on the strip, or click the bar to open it again),
//! - the layout is kept in the settings; 「恢复默认布局」 in the title bar resets it.
//! A panel's strip can carry tabs (the workspace switches 原片 / 成片 / 参考片 there).

use gpui::{div, prelude::*, px, AnyElement, Context, CursorStyle, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, SharedString, Window};

use crate::app::AicutApp;
use crate::core::layout::{Bar, Layout, Rect, Slot};
use crate::theme::Theme;
use crate::ui::{icon, HoverFx as _};

/// Height of a panel's title strip.
pub const STRIP: f32 = 30.;
/// The app's title bar above every page.
const TITLE_BAR: f32 = 44.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageKind {
    /// The open project's one page: left 素材 / 参考片 / 宣传任务, the player, 属性, the timelines.
    Workspace,
}

impl PageKind {
    pub fn key(self) -> &'static str {
        match self {
            PageKind::Workspace => "workspace",
        }
    }

    /// The layout a page starts with (and returns to with 「恢复默认布局」).
    pub fn default_layout(self) -> Layout {
        match self {
            PageKind::Workspace => Layout::new(["side", "player", "inspect", "timeline"], 0.32, 0.24, 0.38),
        }
    }
}

/// One panel of a page: what its strip shows and what is in it.
pub struct Panel {
    pub id: &'static str,
    pub title: SharedString,
    pub icon: &'static str,
    /// Small text at the right of the strip (file name, counts…).
    pub note: Option<SharedString>,
    /// Tabs shown in the strip instead of the title.
    pub tabs: Option<AnyElement>,
    pub body: AnyElement,
}

impl Panel {
    pub fn new(id: &'static str, title: impl Into<SharedString>, icon: &'static str, body: impl IntoElement) -> Self {
        Self { id, title: title.into(), icon, note: None, tabs: None, body: body.into_any_element() }
    }

    pub fn tabs(mut self, tabs: impl IntoElement) -> Self {
        self.tabs = Some(tabs.into_any_element());
        self
    }

    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        let n: SharedString = note.into();
        self.note = (!n.is_empty()).then_some(n);
        self
    }
}

/// What is carried while a panel's strip is dragged.
#[derive(Clone)]
pub struct PanelDrag {
    pub page: PageKind,
    pub panel: &'static str,
    pub title: SharedString,
    pub icon: &'static str,
}

/// A bar between panels being dragged.
#[derive(Clone, Debug)]
pub struct DockDrag {
    pub page: PageKind,
    pub bar: Bar,
    pub start: Layout,
    /// Pointer position (x for side bars, y for the bottom bar) when the drag began.
    pub origin: f32,
}

/// The little card that follows the pointer while a panel is dragged.
struct Ghost {
    title: SharedString,
    icon: &'static str,
    bg: gpui::Rgba,
    fg: gpui::Rgba,
    line: gpui::Rgba,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(12.))
            .h(px(34.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .bg(self.bg)
            .border_1()
            .border_color(self.line)
            .shadow_lg()
            .text_size(px(13.))
            .text_color(self.fg)
            .child(icon(self.icon, 15., self.fg))
            .child(self.title.clone())
            .child(div().text_size(px(12.)).text_color(gpui::Rgba { a: 0.6, ..self.fg }).child(t!("放到另一块面板上互换位置")))
    }
}

/// Size of the page area under the title bar.
pub fn page_size(window: &Window) -> (f32, f32) {
    let s = window.viewport_size();
    (f32::from(s.width), (f32::from(s.height) - TITLE_BAR).max(200.))
}

impl AicutApp {
    /// The page's layout: the saved one if it still fits, else the default.
    pub fn layout(&self, page: PageKind) -> Layout {
        Layout::checked(self.settings.ui.layouts.get(page.key()), &page.default_layout())
    }

    /// Where a panel is on its page (x, y relative to the page area, which starts under the title bar).
    pub fn panel_rect(&self, page: PageKind, panel: &str, window: &Window) -> Rect {
        let (w, h) = page_size(window);
        let l = self.layout(page);
        let r = l.rects(w, h);
        l.slot_of(panel).map(|s| r[s as usize]).unwrap_or(Rect { x: 0., y: 0., w, h })
    }

    fn set_layout(&mut self, page: PageKind, l: Layout, save: bool, cx: &mut Context<Self>) {
        if l == page.default_layout() {
            self.settings.ui.layouts.remove(page.key());
        } else {
            self.settings.ui.layouts.insert(page.key().to_string(), l);
        }
        if save {
            self.persist_settings();
        }
        cx.notify();
    }

    pub fn swap_panels(&mut self, page: PageKind, a: &str, b: &str, cx: &mut Context<Self>) {
        let mut l = self.layout(page);
        if l.swap(a, b) {
            log::info!("layout {}: {:?}", page.key(), l.panels);
            self.set_layout(page, l, true, cx);
        }
    }

    pub fn fold_panel(&mut self, page: PageKind, slot: Slot, cx: &mut Context<Self>) {
        let mut l = self.layout(page);
        l.toggle_fold(slot);
        self.set_layout(page, l, true, cx);
    }

    /// Whether the page differs from its default layout (the title bar then offers 「恢复默认布局」).
    pub fn layout_changed(&self, page: PageKind) -> bool {
        self.layout(page) != page.default_layout()
    }

    pub fn reset_layout(&mut self, page: PageKind, cx: &mut Context<Self>) {
        self.set_layout(page, page.default_layout(), true, cx);
    }

    fn drag_bar_to(&mut self, pos: gpui::Point<gpui::Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(d) = self.dock_drag.clone() else { return };
        let (w, h) = page_size(window);
        let at = if d.bar == Bar::Bottom { f32::from(pos.y) } else { f32::from(pos.x) };
        let l = Layout::dragged(&d.start, d.bar, at - d.origin, w, h);
        self.set_layout(d.page, l, false, cx);
    }

    fn end_bar_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.dock_drag.take() {
            let l = self.layout(d.page);
            log::info!("layout {} resized: left {:.3} right {:.3} bottom {:.3}", d.page.key(), l.left, l.right, l.bottom);
            self.persist_settings();
            cx.notify();
        }
    }
}

/// The page: its panels in their slots, with the bars between them.
pub fn render(app: &AicutApp, page: PageKind, mut panels: Vec<Panel>, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<gpui::Div> {
    let (w, h) = page_size(window);
    let l = app.layout(page);
    let rects = l.rects(w, h);
    let mut root = div()
        .id(SharedString::from(format!("dock-{}", page.key())))
        .relative()
        .size_full()
        .bg(t.chrome)
        .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
            if this.dock_drag.is_some() {
                this.drag_bar_to(e.position, window, cx);
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_bar_drag(cx)))
        .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_bar_drag(cx)));
    for slot in Slot::ALL {
        let id = l.panel(slot).to_string();
        let Some(i) = panels.iter().position(|p| p.id == id) else { continue };
        let p = panels.swap_remove(i);
        root = root.child(frame(page, slot, l.is_folded(slot), p, rects[slot as usize], t, cx));
    }
    for (i, (bar, r, active)) in l.bars(w, h).into_iter().enumerate() {
        root = root.child(bar_el(app, page, i, bar, r, active, t, cx));
    }
    root
}

fn frame(page: PageKind, slot: Slot, folded: bool, p: Panel, r: Rect, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<gpui::Div> {
    let me = p.id;
    let drag = PanelDrag { page, panel: p.id, title: p.title.clone(), icon: p.icon };
    let ghost = (t.pop_bg, t.text, t.pop_line);
    let start_drag = move |d: &PanelDrag, _: gpui::Point<gpui::Pixels>, _: &mut Window, cx: &mut gpui::App| {
        cx.new(|_| Ghost { title: d.title.clone(), icon: d.icon, bg: ghost.0, fg: ghost.1, line: ghost.2 })
    };
    let fold_icon = match (slot, folded) {
        (Slot::Left, false) | (Slot::Right, true) => "chev_left",
        (Slot::Right, false) | (Slot::Left, true) => "chev_right",
        (Slot::Bottom, false) => "chev_down",
        _ => "chev_up",
    };
    let fold_btn = div()
        .id(SharedString::from(format!("fold-{}-{me}", page.key())))
        .size(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover_fx(6., t.hover_tint)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, _, cx| this.fold_panel(page, slot, cx)))
        .child(icon(fold_icon, 15., t.text3));

    let mut el = div()
        .id(SharedString::from(format!("panel-{}-{me}", page.key())))
        .absolute()
        .left(px(r.x))
        .top(px(r.y))
        .w(px(r.w))
        .h(px(r.h))
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(t.panel);

    if folded && slot != Slot::Bottom {
        // a thin bar: open arrow, the panel's icon and its name written top to bottom
        let mut name = div().flex().flex_col().items_center().text_size(px(12.)).text_color(t.text2);
        for ch in p.title.chars() {
            name = name.child(ch.to_string());
        }
        el = el.child(
            div()
                .id(SharedString::from(format!("folded-{}-{me}", page.key())))
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .pt(px(6.))
                .cursor_pointer()
                .hover_fx(0., t.hover_tint)
                .on_click(cx.listener(move |this, _, _, cx| this.fold_panel(page, slot, cx)))
                .on_drag(drag.clone(), start_drag)
                .child(div().size(px(24.)).flex().items_center().justify_center().child(icon(fold_icon, 15., t.text3)))
                .child(icon(p.icon, 16., t.text2))
                .child(name),
        );
    } else {
        let strip = div()
            .id(SharedString::from(format!("strip-{}-{me}", page.key())))
            .h(px(STRIP))
            .flex_none()
            .pl(px(8.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(6.))
            .bg(t.chrome)
            .border_b_1()
            .border_color(t.line)
            .cursor(CursorStyle::OpenHand)
            .hover_anim(|d, p| d.bg(crate::ui::mix(t.chrome, t.raised, p)))
            .on_drag(drag.clone(), start_drag)
            .child(icon("grip", 14., t.text3))
            .map(|d| match p.tabs {
                Some(tabs) => d.child(tabs),
                None => d
                    .child(icon(p.icon, 14., t.text2))
                    .child(div().flex_none().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.text2).child(p.title.clone())),
            })
            .child(div().flex_1().min_w_0().pl(px(6.)).text_size(px(12.)).text_color(t.text3).truncate().children(p.note.clone()))
            .when(slot != Slot::Center, |d| d.child(fold_btn));
        el = el.child(strip);
        if !folded {
            el = el.child(div().flex_1().min_h_0().w_full().flex().flex_col().overflow_hidden().child(p.body));
        }
    }
    // drop target over the whole panel: lights up while another panel is dragged over it
    el.child(
        div()
            .id(SharedString::from(format!("drop-{}-{me}", page.key())))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .drag_over::<PanelDrag>(move |s, d, _, _| {
                if d.panel == me {
                    s
                } else {
                    s.bg(gpui::Rgba { a: 0.14, ..t_accent(d) }).border_2().border_color(t_accent(d))
                }
            })
            .on_drop(cx.listener(move |this, d: &PanelDrag, _, cx| {
                if d.page == page && d.panel != me {
                    this.swap_panels(page, d.panel, me, cx);
                }
            })),
    )
}

/// Accent colour for the drop highlight (the same in both themes).
fn t_accent(_: &PanelDrag) -> gpui::Rgba {
    gpui::rgb(0x3b82f6)
}

#[allow(clippy::too_many_arguments)]
fn bar_el(app: &AicutApp, page: PageKind, i: usize, bar: Bar, r: Rect, active: bool, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<gpui::Div> {
    let dragging = app.dock_drag.as_ref().is_some_and(|d| d.page == page && d.bar == bar);
    let vertical = bar != Bar::Bottom;
    let accent = t.accent;
    let idle = t.line;
    let el = div()
        .id(SharedString::from(format!("bar-{}-{i}", page.key())))
        .absolute()
        .left(px(r.x))
        .top(px(r.y))
        .w(px(r.w))
        .h(px(r.h))
        .flex()
        .items_center()
        .justify_center();
    if !active {
        return el;
    }
    el.cursor(if vertical { CursorStyle::ResizeLeftRight } else { CursorStyle::ResizeUpDown })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                let origin = if vertical { f32::from(e.position.x) } else { f32::from(e.position.y) };
                this.dock_drag = Some(DockDrag { page, bar, start: this.layout(page), origin });
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .hover_anim(move |d, p| {
            let p = if dragging { 1. } else { p };
            let line = crate::ui::mix(idle, accent, p);
            let thick = 1. + 2. * p;
            d.child(if vertical { div().w(px(thick)).h_full().bg(line) } else { div().h(px(thick)).w_full().bg(line) })
        })
}
