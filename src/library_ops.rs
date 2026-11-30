//! 素材库 actions on the root view: open the library, import local files and folders (de-duplicated by
//! contents), run local analysis in the background, add items to projects and keep open projects in step
//! with the library, register the assets of projects made before the library existed.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{Context, PathPromptOptions, PromptLevel, Window};

use crate::app::{AicutApp, HomeTab, Page};
use crate::core::library::{self, Added, Filter, LibItem, Library, License};
use crate::core::model::{Asset, AssetStatus, Project};
use crate::core::media;
use crate::core::search::{self, Hit, Query, Searchable};

/// Library page state.
#[derive(Default)]
pub struct LibState {
    /// None when the library folder could not be opened (`error` says why).
    pub lib: Option<Library>,
    pub error: Option<String>,
    pub filter: Filter,
    /// Item shown in the detail panel.
    pub sel: Option<String>,
    /// Segment highlighted in the detail panel.
    pub sel_seg: Option<String>,
    /// Ticked items (bulk actions).
    pub checked: Vec<String>,
    /// Detail panel tab: 0 片段, 1 口播, 2 信息.
    pub tab: usize,
    pub sort: Sort,
    /// Open dropdown / popover on the library page.
    pub menu: LibMenu,
    /// Folder being renamed.
    pub renaming_folder: Option<String>,
    /// Local analysis worker running.
    pub analyzing: bool,
    /// The video whose pictures, waveform and picture changes are being made in the background now (it is usable
    /// already), and how far that is.
    pub preparing: Option<(String, f32)>,
    /// Fingerprinting files that are being imported.
    pub importing: usize,
    // ---- 提示词搜索
    pub query: String,
    pub q: Query,
    pub hits: Vec<Hit>,
    /// Ticked results: (item id, segment id).
    pub hit_checked: Vec<(String, String)>,
    pub sel_hit: Option<usize>,
    /// When a menu closed by a click outside it (so the same click on its button does not reopen it).
    pub menu_closed: Option<(LibMenu, std::time::Instant)>,
    // ---- preview of an item, a segment or a search result
    pub playing: Option<crate::core::preview::Playback>,
    /// (item id, start, end) being played.
    pub play_range: Option<(String, f64, f64)>,
    pub play_frame: Option<std::sync::Arc<gpui::RenderImage>>,
    /// Position inside the file, seconds.
    pub play_pos: f64,
    pub play_gen: u64,
    /// In/out handle of the selected search result being dragged.
    pub hit_drag: Option<HitDrag>,
    /// New items to AI-analyse once their segments are cut (设置 · 素材库 · 导入后自动 AI 分析).
    pub auto_ai: Vec<String>,
    /// Day the auto-analysis cap was last announced (so it is said once a day).
    pub auto_cap_told: String,
}

/// Dragging the start (or end) handle on a search result's trim bar; `view` is the stretch of the file
/// the bar shows, fixed while dragging.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitDrag {
    pub start: bool,
    pub view: (f64, f64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Newest,
    Name,
    Longest,
}

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::Newest, Sort::Name, Sort::Longest];
    pub fn label(self) -> &'static str {
        match self {
            Sort::Newest => t!("最近导入"),
            Sort::Name => t!("名称"),
            Sort::Longest => t!("时长"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LibMenu {
    #[default]
    None,
    /// 添加素材 ▾
    Add,
    Sort,
    /// 授权 menu for the selected item (or the ticked ones when `bulk`).
    License { bulk: bool },
    /// 移到文件夹 for the ticked items.
    MoveTo,
    /// 加入项目 for the selected item (or the ticked ones).
    AddToProject { bulk: bool },
    /// 提取到项目 for the selected search result (or the ticked ones).
    Extract { bulk: bool },
}

impl LibState {
    /// Open `m`, or close it when it is open (or was closed by this very click).
    pub fn toggle_menu(&mut self, m: LibMenu) {
        let just_closed = self.menu_closed.as_ref().is_some_and(|(x, at)| *x == m && at.elapsed() < std::time::Duration::from_millis(250));
        self.menu = if self.menu == m || just_closed { LibMenu::None } else { m };
        self.menu_closed = None;
    }
    pub fn close_menu(&mut self) {
        if self.menu != LibMenu::None {
            self.menu_closed = Some((std::mem::take(&mut self.menu), std::time::Instant::now()));
        }
    }
    pub fn searching(&self) -> bool {
        !self.q.is_empty()
    }
    pub fn items(&self) -> &[LibItem] {
        self.lib.as_ref().map(|l| l.items.as_slice()).unwrap_or(&[])
    }
    pub fn get(&self, id: &str) -> Option<&LibItem> {
        self.lib.as_ref()?.get(id)
    }
    /// Items the page shows with the current filter and sort.
    pub fn visible(&self) -> Vec<&LibItem> {
        let mut v: Vec<&LibItem> = self.items().iter().filter(|i| self.filter.matches(i)).collect();
        match self.sort {
            Sort::Newest => {}
            Sort::Name => v.sort_by(|a, b| a.title().cmp(b.title())),
            Sort::Longest => v.sort_by(|a, b| b.asset.duration.total_cmp(&a.asset.duration)),
        }
        v
    }
}

/// The project's copy of a library item: same data, the project's own asset id.
fn project_copy(it: &LibItem, asset_id: &str, keep_ai: bool) -> Asset {
    let mut a = it.asset.clone();
    a.id = asset_id.to_string();
    a.lib = Some(it.id().to_string());
    a.ai = keep_ai;
    if !it.origin.title.trim().is_empty() {
        a.name = it.origin.title.clone();
    }
    for s in a.segments.iter_mut() {
        s.asset_id = asset_id.to_string();
    }
    a
}

/// Refresh a project's library assets from the library. True when something changed.
pub fn sync_project(p: &mut Project, lib: &Library) -> bool {
    let mut changed = false;
    for a in p.assets.iter_mut() {
        let Some(it) = a.lib.as_deref().and_then(|l| lib.get(l)) else { continue };
        let fresh = project_copy(it, &a.id, a.ai);
        if serde_json::to_value(&fresh).ok() != serde_json::to_value(&*a).ok() {
            *a = fresh;
            changed = true;
        }
    }
    changed
}

impl AicutApp {
    pub fn open_library(&mut self) {
        match Library::open(&self.store.library_dir) {
            Ok(mut l) => {
                log::info!("library: {} ({} items)", self.store.library_dir.display(), l.items.len());
                // videos an older version cut on import go back to one piece (read again, quickly)
                let old: Vec<String> = l.items.iter().filter(|it| it.cut_by_old_import()).map(|it| it.id().to_string()).collect();
                for id in &old {
                    l.update(id, |it| it.asset.status = AssetStatus::Queued).ok();
                }
                if !old.is_empty() {
                    log::info!("library: {} videos cut by an older import are read again", old.len());
                }
                self.lib.lib = Some(l);
            }
            Err(e) => {
                log::warn!("library: {e:#}");
                self.lib.error = Some(format!("{e:#}"));
            }
        }
    }

    /// Change one library item, save it and pass it on to the open project.
    pub fn lib_update(&mut self, id: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut LibItem)) {
        let Some(lib) = self.lib.lib.as_mut() else { return };
        if let Err(e) = lib.update(id, f) {
            self.notify_user(t!("素材库保存失败：{e}", e = format!("{e:#}")), true, cx);
        }
        if !self.lib.query.is_empty() {
            self.run_lib_search();
        }
        self.sync_open_project(cx);
        cx.notify();
    }

    pub fn sync_open_project(&mut self, cx: &mut Context<Self>) {
        let (Some(p), Some(lib)) = (self.project.as_mut(), self.lib.lib.as_ref()) else { return };
        if sync_project(p, lib) {
            if let Err(e) = self.store.save_project(p) {
                log::warn!("save project: {e:#}");
            }
            // the selected segment may be gone (cut differently): take the one at the playhead, else the first
            let exists = self.sel_segment.as_ref().is_some_and(|id| p.assets.iter().any(|a| a.segments.iter().any(|s| &s.id == id)));
            if !exists {
                let at = self.src.asset.as_ref().and_then(|aid| p.assets.iter().find(|a| &a.id == aid)).and_then(|a| {
                    crate::core::segments::index_at(&a.segments, self.src.playhead).map(|i| a.segments[i].id.clone())
                });
                self.sel_segment = at.or_else(|| p.assets.iter().flat_map(|a| a.segments.first()).next().map(|s| s.id.clone()));
            }
            cx.notify();
        }
    }

    // ------------------------------------------------------------------ import

    pub fn lib_pick(&mut self, folders: bool, into_project: bool, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some(if folders { t!("导入文件夹").into() } else { t!("导入素材").into() }),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update(cx, |app, cx| app.lib_import(paths, into_project, cx)).ok();
            }
        })
        .detach();
    }

    /// Import files and folders (with subfolders) into the library; with `into_project` also add them to the open
    /// project. Files already in the library are not imported again.
    pub fn lib_import(&mut self, paths: Vec<PathBuf>, into_project: bool, cx: &mut Context<Self>) {
        if self.lib.lib.is_none() {
            let e = self.lib.error.clone().unwrap_or_default();
            self.notify_user(t!("素材库打不开：{e}", e = e), true, cx);
            return;
        }
        self.lib.importing += 1;
        cx.notify();
        // 设置 · 素材库: copy new local files into 素材库\本地导入 (files already in the library are not copied again).
        let copy_to = self.settings.library.copy_local.then(|| self.lib.lib.as_ref().map(|l| l.root.join("本地导入"))).flatten();
        let mut known: std::collections::HashSet<String> =
            if copy_to.is_some() { self.lib.items().iter().map(|i| i.fingerprint.clone()).collect() } else { Default::default() };
        let task = cx.background_executor().spawn(async move {
            let (files, skipped) = library::collect_media(&paths);
            let prints: Vec<(PathBuf, anyhow::Result<String>, bool)> = files
                .into_iter()
                .map(|f| {
                    let fp = library::fingerprint(&f);
                    match (&copy_to, &fp) {
                        (Some(dir), Ok(p)) if known.insert(p.clone()) => match copy_into(&f, dir) {
                            Ok(dest) => (dest, fp, true),
                            Err(e) => {
                                log::warn!("copy {} into the library: {e:#}", f.display());
                                (f, fp, false)
                            }
                        },
                        _ => (f, fp, false),
                    }
                })
                .collect();
            (prints, skipped)
        });
        cx.spawn(async move |this, cx| {
            let (prints, mut skipped) = task.await;
            this.update(cx, |app, cx| {
                app.lib.importing -= 1;
                let mut new = 0;
                let mut existing = 0;
                let mut ids = Vec::new();
                let auto = app.settings.library.auto_analyze;
                if let Some(lib) = app.lib.lib.as_mut() {
                    for (path, fp, copied) in prints {
                        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        let added = fp.and_then(|fp| lib.add_local(&path, fp));
                        match added {
                            Ok(Added::New(id)) => {
                                new += 1;
                                if copied {
                                    lib.update(&id, |it| it.owned_file = true).ok();
                                }
                                if auto {
                                    app.lib.auto_ai.push(id.clone());
                                }
                                ids.push(id);
                            }
                            Ok(Added::Existing(id)) => {
                                existing += 1;
                                ids.push(id);
                            }
                            Err(e) => {
                                log::warn!("import {}: {e:#}", path.display());
                                skipped.push(name);
                            }
                        }
                    }
                }
                if into_project {
                    app.add_to_project(&ids, cx);
                } else if let Some(first) = ids.first() {
                    app.lib.sel = Some(first.clone());
                    app.lib.sel_seg = None;
                }
                let mut msg = Vec::new();
                if new > 0 {
                    msg.push(t!("已导入 {new} 个素材", new = new));
                }
                if existing > 0 {
                    msg.push(t!("{existing} 个已在素材库，没有重复导入", existing = existing));
                }
                if !skipped.is_empty() {
                    msg.push(t!("跳过（不是视频、图片或音频，或读不了）：{names}", names = skipped.join(t!("、"))));
                }
                if msg.is_empty() {
                    msg.push(t!("没有找到视频、图片或音频文件").into());
                }
                app.notify_user(msg.join(t!("；")), !skipped.is_empty() || new + existing == 0, cx);
                app.kick_lib_analysis(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Add library items to the open project (skipping ones it already has). Creates a project when none is open.
    /// Returns how many were added; stays on the current page.
    pub fn add_to_project(&mut self, ids: &[String], cx: &mut Context<Self>) -> usize {
        if ids.is_empty() {
            return 0;
        }
        if self.project.is_none() && !self.new_project_quick(cx) {
            return 0;
        }
        let Some(lib) = self.lib.lib.as_ref() else { return 0 };
        let items: Vec<LibItem> = ids.iter().filter_map(|id| lib.get(id).cloned()).collect();
        let mut added = 0;
        self.edit_project(cx, |p| {
            for it in &items {
                if p.assets.iter().any(|a| a.lib.as_deref() == Some(it.id())) {
                    continue;
                }
                let mut aid = it.id().to_string();
                if p.assets.iter().any(|a| a.id == aid) {
                    aid = crate::core::model::new_id("a");
                }
                p.assets.push(project_copy(it, &aid, false));
                added += 1;
            }
        });
        if self.sel_segment.is_none() {
            self.sel_segment = self.project.as_ref().and_then(|p| p.assets.iter().flat_map(|a| a.segments.first()).next()).map(|s| s.id.clone());
        }
        self.refresh_projects();
        added
    }

    /// Add library items to a saved project that is not open.
    pub fn add_to_other_project(&mut self, project_id: &str, ids: &[String], cx: &mut Context<Self>) {
        if let Some(name) = self.project.as_ref().filter(|p| p.id == project_id).map(|p| p.name.clone()) {
            let added = self.add_to_project(ids, cx);
            self.notify_user(if added == 0 { t!("「{name}」里已经有这些素材了", name = name) } else { t!("已加入「{name}」：{added} 条素材", name = name, added = added) }, false, cx);
            return;
        }
        let (Ok(mut p), Some(lib)) = (self.store.load_project(project_id), self.lib.lib.as_ref()) else {
            self.notify_user(t!("打不开这个项目"), true, cx);
            return;
        };
        let mut added = 0;
        for id in ids {
            let Some(it) = lib.get(id) else { continue };
            if p.assets.iter().any(|a| a.lib.as_deref() == Some(id.as_str())) {
                continue;
            }
            let aid = if p.assets.iter().any(|a| a.id == *id) { crate::core::model::new_id("a") } else { id.clone() };
            p.assets.push(project_copy(it, &aid, false));
            added += 1;
        }
        p.modified = chrono::Local::now();
        match self.store.save_project(&p) {
            Ok(()) => self.notify_user(
                if added == 0 { t!("「{name}」里已经有这些素材了", name = p.name) } else { t!("已加入「{name}」：{added} 条素材", name = p.name, added = added) },
                false,
                cx,
            ),
            Err(e) => self.notify_user(t!("保存项目失败：{e}", e = format!("{e:#}")), true, cx),
        }
        self.refresh_projects();
    }

    // ------------------------------------------------------------------ local analysis

    /// Read queued library items, one at a time, in two steps like 剪映: first every new file quickly (info, a
    /// poster, the whole file as one segment — usable from then on), then, in the background, each video's
    /// pictures, waveform and picture changes (`details_pending`, also left over from the last run).
    pub fn kick_lib_analysis(&mut self, cx: &mut Context<Self>) {
        if self.lib.analyzing {
            return;
        }
        let Some(tools) = self.tools.clone() else {
            if self.lib.items().iter().any(|i| i.asset.status == AssetStatus::Queued) {
                let msg = self.tools_error.clone().unwrap_or_else(|| t!("找不到 FFmpeg").into());
                self.notify_user(msg, true, cx);
            }
            return;
        };
        self.lib.analyzing = true;
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            loop {
                // the quick read of a new file first; else the slow part of one already read
                let next = this
                    .update(cx, |app, cx| {
                        let lib = app.lib.lib.as_mut()?;
                        if let Some(id) = lib.items.iter().find(|i| i.asset.status == AssetStatus::Queued && !i.missing).map(|i| i.id().to_string()) {
                            lib.update(&id, |it| it.asset.status = AssetStatus::Analyzing(0.)).ok();
                            app.sync_open_project(cx);
                            cx.notify();
                            return lib_item_asset(app, &id).map(|a| (a, true));
                        }
                        let id = lib.items.iter().find(|i| i.asset.details_pending && i.asset.is_ready() && !i.missing)?.id().to_string();
                        app.lib.preparing = Some((id.clone(), 0.));
                        cx.notify();
                        lib_item_asset(app, &id).map(|a| (a, false))
                    })
                    .ok()
                    .flatten();
                let Some((asset, quick)) = next else { break };
                let id = asset.id.clone();
                let (name, started) = (asset.name.clone(), std::time::Instant::now());
                let cache = store.asset_cache(&id);
                if quick {
                    let tools = tools.clone();
                    let outcome = cx.background_executor().spawn(async move { media::analyze_quick(&tools, asset, &cache) }).await;
                    match &outcome {
                        Ok(a) => log::info!("library: {name} read in {:.1} s, {} segments", started.elapsed().as_secs_f64(), a.segments.len()),
                        Err(e) => log::info!("library: {name} failed after {:.1} s: {e:#}", started.elapsed().as_secs_f64()),
                    }
                    let applied = this.update(cx, |app, cx| {
                        let err = outcome.as_ref().err().map(|e| format!("{e:#}"));
                        let before = app.lib.get(&id).map(|it| it.asset.segments.clone()).unwrap_or_default();
                        let after = outcome.as_ref().map(|a| a.segments.clone()).unwrap_or_default();
                        app.lib_update(&id, cx, |it| match outcome {
                            Ok(done) => {
                                let keep_id = it.id().to_string();
                                it.asset = done;
                                it.asset.id = keep_id;
                            }
                            Err(_) => it.asset.status = AssetStatus::Error(err.clone().unwrap_or_default()),
                        });
                        // read again (an older import's pieces): the project's 必用镜头 and fills move along
                        if err.is_none() && !before.is_empty() && !after.is_empty() {
                            let map = crate::core::segments::remap(&before, &after);
                            app.remap_project_refs(&map, cx);
                        }
                        if let Some(e) = err {
                            let name = app.lib.get(&id).map(|i| i.title().to_string()).unwrap_or_default();
                            app.notify_user(t!("「{name}」读取失败：{e}", name = name, e = e), true, cx);
                        } else if let Some(i) = app.lib.auto_ai.iter().position(|x| *x == id) {
                            app.lib.auto_ai.remove(i);
                            app.auto_analyze(&id, cx);
                        }
                        // the file on screen gets its player and pictures now that it is readable
                        app.src_prepare_mpv(false, cx);
                        app.refresh_projects();
                    });
                    if applied.is_err() {
                        return;
                    }
                    continue;
                }
                // the slow part, shown on the file's line while it runs (the file is usable meanwhile)
                let progress = Arc::new(Mutex::new(0f32));
                let result: Arc<Mutex<Option<anyhow::Result<media::Details>>>> = Arc::new(Mutex::new(None));
                {
                    let (tools, progress, result) = (tools.clone(), progress.clone(), result.clone());
                    cx.background_executor()
                        .spawn(async move {
                            let r = media::analyze_details(&tools, &asset, &cache, &|p| *progress.lock().unwrap() = p);
                            *result.lock().unwrap() = Some(r);
                        })
                        .detach();
                }
                let outcome = loop {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    if let Some(r) = result.lock().unwrap().take() {
                        break r;
                    }
                    let p = *progress.lock().unwrap();
                    let alive = this.update(cx, |app, cx| {
                        app.lib.preparing = Some((id.clone(), p));
                        cx.notify();
                    });
                    if alive.is_err() {
                        return;
                    }
                };
                match &outcome {
                    Ok(d) => log::info!("library: {name} pictures, waveform and {} picture changes in {:.1} s", d.cuts.len(), started.elapsed().as_secs_f64()),
                    Err(e) => log::warn!("library: {name} pictures and waveform failed after {:.1} s: {e:#}", started.elapsed().as_secs_f64()),
                }
                let applied = this.update(cx, |app, cx| {
                    app.lib.preparing = None;
                    // only the pictures, waveform and picture changes: cuts made meanwhile stay
                    app.lib_update(&id, cx, |it| match outcome {
                        Ok(d) => media::apply_details(&mut it.asset, d),
                        // not tried again on every start: the file plays and cuts without them
                        Err(_) => it.asset.details_pending = false,
                    });
                    // the 片段条 reads the new keyframe pictures
                    app.src.kf.borrow_mut().take();
                    app.src_fill_thumbs(cx);
                });
                if applied.is_err() {
                    return;
                }
            }
            this.update(cx, |app, cx| {
                app.lib.analyzing = false;
                app.lib.preparing = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 导入后自动 AI 分析: queue one new item unless today's cap is reached (counted in library.db).
    pub fn auto_analyze(&mut self, id: &str, cx: &mut Context<Self>) {
        let ls = self.settings.library.clone();
        if !ls.auto_analyze || !self.ai().is_remote() || self.analyzable(&[id.to_string()]).is_empty() {
            return;
        }
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let done = self
            .lib
            .lib
            .as_ref()
            .and_then(|l| l.meta("auto_ai"))
            .and_then(|v| v.strip_prefix(&format!("{today} ")).and_then(|n| n.parse::<u32>().ok()))
            .unwrap_or(0);
        if ls.auto_daily > 0 && done >= ls.auto_daily {
            if self.lib.auto_cap_told != today {
                self.lib.auto_cap_told = today;
                self.notify_user(t!("今天已经自动分析了 {n} 条，到了设置里的上限；其余的可以勾选后手动分析", n = ls.auto_daily), false, cx);
            }
            return;
        }
        let est = self.analyze_price(id).unwrap_or(0);
        let title = self.lib.get(id).map(|i| i.title().to_string()).unwrap_or_default();
        self.add_task(crate::core::tasks::Task::analyze(id, &title, est));
        self.lib_update(id, cx, |it| it.ai = crate::core::library::AiState::Queued);
        if let Some(l) = self.lib.lib.as_mut() {
            l.set_meta("auto_ai", &format!("{today} {}", done + 1)).ok();
        }
        self.kick_ai_analysis(cx);
    }

    pub fn update_settings(&mut self, f: impl FnOnce(&mut crate::core::store::Settings), cx: &mut Context<Self>) {
        f(&mut self.settings);
        self.persist_settings();
        self.kick_downloads(cx);
        cx.notify();
    }

    /// 设置 · 素材库: forget items whose files are gone (nothing on disk is touched).
    pub fn lib_remove_missing(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.lib.items().iter().filter(|i| i.missing).map(|i| i.id().to_string()).collect();
        let Some(lib) = self.lib.lib.as_mut() else { return };
        let mut n = 0;
        for id in &ids {
            if lib.remove(id, true).ok().flatten().is_some() {
                n += 1;
            }
        }
        self.lib.checked.retain(|c| !ids.contains(c));
        if self.lib.sel.as_ref().is_some_and(|s| ids.contains(s)) {
            self.lib.sel = None;
        }
        self.notify_user(t!("已移除 {n} 条找不到文件的记录", n = n), false, cx);
    }

    pub fn lib_retry(&mut self, id: &str, cx: &mut Context<Self>) {
        self.lib_update(id, cx, |it| it.asset.status = AssetStatus::Queued);
        self.kick_lib_analysis(cx);
    }

    /// 重新定位: the user points at the moved file.
    pub fn lib_relocate(&mut self, id: &str, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("找到这个文件").into()) });
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update(cx, |app, cx| {
                let fp = library::fingerprint(&path).unwrap_or_default();
                let same = app.lib.get(&id).is_some_and(|it| it.fingerprint.is_empty() || it.fingerprint == fp);
                let p2 = path.clone();
                app.lib_update(&id, cx, |it| {
                    it.asset.path = p2;
                    it.missing = false;
                    if !same {
                        // a different file: read it again
                        it.fingerprint = fp;
                        it.asset.status = AssetStatus::Queued;
                    }
                });
                if !same {
                    app.notify_user(t!("这个文件和原来的内容不一样，已按新文件重新读取"), false, cx);
                    app.kick_lib_analysis(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------------ edits

    pub fn lib_set_license(&mut self, ids: &[String], license: License, cx: &mut Context<Self>) {
        for id in ids {
            let l = license.clone();
            self.lib_update(id, cx, |it| {
                // stock footage keeps its licence
                if !matches!(it.license, License::Commercial { .. }) {
                    it.license = l;
                }
            });
        }
        self.lib.menu = LibMenu::None;
        cx.notify();
    }

    pub fn lib_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(lib) = self.lib.lib.as_mut() else { return };
        let n = (1..).find(|n| !lib.folders.iter().any(|f| f.name == format!("新建文件夹 {n}"))).unwrap_or(1);
        match lib.create_folder(&format!("新建文件夹 {n}")) {
            Ok(id) => {
                self.lib.filter = Filter::Folder(id.clone());
                self.start_folder_rename(&id, window, cx);
            }
            Err(e) => self.notify_user(t!("新建文件夹失败：{e}", e = format!("{e:#}")), true, cx),
        }
    }

    pub fn start_folder_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.lib.lib.as_ref().and_then(|l| l.folders.iter().find(|f| f.id == id)).map(|f| f.name.clone()).unwrap_or_default();
        self.lib.renaming_folder = Some(id.to_string());
        let input = self.inputs().folder_name.clone();
        input.update(cx, |i, cx| i.set_text(name, cx));
        window.focus(&gpui::Focusable::focus_handle(input.read(cx), cx));
        cx.notify();
    }

    pub fn commit_folder_rename(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(id) = self.lib.renaming_folder.take() else { return };
        if let Some(lib) = self.lib.lib.as_mut() {
            if let Err(e) = lib.rename_folder(&id, &name) {
                self.notify_user(t!("改名失败：{e}", e = format!("{e:#}")), true, cx);
            }
        }
        cx.notify();
    }

    pub fn lib_delete_folder(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.lib.lib.as_ref().and_then(|l| l.folders.iter().find(|f| f.id == id)).map(|f| f.name.clone()).unwrap_or_default();
        let answer = window.prompt(PromptLevel::Warning, &t!("删除文件夹「{name}」？", name = name), Some(t!("里面的素材还留在素材库里。")), &[t!("删除"), t!("取消")], cx);
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |app, cx| {
                    if let Some(lib) = app.lib.lib.as_mut() {
                        lib.delete_folder(&id).ok();
                    }
                    if app.lib.filter == Filter::Folder(id.clone()) {
                        app.lib.filter = Filter::All;
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    pub fn lib_move_to_folder(&mut self, ids: &[String], folder: &str, cx: &mut Context<Self>) {
        if let Some(lib) = self.lib.lib.as_mut() {
            if let Err(e) = lib.set_folder(ids, folder, true) {
                self.notify_user(t!("保存失败：{e}", e = format!("{e:#}")), true, cx);
            }
        }
        let name = self.lib.lib.as_ref().and_then(|l| l.folders.iter().find(|f| f.id == folder)).map(|f| f.name.clone()).unwrap_or_default();
        self.lib.menu = LibMenu::None;
        self.notify_user(t!("已放进「{name}」：{n} 条", name = name, n = ids.len()), false, cx);
    }

    pub fn lib_remove_from_folder(&mut self, ids: &[String], folder: &str, cx: &mut Context<Self>) {
        if let Some(lib) = self.lib.lib.as_mut() {
            lib.set_folder(ids, folder, false).ok();
        }
        cx.notify();
    }

    /// Delete items from the library after asking. Projects that use them keep working (downloaded files they
    /// use are kept).
    pub fn lib_delete(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let used: Vec<&str> = ids.iter().filter(|id| self.projects.iter().any(|p| p.libs.iter().any(|l| l == *id))).map(|s| s.as_str()).collect();
        let title = if ids.len() == 1 {
            t!("从素材库删除「{name}」？", name = self.lib.get(&ids[0]).map(|i| i.title().to_string()).unwrap_or_default())
        } else {
            t!("从素材库删除这 {n} 条素材？", n = ids.len())
        };
        let detail = if used.is_empty() {
            t!("本地文件不会被删除；下载到素材库的文件会一起删除。").to_string()
        } else {
            t!("其中 {n} 条有项目在用，这些项目还能继续用（文件保留）。本地文件不会被删除。", n = used.len())
        };
        let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &[t!("删除"), t!("取消")], cx);
        let used: Vec<String> = used.into_iter().map(String::from).collect();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            this.update(cx, |app, cx| {
                let Some(lib) = app.lib.lib.as_mut() else { return };
                for id in &ids {
                    let keep = used.contains(id);
                    if let Err(e) = lib.remove(id, keep) {
                        log::warn!("remove {id}: {e:#}");
                    }
                    if !keep {
                        std::fs::remove_dir_all(app.store.asset_cache(id)).ok();
                    }
                }
                app.lib.checked.retain(|c| !ids.contains(c));
                if app.lib.sel.as_ref().is_some_and(|s| ids.contains(s)) {
                    app.lib.sel = None;
                }
                app.notify_user(t!("已删除 {n} 条素材", n = ids.len()), false, cx);
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------------ preview

    /// Play `start..end` of an item in the detail panel (with sound). Playing again stops.
    pub fn lib_play(&mut self, id: &str, start: f64, end: f64, cx: &mut Context<Self>) {
        if self.lib.playing.is_some() {
            return self.lib_stop(cx);
        }
        let Some(it) = self.lib.get(id) else { return };
        let Some(tools) = self.tools.clone() else {
            return self.notify_user(t!("找不到 FFmpeg，无法播放"), true, cx);
        };
        if it.missing {
            return self.notify_user(t!("文件找不到了，先重新定位"), true, cx);
        }
        let a = &it.asset;
        let mut p = self.preview_project(a);
        let (start, end) = (start.max(0.), if end > start { end } else { a.duration.max(start + 0.5) });
        p.timeline.clips = vec![crate::core::model::Clip { id: "c".into(), asset_id: a.id.clone(), src_in: start, src_out: end, locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None }];
        match crate::core::preview::Playback::start(&tools, &p, 0., 640, 30, true) {
            Ok(pb) => {
                self.lib.playing = Some(pb);
                self.lib.play_range = Some((id.to_string(), start, end));
                self.lib.play_pos = start;
                self.lib.play_gen += 1;
                let gen = self.lib.play_gen;
                cx.spawn(async move |this, cx| loop {
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                    if !this.update(cx, |app, cx| app.lib_play_tick(gen, cx)).unwrap_or(false) {
                        break;
                    }
                })
                .detach();
                cx.notify();
            }
            Err(e) => self.notify_user(format!("{e:#}"), true, cx),
        }
    }

    /// A throwaway project holding one asset, shaped like it (for previews).
    pub fn preview_project(&self, a: &Asset) -> Project {
        use crate::core::model::Aspect;
        let aspect = if a.width > a.height { Aspect::Landscape } else if a.width < a.height { Aspect::Portrait } else { Aspect::Square };
        Project {
            version: crate::core::model::PROJECT_VERSION,
            id: "preview".into(),
            name: String::new(),
            created: chrono::Local::now(),
            modified: chrono::Local::now(),
            brief: crate::core::model::Brief { aspect, ..Default::default() },
            assets: vec![a.clone()],
            pinned: Vec::new(),
            timeline: Default::default(),
            exports: Vec::new(),
            reference: None,
            extracts: Vec::new(),
        }
    }

    pub fn lib_stop(&mut self, cx: &mut Context<Self>) {
        if self.lib.playing.take().is_some() {
            self.lib.play_gen += 1;
        }
        self.lib.play_range = None;
        if let Some(old) = self.lib.play_frame.take() {
            crate::ui::release_image(old, cx);
        }
        cx.notify();
    }

    fn lib_play_tick(&mut self, gen: u64, cx: &mut Context<Self>) -> bool {
        use crate::core::preview::Tick;
        if self.lib.play_gen != gen {
            return false;
        }
        let here = self.page == Page::Home(HomeTab::Library) && matches!(self.overlay, crate::app::Overlay::None | crate::app::Overlay::Tasks);
        let Some(pb) = self.lib.playing.as_mut().filter(|_| here) else {
            self.lib_stop(cx);
            return false;
        };
        let size = pb.size;
        match pb.tick() {
            Tick::Waiting => true,
            Tick::Frame { time, frame } => {
                if let Some(img) = frame.and_then(|f| crate::editor_ops::render_image(size, f)) {
                    if let Some(old) = self.lib.play_frame.replace(img) {
                        crate::ui::release_image(old, cx);
                    }
                }
                self.lib.play_pos = self.lib.play_range.as_ref().map(|r| r.1).unwrap_or(0.) + time;
                cx.notify();
                true
            }
            Tick::Ended => {
                self.lib.playing = None;
                self.lib.play_gen += 1;
                cx.notify();
                false
            }
            Tick::Failed(e) => {
                self.lib_stop(cx);
                self.notify_user(t!("播放失败：{e}", e = e), true, cx);
                false
            }
        }
    }

    pub fn lib_select(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.lib.sel.as_deref() != Some(id) {
            self.lib_stop(cx);
            self.lib.sel = Some(id.to_string());
            self.lib.sel_seg = None;
            self.lib.menu = LibMenu::None;
        }
        cx.notify();
    }

    pub fn lib_toggle_check(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(i) = self.lib.checked.iter().position(|c| c == id) {
            self.lib.checked.remove(i);
        } else {
            self.lib.checked.push(id.to_string());
        }
        cx.notify();
    }

    // ------------------------------------------------------------------ 提示词搜索

    pub fn lib_query_changed(&mut self, s: String, cx: &mut Context<Self>) {
        self.lib.query = s;
        self.run_lib_search();
        cx.notify();
    }

    pub fn lib_search_now(&mut self, s: String, cx: &mut Context<Self>) {
        self.lib.query = s;
        self.run_lib_search();
        self.lib.sel_hit = (!self.lib.hits.is_empty()).then_some(0);
        cx.notify();
    }

    pub fn lib_clear_search(&mut self, cx: &mut Context<Self>) {
        let input = self.inputs().lib_search.clone();
        input.update(cx, |i, cx| i.set_text("", cx));
        self.lib.query.clear();
        self.run_lib_search();
        cx.notify();
    }

    /// Search the items the left column shows (all, a source, a folder …).
    pub fn run_lib_search(&mut self) {
        let q = search::parse(&self.lib.query);
        let st = &self.lib;
        let items: Vec<Searchable> = st
            .items()
            .iter()
            .filter(|i| st.filter.matches(i) && i.asset.is_ready() && !i.missing)
            .map(|i| Searchable { id: i.id(), title: i.title(), asset: &i.asset, lines: &i.transcript, analyzed: i.analyzed() })
            .collect();
        let mut hits = search::search(&items, &q);
        hits.truncate(200);
        let keep_sel = self.lib.sel_hit.and_then(|i| self.lib.hits.get(i)).map(|h| (h.id.clone(), h.seg.clone()));
        self.lib.hit_checked.retain(|(i, s)| hits.iter().any(|h| &h.id == i && &h.seg == s));
        self.lib.sel_hit = keep_sel.and_then(|(i, s)| hits.iter().position(|h| h.id == i && h.seg == s));
        self.lib.hits = hits;
        self.lib.q = q;
    }

    pub fn lib_toggle_hit(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(h) = self.lib.hits.get(i) else { return };
        let key = (h.id.clone(), h.seg.clone());
        if let Some(p) = self.lib.hit_checked.iter().position(|k| *k == key) {
            self.lib.hit_checked.remove(p);
        } else {
            self.lib.hit_checked.push(key);
        }
        cx.notify();
    }

    /// Items in the search scope that AI analysis has not described yet.
    pub fn lib_unanalyzed_in_scope(&self) -> Vec<&LibItem> {
        self.lib.items().iter().filter(|i| self.lib.filter.matches(i) && !i.analyzed() && i.asset.kind != crate::core::model::AssetKind::Audio).collect()
    }

    pub fn go_library(&mut self, cx: &mut Context<Self>) {
        self.go(Page::Home(HomeTab::Library), cx);
    }

    // ------------------------------------------------------------------ projects made before the library

    /// Register the assets of every saved project in the library, once. Fingerprints are read in the background.
    pub fn register_old_projects(&mut self, cx: &mut Context<Self>) {
        let Some(lib) = self.lib.lib.as_ref() else { return };
        if lib.meta("projects_registered").is_some() {
            return;
        }
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            let mut out = Vec::new();
            for s in store.list_projects() {
                let Ok(p) = store.load_project(&s.id) else { continue };
                for a in p.assets.iter().filter(|a| a.lib.is_none() && !a.ai) {
                    out.push((p.id.clone(), a.id.clone(), library::fingerprint(&a.path).ok()));
                }
            }
            out
        });
        cx.spawn(async move |this, cx| {
            let found = task.await;
            this.update(cx, |app, cx| {
                let mut by_project: std::collections::BTreeMap<String, Vec<(String, Option<String>)>> = Default::default();
                for (pid, aid, fp) in found {
                    by_project.entry(pid).or_default().push((aid, fp));
                }
                let mut n = 0;
                for (pid, assets) in by_project {
                    let open = app.project.as_ref().is_some_and(|p| p.id == pid);
                    let loaded = if open { app.project.clone() } else { app.store.load_project(&pid).ok() };
                    let Some(mut p) = loaded else { continue };
                    let Some(lib) = app.lib.lib.as_mut() else { return };
                    for (aid, fp) in assets {
                        if let Some(a) = p.assets.iter_mut().find(|a| a.id == aid && a.lib.is_none()) {
                            if register_asset(lib, a, fp.unwrap_or_default()) {
                                n += 1;
                            }
                        }
                    }
                    if open {
                        app.project = Some(p.clone());
                    }
                    app.store.save_project(&p).ok();
                }
                if let Some(lib) = app.lib.lib.as_ref() {
                    lib.set_meta("projects_registered", &chrono::Local::now().to_rfc3339()).ok();
                }
                if n > 0 {
                    log::info!("library: registered {n} assets from older projects");
                    app.refresh_projects();
                    app.kick_lib_analysis(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Register the open project's unregistered assets (a project copied in from another computer, …).
    pub fn register_project_assets(&mut self, cx: &mut Context<Self>) {
        let (Some(p), Some(lib)) = (self.project.as_mut(), self.lib.lib.as_mut()) else { return };
        let mut changed = false;
        for a in p.assets.iter_mut().filter(|a| a.lib.is_none() && !a.ai && a.path.exists()) {
            let fp = library::fingerprint(&a.path).unwrap_or_default();
            changed |= register_asset(lib, a, fp);
        }
        if changed {
            self.store.save_project(p).ok();
            self.refresh_projects();
        }
        self.sync_open_project(cx);
        self.kick_lib_analysis(cx);
    }
}

fn lib_item_asset(app: &AicutApp, id: &str) -> Option<Asset> {
    app.lib.get(id).map(|i| i.asset.clone())
}

/// Link a project asset to the library: to the item with the same contents, or to a new item made from it.
/// The project's local analysis is kept when the library has none yet. True when the asset was linked.
fn register_asset(lib: &mut Library, a: &mut Asset, fp: String) -> bool {
    if let Some(it) = lib.by_fingerprint(&fp) {
        let id = it.id().to_string();
        if !it.asset.is_ready() && a.is_ready() {
            let mut copy = a.clone();
            copy.id = id.clone();
            copy.lib = None;
            for s in copy.segments.iter_mut() {
                s.asset_id = id.clone();
            }
            lib.update(&id, |it| it.asset = copy).ok();
        }
        a.lib = Some(id);
        return true;
    }
    if fp.is_empty() && !a.path.exists() {
        return false;
    }
    let mut copy = a.clone();
    copy.lib = None;
    if matches!(copy.status, AssetStatus::Analyzing(_)) {
        copy.status = AssetStatus::Queued;
    }
    if lib.get(&copy.id).is_some() {
        copy.id = crate::core::model::new_id("a");
        for s in copy.segments.iter_mut() {
            s.asset_id = copy.id.clone();
        }
    }
    let id = copy.id.clone();
    let mut it = LibItem::local(copy, fp);
    it.imported = chrono::Local::now();
    if lib.put(it).is_err() {
        return false;
    }
    a.lib = Some(id);
    true
}


/// Copy a file into `dir`, keeping its name ("名字 (2).mp4" when taken). Returns the new path.
fn copy_into(src: &std::path::Path, dir: &std::path::Path) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "素材".into());
    let ext = src.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut dest = dir.join(format!("{stem}{ext}"));
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    std::fs::copy(src, &dest)?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::Segment;

    #[test]
    fn project_copies_follow_the_library() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("冲煮实拍 B.mp4");
        std::fs::write(&f, b"video bytes").unwrap();
        let mut lib = Library::open(&d.path().join("lib")).unwrap();
        let id = lib.add_local(&f, library::fingerprint(&f).unwrap()).unwrap().id().to_string();
        let it = lib.get(&id).unwrap().clone();
        let mut p = crate::core::store::Store::at(d.path().join("P"), d.path().join("c"), d.path().join("s.json")).create_project("t").unwrap();
        p.assets.push(project_copy(&it, "a-proj", false));
        assert!(!sync_project(&mut p, &lib), "fresh copy is in step");

        // local analysis lands in the library → the project picks it up under its own asset id
        lib.update(&id, |it| {
            it.asset.status = AssetStatus::Ready;
            it.asset.segments = vec![Segment { id: "s1".into(), asset_id: id.clone(), start: 0., end: 2., description: "杯口冒热气".into(), ..Default::default() }];
        })
        .unwrap();
        assert!(sync_project(&mut p, &lib));
        let a = &p.assets[0];
        assert_eq!((a.id.as_str(), a.lib.as_deref()), ("a-proj", Some(id.as_str())));
        assert!(a.is_ready());
        assert_eq!(a.segments[0].asset_id, "a-proj");
        assert_eq!(a.segments[0].description, "杯口冒热气");
        assert!(!sync_project(&mut p, &lib));
    }

    #[test]
    fn old_assets_register_once_and_keep_their_analysis() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("营地实拍 A.mp4");
        std::fs::write(&f, b"bytes").unwrap();
        let fp = library::fingerprint(&f).unwrap();
        let mut lib = Library::open(&d.path().join("lib")).unwrap();
        let mut a1 = media::new_asset(&f).unwrap();
        a1.status = AssetStatus::Ready;
        a1.segments = vec![Segment { id: "s1".into(), asset_id: a1.id.clone(), label: "片段 1".into(), ..Default::default() }];
        assert!(register_asset(&mut lib, &mut a1, fp.clone()));
        assert_eq!(a1.lib.as_deref(), Some(a1.id.as_str()), "keeps its id as the library id");
        assert!(lib.get(&a1.id).unwrap().asset.is_ready());
        // the same file in another old project → same library item
        let mut a2 = media::new_asset(&f).unwrap();
        assert!(register_asset(&mut lib, &mut a2, fp));
        assert_eq!(a2.lib, a1.lib);
        assert_eq!(lib.items.len(), 1);
        // a missing file without a fingerprint is left alone
        let mut gone = media::new_asset(&d.path().join("gone.mp4")).unwrap();
        assert!(!register_asset(&mut lib, &mut gone, String::new()));
    }
}
