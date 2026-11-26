//! Root view: owns navigation state and the theme, draws the window chrome and the current screen.

use gpui::{div, prelude::*, px, Context, Div, FontWeight, IntoElement, MouseButton, Render, Window, WindowControlArea};

use crate::screens::{home, settings, workflow};
use crate::theme::{ui_font, Theme, ThemeMode};
use crate::ui::{icon, logo};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeTab {
    Home,
    Projects,
    Refs,
    Cloud,
    Brand,
    Help,
}

impl HomeTab {
    pub fn title(self) -> &'static str {
        match self {
            HomeTab::Home => "首页",
            HomeTab::Projects => "我的项目",
            HomeTab::Refs => "参考片库",
            HomeTab::Cloud => "云端素材",
            HomeTab::Brand => "品牌资料",
            HomeTab::Help => "帮助与反馈",
        }
    }
}

/// The four workflow steps shown in the title bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Assets = 1,
    Reference = 2,
    Editor = 3,
    Export = 4,
}

impl Step {
    pub const ALL: [Step; 4] = [Step::Assets, Step::Reference, Step::Editor, Step::Export];
    pub fn title(self) -> &'static str {
        match self {
            Step::Assets => "素材与宣传任务",
            Step::Reference => "参考片复刻",
            Step::Editor => "初剪编辑台",
            Step::Export => "成片导出",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home(HomeTab),
    Workflow(Step),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsCat {
    General,
    Edit,
    Ai,
    Export,
    Perf,
    Keys,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    None,
    AvatarMenu,
    Settings(SettingsCat),
}

pub struct AicutApp {
    pub mode: ThemeMode,
    pub page: Page,
    pub overlay: Overlay,
    /// 素材页: selected search result, and which results are marked 必用镜头.
    pub asset_sel: usize,
    pub pinned: [bool; 3],
    /// 参考片页: which candidate fills the missing shot, and whether it was adopted.
    pub gap_choice: crate::screens::reference_page::GapChoice,
    pub gap_adopted: bool,
    /// 编辑台 state.
    pub editor: crate::screens::editor_page::EditorState,
    /// 导出 dialog state.
    pub export: crate::screens::export_page::ExportState,
}

impl AicutApp {
    pub fn new(mode: ThemeMode, page: Page, overlay: Overlay) -> Self {
        Self {
            mode,
            page,
            overlay,
            asset_sel: 0,
            pinned: [false; 3],
            gap_choice: crate::screens::reference_page::GapChoice::Ai,
            gap_adopted: false,
            editor: Default::default(),
            export: Default::default(),
        }
    }

    pub fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.overlay = Overlay::None;
        cx.notify();
    }

    pub fn open(&mut self, overlay: Overlay, cx: &mut Context<Self>) {
        self.overlay = overlay;
        cx.notify();
    }

    pub fn set_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    fn titlebar(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let left = div()
            .w(px(420.))
            .h_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(16.))
            .child(logo(22.))
            .child(div().text_size(px(15.)).font_weight(FontWeight::BOLD).child("AICut"))
            .when(matches!(self.page, Page::Workflow(_)), |d| {
                d.child(div().text_color(t.text3).child("/"))
                    .child(div().font_weight(FontWeight::MEDIUM).text_size(px(13.)).child("RIDGE 随行咖啡套装"))
                    .child(icon("chev_down", 14., t.text3))
            });

        let mut mid = div().flex_1().h_full().flex().justify_center().gap(px(28.));
        if let Page::Workflow(cur) = self.page {
            for step in Step::ALL {
                let n = step as u8;
                let done = (step as u8) < (cur as u8);
                let on = step == cur;
                let color = if on { t.text } else if done { t.text2 } else { t.text3 };
                let mut s = div()
                    .id(("step", n as usize))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pt(px(2.))
                    .border_b_2()
                    .border_color(if on { t.accent } else { gpui::transparent_black().into() })
                    .text_size(px(13.))
                    .text_color(color)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.go(Page::Workflow(step), cx)));
                if on {
                    s = s.font_weight(FontWeight::SEMIBOLD);
                }
                s = if done { s.child(icon("check", 13., color)) } else { s.child(div().text_size(px(12.)).child(n.to_string())) };
                s = s.child(step.title());
                if step == Step::Reference {
                    s = s.child(div().text_size(px(12.)).text_color(t.text3).child("· 可选"));
                }
                mid = mid.child(s);
            }
        }

        let mut right = div().w(px(420.)).h_full().flex().items_center().justify_end().gap(px(16.));
        if matches!(self.page, Page::Workflow(_)) {
            right = right.child(div().text_size(px(12.)).text_color(t.text3).child("已自动保存"));
        }
        if self.page == Page::Workflow(Step::Editor) {
            right = right.child(
                crate::ui::button("tb-export", "导出", Some("download"), crate::ui::BtnKind::Primary, crate::ui::BtnSize::Sm, t)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.go(Page::Workflow(Step::Export), cx))),
            );
        }
        right = right.child(window_controls(t));

        // On Windows the empty title bar area is the native drag region; on Linux we start the move ourselves.
        div()
            .id("titlebar")
            .h(px(44.))
            .w_full()
            .flex_none()
            .flex()
            .bg(t.chrome)
            .border_b_1()
            .border_color(t.line)
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |_, window, _| {
                if cfg!(not(target_os = "windows")) {
                    window.start_window_move();
                }
            })
            .child(left)
            .child(mid)
            .child(right)
    }
}

fn window_controls(t: &Theme) -> Div {
    let btn = |id: &'static str, name: &'static str, area: WindowControlArea, close: bool| {
        let hover = if close { gpui::rgb(0xe81123) } else { t.raised };
        div()
            .id(id)
            .w(px(46.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(t.text3)
            .hover(move |s| s.bg(hover))
            .window_control_area(area)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                if cfg!(not(target_os = "windows")) {
                    match area {
                        WindowControlArea::Min => window.minimize_window(),
                        WindowControlArea::Max => window.zoom_window(),
                        WindowControlArea::Close => cx.quit(),
                        _ => {}
                    }
                }
            })
            .child(icon(name, if name == "square" { 13. } else { 15. }, t.text3))
    };
    div()
        .h_full()
        .flex()
        .child(btn("win-min", "minus", WindowControlArea::Min, false))
        .child(btn("win-max", "square", WindowControlArea::Max, false))
        .child(btn("win-close", "x", WindowControlArea::Close, true))
}

impl Render for AicutApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(self.mode);
        let body = match self.page {
            Page::Home(tab) => home::render(self, tab, &t, cx).into_any_element(),
            Page::Workflow(step) => workflow::render(self, step, &t, cx).into_any_element(),
        };
        let overlay = match self.overlay {
            Overlay::None => None,
            Overlay::AvatarMenu => Some(home::avatar_menu(self, &t, cx).into_any_element()),
            Overlay::Settings(cat) => Some(settings::render(self, cat, &t, cx).into_any_element()),
        };
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(t.bg)
            .text_color(t.text)
            .font_family(ui_font())
            .text_size(px(13.))
            .child(self.titlebar(&t, cx))
            .child(div().flex_1().min_h_0().flex().child(body))
            .children(overlay)
    }
}
