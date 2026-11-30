//! Root view: owns navigation state and the theme, draws the window chrome and the current screen.

use gpui::{div, prelude::*, px, Context, Div, ExternalPaths, FontWeight, IntoElement, MouseButton, Render, Subscription, Window, WindowControlArea};

use crate::core::media::Tools;
use crate::core::model::{Project, ProjectSummary};
use crate::core::store::{Settings, Store};
use crate::project_ops::{Inputs, Notice};

use crate::screens::{home, settings, workspace};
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
            HomeTab::Home => t!("首页"),
            HomeTab::Projects => t!("我的项目"),
            HomeTab::Library => t!("素材库"),
        }
    }
}

/// What the project's one workspace page is looking at: its player, bottom and right panels follow it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// 成片: the cut, the 剪辑时间线 and the selected clip's properties.
    Edit,
    /// 原片: a file of the project, its 原片时间线 and the selected segment.
    Source,
    /// 参考片: the reference video, 分镜对照 and the selected shot.
    Reference,
}

/// Tabs of the workspace's left panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideTab {
    Assets,
    /// 音频, 文本, 转场, 滤镜: as in 剪映, they work on the cut.
    Audio,
    Text,
    Transition,
    Filter,
    Reference,
    Brief,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home(HomeTab),
    /// The open project: everything on one page (素材, 原片切分, 参考片, 剪辑; 导出 is a dialog over it).
    Workspace,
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
    /// 菜单 in the project's title bar (file, edit, settings), like 剪映's.
    ProjectMenu,
    /// 布局 in the project's title bar: show / hide the panels, put them back.
    LayoutMenu,
    /// 导出 (settings, progress, result) over the workspace.
    Export,
    /// Right-click menu of a file in the 素材 tab (`asset_menu` says which file and where).
    AssetMenu,
    /// 裁剪 for the selected clip (editor_ops::CropEdit).
    Crop,
    /// 封面 of the export.
    Cover,
}

pub struct AicutApp {
    pub mode: ThemeMode,
    pub page: Page,
    /// The workspace's view (原片 / 成片 / 参考片) and its left panel's tab.
    pub focus: Focus,
    pub side_tab: SideTab,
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
    /// Dragging the 首页 side bar's edge: its width and the pointer's x when the drag began.
    pub sidebar_drag: Option<(f32, f32)>,
    /// 素材页 原片回看 / 原片时间线 (source_ops.rs).
    pub src: crate::source_ops::SourceView,
    /// The file a right-click menu is open for, and where the click was (window coordinates).
    pub asset_menu: Option<(String, gpui::Point<gpui::Pixels>)>,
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
        crate::i18n::set(settings.language);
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
            sidebar_drag: None,
            src: Default::default(),
            asset_menu: None,
            ed: Default::default(),
            xp: Default::default(),
            rf: Default::default(),
            editor_focus,
            mode,
            page,
            focus: Focus::Source,
            side_tab: SideTab::Assets,
            overlay,
            store,
            settings,
            tools: tools.as_ref().ok().cloned(),
            tools_error: tools.err().map(|e| format!("{e:#}")),
            projects: Vec::new(),
            project: None,
            sel_asset: None,
            sel_segment: None,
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
        if page == Page::Workspace {
            let f = self.focus;
            return self.work(f, cx);
        }
        self.stop_all_playback(cx);
        self.page = page;
        self.overlay = Overlay::None;
        cx.notify();
    }

    /// Stop every player (cut, original, reference) and let go of the file libmpv has open (Windows keeps
    /// it locked while it is).
    pub fn stop_all_playback(&mut self, cx: &mut Context<Self>) {
        self.stop_play(cx);
        self.stop_ref_play(cx);
        self.src_stop(cx);
        // closed here and now (not on a thread): the caller may be about to move or delete the file
        self.src.mpv = None;
        self.src.mpv_opening = None;
    }

    /// The open project has a reference taken apart into shots.
    pub fn has_reference(&self) -> bool {
        self.project.as_ref().and_then(|p| p.reference.as_ref()).is_some_and(|r| !r.shots.is_empty())
    }

    /// Where a project opens: on the cut when there is one, else on its footage.
    pub fn default_focus(&self) -> Focus {
        if self.project.as_ref().is_some_and(|p| !p.timeline.clips.is_empty()) {
            Focus::Edit
        } else {
            Focus::Source
        }
    }

    /// Show the project's workspace looking at `focus`: 成片 (the cut), 原片 (the selected footage) or 参考片.
    /// What plays stops when the view changes. 参考片 without a reference opens the 参考片 tab to add one.
    pub fn work(&mut self, mut focus: Focus, cx: &mut Context<Self>) {
        let inside = self.page == Page::Workspace;
        if focus == Focus::Reference && !self.has_reference() {
            self.side_tab = SideTab::Reference;
            focus = if inside && self.focus != Focus::Reference { self.focus } else { self.default_focus() };
        } else if focus == Focus::Reference {
            self.side_tab = SideTab::Reference;
        } else if self.side_tab == SideTab::Reference && self.has_reference() {
            // leaving the reference: its tab goes with it
            self.side_tab = SideTab::Assets;
        }
        if !inside || self.focus != focus {
            self.stop_all_playback(cx);
            match focus {
                // 原片回看 starts on the selected segment's picture
                Focus::Source => {
                    if let Some(id) = self.sel_segment.clone() {
                        self.src_select(&id, cx);
                    }
                }
                Focus::Reference => self.request_ref_still(cx),
                Focus::Edit => {}
            }
            log::info!("workspace: {focus:?}");
        }
        self.page = Page::Workspace;
        self.focus = focus;
        self.overlay = Overlay::None;
        cx.notify();
    }

    /// A project was just opened or created: its workspace from a clean start, looking at `focus`.
    pub fn enter_workspace(&mut self, focus: Focus, cx: &mut Context<Self>) {
        self.stop_all_playback(cx);
        self.page = Page::Home(HomeTab::Home);
        self.side_tab = SideTab::Assets;
        self.work(focus, cx);
    }

    /// A segment clicked on the left: into the player as 原片, its file on the 原片时间线.
    pub fn show_source(&mut self, seg_id: &str, cx: &mut Context<Self>) {
        if self.page == Page::Workspace && self.focus == Focus::Source {
            self.src_select(seg_id, cx);
        } else {
            self.sel_segment = Some(seg_id.to_string());
            self.work(Focus::Source, cx);
        }
    }

    /// The left panel's tab. The 参考片 tab shows the reference (and 分镜对照 below) when there is one.
    pub fn set_side_tab(&mut self, tab: SideTab, cx: &mut Context<Self>) {
        match tab {
            SideTab::Reference => self.work(Focus::Reference, cx),
            _ => {
                self.side_tab = tab;
                let for_cut = matches!(tab, SideTab::Audio | SideTab::Text | SideTab::Transition | SideTab::Filter);
                if self.focus == Focus::Reference || (for_cut && self.focus != Focus::Edit) {
                    self.work(if tab == SideTab::Assets { Focus::Source } else { Focus::Edit }, cx);
                    self.side_tab = tab;
                }
                cx.notify();
            }
        }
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
        // the project's page is laid out like 剪映's: logo and 菜单 on the left, the project's name in the middle,
        // 布局 / 快捷键 / 导出 on the right
        let editing = self.page == Page::Workspace && self.project.is_some();
        // a small button in the title bar: a click here, not a title bar drag (Windows)
        let tb_button = |id: &'static str, on: bool| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(7.))
                .text_size(px(13.))
                .text_color(t.text2)
                .cursor_pointer()
                .occlude()
                .when(on, |d| d.bg(t.raised))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let mut left = div()
            .w(px(420.))
            .h_full()
            .flex()
            .items_center()
            .gap(px(6.))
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
                    .tooltip(crate::ui::tip(t!("回到首页")))
                    .hover_anim(|d, p| {
                        d.hover_overlay(7., t.hover_tint, p)
                            .child(logo(22. + 2. * p))
                            .child(div().text_size(px(15.)).font_weight(FontWeight::BOLD).child("AICut"))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        log::info!("home from the title bar");
                        this.go(Page::Home(HomeTab::Home), cx)
                    })),
            );
        if editing {
            let open = self.overlay == Overlay::ProjectMenu;
            left = left.child(
                tb_button("tb-menu", open)
                    .hover_anim(move |d, k| {
                        let c = crate::ui::mix(t.text2, t.text, k.max(open as u8 as f32));
                        d.hover_overlay(7., t.hover_tint, k).text_color(c).child(t!("菜单")).child(icon(if open { "chev_up" } else { "chev_down" }, 13., c))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = if this.overlay == Overlay::ProjectMenu { Overlay::None } else { Overlay::ProjectMenu };
                        if next == Overlay::ProjectMenu {
                            log::info!("project menu");
                            this.refresh_projects();
                        }
                        this.open(next, cx)
                    })),
            );
        }

        let mid = div().flex_1().h_full();

        // the project's name in the middle of the window: a click renames it right there (Enter saves, Esc
        // cancels)
        let centre = self.project.as_ref().filter(|_| editing).map(|p| {
            let name: gpui::AnyElement = if self.renaming.as_deref() == Some(p.id.as_str()) {
                div().w(px(240.)).occlude().child(crate::screens::assets_real::input_box(&self.inputs().rename, 30., window, cx, t)).into_any_element()
            } else {
                let pid = p.id.clone();
                div()
                    .id("tb-project")
                    .h(px(28.))
                    .pl(px(10.))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .occlude()
                    .tooltip(crate::ui::tip(t!("点击重命名")))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .hover_anim(|d, k| {
                        d.hover_overlay(7., t.hover_tint, k)
                            .child(div().max_w(px(220.)).truncate().font_weight(FontWeight::MEDIUM).text_size(px(13.)).child(p.name.clone()))
                            .child(div().opacity(k).child(icon("pencil", 13., t.text3)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        log::info!("rename from the title bar");
                        this.overlay = Overlay::None;
                        this.start_rename(&pid, window, cx);
                    }))
                    .into_any_element()
            };
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(div().relative().flex().items_center().child(name).child(div().absolute().left_full().ml(px(4.)).whitespace_nowrap().text_size(px(11.)).text_color(t.text3).child(t!("已自动保存"))))
        });

        let mut right = div().w(px(480.)).h_full().flex().items_center().justify_end().gap(px(8.));
        right = right.child(crate::screens::online::titlebar_items(self, t, cx));
        if editing {
            let layout_open = self.overlay == Overlay::LayoutMenu;
            right = right
                .child(
                    tb_button("tb-layout", layout_open)
                        .tooltip(crate::ui::tip(t!("布局")))
                        .hover_anim(move |d, k| {
                            let c = crate::ui::mix(t.text2, t.text, k.max(layout_open as u8 as f32));
                            d.hover_overlay(7., t.hover_tint, k).child(icon("layout", 16., c)).child(icon("chev_down", 12., c))
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = if this.overlay == Overlay::LayoutMenu { Overlay::None } else { Overlay::LayoutMenu };
                            this.open(next, cx)
                        })),
                )
                .child(
                    tb_button("tb-keys", false)
                        .tooltip(crate::ui::tip(t!("快捷键")))
                        .hover_anim(move |d, k| d.hover_overlay(7., t.hover_tint, k).child(icon("keyboard", 17., crate::ui::mix(t.text2, t.text, k))))
                        .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(SettingsCat::Keys), cx))),
                )
                .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(t.line))
                .child(
                    crate::ui::button("tb-export", t!("导出"), Some("download"), crate::ui::BtnKind::Primary, crate::ui::BtnSize::Sm, t)
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| this.open_export(cx))),
                )
                .child(div().w(px(4.)));
        }
        right = right.child(window_controls(t));

        // On Windows the empty title bar area is the native drag region; on Linux we start the move ourselves.
        div()
            .id("titlebar")
            .h(px(44.))
            .w_full()
            .flex_none()
            .relative()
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
            .children(centre)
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
        let t0 = std::time::Instant::now();
        let el = self.render_window(window, cx);
        if crate::perf::on() {
            crate::perf::render(t0.elapsed(), self.src_is_playing() || self.is_playing());
        }
        el
    }
}

impl AicutApp {
    fn render_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let t = Theme::of(self.mode);
        // In the editor the keyboard belongs to it (Space, Delete, arrows) unless an input has it.
        if self.overlay == Overlay::NewProject && std::mem::take(&mut self.np.focus) {
            let h = gpui::Focusable::focus_handle(self.inputs().new_name.read(cx), cx);
            window.focus(&h);
        }
        let keyboard_page = self.page == Page::Workspace;
        if keyboard_page && self.project.is_some() && self.overlay == Overlay::None && window.focused(cx).is_none() {
            window.focus(&self.editor_focus);
        }
        let body = match self.page {
            Page::Home(tab) => home::render(self, tab, window, &t, cx).into_any_element(),
            Page::Workspace => workspace::render(self, window, &t, cx),
        };
        let overlay = match self.overlay {
            Overlay::None => None,
            Overlay::AvatarMenu => Some(home::avatar_menu(self, &t, cx).into_any_element()),
            Overlay::ProjectMenu => Some(home::project_menu(self, &t, cx).into_any_element()),
            Overlay::LayoutMenu => Some(home::layout_menu(self, &t, cx).into_any_element()),
            Overlay::Settings(cat) => Some(settings::render(self, cat, window, &t, cx).into_any_element()),
            Overlay::Tasks => Some(crate::screens::online::tasks_drawer(self, &t, cx).into_any_element()),
            Overlay::LinkImport => Some(crate::screens::online::link_dialog(self, window, &t, cx).into_any_element()),
            Overlay::Find => Some(crate::screens::online::find_dialog(self, window, &t, cx).into_any_element()),
            Overlay::Analyze => Some(crate::screens::online::analyze_dialog(self, &t, cx).into_any_element()),
            Overlay::PromptCut => Some(crate::screens::prompt_cut::render(self, window, &t, cx).into_any_element()),
            Overlay::NewProject => Some(home::new_project_dialog(self, window, &t, cx).into_any_element()),
            Overlay::Export => Some(crate::screens::export_real::render(self, window, &t, cx).into_any_element()),
            Overlay::AssetMenu => Some(crate::screens::assets_real::asset_menu(self, window, &t, cx).into_any_element()),
            Overlay::Crop => Some(crate::screens::editor_real::crop_dialog(self, window, &t, cx).into_any_element()),
            Overlay::Cover => Some(crate::screens::editor_real::cover_dialog(self, &t, cx).into_any_element()),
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
                                    .child(t!("查看"))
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
                                    .child(t!("重启安装"))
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
                // On the 参考片 tab without a reference yet, a dropped video becomes the reference.
                let wants_ref = this.page == Page::Workspace && this.side_tab == SideTab::Reference && this.project.as_ref().is_some_and(|p| p.reference.is_none());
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
