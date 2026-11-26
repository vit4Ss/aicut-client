//! Real project actions on the root view: create / open / rename / delete projects, import files,
//! run the local analysis queue in the background, edit the brief.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Local;
use gpui::{prelude::*, Context, Focusable, PathPromptOptions, PromptLevel, Window};

use crate::app::{AicutApp, HomeTab, Page, Step};
use crate::core::model::{AssetStatus, Project};
use crate::core::{autocut, media, model};
use crate::theme::Theme;
use crate::widgets::text_input::{InputEvent, TextInput};

/// Text inputs that live as long as the window.
pub struct Inputs {
    pub search: gpui::Entity<TextInput>,
    pub product: gpui::Entity<TextInput>,
    pub audience: gpui::Entity<TextInput>,
    pub point: gpui::Entity<TextInput>,
    pub rename: gpui::Entity<TextInput>,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

impl AicutApp {
    /// Second-stage setup that needs the entity context (inputs + their subscriptions).
    pub fn init(&mut self, cx: &mut Context<Self>) {
        let t = Theme::of(self.mode);
        let mk = |cx: &mut Context<Self>, ph: &'static str| cx.new(|cx| TextInput::new(cx, "", ph, &t));
        let inputs = Inputs {
            search: mk(cx, "搜片段名或文件名"),
            product: mk(cx, "例如：RIDGE 随行咖啡套装"),
            audience: mk(cx, "例如：周末露营的城市上班族，在意颜值和便携"),
            point: mk(cx, "输入卖点，回车添加"),
            rename: mk(cx, "项目名称"),
        };
        self.subs.push(cx.subscribe(&inputs.search, |this, _, e: &InputEvent, cx| {
            if let InputEvent::Changed(s) = e {
                this.query = s.trim().to_string();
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
        self.inputs = Some(inputs);
        self.refresh_projects();
    }

    pub fn inputs(&self) -> &Inputs {
        self.inputs.as_ref().expect("init() not called")
    }

    pub fn refresh_projects(&mut self) {
        self.projects = self.store.list_projects();
    }

    pub fn notify_user(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.notice = Some(Notice { text: text.into(), error });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            this.update(cx, |app, cx| {
                app.notice = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn persist_settings(&mut self) {
        self.settings.theme = if self.mode == crate::theme::ThemeMode::Light { "light".into() } else { "dark".into() };
        if let Err(e) = self.store.save_settings(&self.settings) {
            log::warn!("save settings: {e:#}");
        }
    }

    /// Theme changes must reach the inputs, which keep their own colours.
    pub fn retheme_inputs(&mut self, cx: &mut Context<Self>) {
        let t = Theme::of(self.mode);
        if let Some(i) = &self.inputs {
            for e in [&i.search, &i.product, &i.audience, &i.point, &i.rename] {
                e.update(cx, |input, cx| {
                    input.set_theme(&t);
                    cx.notify();
                });
            }
        }
    }

    // ------------------------------------------------------------------ projects

    pub fn new_project(&mut self, cx: &mut Context<Self>) {
        let name = self.store.next_untitled_name();
        match self.store.create_project(&name) {
            Ok(p) => {
                self.refresh_projects();
                self.set_project(p, cx);
                self.go(Page::Workflow(Step::Assets), cx);
            }
            Err(e) => self.notify_user(format!("新建项目失败：{e:#}"), true, cx),
        }
    }

    pub fn open_project(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.store.load_project(id) {
            Ok(mut p) => {
                // An analysis interrupted by quitting starts over.
                for a in p.assets.iter_mut() {
                    if matches!(a.status, AssetStatus::Analyzing(_)) {
                        a.status = AssetStatus::Queued;
                    }
                }
                self.set_project(p, cx);
                self.go(Page::Workflow(Step::Assets), cx);
                self.kick_analysis(cx);
            }
            Err(e) => self.notify_user(format!("打不开这个项目：{e:#}"), true, cx),
        }
    }

    /// Opens the built-in RIDGE demo (fixed sample data, nothing saved).
    pub fn open_demo(&mut self, step: Step, cx: &mut Context<Self>) {
        self.project = None;
        self.go(Page::Workflow(step), cx);
    }

    fn set_project(&mut self, p: Project, cx: &mut Context<Self>) {
        let (product, audience) = (p.brief.product.clone(), p.brief.audience.clone());
        self.sel_asset = None;
        self.sel_segment = p.assets.iter().flat_map(|a| a.segments.first()).next().map(|s| s.id.clone());
        self.query.clear();
        self.project = Some(p);
        let i = self.inputs();
        let (pr, au, se, po) = (i.product.clone(), i.audience.clone(), i.search.clone(), i.point.clone());
        pr.update(cx, |x, cx| x.set_text(product, cx));
        au.update(cx, |x, cx| x.set_text(audience, cx));
        se.update(cx, |x, cx| x.set_text("", cx));
        po.update(cx, |x, cx| x.set_text("", cx));
    }

    /// Change the open project and save it.
    pub fn edit_project(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Project)) {
        let Some(p) = self.project.as_mut() else { return };
        f(p);
        p.modified = Local::now();
        if let Err(e) = self.store.save_project(p) {
            self.notify_user(format!("保存失败：{e:#}"), true, cx);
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
        let name = name.trim().to_string();
        if name.is_empty() {
            cx.notify();
            return;
        }
        if self.project.as_ref().is_some_and(|p| p.id == id) {
            self.edit_project(cx, |p| p.name = name.clone());
        } else if let Ok(mut p) = self.store.load_project(&id) {
            p.name = name;
            p.modified = Local::now();
            if let Err(e) = self.store.save_project(&p) {
                self.notify_user(format!("改名失败：{e:#}"), true, cx);
            }
        }
        self.refresh_projects();
        cx.notify();
    }

    pub fn confirm_delete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.projects.iter().find(|p| p.id == id).map(|p| p.name.clone()).unwrap_or_default();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("删除项目「{name}」？"),
            Some("项目里的剪辑和设置会被删除，导入的原始素材文件不会动。"),
            &["删除", "取消"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |app, cx| {
                    if let Err(e) = app.store.delete_project(&id) {
                        app.notify_user(format!("删除失败：{e:#}"), true, cx);
                    }
                    if app.project.as_ref().is_some_and(|p| p.id == id) {
                        app.project = None;
                        app.go(Page::Home(HomeTab::Projects), cx);
                    }
                    app.refresh_projects();
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    // ------------------------------------------------------------------ import + analysis

    pub fn pick_files(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("导入素材".into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update(cx, |app, cx| app.import_paths(paths, cx)).ok();
            }
        })
        .detach();
    }

    /// Add files to the open project (creating one if none is open) and analyse them.
    pub fn import_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let files = expand_dirs(paths);
        if files.is_empty() {
            return;
        }
        if self.project.is_none() {
            self.new_project(cx);
        }
        let mut added = 0;
        let mut skipped = Vec::new();
        self.edit_project(cx, |p| {
            for f in &files {
                if p.assets.iter().any(|a| &a.path == f) {
                    continue;
                }
                match media::new_asset(f) {
                    Ok(a) => {
                        p.assets.push(a);
                        added += 1;
                    }
                    Err(_) => skipped.push(f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
                }
            }
        });
        if !skipped.is_empty() {
            self.notify_user(format!("这些文件不是视频、图片或音频，已跳过：{}", skipped.join("、")), true, cx);
        } else if added > 0 {
            self.notify_user(format!("已导入 {added} 个文件，正在分析"), false, cx);
        }
        self.go(Page::Workflow(Step::Assets), cx);
        self.kick_analysis(cx);
    }

    /// Analyse queued assets one at a time in the background. Safe to call repeatedly.
    pub fn kick_analysis(&mut self, cx: &mut Context<Self>) {
        if self.analyzing {
            return;
        }
        let Some(tools) = self.tools.clone() else {
            if self.project.as_ref().is_some_and(|p| p.assets.iter().any(|a| a.status == AssetStatus::Queued)) {
                let msg = self.tools_error.clone().unwrap_or_else(|| "找不到 FFmpeg".into());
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
                        let a = p.assets.iter_mut().find(|a| a.status == AssetStatus::Queued)?;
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
                        app.notify_user(format!("有一个文件分析失败：{e:#}"), true, cx);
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
        let id = asset_id.to_string();
        self.edit_project(cx, |p| {
            if let Some(a) = p.assets.iter_mut().find(|a| a.id == id) {
                a.status = AssetStatus::Queued;
            }
        });
        self.kick_analysis(cx);
    }

    pub fn remove_asset(&mut self, asset_id: &str, cx: &mut Context<Self>) {
        let id = asset_id.to_string();
        self.edit_project(cx, |p| {
            let seg_ids: Vec<String> = p.assets.iter().filter(|a| a.id == id).flat_map(|a| a.segments.iter().map(|s| s.id.clone())).collect();
            p.assets.retain(|a| a.id != id);
            p.pinned.retain(|s| !seg_ids.contains(s));
            p.timeline.clips.retain(|c| c.asset_id != id);
        });
        if self.sel_asset.as_deref() == Some(asset_id) {
            self.sel_asset = None;
        }
        std::fs::remove_dir_all(self.store.asset_cache(asset_id)).ok();
        self.refresh_projects();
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

    /// Local quick first cut → editor.
    pub fn generate_cut(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.project.as_ref() else { return };
        if !p.assets.iter().any(|a| a.is_ready()) {
            self.notify_user("先导入素材，等分析完成后再生成初剪", true, cx);
            return;
        }
        let clips = autocut::build(p);
        let n = clips.len();
        let secs: f64 = clips.iter().map(|c| c.duration()).sum();
        self.edit_project(cx, |p| p.timeline.clips = clips);
        self.refresh_projects();
        self.notify_user(format!("初剪已生成：{n} 个镜头，共 {secs:.1} 秒"), false, cx);
        self.go(Page::Workflow(Step::Editor), cx);
    }
}

/// Folders dropped onto the window import their media files (one level deep).
fn expand_dirs(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&p) {
                let mut files: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|f| f.is_file() && model::kind_for_path(f).is_some()).collect();
                files.sort();
                out.extend(files);
            }
        } else {
            out.push(p);
        }
    }
    out
}
