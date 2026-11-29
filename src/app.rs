//! Root view: owns navigation state and the theme, draws the window chrome and the current screen.

use gpui::{div, prelude::*, px, Context, Div, ExternalPaths, FontWeight, IntoElement, MouseButton, Render, Subscription, Window, WindowControlArea};

use crate::core::media::Tools;
use crate::core::model::{Project, ProjectSummary};
use crate::core::store::{Settings, Store};
use crate::project_ops::{Inputs, Notice};

use crate::screens::{home, settings, workflow};
use crate::ui::HoverFx as _;
use crate::theme::{ui_font, Theme, ThemeMode};
use crate::ui::{icon, logo};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeTab {
    Home,
    Projects,
    Library,
}

impl HomeTab {
    pub fn title(self) -> &'static str {
        match self {
            HomeTab::Home => "首页",
            HomeTab::Projects => "我的项目",
            HomeTab::Library => "素材库",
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
            Step::Assets => "素材",
            Step::Reference => "参考片复刻",
            Step::Editor => "剪辑",
            Step::Export => "导出",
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
    Library,
    Export,
    Ai,
    Keys,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    None,
    AvatarMenu,
    Settings(SettingsCat),
    /// 任务中心 drawer.
    Tasks,
    /// 从抖音链接导入.
    LinkImport,
    /// 关键词搜索 (抖音 / 正版素材库).
    Find,
    /// Confirm AI 分析 and its price.
    Analyze,
    /// 按提示词出初剪.
    PromptCut,
    /// 新建宣传片: name and place of the project folder.
    NewProject,
    /// The project menu under the project name in the title bar.
    ProjectMenu,
}

pub struct AicutApp {
    pub mode: ThemeMode,
    pub page: Page,
    pub overlay: Overlay,

    // ---- real data (see project_ops.rs)
    pub store: Store,
    pub settings: Settings,
    pub tools: Option<Tools>,
    pub tools_error: Option<String>,
    pub projects: Vec<ProjectSummary>,
    /// The open project; None while the built-in demo is shown.
    pub project: Option<Project>,
    pub sel_asset: Option<String>,
    pub sel_segment: Option<String>,
    pub query: String,
    /// Project id being renamed on the 我的项目 page.
    pub renaming: Option<String>,
    pub inputs: Option<Inputs>,
    pub analyzing: bool,
    /// A first cut is being planned.
    pub generating: bool,
    /// Result of 测试连接: Ok(message) / Err(message).
    pub api_status: Option<Result<String, String>>,
    pub notice: Option<Notice>,
    pub subs: Vec<Subscription>,
    /// Real editor state (editor_ops.rs).
    pub ed: crate::editor_ops::EditState,
    pub editor_focus: gpui::FocusHandle,
    /// Real export dialog state.
    pub xp: crate::screens::export_real::ExportUi,
    pub rf: crate::reference_ops::RefState,
    /// 素材库 (library_ops.rs).
    pub lib: crate::library_ops::LibState,
    /// Online footage, downloads, 任务中心, account (online_ops.rs).
    pub online: crate::online_ops::OnlineState,
    /// 按提示词出初剪 (prompt_cut.rs).
    pub pc: crate::prompt_cut::PromptCut,
    /// Project 素材 page: 0 项目素材, 1 提取的片段.
    pub asset_tab: usize,
    /// In-app updates (update_ops.rs).
    pub up: crate::update_ops::UpdateState,
    /// 「跟随系统」: dark / light follows Windows' app mode.
    pub follow_system: bool,
    /// A folder is being moved (设置 · 更改).
    pub moving_location: bool,
    /// 新建宣传片 dialog.
    pub np: crate::project_ops::NewProject,
    /// A bar between workflow panels being dragged (dock.rs).
    pub dock_drag: Option<crate::dock::DockDrag>,
    /// 素材页 原片回看 / 原片时间线 (source_ops.rs).
    pub src: crate::source_ops::SourceView,
}

impl AicutApp {
    pub fn new(mode: Option<ThemeMode>, page: Page, overlay: Overlay, editor_focus: gpui::FocusHandle) -> Self {
        let store = match std::env::var_os("AICUT_HOME") {
            Some(home) => {
                let h = std::path::PathBuf::from(home);
                Store::at(h.join("Projects"), h.join("cache"), h.join("settings.json"))
            }
            None => Store::default_locations(),
        };
        let settings = store.load_settings();
        let mode = mode.unwrap_or(if settings.theme == "light" { ThemeMode::Light } else { ThemeMode::Dark });
        let tools = Tools::locate();
        if let Ok(t) = &tools {
            log::info!("ffmpeg: {} ({})", t.ffmpeg.display(), t.version().unwrap_or_default());
        }
        let mut app = Self {
            lib: Default::default(),
            online: Default::default(),
            pc: Default::default(),
            asset_tab: 0,
            up: Default::default(),
            follow_system: false,
            moving_location: false,
            np: Default::default(),
            dock_drag: None,
            src: Default::default(),
            ed: Default::default(),
            xp: Default::default(),
            rf: Default::default(),
            editor_focus,
            mode,
            page,
            overlay,
            store,
            settings,
            tools: tools.as_ref().ok().cloned(),
            tools_error: tools.err().map(|e| format!("{e:#}")),
            projects: Vec::new(),
            project: None,
            sel_asset: None,
            sel_segment: None,
            query: String::new(),
            renaming: None,
            inputs: None,
            analyzing: false,
            generating: false,
            api_status: None,
            notice: None,
            subs: Vec::new(),
        };
        app.open_library();
        app.restore_tasks();
        app
    }

    pub fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.stop_play(cx);
        self.stop_ref_play(cx);
        self.src_stop(cx);
        // let go of the file (Windows keeps it locked while libmpv has it open)
        self.src.mpv = None;
        if page == Page::Workflow(Step::Assets) && self.page != page {
            // 原片回看 starts on the selected segment's picture
            if let Some(id) = self.sel_segment.clone() {
                self.src_select(&id, cx);
            }
        }
        if page == Page::Workflow(Step::Reference) && self.page != page {
            self.request_ref_still(cx);
        }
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
        self.follow_system = false;
        self.persist_settings();
        self.retheme_inputs(cx);
        cx.notify();
    }

    /// 「跟随系统」: take the window's light / dark appearance now and whenever Windows changes it.
    pub fn follow_system_theme(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.follow_system = true;
        self.mode = mode_of(window.appearance());
        self.persist_settings();
        self.retheme_inputs(cx);
        cx.notify();
    }

    /// Called when Windows switches between light and dark.
    pub fn appearance_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.follow_system {
            let m = mode_of(window.appearance());
            if m != self.mode {
                self.mode = m;
                self.retheme_inputs(cx);
                cx.notify();
            }
        }
    }

    fn titlebar(&self, window: &Window, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let left = div()
            .w(px(420.))
            .h_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(16.))
            // the logo is the way home (from any page)
            .child(
                div()
                    .id("tb-home")
                    .h(px(32.))
                    .px(px(6.))
                    .ml(px(-6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    // a click here, not a title bar drag (Windows)
                    .occlude()
                    .tooltip(crate::ui::tip("回到首页"))
                    .hover_anim(|d, p| {
                        d.hover_overlay(7., t.hover_tint, p)
                            .child(logo(22. + 2. * p))
                            .child(div().text_size(px(15.)).font_weight(FontWeight::BOLD).child("AICut"))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        log::info!("home from the title bar");
                        this.go(Page::Home(HomeTab::Home), cx)
                    })),
            )
            .when_some(self.project.as_ref().filter(|_| matches!(self.page, Page::Workflow(_))), |d, p| {
                let open = self.overlay == Overlay::ProjectMenu;
                let name: gpui::AnyElement = if self.renaming.as_deref() == Some(p.id.as_str()) {
                    // 重命名 from the menu: the name becomes an input right here (Enter saves, Esc cancels)
                    div().w(px(240.)).occlude().child(crate::screens::assets_real::input_box(&self.inputs().rename, 30., window, cx, t)).into_any_element()
                } else {
                    div()
                        .id("tb-project")
                        .h(px(30.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(7.))
                        .cursor_pointer()
                        // a click here, not a title bar drag (Windows)
                        .occlude()
                        .when(open, |d| d.bg(t.raised))
                        .hover_anim(|d, k| {
                            d.hover_overlay(7., t.hover_tint, k)
                                .child(div().max_w(px(240.)).truncate().font_weight(FontWeight::MEDIUM).text_size(px(13.)).child(p.name.clone()))
                                .child(icon(if open { "chev_up" } else { "chev_down" }, 14., crate::ui::mix(t.text3, t.text, k)))
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = if this.overlay == Overlay::ProjectMenu { Overlay::None } else { Overlay::ProjectMenu };
                            if next == Overlay::ProjectMenu {
                                log::info!("project menu");
                                this.refresh_projects();
                            }
                            this.open(next, cx)
                        }))
                        .into_any_element()
                };
                d.child(div().text_color(t.text3).child("/")).child(name)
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
                    .occlude() // a click here, not a title bar drag
                    .hover_anim(move |d, p| if on { d } else { d.text_color(crate::ui::mix(color, t.text, p)).border_color(gpui::Rgba { a: 0.45 * p, ..t.accent }) })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if step == Step::Export {
                            this.open_export(cx)
                        } else {
                            this.go(Page::Workflow(step), cx)
                        }
                    }));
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

        let mut right = div().w(px(480.)).h_full().flex().items_center().justify_end().gap(px(12.));
        if let Page::Workflow(step) = self.page {
            // the page's panels were moved or resized: one click puts them back
            let dock_page = match step {
                Step::Assets => Some(crate::dock::PageKind::Assets),
                Step::Reference => Some(crate::dock::PageKind::Reference),
                Step::Editor => Some(crate::dock::PageKind::Editor),
                Step::Export => None,
            };
            if let Some(pk) = dock_page.filter(|pk| self.project.is_some() && self.layout_changed(*pk)) {
                right = right.child(
                    div()
                        .id("reset-layout")
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .text_color(t.text2)
                        .cursor_pointer()
                        .occlude()
                        .hover_fx(6., t.hover_tint)
                        .on_click(cx.listener(move |this, _, _, cx| this.reset_layout(pk, cx)))
                        .child(icon("layout", 14., t.text2))
                        .child("恢复默认布局"),
                );
            }
            right = right.child(div().text_size(px(12.)).text_color(t.text3).child("已自动保存"));
        }
        right = right.child(crate::screens::online::titlebar_items(self, t, cx));
        if self.page == Page::Workflow(Step::Editor) {
            right = right.child(
                crate::ui::button("tb-export", "导出", Some("download"), crate::ui::BtnKind::Primary, crate::ui::BtnSize::Sm, t)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.open_export(cx))),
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
            .on_mouse_down(MouseButton::Left, |e, window, cx| {
                if e.click_count >= 2 {
                    // no double-click maximize: Windows only toggles it when nobody handled the press
                    cx.stop_propagation();
                } else if cfg!(not(target_os = "windows")) {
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
        let (tint, fg) = (t.hover_tint, t.text3);
        div()
            .id(id)
            .w(px(46.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            // The title bar under it is the drag area: without this GPUI would report the title bar to Windows
            // (it checks parents first) and the button would act like the title bar.
            .occlude()
            .window_control_area(area)
            .hover_anim(move |d, p| {
                let colour = if close { crate::ui::mix(fg, gpui::rgb(0xffffff), p) } else { crate::ui::mix(fg, t.text, p) };
                let d = if close { d.bg(gpui::Rgba { a: p, ..gpui::rgb(0xe81123) }) } else { d.hover_overlay(0., tint, p) };
                d.child(icon(name, if name == "square" { 13. } else { 15. }, colour))
            })
            // On Windows the system runs these (GPUI hit-tests them as HTMINBUTTON / HTMAXBUTTON / HTCLOSE and
            // acts on the release); elsewhere we do.
            .when(cfg!(not(target_os = "windows")), |d| {
                d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(move |_, window, cx| match area {
                    WindowControlArea::Min => window.minimize_window(),
                    WindowControlArea::Max => window.zoom_window(),
                    WindowControlArea::Close => cx.quit(),
                    _ => {}
                })
            })
    };
    div()
        .h_full()
        .flex()
        .child(btn("win-min", "minus", WindowControlArea::Min, false))
        .child(btn("win-max", "square", WindowControlArea::Max, false))
        .child(btn("win-close", "x", WindowControlArea::Close, true))
}

impl Render for AicutApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(self.mode);
        // In the editor the keyboard belongs to it (Space, Delete, arrows) unless an input has it.
        if self.overlay == Overlay::NewProject && std::mem::take(&mut self.np.focus) {
            let h = gpui::Focusable::focus_handle(self.inputs().new_name.read(cx), cx);
            window.focus(&h);
        }
        let keyboard_page = matches!(self.page, Page::Workflow(Step::Assets | Step::Editor | Step::Reference));
        if keyboard_page && self.project.is_some() && self.overlay == Overlay::None && window.focused(cx).is_none() {
            window.focus(&self.editor_focus);
        }
        let body = match self.page {
            Page::Home(tab) => home::render(self, tab, window, &t, cx).into_any_element(),
            Page::Workflow(step) => workflow::render(self, step, window, &t, cx).into_any_element(),
        };
        let overlay = match self.overlay {
            Overlay::None => None,
            Overlay::AvatarMenu => Some(home::avatar_menu(self, &t, cx).into_any_element()),
            Overlay::ProjectMenu => Some(home::project_menu(self, &t, cx).into_any_element()),
            Overlay::Settings(cat) => Some(settings::render(self, cat, window, &t, cx).into_any_element()),
            Overlay::Tasks => Some(crate::screens::online::tasks_drawer(self, &t, cx).into_any_element()),
            Overlay::LinkImport => Some(crate::screens::online::link_dialog(self, window, &t, cx).into_any_element()),
            Overlay::Find => Some(crate::screens::online::find_dialog(self, window, &t, cx).into_any_element()),
            Overlay::Analyze => Some(crate::screens::online::analyze_dialog(self, &t, cx).into_any_element()),
            Overlay::PromptCut => Some(crate::screens::prompt_cut::render(self, window, &t, cx).into_any_element()),
            Overlay::NewProject => Some(home::new_project_dialog(self, window, &t, cx).into_any_element()),
        };
        let notice = self.notice.clone().map(|n| {
            div()
                .absolute()
                .bottom(px(24.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .max_w(px(720.))
                        .px(px(16.))
                        .py(px(10.))
                        .rounded(px(10.))
                        .bg(t.pop_bg)
                        .border_1()
                        .border_color(if n.error { t.amber } else { t.pop_line })
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(13.))
                        .child(crate::ui::icon(if n.error { "alert" } else { "check_circle" }, 16., if n.error { t.amber } else { t.green }))
                        .child(n.text)
                        .when(n.tasks, |d| {
                            d.child(
                                div()
                                    .id("notice-tasks")
                                    .ml(px(6.))
                                    .cursor_pointer().hover_fx(6., t.hover_tint)
                                    .text_color(t.accent)
                                    .child("查看")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.notice = None;
                                        this.open(Overlay::Tasks, cx);
                                    })),
                            )
                        })
                        .when(n.install, |d| {
                            d.child(
                                div()
                                    .id("notice-install")
                                    .ml(px(6.))
                                    .cursor_pointer().hover_fx(6., t.hover_tint)
                                    .text_color(t.accent)
                                    .child("重启安装")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.notice = None;
                                        this.install_update(cx);
                                    })),
                            )
                        }),
                )
        });
        div()
            .id("root")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(t.bg)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                // On 参考片复刻 without a reference yet, a dropped video becomes the reference.
                let wants_ref = this.page == Page::Workflow(Step::Reference) && this.project.as_ref().is_some_and(|p| p.reference.is_none());
                let video = paths.paths().iter().find(|f| crate::core::model::kind_for_path(f) == Some(crate::core::model::AssetKind::Video)).cloned();
                match video.filter(|_| wants_ref) {
                    Some(v) => this.set_reference_file(v, cx),
                    // dropped on a home page → the 素材库; inside a project → the library and the project
                    None if matches!(this.page, Page::Home(_)) => {
                        this.lib_import(paths.paths().to_vec(), false, cx);
                        this.go_library(cx);
                    }
                    None => this.import_paths(paths.paths().to_vec(), cx),
                }
            }))
            .text_color(t.text)
            .font_family(ui_font())
            .text_size(px(13.))
            .child(self.titlebar(window, &t, cx))
            .child(div().flex_1().min_h_0().flex().child(body))
            .children(overlay)
            .children(notice)
    }
}

pub fn mode_of(a: gpui::WindowAppearance) -> ThemeMode {
    match a {
        gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => ThemeMode::Light,
        _ => ThemeMode::Dark,
    }
}
