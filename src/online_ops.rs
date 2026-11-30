//! Online footage (docs/产品设计.md 6.0.2 / 7.0.2a): 抖音 share links and keyword search through the AICut
//! backend, downloads straight to this computer in the 任务中心, then into the 素材库. Also the account
//! balance and price list shown in the title bar and on buttons that cost credits.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use gpui::Context;

use crate::ai::types::{Account, LinkResolveRequest, OnlineVideo, Pricing, ResolvedLink, VideoSearchRequest};
use crate::ai::{Ai, AiError};
use crate::app::{AicutApp, Overlay};
use crate::core::download::{self, Stop};
use crate::core::library::{self, LibItem, License, Origin, Source};
use crate::core::tasks::{self, DownloadJob, Task, TaskKind, TaskState};

/// At most this many downloads at once (设置 · 素材库 will make it adjustable).

#[derive(Default)]
pub struct OnlineState {
    /// Newest first.
    pub tasks: Vec<Task>,
    /// 任务中心 tab: 0 全部, 1 进行中, 2 已完成, 3 失败.
    pub task_tab: usize,
    pub cancels: HashMap<String, Arc<AtomicBool>>,
    pub account: Option<Account>,
    pub pricing: Option<Pricing>,
    pub pricing_at: Option<Instant>,
    pub link: LinkModal,
    pub find: FindModal,
    /// Items waiting for the AI 分析 confirmation.
    pub analyze_ask: Vec<String>,
    /// When the 任务中心 drawer closed by a click outside it (its title bar button must not reopen it).
    pub drawer_closed: Option<Instant>,
}

#[derive(Default)]
pub struct LinkModal {
    pub resolving: bool,
    /// Links the rows below were read for.
    pub resolved_for: Vec<String>,
    pub rows: Vec<ResolvedLink>,
    pub error: Option<String>,
    /// 原画质 (costs credits per work, charged when the download starts).
    pub original: bool,
    /// 都是我自己的作品 instead of 未确认.
    pub mine: bool,
    /// Also add to the open project.
    pub into_project: bool,
    /// Bumped on every edit, so a pending automatic read only runs for the latest text.
    pub gen: u64,
    /// Import as soon as the links are read (`--link-import-now`, CI).
    pub auto: bool,
}

#[derive(Default)]
pub struct FindModal {
    pub stock: bool,
    /// 抖音: 发布时间 (0 = 不限), 类型 label, 时长. 正版: 横竖屏, 时长.
    pub days: u32,
    pub label: &'static str,
    pub duration: &'static str,
    pub orientation: &'static str,
    pub searching: bool,
    pub query: String,
    pub items: Vec<OnlineVideo>,
    /// Picked result ids.
    pub picked: Vec<String>,
    pub next_page: Option<u32>,
    pub error: Option<String>,
    pub cached: bool,
    /// cover_url → downloaded file.
    pub covers: HashMap<String, PathBuf>,
    pub into_project: bool,
    /// Pick the first N results and import them as soon as they arrive (`--find-pick N`, CI).
    pub auto_pick: usize,
}

/// 抖音 links in pasted share text, in order, without repeats.
pub fn find_links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("http") {
        let tail = &rest[i..];
        let end = tail.find(|c: char| c.is_whitespace() || !c.is_ascii() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']')).unwrap_or(tail.len());
        let url = tail[..end].trim_end_matches(['.', ',', ';', '!', '?']);
        if (url.starts_with("http://") || url.starts_with("https://")) && (url.contains("douyin.com") || url.contains("iesdouyin.com")) && !out.iter().any(|u| u == url) {
            out.push(url.to_string());
        }
        rest = &tail[end.max(4)..];
    }
    out
}

fn friendly(e: &anyhow::Error) -> String {
    match e.downcast_ref::<AiError>() {
        Some(a) => a.to_string(),
        None => format!("{e:#}"),
    }
}

fn source_of(v: &OnlineVideo) -> Source {
    if v.source == "douyin" {
        Source::Douyin
    } else {
        Source::Stock
    }
}

/// Fresh download address for a 抖音 work (also used when the old one expired).
fn resolve_one(ai: &Ai, video: &OnlineVideo, quality: &str) -> Result<(OnlineVideo, String)> {
    let Ai::Remote(r) = ai else { return Err(AiError::NotConfigured.into()) };
    let link = if video.link.is_empty() { format!("https://www.douyin.com/video/{}", video.id) } else { video.link.clone() };
    let resp = r.resolve_links(&LinkResolveRequest { text: String::new(), links: vec![link], quality: quality.into() })?;
    let item = resp.items.into_iter().next().ok_or_else(|| anyhow!(t!("后端没有返回这条作品")))?;
    match (item.ok, item.video) {
        (true, Some(v)) => Ok((v, item.note)),
        _ => Err(anyhow!(item.error.map(|e| e.message).filter(|m| !m.is_empty()).unwrap_or_else(|| t!("暂时无法读取此链接").into()))),
    }
}

/// The blocking part of a download: get an address if needed, fetch with retries. Returns the file, the
/// work's final info and a note for the user.
fn run_download(ai: &Ai, job: &DownloadJob, dir: PathBuf, progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<(PathBuf, OnlineVideo, String)> {
    let mut video = job.video.clone();
    let mut note = String::new();
    let expired = video.download.as_ref().and_then(|d| d.expires_at.as_deref()).and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).is_some_and(|t| t < chrono::Utc::now() + chrono::Duration::minutes(2));
    if job.source == Source::Douyin && (video.download.is_none() || job.quality == "original" || expired) {
        (video, note) = resolve_one(ai, &video, if job.quality.is_empty() { "default" } else { &job.quality })?;
    }
    let title = if video.title.trim().is_empty() { video.id.clone() } else { video.title.clone() };
    let stem = { let s = library::safe_name(&title, 60); if s.is_empty() { video.id.clone() } else { s } };
    let out = crate::core::render::unique_path(&dir, &stem, "mp4");
    let mut attempt = 0;
    loop {
        let dl = video.download.clone().ok_or_else(|| anyhow!(t!("后端没有给下载地址")))?;
        match download::fetch(&dl.url, &dl.headers, &out, progress, cancel) {
            Ok(_) => return Ok((out, video, note)),
            Err(e) if e.downcast_ref::<Stop>() == Some(&Stop::Cancelled) => return Err(e),
            Err(e) if attempt >= 2 => return Err(e),
            Err(e) => {
                attempt += 1;
                if e.downcast_ref::<Stop>() == Some(&Stop::Expired) && job.source == Source::Douyin {
                    (video, note) = resolve_one(ai, &video, if job.quality.is_empty() { "default" } else { &job.quality })?;
                } else {
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        }
    }
}

fn mb(b: u64) -> String {
    format!("{:.1}", b as f64 / 1e6)
}

impl AicutApp {
    // ------------------------------------------------------------------ account and prices

    pub fn refresh_account(&mut self, cx: &mut Context<Self>) {
        let Ai::Remote(r) = self.ai() else {
            self.online.account = None;
            return;
        };
        let task = cx.background_executor().spawn(async move { r.account() });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |app, cx| {
                match res {
                    Ok(a) => app.online.account = Some(a),
                    Err(e) => log::info!("account: {e}"),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fetch the price list when it is missing or older than 5 minutes.
    pub fn ensure_pricing(&mut self, cx: &mut Context<Self>) {
        let Ai::Remote(r) = self.ai() else { return };
        if self.online.pricing_at.is_some_and(|t| t.elapsed() < Duration::from_secs(300)) {
            return;
        }
        self.online.pricing_at = Some(Instant::now());
        let task = cx.background_executor().spawn(async move { r.pricing() });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |app, cx| {
                match res {
                    Ok(p) => app.online.pricing = Some(p),
                    Err(e) => {
                        log::info!("pricing: {e}");
                        // try again in about a minute, not on every redraw
                        app.online.pricing_at = Instant::now().checked_sub(Duration::from_secs(240));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Price per unit of an item for button labels, e.g. 原画质 「每条 1 积分」.
    pub fn price_of(&self, code: &str) -> Option<f64> {
        self.online.pricing.as_ref()?.item(code).filter(|i| i.enabled).map(|i| i.price)
    }

    // ------------------------------------------------------------------ 抖音链接

    pub fn open_link_import(&mut self, cx: &mut Context<Self>) {
        self.lib.menu = crate::library_ops::LibMenu::None;
        self.online.link = LinkModal { into_project: self.project.is_some() && !matches!(self.page, crate::app::Page::Home(_)), ..Default::default() };
        let input = self.inputs().link_text.clone();
        input.update(cx, |i, cx| i.set_text("", cx));
        self.ensure_pricing(cx);
        self.open(Overlay::LinkImport, cx);
    }

    /// The pasted text changed: read the links shortly after the user stops typing.
    pub fn link_text_changed(&mut self, text: String, cx: &mut Context<Self>) {
        self.online.link.gen += 1;
        let gen = self.online.link.gen;
        let links = find_links(&text);
        if links.is_empty() {
            self.online.link.rows.clear();
            self.online.link.resolved_for.clear();
            self.online.link.error = (!text.trim().is_empty()).then(|| t!("没找到抖音链接。分享文本里要有 v.douyin.com 或 douyin.com 的链接").into());
            cx.notify();
            return;
        }
        self.online.link.error = None;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            this.update(cx, |app, cx| {
                if app.online.link.gen == gen {
                    app.resolve_links(cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn resolve_links(&mut self, cx: &mut Context<Self>) {
        let text = self.inputs().link_text.read(cx).text().to_string();
        let links = find_links(&text);
        if links.is_empty() || links == self.online.link.resolved_for || self.online.link.resolving {
            return;
        }
        if links.len() > 50 {
            self.online.link.error = Some(t!("一次最多 50 条，现在有 {n} 条", n = links.len()));
            cx.notify();
            return;
        }
        let Ai::Remote(r) = self.ai() else {
            self.online.link.error = Some(AiError::NotConfigured.to_string());
            cx.notify();
            return;
        };
        self.online.link.resolving = true;
        self.online.link.error = None;
        cx.notify();
        let req = LinkResolveRequest { text: String::new(), links: links.clone(), quality: "default".into() };
        let task = cx.background_executor().spawn(async move { r.resolve_links(&req) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |app, cx| {
                let m = &mut app.online.link;
                m.resolving = false;
                match res {
                    Ok(r) => {
                        m.rows = r.items;
                        m.resolved_for = links;
                    }
                    Err(e) => m.error = Some(e.to_string()),
                }
                app.fetch_covers(cx);
                if app.online.link.auto && !app.online.link.rows.is_empty() {
                    app.online.link.auto = false;
                    app.import_links(cx);
                }
                app.refresh_account(cx);
                cx.notify();
                // the text may have changed while reading
                app.resolve_links(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Why a resolved work cannot be imported (None = it can).
    pub fn link_row_block(&self, row: &ResolvedLink) -> Option<String> {
        let Some(v) = row.video.as_ref().filter(|_| row.ok) else {
            return Some(row.error.as_ref().map(|e| e.message.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| t!("暂时无法读取此链接").into()));
        };
        if self.lib.lib.as_ref().is_some_and(|l| l.by_platform(Source::Douyin, &v.id).is_some()) {
            return Some(t!("已在素材库，不重复下载").into());
        }
        if self.online.tasks.iter().any(|t| t.state.active() && t.same_work(Source::Douyin, &v.id)) {
            return Some(t!("已在下载").into());
        }
        None
    }

    pub fn import_links(&mut self, cx: &mut Context<Self>) {
        let m = &self.online.link;
        let videos: Vec<OnlineVideo> = m.rows.iter().filter(|r| self.link_row_block(r).is_none()).filter_map(|r| r.video.clone()).collect();
        let license = if m.mine { License::MyWork } else { License::Unconfirmed };
        let quality = if m.original { "original" } else { "default" };
        let project = if m.into_project { self.project.as_ref().map(|p| p.id.clone()) } else { None };
        let n = self.queue_downloads(videos, license, quality, project, cx);
        self.open(Overlay::None, cx);
        if n > 0 {
            self.notify_user(t!("已添加 {n} 个下载任务", n = n), false, cx);
        }
    }

    // ------------------------------------------------------------------ 关键词搜索

    pub fn open_find(&mut self, stock: bool, cx: &mut Context<Self>) {
        self.lib.menu = crate::library_ops::LibMenu::None;
        let keep_covers = std::mem::take(&mut self.online.find.covers);
        self.online.find = FindModal { stock, covers: keep_covers, into_project: self.project.is_some() && !matches!(self.page, crate::app::Page::Home(_)), ..Default::default() };
        self.ensure_pricing(cx);
        self.open(Overlay::Find, cx);
    }

    pub fn find_switch(&mut self, stock: bool, cx: &mut Context<Self>) {
        if self.online.find.stock != stock {
            let f = &mut self.online.find;
            f.stock = stock;
            f.items.clear();
            f.picked.clear();
            f.next_page = None;
            f.error = None;
            if !f.query.is_empty() {
                self.run_find(false, cx);
            }
        }
        cx.notify();
    }

    pub fn run_find(&mut self, more: bool, cx: &mut Context<Self>) {
        let query = self.inputs().find_query.read(cx).text().trim().to_string();
        if query.is_empty() || self.online.find.searching {
            return;
        }
        let Ai::Remote(r) = self.ai() else {
            self.online.find.error = Some(AiError::NotConfigured.to_string());
            cx.notify();
            return;
        };
        let f = &mut self.online.find;
        f.query = query.clone();
        f.searching = true;
        f.error = None;
        let req = VideoSearchRequest {
            source: if f.stock { "stock".into() } else { "douyin".into() },
            query,
            days: (!f.stock && f.days > 0).then_some(f.days),
            label: if f.stock { String::new() } else { f.label.to_string() },
            duration: f.duration.to_string(),
            orientation: if f.stock { f.orientation.to_string() } else { String::new() },
            page: if more { f.next_page } else { None },
        };
        if !more {
            f.items.clear();
            f.picked.clear();
        }
        cx.notify();
        let task = cx.background_executor().spawn(async move { r.search_videos(&req) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |app, cx| {
                let f = &mut app.online.find;
                f.searching = false;
                match res {
                    Ok(r) => {
                        f.next_page = r.next_page;
                        f.cached = r.cached;
                        for v in r.items {
                            if !f.items.iter().any(|x| x.id == v.id) {
                                f.items.push(v);
                            }
                        }
                    }
                    Err(e) => f.error = Some(e.to_string()),
                }
                if f.auto_pick > 0 {
                    let n = std::mem::take(&mut f.auto_pick);
                    let ids: Vec<String> = f.items.iter().take(n).map(|v| v.id.clone()).collect();
                    f.picked = ids;
                    app.import_found(cx);
                }
                app.fetch_covers(cx);
                app.refresh_account(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Download the result covers into the cache (the window shows local files only).
    fn fetch_covers(&mut self, cx: &mut Context<Self>) {
        let dir = self.store.cache_dir.join("covers");
        let videos: Vec<&OnlineVideo> = self.online.find.items.iter().chain(self.online.link.rows.iter().filter_map(|r| r.video.as_ref())).collect();
        let want: Vec<(String, PathBuf)> = videos
            .into_iter()
            .filter(|v| !v.cover_url.is_empty() && !self.online.find.covers.contains_key(&v.cover_url))
            .map(|v| {
                use sha2::Digest;
                let h = sha2::Sha256::digest(v.cover_url.as_bytes());
                let name: String = h[..10].iter().map(|b| format!("{b:02x}")).collect();
                (v.cover_url.clone(), dir.join(format!("{name}.jpg")))
            })
            .collect();
        if want.is_empty() {
            return;
        }
        let task = cx.background_executor().spawn(async move {
            let none = std::collections::BTreeMap::new();
            let mut got = Vec::new();
            for (url, path) in want {
                if path.exists() || download::fetch(&url, &none, &path, &|_, _| {}, &AtomicBool::new(false)).is_ok() {
                    got.push((url, path));
                }
            }
            got
        });
        cx.spawn(async move |this, cx| {
            let got = task.await;
            this.update(cx, |app, cx| {
                app.online.find.covers.extend(got);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn find_toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        let f = &mut self.online.find;
        if let Some(i) = f.picked.iter().position(|x| x == id) {
            f.picked.remove(i);
        } else {
            f.picked.push(id.to_string());
        }
        cx.notify();
    }

    /// Already in the library or downloading.
    pub fn find_have(&self, v: &OnlineVideo) -> bool {
        let s = source_of(v);
        self.lib.lib.as_ref().is_some_and(|l| l.by_platform(s, &v.id).is_some()) || self.online.tasks.iter().any(|t| t.state.active() && t.same_work(s, &v.id))
    }

    pub fn import_found(&mut self, cx: &mut Context<Self>) {
        let f = &self.online.find;
        let videos: Vec<OnlineVideo> = f.items.iter().filter(|v| f.picked.contains(&v.id) && !self.find_have(v)).cloned().collect();
        let project = if f.into_project { self.project.as_ref().map(|p| p.id.clone()) } else { None };
        let n = self.queue_downloads(videos, License::Unconfirmed, "default", project, cx);
        self.open(Overlay::None, cx);
        if n > 0 {
            self.notify_user(t!("已添加 {n} 个下载任务", n = n), false, cx);
        }
    }

    // ------------------------------------------------------------------ 任务中心

    pub fn restore_tasks(&mut self) {
        let Some(lib) = self.lib.lib.as_ref() else { return };
        let (keep, drop) = tasks::restore(lib.load_tasks().unwrap_or_default());
        for id in drop {
            lib.delete_task(&id).ok();
        }
        self.online.tasks = keep;
    }

    fn save_task(&self, t: &Task) {
        if let Some(lib) = self.lib.lib.as_ref() {
            if let Err(e) = serde_json::to_string(t).map_err(anyhow::Error::from).and_then(|j| lib.save_task(&t.id, &j)) {
                log::warn!("save task: {e:#}");
            }
        }
    }

    fn task_mut(&mut self, id: &str) -> Option<&mut Task> {
        self.online.tasks.iter_mut().find(|t| t.id == id)
    }

    /// Change a task and save it.
    pub fn edit_task(&mut self, id: &str, f: impl FnOnce(&mut Task)) {
        let Some(t) = self.task_mut(id) else { return };
        f(t);
        let t = t.clone();
        self.save_task(&t);
    }

    pub fn add_task(&mut self, t: Task) {
        self.save_task(&t);
        self.online.tasks.insert(0, t);
    }

    pub fn active_tasks(&self) -> usize {
        self.online.tasks.iter().filter(|t| t.state.active()).count()
    }

    /// Queue downloads (skipping works already in the library or downloading). Returns how many were queued.
    pub fn queue_downloads(&mut self, videos: Vec<OnlineVideo>, license: License, quality: &str, project: Option<String>, cx: &mut Context<Self>) -> usize {
        let mut n = 0;
        for v in videos {
            if self.find_have(&v) {
                continue;
            }
            let source = source_of(&v);
            let license = match (&source, &v.license) {
                (Source::Stock, Some(l)) => License::Commercial { name: l.name.clone(), url: l.url.clone() },
                (Source::Stock, None) => License::Commercial { name: "正版素材库许可".into(), url: String::new() },
                _ => license.clone(),
            };
            self.add_task(Task::download(DownloadJob { source, video: v, quality: quality.into(), license, project: project.clone(), retries: 0 }));
            n += 1;
        }
        self.kick_downloads(cx);
        cx.notify();
        n
    }

    pub fn kick_downloads(&mut self, cx: &mut Context<Self>) {
        let mut running = self.online.tasks.iter().filter(|t| t.kind == TaskKind::Download && matches!(t.state, TaskState::Running(_))).count();
        let parallel = self.settings.library.downloads.clamp(1, 5) as usize;
        let queued: Vec<String> = self.online.tasks.iter().rev().filter(|t| t.kind == TaskKind::Download && t.state == TaskState::Queued).map(|t| t.id.clone()).collect();
        for id in queued {
            if running >= parallel {
                break;
            }
            self.start_download(&id, cx);
            running += 1;
        }
    }

    fn start_download(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(job) = self.online.tasks.iter().find(|t| t.id == id).and_then(|t| t.download.clone()) else { return };
        let Some(dir) = self.lib.lib.as_ref().map(|l| l.download_dir(job.source, &job.video.author.name)) else { return };
        self.edit_task(id, |t| {
            t.state = TaskState::Running(0.);
            t.detail = t!("正在获取下载地址").into();
        });
        let cancel = Arc::new(AtomicBool::new(false));
        self.online.cancels.insert(id.to_string(), cancel.clone());
        let ai = self.ai();
        let progress = Arc::new(Mutex::new((0u64, 0u64)));
        let result: Arc<Mutex<Option<Result<(PathBuf, OnlineVideo, String)>>>> = Arc::new(Mutex::new(None));
        {
            let (progress, result, cancel) = (progress.clone(), result.clone(), cancel.clone());
            cx.background_executor()
                .spawn(async move {
                    let r = run_download(&ai, &job, dir, &|a, b| *progress.lock().unwrap() = (a, b), &cancel);
                    *result.lock().unwrap() = Some(r);
                })
                .detach();
        }
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let outcome = loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                if let Some(r) = result.lock().unwrap().take() {
                    break r;
                }
                let (done, total) = *progress.lock().unwrap();
                let alive = this.update(cx, |app, cx| {
                    if let Some(t) = app.task_mut(&id) {
                        if done > 0 {
                            let p = if total > 0 { done as f32 / total as f32 } else { 0. };
                            t.state = TaskState::Running(p);
                            t.detail = if total > 0 { t!("下载中 {pct}% · {done} / {total} MB", pct = (p * 100.) as u32, done = mb(done), total = mb(total)) } else { t!("下载中 · {done} MB", done = mb(done)) };
                        }
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            };
            this.update(cx, |app, cx| {
                app.online.cancels.remove(&id);
                app.finish_download(&id, outcome, cx);
                app.kick_downloads(cx);
            })
            .ok();
        })
        .detach();
    }

    fn finish_download(&mut self, id: &str, outcome: Result<(PathBuf, OnlineVideo, String)>, cx: &mut Context<Self>) {
        let Some(job) = self.online.tasks.iter().find(|t| t.id == id).and_then(|t| t.download.clone()) else { return };
        let (path, video, note) = match outcome {
            Ok(x) => x,
            Err(e) if e.downcast_ref::<Stop>() == Some(&Stop::Cancelled) => {
                self.edit_task(id, |t| {
                    t.finish(TaskState::Canceled);
                    t.detail = t!("已取消").into();
                });
                return cx.notify();
            }
            Err(e) => {
                let msg = friendly(&e);
                self.edit_task(id, |t| {
                    t.finish(TaskState::Failed(msg.clone()));
                    t.detail = t!("失败：{msg}", msg = msg);
                });
                let title = self.online.tasks.iter().find(|t| t.id == id).map(|t| t.title.clone()).unwrap_or_default();
                self.notify_tasks(t!("「{title}」下载失败：{msg}", title = title, msg = msg), true, cx);
                return;
            }
        };
        let fp = library::fingerprint(&path).unwrap_or_default();
        let Some(lib) = self.lib.lib.as_mut() else { return };
        if let Some(existing) = lib.by_fingerprint(&fp).map(|i| i.id().to_string()) {
            std::fs::remove_file(&path).ok();
            self.edit_task(id, |t| {
                t.finish(TaskState::Done);
                t.detail = t!("素材库里已有同样的文件，没有重复保存").into();
                t.item = Some(existing);
            });
            return cx.notify();
        }
        let mut asset = match crate::core::media::new_asset(&path) {
            Ok(a) => a,
            Err(e) => {
                let msg = format!("{e:#}");
                self.edit_task(id, |t| t.finish(TaskState::Failed(msg)));
                return cx.notify();
            }
        };
        asset.size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let mut it = LibItem::local(asset, fp);
        it.source = job.source;
        it.license = job.license.clone();
        it.owned_file = true;
        it.origin = Origin { link: video.link.clone(), platform_id: video.id.clone(), title: video.title.clone(), author: video.author.name.clone(), author_url: video.author.url.clone() };
        let item_id = it.id().to_string();
        if self.settings.library.auto_analyze {
            self.lib.auto_ai.push(item_id.clone());
        }
        let Some(lib) = self.lib.lib.as_mut() else { return };
        if let Err(e) = lib.put(it) {
            let msg = t!("素材库保存失败：{e}", e = format!("{e:#}"));
            self.edit_task(id, |t| t.finish(TaskState::Failed(msg)));
            return cx.notify();
        }
        let detail = if note.is_empty() { t!("已加入素材库").to_string() } else { t!("已加入素材库 · {note}", note = note) };
        self.edit_task(id, |t| {
            t.finish(TaskState::Done);
            t.detail = detail;
            t.item = Some(item_id.clone());
        });
        if let Some(pid) = job.project {
            if self.project.as_ref().is_some_and(|p| p.id == pid) {
                self.add_to_project(&[item_id.clone()], cx);
            } else {
                self.add_to_other_project(&pid, &[item_id.clone()], cx);
            }
        }
        if !self.lib.query.is_empty() {
            self.run_lib_search();
        }
        self.kick_lib_analysis(cx);
        if self.active_tasks() == 0 {
            self.notify_tasks(t!("下载完成，已加入素材库"), false, cx);
        }
        cx.notify();
    }

    pub fn cancel_task(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(c) = self.online.cancels.get(id) {
            c.store(true, Ordering::Relaxed);
        } else {
            self.edit_task(id, |t| {
                if t.state.active() {
                    t.finish(TaskState::Canceled);
                    t.detail = t!("已取消").into();
                }
            });
        }
        cx.notify();
    }

    pub fn retry_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let kind = self.online.tasks.iter().find(|t| t.id == id).map(|t| t.kind);
        self.edit_task(id, |t| {
            t.state = TaskState::Queued;
            t.finished = None;
            t.detail.clear();
        });
        match kind {
            Some(TaskKind::Download) => self.kick_downloads(cx),
            Some(TaskKind::Analyze) => self.kick_ai_analysis(cx),
            None => {}
        }
        cx.notify();
    }

    /// 任务中心 → 查看: show the item in the 素材库.
    pub fn show_task_item(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(item) = self.online.tasks.iter().find(|t| t.id == id).and_then(|t| t.item.clone()) else { return };
        if self.lib.get(&item).is_none() {
            self.notify_user(t!("这条素材已经从素材库删除了"), true, cx);
            return;
        }
        self.lib.filter = library::Filter::All;
        self.lib.sel = Some(item);
        self.lib.sel_seg = None;
        self.go_library(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_from_share_text() {
        let text = "7.43 复制打开抖音，看看【山野慢生活的作品】周末，带杯好咖啡上山 #露营 https://v.douyin.com/iRk3x9Pq/ 03/12 ZMa:/ \
                    3.21 复制打开抖音 https://v.douyin.com/iRm7Lw2A/复制此链接 https://www.douyin.com/video/7438112093456789012 \
                    https://v.douyin.com/iRk3x9Pq/ https://example.com/a";
        assert_eq!(
            find_links(text),
            ["https://v.douyin.com/iRk3x9Pq/", "https://v.douyin.com/iRm7Lw2A/", "https://www.douyin.com/video/7438112093456789012"]
        );
        assert!(find_links("没有链接").is_empty());
        assert_eq!(find_links("http://v.douyin.com/abc."), ["http://v.douyin.com/abc"]);
    }
}
