//! Real project actions on the root view: create / open / rename / delete projects, import files,
//! run the local analysis queue in the background, edit the brief.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Local;
use gpui::{prelude::*, Context, Focusable, PathPromptOptions, PromptLevel, Window};

use crate::app::{AicutApp, Focus, HomeTab, Page};
use crate::core::model::{AssetStatus, Project};
use crate::core::{media, model};
use crate::theme::Theme;
use crate::widgets::text_input::{InputEvent, TextInput};

/// Text inputs that live as long as the window.
pub struct Inputs {
    pub product: gpui::Entity<TextInput>,
    pub audience: gpui::Entity<TextInput>,
    pub point: gpui::Entity<TextInput>,
    pub rename: gpui::Entity<TextInput>,
    pub api_base: gpui::Entity<TextInput>,
    pub api_token: gpui::Entity<TextInput>,
    /// Narration line of the selected clip (editor).
    pub line: gpui::Entity<TextInput>,
    /// 素材库: search box and the folder name being edited.
    pub lib_search: gpui::Entity<TextInput>,
    pub folder_name: gpui::Entity<TextInput>,
    /// 从抖音链接导入: pasted share text. 关键词搜索: keywords.
    pub link_text: gpui::Entity<TextInput>,
    pub find_query: gpui::Entity<TextInput>,
    pub export_name: gpui::Entity<TextInput>,
    /// 参考片复刻: share link of the reference video.
    pub ref_link: gpui::Entity<TextInput>,
    /// 剪辑页素材面板: search by picture.
    pub ed_search: gpui::Entity<TextInput>,
    /// 文字轨: the selected text item's words.
    pub text_item: gpui::Entity<TextInput>,
    pub caption: gpui::Entity<TextInput>,
    /// 新建宣传片: the new project's name.
    pub new_name: gpui::Entity<TextInput>,
}

/// What happens after the 新建宣传片 dialog made the project.
#[derive(Clone)]
pub enum AfterCreate {
    /// Open it looking at this (参考片 opens the 参考片 tab).
    Open(Focus),
    /// 素材库 「加入项目 / 提取到项目 → 新建项目」.
    Lib(crate::screens::library::ProjAction),
    /// 首页 with no projects: footage dropped or picked there goes into the new project, which opens on it.
    Import(Vec<PathBuf>),
}

/// The 新建宣传片 dialog: name (input `new_name`) and the folder the project folder goes in.
#[derive(Default)]
pub struct NewProject {
    pub parent: PathBuf,
    pub then: Option<AfterCreate>,
    pub error: Option<String>,
    /// Focus the name field on the next frame.
    pub focus: bool,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub text: String,
    pub error: bool,
    /// Show 「查看」, which opens the 任务中心.
    pub tasks: bool,
    /// Show 「重启安装」 (a downloaded update).
    pub install: bool,
    /// Tells this notice's timer from a later one's.
    pub id: u64,
}

impl AicutApp {
    /// Second-stage setup that needs the entity context (inputs + their subscriptions).
    /// The inputs' grey hints in the interface language: when they are made, and again when the language changes.
    pub fn relabel_inputs(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.inputs.as_ref() else { return };
        let all: [(gpui::Entity<TextInput>, &'static str); 17] = [
            (i.product.clone(), t!("例如：RIDGE 随行咖啡套装")),
            (i.audience.clone(), t!("例如：周末露营的城市上班族，在意颜值和便携")),
            (i.point.clone(), t!("输入卖点，回车添加")),
            (i.rename.clone(), t!("项目名称")),
            (i.api_base.clone(), t!("https://api.你的域名.com")),
            (i.api_token.clone(), t!("后端发给这台电脑的访问令牌")),
            (i.line.clone(), t!("输入这句旁白")),
            (i.lib_search.clone(), t!("描述你要的画面，比如：杯口冒热气的特写，3 秒以内")),
            (i.ed_search.clone(), t!("按画面找片段，比如：杯口冒热气的特写")),
            (i.text_item.clone(), t!("输入画面上的文字")),
            (i.caption.clone(), t!("字幕的文字")),
            (i.folder_name.clone(), t!("文件夹名称")),
            (i.link_text.clone(), t!("粘贴抖音分享文本，比如：7.43 复制打开抖音，看看【…的作品】… https://v.douyin.com/…/")),
            (i.find_query.clone(), t!("输入关键词，比如：露营咖啡")),
            (i.export_name.clone(), t!("成片文件名")),
            (i.ref_link.clone(), t!("粘贴抖音 / TikTok 分享链接")),
            (i.new_name.clone(), t!("项目名称")),
        ];
        for (input, hint) in all {
            input.update(cx, |x, cx| x.set_placeholder(hint, cx));
        }
    }

    pub fn init(&mut self, cx: &mut Context<Self>) {
        // libmpv loads in the background from the start; the 原片 on screen gets its player once it is there
        crate::core::mpv::preload();
        cx.spawn(async move |this, cx| {
            while crate::core::mpv::loaded().is_none() {
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            this.update(cx, |app, cx| app.src_prepare_mpv(false, cx)).ok();
        })
        .detach();
        let t = Theme::of(self.mode);
        // their grey hints come from relabel_inputs (in the interface language)
        let mk = |cx: &mut Context<Self>, ph: &'static str| cx.new(|cx| TextInput::new(cx, "", ph, &t));
        let inputs = Inputs {
            product: mk(cx, ""),
            audience: mk(cx, ""),
            point: mk(cx, ""),
            rename: mk(cx, ""),
            api_base: cx.new(|cx| TextInput::new(cx, self.settings.api.base_url.clone(), "", &t)),
            api_token: cx.new(|cx| TextInput::new(cx, self.settings.api.token.clone(), "", &t).masked()),
            line: mk(cx, ""),
            lib_search: mk(cx, ""),
            ed_search: mk(cx, ""),
            text_item: mk(cx, ""),
            caption: mk(cx, ""),
            folder_name: mk(cx, ""),
            link_text: mk(cx, ""),
            find_query: mk(cx, ""),
            export_name: mk(cx, ""),
            ref_link: mk(cx, ""),
            new_name: mk(cx, ""),
        };
        self.subs.push(cx.subscribe(&inputs.new_name, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Submit(_) => this.create_from_dialog(cx),
            InputEvent::Cancel => this.open(crate::app::Overlay::None, cx),
            InputEvent::Changed(_) => {
                if this.np.error.take().is_some() {
                    cx.notify();
                }
            }
        }));
        self.subs.push(cx.subscribe(&inputs.ref_link, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Submit(_) => this.read_reference_link(cx),
            InputEvent::Changed(_) => {
                if this.rf.error.take().is_some() {
                    cx.notify();
                }
            }
            _ => {}
        }));
        self.subs.push(cx.subscribe(&inputs.text_item, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Changed(s) = e {
                this.set_text_content(s.clone(), cx);
            }
        }));
        self.subs.push(cx.subscribe(&inputs.caption, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Changed(s) = e {
                this.set_caption_text(s.clone(), cx);
            }
        }));
        self.subs.push(cx.subscribe(&inputs.line, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Changed(s) = e {
                this.set_line_text(s.clone(), cx);
            }
        }));
        self.subs.push(cx.subscribe(&inputs.api_base, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Changed(s) = e {
                this.settings.api.base_url = s.trim().to_string();
                this.api_status = None;
                this.persist_settings();
                cx.notify();
            }
        }));
        self.subs.push(cx.subscribe(&inputs.api_token, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Changed(s) = e {
                this.settings.api.token = s.trim().to_string();
                this.api_status = None;
                this.persist_settings();
                cx.notify();
            }
        }));
        self.subs.push(cx.subscribe(&inputs.product, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Changed(s) = e {
                this.edit_project(cx, |p| p.brief.product = s.clone());
            }
        }));
        self.subs.push(cx.subscribe(&inputs.audience, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Changed(s) = e {
                this.edit_project(cx, |p| p.brief.audience = s.clone());
            }
        }));
        self.subs.push(cx.subscribe(&inputs.point, |this, input, e: &InputEvent, cx| {
            if let InputEvent::Submit(s) = e {
                let s = s.trim().to_string();
                if !s.is_empty() {
                    this.edit_project(cx, |p| {
                        if !p.brief.selling_points.contains(&s) {
                            p.brief.selling_points.push(s.clone())
                        }
                    });
                    input.update(cx, |i, cx| i.set_text("", cx));
                }
            }
        }));
        self.subs.push(cx.subscribe(&inputs.rename, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Submit(s) => this.commit_rename(s.clone(), cx),
            InputEvent::Cancel => {
                this.renaming = None;
                cx.notify();
            }
            _ => {}
        }));
        self.subs.push(cx.subscribe(&inputs.folder_name, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Submit(s) => this.commit_folder_rename(s.clone(), cx),
            InputEvent::Cancel => {
                this.lib.renaming_folder = None;
                cx.notify();
            }
            _ => {}
        }));
        self.subs.push(cx.subscribe(&inputs.lib_search, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Changed(s) => {
                this.lib_query_changed(s.trim().to_string(), cx);
            }
            InputEvent::Submit(s) => this.lib_search_now(s.trim().to_string(), cx),
            _ => {}
        }));
        self.subs.push(cx.subscribe(&inputs.ed_search, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Changed(s) = e {
                this.ed_search_changed(s.trim().to_string(), cx);
            }
        }));
        self.subs.push(cx.subscribe(&inputs.link_text, |this, _, e: &InputEvent, cx| match e {
            InputEvent::Changed(s) => this.link_text_changed(s.clone(), cx),
            InputEvent::Submit(_) => this.resolve_links(cx),
            _ => {}
        }));
        self.subs.push(cx.subscribe(&inputs.find_query, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Submit(_) = e {
                this.run_find(false, cx);
            }
        }));
        self.inputs = Some(inputs);
        self.relabel_inputs(cx);
        self.refresh_projects();
        self.register_old_projects(cx);
        self.kick_lib_analysis(cx);
        self.src_fill_thumbs(cx);
        self.kick_downloads(cx);
        self.kick_ai_analysis(cx);
        self.refresh_account(cx);
        self.ensure_pricing(cx);
        self.start_update_timer(cx);
    }

    pub fn inputs(&self) -> &Inputs {
        self.inputs.as_ref().expect("init() not called")
    }

    pub fn refresh_projects(&mut self) {
        self.projects = self.store.list_projects();
    }

    pub fn notify_user(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.show_notice(text.into(), error, false, cx);
    }

    /// A notice about finished background work, with 「查看」 to open the 任务中心.
    pub fn notify_tasks(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.show_notice(text.into(), error, true, cx);
    }

    fn show_notice(&mut self, text: String, error: bool, tasks: bool, cx: &mut Context<Self>) {
        let id = self.notice.as_ref().map(|n| n.id + 1).unwrap_or(1);
        self.notice = Some(Notice { text, error, tasks, install: false, id });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(if error { 9 } else { 6 })).await;
            this.update(cx, |app, cx| {
                // a newer notice keeps its own time
                if app.notice.as_ref().is_some_and(|n| n.id == id) {
                    app.notice = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn persist_settings(&mut self) {
        self.settings.theme = if self.follow_system {
            "system".into()
        } else if self.mode == crate::theme::ThemeMode::Light {
            "light".into()
        } else {
            "dark".into()
        };
        if let Err(e) = self.store.save_settings(&self.settings) {
            log::warn!("save settings: {e:#}");
        }
    }

    /// Theme changes must reach the inputs, which keep their own colours.
    pub fn retheme_inputs(&mut self, cx: &mut Context<Self>) {
        let t = Theme::of(self.mode);
        if let Some(i) = &self.inputs {
            for e in [&i.product, &i.audience, &i.point, &i.rename, &i.api_base, &i.api_token, &i.line, &i.export_name, &i.ref_link, &i.lib_search, &i.folder_name, &i.link_text, &i.find_query, &i.new_name, &i.ed_search, &i.text_item, &i.caption] {
                e.update(cx, |input, cx| {
                    input.set_theme(&t);
                    cx.notify();
                });
            }
        }
    }

    // ------------------------------------------------------------------ projects

    /// 新建宣传片: asks for a name and a place, then opens the new project on its footage.
    pub fn new_project(&mut self, cx: &mut Context<Self>) {
        self.new_project_at(Focus::Source, cx);
    }

    /// Same, opening on `focus` (复刻热门视频 opens the 参考片 tab).
    pub fn new_project_at(&mut self, focus: Focus, cx: &mut Context<Self>) {
        self.ask_new_project(AfterCreate::Open(focus), cx);
    }

    pub fn ask_new_project(&mut self, then: AfterCreate, cx: &mut Context<Self>) {
        let parent = self.store.projects_dir.clone();
        let name = self.store.next_untitled_name_in(&parent);
        self.np = NewProject { parent, then: Some(then), error: None, focus: true };
        let input = self.inputs().new_name.clone();
        input.update(cx, |i, cx| i.set_text_selected(name, cx));
        self.open(crate::app::Overlay::NewProject, cx);
    }

    /// Footage dropped on (or picked from) the empty 最近项目: the 新建宣传片 dialog, then the project opens on
    /// those files. Folders are walked on import; files that are not video, pictures or sound are left out.
    pub fn new_project_with_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_dir() || crate::core::model::kind_for_path(p).is_some()).collect();
        if paths.is_empty() {
            self.notify_user(t!("不支持的文件类型").to_string(), true, cx);
            return;
        }
        self.ask_new_project(AfterCreate::Import(paths), cx);
    }

    /// 「选择素材…」 on the empty 最近项目.
    pub fn pick_files_for_new_project(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(t!("选择素材").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update(cx, |app, cx| app.new_project_with_files(paths, cx)).ok();
            }
        })
        .detach();
    }

    /// 新建宣传片 · 位置 「更改」.
    pub fn choose_new_project_parent(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t!("选择放项目的位置").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    this.update(cx, |app, cx| {
                        app.np.parent = p;
                        app.np.error = None;
                        app.np.focus = true;
                        cx.notify();
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// 新建宣传片 · 「创建」.
    pub fn create_from_dialog(&mut self, cx: &mut Context<Self>) {
        if self.overlay != crate::app::Overlay::NewProject {
            return;
        }
        let name = self.inputs().new_name.read(cx).text().to_string();
        let parent = self.np.parent.clone();
        match self.store.create_project_in(&name, &parent) {
            Ok(p) => {
                // the place picked is where the next one goes too
                if parent != self.store.projects_dir {
                    self.store.set_projects_dir(&parent).ok();
                }
                let then = self.np.then.take();
                self.overlay = crate::app::Overlay::None;
                self.refresh_projects();
                match then.unwrap_or(AfterCreate::Open(Focus::Source)) {
                    AfterCreate::Lib(a) => crate::screens::library::run_proj_action(self, &a, Some(p.id.clone()), false, cx),
                    AfterCreate::Open(focus) => {
                        self.set_project(p, cx);
                        self.enter_workspace(focus, cx);
                    }
                    AfterCreate::Import(paths) => {
                        self.set_project(p, cx);
                        self.import_paths(paths, cx);
                    }
                }
                cx.notify();
            }
            Err(e) => {
                self.np.error = Some(format!("{e:#}"));
                cx.notify();
            }
        }
    }

    /// A project made without asking (files dropped with no project open, CI): untitled, in the default place.
    pub fn new_project_quick(&mut self, cx: &mut Context<Self>) -> bool {
        let name = self.store.next_untitled_name();
        match self.store.create_project(&name) {
            Ok(p) => {
                let dir = self.store.project_dir(&p.id);
                self.refresh_projects();
                self.set_project(p, cx);
                self.notify_user(t!("已新建项目「{name}」，保存在 {dir}", name = name, dir = dir.display()), false, cx);
                true
            }
            Err(e) => {
                self.notify_user(t!("新建项目失败：{e}", e = format!("{e:#}")), true, cx);
                false
            }
        }
    }

    pub fn open_project(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.store.load_project(id) {
            Ok(p) => self.show_project(p, cx),
            Err(e) => self.notify_user(t!("打不开这个项目：{e}", e = format!("{e:#}")), true, cx),
        }
    }

    fn show_project(&mut self, mut p: Project, cx: &mut Context<Self>) {
        // An analysis interrupted by quitting starts over.
        for a in p.assets.iter_mut() {
            if matches!(a.status, AssetStatus::Analyzing(_)) {
                a.status = AssetStatus::Queued;
            }
        }
        self.set_project(p, cx);
        self.register_project_assets(cx);
        self.refresh_projects();
        let f = self.default_focus();
        self.enter_workspace(f, cx);
        self.kick_analysis(cx);
        // segments cut while this project was closed may still need their pictures
        self.src_fill_thumbs(cx);
    }

    /// A project card was clicked: open it, or say its folder is gone and offer to find it again.
    pub fn open_or_find(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.projects.iter().find(|p| p.id == id).cloned() else { return };
        if !s.missing {
            self.open_project(id, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            &t!("找不到「{name}」的项目文件夹", name = s.name),
            Some(&t!("原来在 {dir}\n可能被移动、改了名、删掉了，或者在没插上的硬盘里。", dir = s.dir.display())),
            &[t!("重新找到它…"), t!("从列表移除"), t!("取消")],
            cx,
        );
        let id = id.to_string();
        cx.spawn(async move |this, cx| match answer.await {
            Ok(0) => {
                this.update(cx, |app, cx| app.open_project_dialog(cx)).ok();
            }
            Ok(1) => {
                this.update(cx, |app, cx| {
                    app.store.remove_project(&id, false).ok();
                    app.refresh_projects();
                    cx.notify();
                })
                .ok();
            }
            _ => {}
        })
        .detach();
    }

    /// 打开项目: pick a project folder anywhere (one copied from another computer, a moved one…).
    pub fn open_project_dialog(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t!("打开项目文件夹").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    this.update(cx, |app, cx| app.open_project_path(&p, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// Open a project folder or .aicut file (打开项目, double-clicking a .aicut file, CI).
    pub fn open_project_path(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        match self.store.open_project_path(path) {
            Ok(p) => self.show_project(p, cx),
            Err(e) => self.notify_user(format!("{e:#}"), true, cx),
        }
    }

    fn set_project(&mut self, p: Project, cx: &mut Context<Self>) {
        let (product, audience) = (p.brief.product.clone(), p.brief.audience.clone());
        self.sel_asset = None;
        self.sel_segment = p.assets.iter().flat_map(|a| a.segments.first()).next().map(|s| s.id.clone());
        self.project = Some(p);
        self.reset_editor(cx);
        self.stop_ref_play(cx);
        self.rf = Default::default();
        let i = self.inputs();
        let (pr, au, se, po) = (i.product.clone(), i.audience.clone(), i.ed_search.clone(), i.point.clone());
        pr.update(cx, |x, cx| x.set_text(product, cx));
        au.update(cx, |x, cx| x.set_text(audience, cx));
        se.update(cx, |x, cx| x.set_text("", cx));
        po.update(cx, |x, cx| x.set_text("", cx));
    }

    /// Change the open project and save it.
    pub fn edit_project(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Project)) {
        let Some(p) = self.project.as_mut() else { return };
        f(p);
        // 比例「原始」: the frame keeps the shape of the first clip on the main track
        let reshaped = p.follow_aspect();
        if reshaped {
            log::info!("frame follows the first clip: {}", p.brief.aspect.label());
        }
        p.modified = Local::now();
        if let Err(e) = self.store.save_project(p) {
            self.notify_user(t!("保存失败：{e}", e = format!("{e:#}")), true, cx);
        }
        if reshaped {
            self.request_preview(cx);
        }
        cx.notify();
    }

    pub fn start_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.projects.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
        self.renaming = Some(id.to_string());
        let input = self.inputs().rename.clone();
        input.update(cx, |i, cx| i.set_text(name, cx));
        window.focus(&input.focus_handle(cx));
        cx.notify();
    }

    fn commit_rename(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(id) = self.renaming.take() else { return };
        if name.trim().is_empty() {
            cx.notify();
            return;
        }
        let open = self.project.as_ref().is_some_and(|p| p.id == id);
        if open {
            // nothing may hold files in the folder while it is renamed
            self.stop_play(cx);
            self.ed.decoders = Default::default();
        }
        match self.store.rename_project(&id, &name) {
            Ok(p) => {
                if open {
                    self.project = Some(p);
                }
            }
            Err(e) => self.notify_user(t!("改名失败：{e}", e = format!("{e:#}")), true, cx),
        }
        self.refresh_projects();
        cx.notify();
    }

    pub fn confirm_delete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.projects.iter().find(|p| p.id == id).cloned() else { return };
        let answer = window.prompt(
            PromptLevel::Warning,
            &t!("删除项目「{name}」？", name = s.name),
            Some(&t!(
                "「移到回收站」会把项目文件夹 {dir} 整个移到回收站（你放进去的文件也在里面，可以从回收站还原）。\n「只从列表移除」不动任何文件，以后可以用「打开项目」找回来。",
                dir = s.dir.display()
            )),
            &[t!("移到回收站"), t!("只从列表移除"), t!("取消")],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let delete_files = match answer.await {
                Ok(0) => true,
                Ok(1) => false,
                _ => return,
            };
            this.update(cx, |app, cx| {
                if app.project.as_ref().is_some_and(|p| p.id == id) {
                    app.stop_play(cx);
                    app.ed.decoders = Default::default();
                    app.project = None;
                    app.go(Page::Home(HomeTab::Projects), cx);
                }
                if let Err(e) = app.store.remove_project(&id, delete_files) {
                    app.notify_user(t!("删除失败：{e}", e = format!("{e:#}")), true, cx);
                }
                app.refresh_projects();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------------ import + analysis

    pub fn pick_files(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(t!("导入素材").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update(cx, |app, cx| app.import_paths(paths, cx)).ok();
            }
        })
        .detach();
    }

    /// Add files to the 素材库 and to the open project (creating one if none is open). Files already in the
    /// library are reused, not imported again.
    pub fn import_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        if self.project.is_none() && !self.new_project_quick(cx) {
            return;
        }
        self.lib_import(paths, true, cx);
        // the files show up in the 素材 tab; outside the project, it opens on them
        self.side_tab = crate::app::SideTab::Assets;
        if self.page != Page::Workspace {
            self.work(Focus::Source, cx);
        }
    }

    /// Analyse the project's own queued assets (AI 补镜 results; library items are analysed by the library)
    /// one at a time in the background. Safe to call repeatedly.
    pub fn kick_analysis(&mut self, cx: &mut Context<Self>) {
        if self.analyzing {
            return;
        }
        let Some(tools) = self.tools.clone() else {
            if self.project.as_ref().is_some_and(|p| p.assets.iter().any(|a| a.status == AssetStatus::Queued && a.lib.is_none())) {
                let msg = self.tools_error.clone().unwrap_or_else(|| t!("找不到 FFmpeg").into());
                self.notify_user(msg, true, cx);
            }
            return;
        };
        self.analyzing = true;
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            loop {
                // Next queued asset of the project that is open right now.
                let next = this
                    .update(cx, |app, cx| {
                        let p = app.project.as_mut()?;
                        let a = p.assets.iter_mut().find(|a| a.status == AssetStatus::Queued && a.lib.is_none())?;
                        a.status = AssetStatus::Analyzing(0.);
                        let job = (p.id.clone(), a.clone());
                        cx.notify();
                        Some(job)
                    })
                    .ok()
                    .flatten();
                let Some((pid, asset)) = next else { break };
                let aid = asset.id.clone();
                let cache = store.asset_cache(&aid);
                let progress = Arc::new(Mutex::new(0f32));
                let result: Arc<Mutex<Option<anyhow::Result<model::Asset>>>> = Arc::new(Mutex::new(None));
                {
                    let (tools, progress, result) = (tools.clone(), progress.clone(), result.clone());
                    cx.background_executor()
                        .spawn(async move {
                            let r = media::analyze(&tools, asset, &cache, &|p| *progress.lock().unwrap() = p);
                            *result.lock().unwrap() = Some(r);
                        })
                        .detach();
                }
                // Poll progress until the worker finishes.
                let outcome = loop {
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                    if let Some(r) = result.lock().unwrap().take() {
                        break r;
                    }
                    let p = *progress.lock().unwrap();
                    let alive = this.update(cx, |app, cx| {
                        if let Some(a) = app.project.as_mut().filter(|p| p.id == pid).and_then(|p| p.assets.iter_mut().find(|a| a.id == aid)) {
                            a.status = AssetStatus::Analyzing(p);
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        return;
                    }
                };
                let applied = this.update(cx, |app, cx| {
                    let apply = |p: &mut Project| {
                        if let Some(slot) = p.assets.iter_mut().find(|a| a.id == aid) {
                            match &outcome {
                                Ok(done) => *slot = done.clone(),
                                Err(e) => slot.status = AssetStatus::Error(format!("{e:#}")),
                            }
                        }
                    };
                    if app.project.as_ref().is_some_and(|p| p.id == pid) {
                        app.edit_project(cx, apply);
                        if app.sel_segment.is_none() {
                            app.sel_segment = app.project.as_ref().and_then(|p| p.assets.iter().flat_map(|a| a.segments.first()).next()).map(|s| s.id.clone());
                        }
                    } else if let Ok(mut p) = app.store.load_project(&pid) {
                        apply(&mut p);
                        app.store.save_project(&p).ok();
                    }
                    if let Err(e) = &outcome {
                        app.notify_user(t!("有一个文件分析失败：{e}", e = format!("{e:#}")), true, cx);
                    }
                    app.refresh_projects();
                });
                if applied.is_err() {
                    return;
                }
            }
            this.update(cx, |app, cx| {
                app.analyzing = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn retry_asset(&mut self, asset_id: &str, cx: &mut Context<Self>) {
        if let Some(lid) = self.project.as_ref().and_then(|p| p.assets.iter().find(|a| a.id == asset_id)).and_then(|a| a.lib.clone()) {
            self.lib_retry(&lid, cx);
            return;
        }
        let id = asset_id.to_string();
        self.edit_project(cx, |p| {
            if let Some(a) = p.assets.iter_mut().find(|a| a.id == id) {
                a.status = AssetStatus::Queued;
            }
        });
        self.kick_analysis(cx);
    }

    /// Remove an asset from the project; a 素材库 item stays in the library.
    pub fn remove_asset(&mut self, asset_id: &str, cx: &mut Context<Self>) {
        let from_lib = self.project.as_ref().and_then(|p| p.assets.iter().find(|a| a.id == asset_id)).is_some_and(|a| a.lib.is_some());
        let id = asset_id.to_string();
        // 原片回看 must let go of it: stop playing, forget its picture, select something else
        let shown = self.src.asset.as_deref() == Some(asset_id) || self.src_asset().is_some_and(|a| a.id == asset_id);
        if shown {
            self.src_forget(cx);
        }
        // the editor may be playing a timeline that uses it
        if self.project.as_ref().is_some_and(|p| p.timeline.clips.iter().any(|c| c.asset_id == asset_id)) {
            self.stop_play(cx);
        }
        self.edit_project(cx, |p| {
            let seg_ids: Vec<String> = p.assets.iter().filter(|a| a.id == id).flat_map(|a| a.segments.iter().map(|s| s.id.clone())).collect();
            p.assets.retain(|a| a.id != id);
            p.pinned.retain(|s| !seg_ids.contains(s));
            p.timeline.clips.retain(|c| c.asset_id != id);
            p.extracts.retain(|x| x.asset_id != id);
        });
        if self.sel_asset.as_deref() == Some(asset_id) {
            self.sel_asset = None;
        }
        if shown {
            // the first segment of what is left
            if let Some(id) = self.project.as_ref().and_then(|p| p.assets.iter().flat_map(|a| a.segments.first()).next()).map(|s| s.id.clone()) {
                self.src_select(&id, cx);
            } else {
                self.sel_segment = None;
            }
        }
        if !from_lib {
            std::fs::remove_dir_all(self.store.asset_cache(asset_id)).ok();
        }
        self.refresh_projects();
        cx.notify();
    }

    pub fn toggle_pin(&mut self, seg_id: &str, cx: &mut Context<Self>) {
        let id = seg_id.to_string();
        self.edit_project(cx, |p| {
            if let Some(i) = p.pinned.iter().position(|s| *s == id) {
                p.pinned.remove(i);
            } else {
                p.pinned.push(id.clone());
            }
        });
    }

    pub fn ai(&self) -> crate::ai::Ai {
        crate::ai::Ai::from_settings(&self.settings.api)
    }

    /// First cut via the AI service (backend if configured, local rules otherwise) → editor.
    pub fn generate_cut(&mut self, cx: &mut Context<Self>) {
        if self.generating {
            return;
        }
        let Some(p) = self.project.clone() else { return };
        if !p.assets.iter().any(|a| a.is_ready()) {
            self.notify_user(t!("先导入素材，等分析完成后再生成初剪"), true, cx);
            return;
        }
        let ai = self.ai();
        let remote = ai.is_remote();
        self.generating = true;
        cx.notify();
        let p = crate::analysis_ops::with_extracts(&p);
        // The backend plans with its AI model; if it can't (not set up, busy, out of credits…), cut with the
        // local rules instead of failing, and say why.
        let task = cx.background_executor().spawn(async move {
            match ai.plan_cut(&p) {
                Err(e) if remote => match crate::ai::Ai::Local.plan_cut(&p) {
                    Ok(local) => Ok((local, Some(e.to_string()))),
                    Err(_) => Err(e),
                },
                r => r.map(|x| (x, None)),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |app, cx| {
                app.generating = false;
                match result {
                    Ok(((clips, voice), fallback)) if !clips.is_empty() => {
                        let n = clips.len();
                        let secs: f64 = clips.iter().map(|c| c.duration()).sum();
                        let lines = voice.len();
                        let before = app.project.as_ref().map(|p| p.timeline.clone()).unwrap_or_default();
                        app.edit_project(cx, |p| {
                            p.timeline.clips = clips;
                            p.timeline.voice = voice;
                            crate::reference_ops::mark_ai(&mut p.timeline);
                        });
                        app.reset_editor(cx);
                        if !before.clips.is_empty() {
                            app.ed.history.record(&before, t!("生成初剪")); // 重新生成 can be undone
                        }
                        app.refresh_projects();
                        let how = match (&fallback, remote) {
                            (Some(why), _) => t!("。AI 初剪没成功（{why}），先用本地规则剪了一版，没写旁白", why = why),
                            (None, true) => t!("，旁白 {lines} 句", lines = lines),
                            (None, false) => t!("（本地规则，未写旁白）").into(),
                        };
                        app.notify_user(t!("初剪已生成：{n} 个镜头，共 {secs} 秒{how}", n = n, secs = format!("{secs:.1}"), how = how), fallback.is_some(), cx);
                        app.work(Focus::Edit, cx);
                    }
                    Ok(_) => app.notify_user(t!("没有可用的片段生成初剪"), true, cx),
                    Err(e) => app.notify_user(t!("生成初剪失败：{e}", e = e), true, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// 设置 · AI 与云端 → 测试连接.
    pub fn test_backend(&mut self, cx: &mut Context<Self>) {
        let crate::ai::Ai::Remote(r) = self.ai() else {
            self.api_status = Some(Err(crate::ai::AiError::NotConfigured.to_string()));
            cx.notify();
            return;
        };
        self.api_status = Some(Ok(t!("正在连接…").into()));
        cx.notify();
        let task = cx.background_executor().spawn(async move { r.account() });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            this.update(cx, |app, cx| {
                app.api_status = Some(match r {
                    Ok(a) => Ok(t!("已连接：{name} · {plan} · AI 积分 {credits}", name = a.name, plan = if a.plan.is_empty() { "—" } else { &a.plan }, credits = a.credits)),
                    Err(e) => Err(e.to_string()),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 设置 · 「更改」: pick a new folder for projects' files, the 素材库 or the cache, and move it there.
    pub fn change_location(&mut self, loc: crate::core::store::Location, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t!("选择新位置").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    this.update(cx, |app, cx| app.move_location_to(loc, p, cx)).ok();
                }
            }
        })
        .detach();
    }

    fn move_location_to(&mut self, loc: crate::core::store::Location, picked: std::path::PathBuf, cx: &mut Context<Self>) {
        use crate::core::store::Location;
        if loc == Location::Projects {
            // projects are folders of their own; this is only where new ones go
            match self.store.set_projects_dir(&picked) {
                Ok(()) => self.notify_user(t!("新项目会放在 {dir}", dir = picked.display()), false, cx),
                Err(e) => self.notify_user(format!("{e:#}"), true, cx),
            }
            cx.notify();
            return;
        }
        let current = self.store.dir(loc).to_path_buf();
        // a folder that already has things in it gets a subfolder named like the current one (D:\ → D:\素材库)
        let busy = picked.is_dir() && std::fs::read_dir(&picked).map(|mut d| d.next().is_some()).unwrap_or(false);
        let target = if busy { picked.join(current.file_name().unwrap_or_default()) } else { picked };
        if target == current {
            return;
        }
        // nothing may hold files in the old folder while it moves
        self.stop_play(cx);
        self.ed.decoders = Default::default();
        if loc == Location::Library {
            self.lib.lib = None;
        }
        self.moving_location = true;
        self.notify_user(t!("正在移动到 {dir} …", dir = target.display()), false, cx);
        let mut store = self.store.clone();
        let to = target.clone();
        let task = cx.background_executor().spawn(async move { store.move_location(loc, &to).map(|_| store) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            this.update(cx, |app, cx| {
                app.moving_location = false;
                match r {
                    Ok(st) => {
                        app.store = st;
                        app.notify_user(t!("已移动到 {dir}", dir = target.display()), false, cx);
                    }
                    Err(e) => app.notify_user(t!("没有移动成功：{e}", e = format!("{e:#}")), true, cx),
                }
                if app.lib.lib.is_none() {
                    app.open_library();
                }
                // the open project's paths were rewritten in the database
                if let Some(id) = app.project.as_ref().map(|p| p.id.clone()) {
                    if let Ok(p) = app.store.load_project(&id) {
                        app.project = Some(p);
                    }
                }
                app.refresh_projects();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
