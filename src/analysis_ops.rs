//! AI 分析 of library items (docs/产品设计.md 7.0.3) and 提取 of search results into projects or files (7.0.5).
//!
//! Analysis: quote from the backend price list → the user confirms → one task per item in the 任务中心 →
//! frames + 16 kHz sound are uploaded (never the whole video) → descriptions, tags, 口播 come back and are
//! stored with the library item, so every project reuses them.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{Context, PathPromptOptions};

use crate::ai::types::AnalyzeSegmentsResponse;
use crate::ai::{Ai, AiError};
use crate::app::{AicutApp, Overlay};
use crate::core::library::{AiState, LibItem, Line};
use crate::core::model::{new_id, AssetKind, Extract};
use crate::core::search::Hit;
use crate::core::tasks::{Task, TaskKind, TaskState};

/// The project as the first-cut planner sees it: every 提取的片段 becomes a 必用 segment of its asset.
pub fn with_extracts(p: &crate::core::model::Project) -> crate::core::model::Project {
    let mut q = p.clone();
    // segments mostly covered by an extract would repeat the same picture
    for a in q.assets.iter_mut() {
        let xs: Vec<(f64, f64)> = p.extracts.iter().filter(|x| x.asset_id == a.id).map(|x| (x.start, x.end)).collect();
        if xs.is_empty() {
            continue;
        }
        a.segments.retain(|s| {
            let covered: f64 = xs.iter().map(|(x0, x1)| (s.end.min(*x1) - s.start.max(*x0)).max(0.)).sum();
            covered < 0.5 * s.duration() || q.pinned.contains(&s.id)
        });
    }
    for x in &p.extracts {
        let Some(a) = q.assets.iter_mut().find(|a| a.id == x.asset_id) else { continue };
        let id = format!("x-{}", x.id);
        let thumb = a.segments.iter().find(|s| s.start <= x.start + 0.01 && s.end > x.start).and_then(|s| s.thumb.clone());
        a.segments.push(crate::core::model::Segment {
            id: id.clone(),
            asset_id: a.id.clone(),
            start: x.start,
            end: x.end,
            label: x.label.clone(),
            description: x.label.clone(),
            thumb,
            ..Default::default()
        });
        if !q.pinned.contains(&id) {
            q.pinned.push(id);
        }
    }
    q
}

/// Store an analysis result with the item.
/// Segments from an AI timeline answer: where the AI cut, what it wrote; laid end to end over the file.
/// An older server answers per window (no times): then the windows we sent become the segments.
pub fn timeline_segments(asset_id: &str, duration: f64, r: &AnalyzeSegmentsResponse, windows: &[(String, f64, f64)]) -> Vec<crate::core::model::Segment> {
    use crate::core::model::Segment;
    let seg = |x: &crate::ai::types::SegmentInsight, a: f64, b: f64| Segment {
        id: new_id("s"),
        asset_id: asset_id.to_string(),
        start: a,
        end: b,
        label: if x.label.trim().is_empty() { "片段".into() } else { x.label.trim().to_string() },
        tags: x.tags.clone(),
        thumb: None,
        description: x.description.trim().to_string(),
        shot: x.shot.clone(),
        camera: x.camera.clone(),
        people: x.people.clone(),
        ocr: x.ocr.clone(),
        watermark: x.watermark.clone(),
        quality: x.quality.clone(),
        use_hint: x.use_hint.clone(),
        transcript: x.transcript.clone().unwrap_or_default(),
    };
    let mut v: Vec<Segment> = r.segments.iter().filter_map(|x| Some(seg(x, x.start?, x.end?))).filter(|s| s.end > s.start).collect();
    if v.is_empty() {
        v = windows.iter().filter_map(|(id, a, b)| r.segments.iter().find(|x| &x.id == id).map(|x| seg(x, *a, *b))).collect();
    }
    v.sort_by(|a, b| a.start.total_cmp(&b.start));
    if let Some(f) = v.first_mut() {
        f.start = 0.;
    }
    for i in 0..v.len().saturating_sub(1) {
        let next = v[i + 1].start;
        v[i].end = next;
    }
    if let Some(l) = v.last_mut() {
        l.end = duration;
    }
    v.retain(|s| s.end > s.start);
    v
}

pub fn apply_insights(it: &mut LibItem, r: &AnalyzeSegmentsResponse) {
    for s in it.asset.segments.iter_mut() {
        let Some(x) = r.segments.iter().find(|x| x.id == s.id) else { continue };
        if !x.label.trim().is_empty() {
            s.label = x.label.trim().to_string();
        }
        s.description = x.description.trim().to_string();
        if !x.tags.is_empty() {
            s.tags = x.tags.clone();
        }
        s.shot = x.shot.clone();
        s.camera = x.camera.clone();
        s.people = x.people.clone();
        s.ocr = x.ocr.clone();
        s.watermark = x.watermark.clone();
        s.quality = x.quality.clone();
        s.use_hint = x.use_hint.clone();
        s.transcript = x.transcript.clone().unwrap_or_default();
    }
    it.summary = r.summary.trim().to_string();
    it.transcript = r.transcript.iter().map(|l| Line { start: l.start, end: l.end, text: l.text.clone() }).collect();
    it.ai = AiState::Done;
    it.ai_credits = r.credits_used.max(0) as u32;
}

impl AicutApp {
    /// Items among `ids` that AI analysis can take now.
    pub fn analyzable(&self, ids: &[String]) -> Vec<String> {
        ids.iter()
            .filter(|id| {
                self.lib.get(id).is_some_and(|it| it.asset.is_ready() && !it.missing && it.asset.kind != AssetKind::Audio && !matches!(it.ai, AiState::Queued | AiState::Running(_)))
            })
            .cloned()
            .collect()
    }

    /// Credits to analyse one item: priced per started minute (docs/后端接口.md 13).
    pub fn analyze_price(&self, id: &str) -> Option<i64> {
        let it = self.lib.get(id)?;
        let minutes = if it.asset.kind == AssetKind::Image { 0.2 } else { it.asset.duration / 60. };
        self.online.pricing.as_ref()?.quote("analyze", minutes)
    }

    pub fn analyze_quote(&self, ids: &[String]) -> Option<i64> {
        ids.iter().map(|id| self.analyze_price(id)).sum()
    }

    /// 「AI 分析 · 约 N 积分」 on a button, or why it can't run.
    pub fn analyze_label(&self, ids: &[String]) -> String {
        let n = ids.len();
        let what = if n == 1 { t!("AI 分析").to_string() } else { t!("AI 分析 {n} 条", n = n) };
        match self.analyze_quote(ids) {
            Some(c) => t!("{what} · 约 {c} 积分", what = what, c = c),
            None => what,
        }
    }

    /// Open the confirmation for analysing these items.
    pub fn ask_analyze(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let ids = self.analyzable(&ids);
        if ids.is_empty() {
            self.notify_user(t!("这些素材已经分析过，或者还在读取中"), false, cx);
            return;
        }
        if !self.ai().is_remote() {
            self.notify_user(AiError::NotConfigured.to_string(), true, cx);
            self.open(Overlay::Settings(crate::app::SettingsCat::Ai), cx);
            return;
        }
        self.online.analyze_ask = ids;
        self.ensure_pricing(cx);
        self.refresh_account(cx);
        self.lib.menu = crate::library_ops::LibMenu::None;
        self.open(Overlay::Analyze, cx);
    }

    pub fn confirm_analyze(&mut self, cx: &mut Context<Self>) {
        let asked = std::mem::take(&mut self.online.analyze_ask);
        let ids = self.analyzable(&asked);
        for id in &ids {
            let est = self.analyze_price(id).unwrap_or(0);
            let title = self.lib.get(id).map(|i| i.title().to_string()).unwrap_or_default();
            self.add_task(Task::analyze(id, &title, est));
            self.lib_update(id, cx, |it| it.ai = AiState::Queued);
        }
        self.open(Overlay::None, cx);
        if !ids.is_empty() {
            self.notify_user(t!("{n} 条已加入任务中心，分析完就能按画面搜到", n = ids.len()), false, cx);
        }
        self.kick_ai_analysis(cx);
    }

    /// Run queued analyses one at a time.
    pub fn kick_ai_analysis(&mut self, cx: &mut Context<Self>) {
        if self.online.tasks.iter().any(|t| t.kind == TaskKind::Analyze && matches!(t.state, TaskState::Running(_))) {
            return;
        }
        let Some(task) = self.online.tasks.iter().rev().find(|t| t.kind == TaskKind::Analyze && t.state == TaskState::Queued).cloned() else { return };
        let item_id = task.item.clone().unwrap_or_default();
        let Some(it) = self.lib.get(&item_id).cloned() else {
            self.edit_task(&task.id, |t| {
                t.finish(TaskState::Failed(t!("素材已经从素材库删除").into()));
                t.refunded = true;
            });
            return self.kick_ai_analysis(cx);
        };
        let (Some(tools), Ai::Remote(remote)) = (self.tools.clone(), self.ai()) else {
            let why = if self.tools.is_none() { self.tools_error.clone().unwrap_or_else(|| t!("找不到 FFmpeg").into()) } else { AiError::NotConfigured.to_string() };
            self.edit_task(&task.id, |t| {
                t.finish(TaskState::Failed(why.clone()));
                t.refunded = true;
            });
            self.lib_update(&item_id, cx, |it| it.ai = AiState::Failed(why));
            return;
        };
        let tid = task.id.clone();
        self.edit_task(&tid, |t| {
            t.state = TaskState::Running(0.02);
            t.detail = t!("准备关键帧和声音").into();
        });
        self.lib_update(&item_id, cx, |it| it.ai = AiState::Running(0.02));
        let work = self.store.cache_dir.join("upload").join(&item_id);
        let cache = self.store.asset_cache(&item_id);
        // a video nobody cut by hand: the AI decides the cuts (timeline); otherwise it only describes the segments
        let timeline = it.asset.kind == AssetKind::Video && it.asset.cut_by != crate::core::model::CutBy::Hand;
        let progress = Arc::new(Mutex::new(0f32));
        type Outcome = Result<(AnalyzeSegmentsResponse, Vec<(String, f64, f64)>), String>;
        let result: Arc<Mutex<Option<Outcome>>> = Arc::new(Mutex::new(None));
        {
            let (progress, result) = (progress.clone(), result.clone());
            let asset = it.asset.clone();
            cx.background_executor()
                .spawn(async move {
                    let r = (|| {
                        let set = |p: f32| *progress.lock().unwrap() = 0.5 * p;
                        let (req, windows) = if timeline {
                            crate::core::media::timeline_request(&tools, &asset, &cache, &work, &set).map_err(|e| format!("{e:#}"))?
                        } else {
                            (crate::core::media::analysis_request(&tools, &asset, &work, &set).map_err(|e| format!("{e:#}"))?, Vec::new())
                        };
                        *progress.lock().unwrap() = 0.6;
                        remote.analyze_segments(&req).map(|r| (r, windows)).map_err(|e| e.to_string())
                    })();
                    std::fs::remove_dir_all(&work).ok();
                    *result.lock().unwrap() = Some(r);
                })
                .detach();
        }
        cx.spawn(async move |this, cx| {
            let outcome = loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                if let Some(r) = result.lock().unwrap().take() {
                    break r;
                }
                let p = *progress.lock().unwrap();
                let alive = this.update(cx, |app, cx| {
                    if let Some(t) = app.online.tasks.iter_mut().find(|t| t.id == tid) {
                        t.state = TaskState::Running(p);
                        t.detail = if p < 0.55 { t!("准备关键帧和声音 {pct}%", pct = (p * 200.) as u32) } else { t!("上传并分析中…").into() };
                    }
                    if let Some(i) = app.lib.lib.as_mut().and_then(|l| l.items.iter_mut().find(|i| i.id() == item_id)) {
                        i.ai = AiState::Running(p);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            };
            this.update(cx, |app, cx| {
                match outcome {
                    Ok((r, windows)) => {
                        let used = r.credits_used;
                        let cut = timeline.then(|| app.lib.get(&item_id).map(|it| (it.asset.segments.clone(), timeline_segments(&item_id, it.asset.duration, &r, &windows)))).flatten();
                        let n = match cut {
                            Some((old, segs)) if !segs.is_empty() => {
                                // the AI's cuts replace the segments; the project's 必用镜头 and 参考片 fills follow
                                let n = segs.len();
                                let map = crate::core::segments::remap(&old, &segs);
                                app.lib_update(&item_id, cx, |it| {
                                    it.asset.segments = segs;
                                    it.asset.cut_by = crate::core::model::CutBy::Ai;
                                    it.summary = r.summary.trim().to_string();
                                    it.transcript = r.transcript.iter().map(|l| Line { start: l.start, end: l.end, text: l.text.clone() }).collect();
                                    it.ai = AiState::Done;
                                    it.ai_credits = r.credits_used.max(0) as u32;
                                });
                                app.remap_project_refs(&map, cx);
                                app.src_fill_thumbs(cx);
                                n
                            }
                            _ => {
                                app.lib_update(&item_id, cx, |it| apply_insights(it, &r));
                                r.segments.len()
                            }
                        };
                        app.edit_task(&tid, |t| {
                            t.finish(TaskState::Done);
                            t.credits_used = used;
                            t.detail = if timeline { t!("AI 切成了 {n} 段", n = n) } else { t!("分析了 {n} 个片段", n = n) };
                        });
                    }
                    Err(e) => {
                        app.lib_update(&item_id, cx, |it| it.ai = AiState::Failed(e.clone()));
                        app.edit_task(&tid, |t| {
                            t.finish(TaskState::Failed(e.clone()));
                            t.refunded = true;
                        });
                        let title = app.lib.get(&item_id).map(|i| i.title().to_string()).unwrap_or_default();
                        app.notify_tasks(t!("「{title}」AI 分析没有成功：{e}", title = title, e = e), true, cx);
                    }
                }
                app.refresh_account(cx);
                if !app.online.tasks.iter().any(|t| t.kind == TaskKind::Analyze && t.state.active()) {
                    app.notify_tasks(t!("AI 分析完成，现在可以按画面搜索了"), false, cx);
                }
                app.kick_ai_analysis(cx);
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------------ 提取

    /// Ticked search results, or the selected one.
    pub fn picked_hits(&self, only_selected: bool) -> Vec<Hit> {
        let st = &self.lib;
        if only_selected {
            return st.sel_hit.and_then(|i| st.hits.get(i)).cloned().into_iter().collect();
        }
        st.hits.iter().filter(|h| st.hit_checked.iter().any(|(a, b)| *a == h.id && *b == h.seg)).cloned().collect()
    }

    /// Move the selected result's in or out point by `delta` seconds (stays inside the file, at least 0.5 s).
    pub fn nudge_hit(&mut self, start: bool, delta: f64, cx: &mut Context<Self>) {
        let Some(i) = self.lib.sel_hit else { return };
        let dur = self.lib.hits.get(i).and_then(|h| self.lib.get(&h.id)).map(|it| it.asset.duration).unwrap_or(0.);
        let Some(h) = self.lib.hits.get_mut(i) else { return };
        if start {
            h.start = (h.start + delta).clamp(0., (h.end - 0.5).max(0.));
        } else {
            h.end = (h.end + delta).clamp(h.start + 0.5, dur.max(h.start + 0.5));
        }
        cx.notify();
    }

    /// The stretch of the file the trim bar shows: the AI's segment with some room on both sides
    /// (at least 5 s), widened to the current in/out if those were moved further.
    pub fn hit_view(&self, h: &Hit) -> (f64, f64) {
        let Some(it) = self.lib.get(&h.id) else { return (h.start, h.end.max(h.start + 0.5)) };
        let dur = if it.asset.duration > 0. { it.asset.duration } else { h.end };
        let (s0, s1) = it.asset.segments.iter().find(|s| s.id == h.seg).map(|s| (s.start, s.end)).unwrap_or((h.start, h.end));
        let pad = (s1 - s0).max(5.);
        let (a, b) = ((s0 - pad).max(0.).min(h.start), (s1 + pad).min(dur).max(h.end));
        if b - a < 0.5 { (a, a + 0.5) } else { (a, b) }
    }

    pub fn hit_drag_start(&mut self, start: bool, cx: &mut Context<Self>) {
        let Some(h) = self.lib.sel_hit.and_then(|i| self.lib.hits.get(i)).cloned() else { return };
        if self.lib.playing.is_some() {
            self.lib_stop(cx);
        }
        self.lib.hit_drag = Some(crate::library_ops::HitDrag { start, view: self.hit_view(&h) });
        cx.notify();
    }

    /// x: mouse position in the window; the bar spans the detail panel (flush right) minus its padding.
    pub fn hit_drag_move(&mut self, x: f32, window_w: f32, cx: &mut Context<Self>) {
        let Some(d) = self.lib.hit_drag else { return };
        let Some(i) = self.lib.sel_hit else { return };
        let (left, width) = trim_bar_geometry(window_w);
        let frac = ((x - left) / width).clamp(0., 1.) as f64;
        let Some(h) = self.lib.hits.get_mut(i) else { return };
        (h.start, h.end) = dragged(h.start, h.end, d.start, d.view, frac);
        cx.notify();
    }

    /// Let go of a handle: play from the new start (or the last 2 s up to the new end) to check the cut.
    pub fn hit_drag_end(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.lib.hit_drag.take() else { return };
        let Some(h) = self.lib.sel_hit.and_then(|i| self.lib.hits.get(i)).cloned() else { return };
        let (a, b) = if d.start { (h.start, h.end) } else { ((h.end - 2.).max(h.start), h.end) };
        self.lib_play(&h.id, a, b, cx);
    }

    /// Back to the segment's own range.
    pub fn reset_hit(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.lib.sel_hit else { return };
        let q = self.lib.q.clone();
        let Some(h) = self.lib.hits.get(i).cloned() else { return };
        let Some(seg) = self.lib.get(&h.id).and_then(|it| it.asset.segments.iter().find(|s| s.id == h.seg)).cloned() else { return };
        let (mut a, mut b) = (seg.start, seg.end);
        if let Some(max) = q.max_secs.filter(|m| b - a > *m) {
            let mid = (a + b) / 2.;
            (a, b) = (mid - max / 2., mid + max / 2.);
        }
        if let Some(h) = self.lib.hits.get_mut(i) {
            h.start = a;
            h.end = b;
        }
        cx.notify();
    }

    fn extracts_for(&self, hits: &[Hit], asset_ids: &dyn Fn(&str) -> Option<String>) -> Vec<Extract> {
        let prompt = self.lib.query.trim().to_string();
        hits.iter()
            .filter_map(|h| {
                let it = self.lib.get(&h.id)?;
                let seg = it.asset.segments.iter().find(|s| s.id == h.seg);
                let label = seg.map(|s| if s.described() { s.description.clone() } else { s.label.clone() }).unwrap_or_default();
                Some(Extract { id: new_id("x"), asset_id: asset_ids(&h.id)?, start: h.start, end: h.end, label, prompt: prompt.clone(), time: chrono::Local::now() })
            })
            .collect()
    }

    /// 提取到项目: the open project when `project` is None (a new one when none is open).
    pub fn extract_hits(&mut self, hits: Vec<Hit>, project: Option<String>, cx: &mut Context<Self>) {
        if hits.is_empty() {
            return;
        }
        self.lib.menu = crate::library_ops::LibMenu::None;
        let items: Vec<String> = hits.iter().map(|h| h.id.clone()).collect();
        let n = hits.len();
        let other = project.filter(|pid| self.project.as_ref().is_none_or(|p| &p.id != pid));
        match other {
            None => {
                self.add_to_project(&items, cx);
                let map: Vec<(String, String)> = self.project.as_ref().map(|p| p.assets.iter().filter_map(|a| a.lib.clone().map(|l| (l, a.id.clone()))).collect()).unwrap_or_default();
                let xs = self.extracts_for(&hits, &|lib| map.iter().find(|(l, _)| l == lib).map(|(_, a)| a.clone()));
                let name = self.project.as_ref().map(|p| p.name.clone()).unwrap_or_default();
                self.edit_project(cx, |p| p.extracts.extend(xs));
                self.refresh_projects();
                self.notify_user(t!("已提取 {n} 段到「{name}」", n = n, name = name), false, cx);
            }
            Some(pid) => {
                self.add_to_other_project(&pid, &items, cx);
                let Ok(mut p) = self.store.load_project(&pid) else { return };
                let map: Vec<(String, String)> = p.assets.iter().filter_map(|a| a.lib.clone().map(|l| (l, a.id.clone()))).collect();
                let xs = self.extracts_for(&hits, &|lib| map.iter().find(|(l, _)| l == lib).map(|(_, a)| a.clone()));
                p.extracts.extend(xs);
                p.modified = chrono::Local::now();
                match self.store.save_project(&p) {
                    Ok(()) => self.notify_user(t!("已提取 {n} 段到「{name}」", n = n, name = p.name), false, cx),
                    Err(e) => self.notify_user(t!("保存项目失败：{e}", e = format!("{e:#}")), true, cx),
                }
                self.refresh_projects();
            }
        }
        self.lib.hit_checked.clear();
        cx.notify();
    }

    /// 导出为文件: cut each result into its own MP4 in a folder the user picks.
    pub fn export_hits(&mut self, hits: Vec<Hit>, cx: &mut Context<Self>) {
        if hits.is_empty() {
            return;
        }
        let Some(tools) = self.tools.clone() else {
            let msg = self.tools_error.clone().unwrap_or_else(|| t!("找不到 FFmpeg").into());
            return self.notify_user(msg, true, cx);
        };
        let jobs: Vec<(PathBuf, f64, f64, u32, bool, String)> = hits
            .iter()
            .filter_map(|h| {
                let it = self.lib.get(&h.id)?;
                let stem = crate::core::library::safe_name(&format!("{} {:.1}-{:.1}秒", it.title().trim_end_matches(".mp4"), h.start, h.end), 80);
                Some((it.asset.path.clone(), h.start, h.end, it.asset.width.max(320), it.asset.has_audio, stem))
            })
            .collect();
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t!("导出到这个文件夹").into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dirs))) = rx.await else { return };
            let Some(dir) = dirs.into_iter().next() else { return };
            this.update(cx, |app, cx| app.notify_user(t!("正在导出 {n} 段…", n = jobs.len()), false, cx)).ok();
            let task = cx.background_executor().spawn(async move {
                let mut ok = 0;
                let mut err = None;
                for (src, a, b, w, audio, stem) in jobs {
                    let out = crate::core::render::unique_path(&dir, &stem, "mp4");
                    match crate::core::render::cut_clip(&tools, &src, a, b, w, audio, &out) {
                        Ok(()) => ok += 1,
                        Err(e) => err = Some(format!("{e:#}")),
                    }
                }
                (ok, err, dir)
            });
            let (ok, err, dir) = task.await;
            this.update(cx, |app, cx| {
                match err {
                    None => app.notify_user(t!("已导出 {ok} 段到 {dir}", ok = ok, dir = dir.display()), false, cx),
                    Some(e) => app.notify_user(t!("导出了 {ok} 段，有的没成功：{e}", ok = ok, e = e), true, cx),
                }
                if ok > 0 {
                    cx.open_with_system(&dir);
                }
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------------ project extracts

    pub fn remove_extract(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_string();
        self.edit_project(cx, |p| p.extracts.retain(|x| x.id != id));
    }
}


/// New (start, end) when a handle is at `frac` of the bar showing `view`: 0.1 s steps, at least 0.5 s long,
/// never outside the view.
pub fn dragged(start: f64, end: f64, is_start: bool, view: (f64, f64), frac: f64) -> (f64, f64) {
    let t = ((view.0 + frac.clamp(0., 1.) * (view.1 - view.0)) * 10.).round() / 10.;
    if is_start {
        (t.clamp(view.0, (end - 0.5).max(view.0)), end)
    } else {
        (start, t.clamp((start + 0.5).min(view.1), view.1))
    }
}

/// Where the trim bar sits in the window: inside the detail panel, which is flush right.
pub fn trim_bar_geometry(window_w: f32) -> (f32, f32) {
    let d = crate::screens::library::DETAIL_W;
    (window_w - d + 16., d - 32.)
}

#[cfg(test)]
mod tests {
    #[test]
    fn trim_handles() {
        let view = (10.0, 30.0);
        // start handle to the middle of the bar → 20 s, rounded to 0.1 s
        assert_eq!(super::dragged(12., 25., true, view, 0.5), (20., 25.));
        // can't pass the end (keeps 0.5 s) or leave the view
        assert_eq!(super::dragged(12., 25., true, view, 0.99), (24.5, 25.));
        assert_eq!(super::dragged(12., 25., true, view, -1.), (10., 25.));
        // end handle
        assert_eq!(super::dragged(12., 25., false, view, 0.123), (12., 12.5));
        assert_eq!(super::dragged(12., 25., false, view, 1.), (12., 30.));
        assert_eq!(super::dragged(12., 25., false, view, 0.7666), (12., 25.3));
        let (l, w) = super::trim_bar_geometry(1440.);
        assert_eq!((l, w), (1440. - crate::screens::library::DETAIL_W + 16., crate::screens::library::DETAIL_W - 32.));
    }

    use super::*;
    use crate::ai::types::{SegmentInsight, TranscriptLine};
    use crate::core::model::Segment;

    #[test]
    fn timeline_answers_become_segments() {
        let x = |id: &str, label: &str, a: Option<f64>, b: Option<f64>| SegmentInsight {
            id: id.into(),
            label: label.into(),
            description: String::new(),
            tags: vec![],
            transcript: None,
            shot: "近景".into(),
            camera: String::new(),
            people: String::new(),
            ocr: String::new(),
            watermark: String::new(),
            quality: String::new(),
            use_hint: String::new(),
            start: a,
            end: b,
        };
        let r = AnalyzeSegmentsResponse { segments: vec![x("t002", "注水", Some(3.2), Some(9.)), x("t001", "远山", Some(0.1), Some(3.2)), x("t003", "收纳", Some(9.), Some(14.))], ..Default::default() };
        let s = timeline_segments("a1", 15., &r, &[]);
        assert_eq!(s.iter().map(|s| (s.start, s.end, s.label.as_str())).collect::<Vec<_>>(), [(0., 3.2, "远山"), (3.2, 9., "注水"), (9., 15., "收纳")]);
        assert!(s.iter().all(|s| s.asset_id == "a1" && s.shot == "近景"));
        // an older server: one answer per window, no times
        let old = AnalyzeSegmentsResponse { segments: vec![x("w1", "开场", None, None), x("w2", "倒水", None, None)], ..Default::default() };
        let s = timeline_segments("a1", 20., &old, &[("w1".into(), 0., 12.), ("w2".into(), 12., 20.)]);
        assert_eq!(s.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(), [(0., 12.), (12., 20.)]);
    }

    #[test]
    fn extracts_become_pinned_segments() {
        let d = tempfile::tempdir().unwrap();
        let s = crate::core::store::Store::at(d.path().join("P"), d.path().join("c"), d.path().join("s.json"));
        let mut p = s.create_project("t").unwrap();
        let mut a = crate::core::media::new_asset(std::path::Path::new("a.mp4")).unwrap();
        a.id = "a1".into();
        a.status = crate::core::model::AssetStatus::Ready;
        a.segments = vec![
            Segment { id: "s1".into(), asset_id: "a1".into(), start: 0., end: 6., ..Default::default() },
            Segment { id: "s2".into(), asset_id: "a1".into(), start: 6., end: 10., ..Default::default() },
        ];
        p.assets.push(a);
        p.extracts.push(Extract { id: "e1".into(), asset_id: "a1".into(), start: 7., end: 10., label: "杯口蒸汽特写".into(), prompt: "热气".into(), time: chrono::Local::now() });
        p.extracts.push(Extract { id: "e2".into(), asset_id: "gone".into(), start: 0., end: 1., label: String::new(), prompt: String::new(), time: chrono::Local::now() });
        let q = with_extracts(&p);
        assert_eq!(q.pinned, ["x-e1"]);
        let seg = q.assets[0].segments.iter().find(|s| s.id == "x-e1").unwrap();
        assert_eq!((seg.start, seg.end, seg.description.as_str()), (7., 10., "杯口蒸汽特写"));
        assert!(q.assets[0].segments.iter().all(|s| s.id != "s2"), "6–10 is mostly the extract: dropped");
        let (clips, _) = crate::ai::Ai::Local.plan_cut(&q).unwrap();
        assert_eq!((clips[0].src_in, clips[0].src_out), (7., 10.), "the extract leads the cut");
        assert!(clips.iter().skip(1).all(|c| c.src_out <= 7. + 1e-9), "{clips:?}");
        std::fs::remove_dir_all(std::env::temp_dir().join("aicut-x")).ok();
    }

    #[test]
    fn insights_land_on_the_right_segments() {
        let mut asset = crate::core::media::new_asset(std::path::Path::new("冲煮实拍 B.mp4")).unwrap();
        asset.segments = vec![
            Segment { id: "s1".into(), label: "片段 1".into(), start: 0., end: 3., ..Default::default() },
            Segment { id: "s2".into(), label: "片段 2".into(), start: 3., end: 6., tags: vec!["旧".into()], ..Default::default() },
        ];
        let mut it = LibItem::local(asset, "fp".into());
        let r = AnalyzeSegmentsResponse {
            segments: vec![SegmentInsight {
                id: "s2".into(),
                label: "热水注入滤杯".into(),
                description: "手冲壶绕圈注水，杯口冒热气".into(),
                tags: vec!["注水".into()],
                transcript: Some("水温九十二度".into()),
                shot: "特写".into(),
                camera: String::new(),
                people: "无".into(),
                ocr: String::new(),
                watermark: String::new(),
                quality: "清晰".into(),
                use_hint: "产品特写".into(),
                start: None,
                end: None,
            }],
            summary: "户外营地手冲咖啡全过程".into(),
            transcript: vec![TranscriptLine { start: 3.2, end: 5.0, text: "水温九十二度".into() }],
            model: "m1".into(),
            credits_used: 2,
        };
        apply_insights(&mut it, &r);
        assert_eq!(it.ai, AiState::Done);
        assert_eq!(it.ai_credits, 2);
        assert_eq!(it.asset.segments[0].label, "片段 1", "untouched");
        let s = &it.asset.segments[1];
        assert_eq!((s.label.as_str(), s.shot.as_str(), s.use_hint.as_str()), ("热水注入滤杯", "特写", "产品特写"));
        assert_eq!(s.tags, ["注水"]);
        assert_eq!(it.transcript[0].text, "水温九十二度");
        assert!(it.analyzed());
    }
}
