//! 参考片复刻 actions on the root view: import / read a reference, pick footage per shot, play the reference,
//! and build the first cut from its structure.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;

use gpui::{Context, PathPromptOptions, RenderImage, ScrollHandle};

use crate::app::{AicutApp, Overlay, Page};
use crate::core::model::{new_id, Aspect, AssetStatus, Clip, Project, Reference, Timeline};
use crate::core::preview::{Playback, Tick};
use crate::core::{media, reference as refops};

pub struct RefState {
    /// Selected shot.
    pub sel: usize,
    /// Position in the reference video (seconds).
    pub playhead: f64,
    /// What is running: 「正在拆解参考片…」 etc.
    pub busy: Option<String>,
    /// Shown on the import screen (e.g. an unreadable link).
    pub error: Option<String>,
    pub playing: Option<Playback>,
    pub frame: Option<Arc<RenderImage>>,
    pub gen: u64,
    /// Still frame at the playhead, and the one we want next (source, time, cache file).
    pub still: Option<PathBuf>,
    still_want: Option<(PathBuf, f64, PathBuf)>,
    still_busy: bool,
    pub cands_scroll: ScrollHandle,
    pub tl_scroll: ScrollHandle,
    /// Where the 分镜对照 panel is (x in the window) and how wide, set while drawing it.
    pub tl_x: std::cell::Cell<f32>,
    pub tl_w: std::cell::Cell<f32>,
    /// Generating the cut (the backend may be writing narration).
    pub generating: bool,
    /// AI 补镜 running or waiting for the user to adopt it.
    pub ai: Option<AiFill>,
}

/// One AI 补镜 job: generated for `shot`, then shown until the user adopts it (or starts another).
pub struct AiFill {
    pub shot: usize,
    /// 0..1 while generating.
    pub progress: f32,
    pub credits: i64,
    /// Set when the shot has been generated and imported.
    pub asset_id: Option<String>,
    cancel: Arc<AtomicBool>,
}

impl AiFill {
    pub fn running(&self) -> bool {
        self.asset_id.is_none()
    }
}

impl Default for RefState {
    fn default() -> Self {
        Self {
            sel: 0,
            playhead: 0.,
            busy: None,
            error: None,
            playing: None,
            frame: None,
            gen: 0,
            still: None,
            still_want: None,
            still_busy: false,
            cands_scroll: ScrollHandle::new(),
            tl_scroll: ScrollHandle::new(),
            tl_x: Default::default(),
            tl_w: Default::default(),
            generating: false,
            ai: None,
        }
    }
}

/// A one-clip project that plays the reference video in the preview player.
fn playable(r: &Reference) -> Option<Project> {
    let video = r.video.clone().filter(|v| v.is_file())?;
    let mut asset = media::new_asset(&video).ok()?;
    asset.status = AssetStatus::Ready;
    asset.duration = r.duration;
    asset.has_audio = r.has_audio;
    asset.width = r.width;
    asset.height = r.height;
    let aspect = match (r.width as f64) / (r.height.max(1) as f64) {
        x if x < 0.8 => Aspect::Portrait,
        x if x > 1.25 => Aspect::Landscape,
        _ => Aspect::Square,
    };
    let mut p: Project = serde_json::from_str(r#"{"version":1,"id":"ref","name":"参考片","created":"2026-01-01T00:00:00+08:00","modified":"2026-01-01T00:00:00+08:00"}"#).ok()?;
    p.brief.aspect = aspect;
    p.timeline = Timeline { clips: vec![Clip { id: "c".into(), asset_id: asset.id.clone(), src_in: 0., src_out: r.duration, locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None }], ..Default::default() };
    p.assets = vec![asset];
    Some(p)
}

impl AicutApp {
    fn reference(&self) -> Option<&Reference> {
        self.project.as_ref().and_then(|p| p.reference.as_ref())
    }

    fn ref_cache(&self, id: &str) -> PathBuf {
        self.store.cache_dir.join(format!("ref_{id}"))
    }

    /// Change the reference (saved with the project).
    fn edit_reference(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Project, &mut Reference)) {
        self.edit_project(cx, |p| {
            if let Some(mut r) = p.reference.take() {
                f(p, &mut r);
                p.reference = Some(r);
            }
        });
    }

    // ------------------------------------------------------------------ import

    pub fn ref_pick_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(t!("选择参考视频").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |app, cx| app.set_reference_file(path, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// Analyse a local video as the reference, then match the footage to its shots.
    pub fn set_reference_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(pid) = self.project.as_ref().map(|p| p.id.clone()) else { return };
        let Some(tools) = self.tools.clone() else {
            self.rf.error = Some(t!("找不到 FFmpeg，无法分析参考片").into());
            cx.notify();
            return;
        };
        if self.rf.busy.is_some() {
            return;
        }
        self.stop_ref_play(cx);
        let id = new_id("r");
        let cache = self.ref_cache(&id);
        self.rf.busy = Some(t!("正在拆解参考片：找镜头切换点、截每一镜的画面…").into());
        self.rf.error = None;
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            refops::analyze_local(&tools, &path, &cache, &|_| {}).map(|mut r| {
                r.id = id;
                r
            })
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |app, cx| {
                app.rf.busy = None;
                match result {
                    Ok(r) => app.adopt_reference(&pid, r, cx),
                    Err(e) => app.rf.error = Some(format!("{e:#}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Read a share link through the backend; download its preview for the player when there is one.
    pub fn read_reference_link(&mut self, cx: &mut Context<Self>) {
        let Some(pid) = self.project.as_ref().map(|p| p.id.clone()) else { return };
        let link = self.inputs().ref_link.read(cx).text().trim().to_string();
        if link.is_empty() || self.rf.busy.is_some() {
            return;
        }
        let ai = self.ai();
        let crate::ai::Ai::Remote(remote) = ai.clone() else {
            self.rf.error = Some(t!("连接 AICut 后端后才能直接读取链接。现在可以先把视频保存到电脑，再导入本地参考片").into());
            cx.notify();
            return;
        };
        let tools = self.tools.clone();
        let id = new_id("r");
        let cache = self.ref_cache(&id);
        self.stop_ref_play(cx);
        self.rf.busy = Some(t!("正在读取链接：抖音作品先下载到本机再拆解，其他链接由后端拆解…").into());
        self.rf.error = None;
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            // 抖音: resolve through the backend (TikHub), download straight from the CDN and take it apart here,
            // like a local file. Anything else goes to the backend's 参考片拆解.
            match fetch_douyin(&remote, &link, &cache) {
                Ok((path, v)) => {
                    let tools = tools.ok_or_else(|| t!("找不到 FFmpeg，无法分析参考片").to_string())?;
                    let mut r = refops::analyze_local(&tools, &path, &cache, &|_| {}).map_err(|e| format!("{e:#}"))?;
                    r.id = id;
                    if !v.title.trim().is_empty() {
                        r.title = v.title.clone();
                    }
                    r.author = v.author.name.clone();
                    r.platform = "抖音".into();
                    r.link = Some(if v.link.is_empty() { link.clone() } else { v.link.clone() });
                    return Ok(r);
                }
                Err(Some(msg)) => return Err(msg),
                Err(None) => {}
            }
            let a = ai.read_reference(&link).map_err(|e| e.to_string())?;
            let preview = a.preview_url.clone();
            let mut r = refops::from_backend(a, &link);
            r.id = id;
            if let (Some(url), Some(tools)) = (preview, tools) {
                let out = cache.join("preview.mp4");
                match remote.download(&url, &out) {
                    Ok(_) => {
                        if let Ok(info) = media::probe(&tools, &out) {
                            let (w, h) = info.display_size();
                            r.video = Some(out);
                            r.width = w;
                            r.height = h;
                            r.has_audio = info.has_audio;
                            if info.duration > 0. {
                                r.duration = info.duration;
                            }
                            refops::make_thumbs(&tools, &mut r, &cache, &|_| {});
                        }
                    }
                    Err(e) => log::warn!("reference preview download failed: {e}"),
                }
            }
            Ok::<_, String>(r)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |app, cx| {
                app.rf.busy = None;
                match result {
                    Ok(r) => {
                        app.inputs().ref_link.clone().update(cx, |i, cx| i.set_text("", cx));
                        app.adopt_reference(&pid, r, cx);
                    }
                    Err(e) => app.rf.error = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn adopt_reference(&mut self, pid: &str, mut r: Reference, cx: &mut Context<Self>) {
        if self.project.as_ref().map(|p| p.id.as_str()) != Some(pid) {
            return; // the user opened another project meanwhile
        }
        let p = self.project.as_ref().unwrap();
        let m = refops::match_shots(p, &r);
        for (s, f) in r.shots.iter_mut().zip(m) {
            s.fill = f;
        }
        let (n, filled) = (r.shots.len(), r.shots.iter().filter(|s| s.fill.is_some()).count());
        self.edit_project(cx, |p| p.reference = Some(r));
        self.rf.sel = 0;
        self.rf.playhead = 0.;
        self.rf.still = None;
        // the workspace turns to it: reference in the player, 分镜对照 below, 补这一镜 on the left
        if self.page == Page::Workspace {
            self.work(crate::app::Focus::Reference, cx);
        }
        self.request_ref_still(cx);
        let msg = if filled == n { t!("参考片拆成 {n} 镜，都从你的素材里找到了对应镜头", n = n) } else { t!("参考片拆成 {n} 镜，{filled} 镜已匹配，{missing} 镜待补", n = n, filled = filled, missing = n - filled) };
        self.notify_user(msg, false, cx);
    }

    /// 更换: forget this reference (after a confirmation).
    pub fn ref_replace(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let answer = window.prompt(gpui::PromptLevel::Warning, t!("更换参考片？"), Some(t!("现在的分镜匹配和锁定会清除，已生成的初剪不受影响。")), &[t!("更换"), t!("取消")], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |app, cx| {
                    app.stop_ref_play(cx);
                    app.edit_project(cx, |p| p.reference = None);
                    app.rf = RefState::default();
                    // back to the 参考片 tab's import card; the player goes back to the footage or the cut
                    app.work(crate::app::Focus::Reference, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    // ------------------------------------------------------------------ shots

    pub fn ref_select(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(s) = self.reference().and_then(|r| r.shots.get(i)) else { return };
        let t = s.start + (s.duration() * 0.4).min(0.6);
        self.stop_ref_play(cx);
        self.rf.sel = i;
        self.rf.playhead = t;
        self.rf.cands_scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        self.request_ref_still(cx);
        cx.notify();
    }

    pub fn ref_seek(&mut self, t: f64, cx: &mut Context<Self>) {
        let Some(r) = self.reference() else { return };
        let t = t.clamp(0., r.duration);
        let sel = r.shots.iter().position(|s| t >= s.start && t < s.end).unwrap_or(r.shots.len().saturating_sub(1));
        self.stop_ref_play(cx);
        self.rf.playhead = t;
        self.rf.sel = sel;
        self.request_ref_still(cx);
        cx.notify();
    }

    /// Use a segment for the selected shot. The user's choice is locked so 重新匹配 keeps it.
    pub fn ref_use(&mut self, segment_id: String, cx: &mut Context<Self>) {
        let i = self.rf.sel;
        let Some(p) = self.project.as_ref() else { return };
        let Some(c) = refops::candidates(p).into_iter().find(|c| c.segment_id == segment_id) else { return };
        self.edit_reference(cx, |_, r| {
            if let Some(s) = r.shots.get_mut(i) {
                s.fill = Some(refops::fill_from(&c, s.duration(), true));
            }
        });
        cx.notify();
    }

    pub fn ref_toggle_lock(&mut self, cx: &mut Context<Self>) {
        let i = self.rf.sel;
        self.edit_reference(cx, |_, r| {
            if let Some(f) = r.shots.get_mut(i).and_then(|s| s.fill.as_mut()) {
                f.locked = !f.locked;
            }
        });
        cx.notify();
    }

    pub fn ref_clear(&mut self, cx: &mut Context<Self>) {
        let i = self.rf.sel;
        self.edit_reference(cx, |_, r| {
            if let Some(s) = r.shots.get_mut(i) {
                s.fill = None;
            }
        });
        cx.notify();
    }

    /// 重新匹配: refill every shot that is not locked.
    pub fn ref_rematch(&mut self, cx: &mut Context<Self>) {
        let mut locked = 0;
        self.edit_reference(cx, |p, r| {
            let m = refops::match_shots(p, r);
            for (s, f) in r.shots.iter_mut().zip(m) {
                if s.fill.as_ref().is_some_and(|f| f.locked) {
                    locked += 1;
                } else {
                    s.fill = f;
                }
            }
        });
        let msg = if locked > 0 { t!("已重新匹配，锁定的 {locked} 镜没有改动", locked = locked) } else { t!("已重新匹配").to_string() };
        self.notify_user(msg, false, cx);
    }

    /// 按这个结构生成初剪 → editor.
    pub fn generate_from_reference(&mut self, cx: &mut Context<Self>) {
        if self.rf.generating {
            return;
        }
        let Some(p) = self.project.clone() else { return };
        let Some(r) = p.reference.clone() else { return };
        let built = refops::build_timeline(&p, &r);
        if built.clips.is_empty() {
            self.notify_user(t!("素材里还没有可用的片段：先在左边「素材」里导入并等分析完成"), true, cx);
            return;
        }
        let ai = self.ai();
        let remote = ai.is_remote();
        self.rf.generating = true;
        self.stop_ref_play(cx);
        cx.notify();
        let job = cx.background_executor().spawn(async move { ai.reference_voice(&p, &r) });
        cx.spawn(async move |this, cx| {
            let voice = job.await;
            this.update(cx, |app, cx| {
                app.rf.generating = false;
                let (voice, voice_note) = match voice {
                    Ok(v) if remote => {
                        let n = v.len();
                        (v, t!("，旁白 {n} 句", n = n))
                    }
                    Ok(v) => (v, t!("（未连接后端，旁白可以在剪辑时自己写）").into()),
                    Err(e) => (Vec::new(), t!("（旁白没写成：{e}）", e = e)),
                };
                let n = built.clips.len();
                let secs: f64 = built.clips.iter().map(|c| c.duration()).sum();
                let before = app.project.as_ref().map(|p| p.timeline.clone()).unwrap_or_default();
                app.edit_project(cx, |p| {
                    p.timeline.clips = built.clips;
                    p.timeline.voice = voice;
                    mark_ai(&mut p.timeline);
                });
                app.reset_editor(cx);
                if !before.clips.is_empty() {
                    app.ed.history.record(&before, t!("按参考片生成"));
                }
                app.refresh_projects();
                let mut msg = t!("已按参考片结构生成初剪：{n} 个镜头，共 {secs} 秒{voice_note}", n = n, secs = format!("{secs:.1}"), voice_note = voice_note);
                if built.placeholders > 0 {
                    msg.push_str(&t!("；{n} 镜待补，先用相近的片段占位", n = built.placeholders));
                }
                app.notify_user(msg, false, cx);
                app.work(crate::app::Focus::Edit, cx);
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------------ player

    /// Show the reference frame at the playhead (cached by 0.1 s, extracted in the background).
    pub fn request_ref_still(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.reference() else { return };
        let Some(video) = r.video.clone().filter(|v| v.is_file()) else {
            // no video (link without preview): the shot's thumbnail if any
            self.rf.still = r.shots.get(self.rf.sel).and_then(|s| s.thumb.clone());
            return;
        };
        let key_ms = (self.rf.playhead * 10.).round() as i64 * 100;
        let out = self.ref_cache(&r.id).join("frames").join(format!("{key_ms:08}.jpg"));
        if out.is_file() {
            self.rf.still = Some(out);
            self.rf.still_want = None;
            self.clear_ref_frame(cx);
            cx.notify();
            return;
        }
        self.rf.still_want = Some((video, key_ms as f64 / 1000., out));
        self.pump_ref_still(cx);
    }

    fn pump_ref_still(&mut self, cx: &mut Context<Self>) {
        if self.rf.still_busy {
            return;
        }
        let Some((src, at, out)) = self.rf.still_want.take() else { return };
        let Some(tools) = self.tools.clone() else { return };
        self.rf.still_busy = true;
        let job = cx.background_executor().spawn({
            let out = out.clone();
            async move { media::extract_frame(&tools, &src, at, 720, &out).map(|_| out) }
        });
        cx.spawn(async move |this, cx| {
            let r = job.await;
            this.update(cx, |app, cx| {
                app.rf.still_busy = false;
                if let Ok(path) = r {
                    if app.rf.still_want.is_none() {
                        app.rf.still = Some(path);
                        app.clear_ref_frame(cx);
                    }
                }
                app.pump_ref_still(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn clear_ref_frame(&mut self, cx: &mut Context<Self>) {
        if let Some(old) = self.rf.frame.take() {
            crate::ui::release_image(old, cx);
        }
    }

    pub fn ref_toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.rf.playing.is_some() {
            self.stop_ref_play(cx);
            self.request_ref_still(cx);
            cx.notify();
            return;
        }
        let Some(r) = self.reference() else { return };
        let Some(p) = playable(r) else {
            self.notify_user(t!("没有可播放的参考视频（链接没有提供预览，或本地文件已移走）"), true, cx);
            return;
        };
        let Some(tools) = self.tools.clone() else { return };
        let t0 = if self.rf.playhead >= r.duration - 0.05 { 0. } else { self.rf.playhead };
        match Playback::start(&tools, &p, t0, 640, 30, true) {
            Ok(pb) => {
                self.rf.playing = Some(pb);
                self.rf.gen += 1;
                let gen = self.rf.gen;
                cx.spawn(async move |this, cx| loop {
                    cx.background_executor().timer(Duration::from_millis(15)).await;
                    if !this.update(cx, |app, cx| app.ref_tick(gen, cx)).unwrap_or(false) {
                        break;
                    }
                })
                .detach();
            }
            Err(e) => self.notify_user(format!("{e}"), true, cx),
        }
        cx.notify();
    }

    pub fn stop_ref_play(&mut self, cx: &mut Context<Self>) {
        if self.rf.playing.take().is_some() {
            self.rf.gen += 1;
            cx.notify();
        }
    }

    fn ref_tick(&mut self, gen: u64, cx: &mut Context<Self>) -> bool {
        if self.rf.gen != gen {
            return false;
        }
        let here = self.page == Page::Workspace && self.focus == crate::app::Focus::Reference && self.overlay == Overlay::None;
        let Some(pb) = self.rf.playing.as_mut().filter(|_| here) else {
            self.stop_ref_play(cx);
            return false;
        };
        let size = pb.size;
        let end = pb.t0 + pb.len;
        match pb.tick() {
            Tick::Waiting => true,
            Tick::Frame { time, frame } => {
                if let Some(img) = frame.and_then(|f| image::RgbaImage::from_raw(size.0, size.1, f)) {
                    let img = Arc::new(RenderImage::new(vec![image::Frame::new(img)]));
                    if let Some(old) = self.rf.frame.replace(img) {
                        crate::ui::release_image(old, cx);
                    }
                }
                self.rf.playhead = time;
                if let Some(i) = self.reference().and_then(|r| r.shots.iter().position(|s| time >= s.start && time < s.end)) {
                    self.rf.sel = i;
                }
                cx.notify();
                true
            }
            Tick::Ended => {
                self.stop_ref_play(cx);
                self.rf.playhead = end;
                self.request_ref_still(cx);
                false
            }
            Tick::Failed(msg) => {
                self.stop_ref_play(cx);
                self.notify_user(msg, true, cx);
                false
            }
        }
    }

    pub fn ref_is_playing(&self) -> bool {
        self.rf.playing.is_some()
    }

    // ------------------------------------------------------------------ AI 补镜

    /// Ask before spending credits, then generate the selected shot.
    pub fn ref_ai_fill(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if !self.ai().is_remote() {
            self.notify_user(crate::ai::AiError::NotConfigured.to_string(), true, cx);
            return;
        }
        if self.rf.ai.as_ref().is_some_and(|j| j.running()) {
            return;
        }
        let answer = window.prompt(
            gpui::PromptLevel::Info,
            t!("用 AI 补这一镜？"),
            Some(t!("会按参考片这一镜的构图，用你的产品和画面风格生成一段视频，需要消耗 AI 积分。生成后由你确认采用，才会用进成片。")),
            &[t!("生成"), t!("取消")],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                this.update(cx, |app, cx| app.start_ai_fill(cx)).ok();
            }
        })
        .detach();
    }

    pub fn start_ai_fill(&mut self, cx: &mut Context<Self>) {
        let crate::ai::Ai::Remote(remote) = self.ai() else { return };
        let Some(p) = self.project.clone() else { return };
        let Some(r) = p.reference.as_ref() else { return };
        let shot = self.rf.sel.min(r.shots.len().saturating_sub(1));
        let Some(s) = r.shots.get(shot).cloned() else { return };
        let b64 = |f: &std::path::Path| std::fs::read(f).ok().map(|b| base64::engine::general_purpose::STANDARD.encode(b));
        // the user's own look: 必用镜头 first, then the first pieces of footage
        let mut cands = refops::candidates(&p);
        cands.retain(|c| !c.ai);
        cands.sort_by_key(|c| !c.pinned);
        let style_frames: Vec<String> = cands.iter().filter_map(|c| c.thumb.as_deref().and_then(b64)).take(3).collect();
        let what = if r.described && !s.description.trim().is_empty() {
            s.description.clone()
        } else {
            format!("{}，构图和运镜参考提供的参考帧", if s.role.is_empty() { "这个镜头" } else { s.role.as_str() })
        };
        let description = if p.brief.product.trim().is_empty() { what } else { format!("{what}。产品：{}", p.brief.product.trim()) };
        let req = crate::ai::types::FillShotRequest {
            description,
            duration: (s.duration() * 10.).round() / 10.,
            aspect: p.brief.aspect.label().to_string(),
            style_frames,
            reference_frame: s.thumb.as_deref().and_then(b64),
        };
        let out = self.store.project_dir(&p.id).join("ai").join(format!("{}.mp4", new_id("fill")));
        let cancel = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new((0f32, 0i64)));
        self.rf.ai = Some(AiFill { shot, progress: 0., credits: 0, asset_id: None, cancel: cancel.clone() });
        cx.notify();
        let job = cx.background_executor().spawn({
            let (state, out) = (state.clone(), out.clone());
            async move {
                remote.fill_shot_and_wait(&req, &out, Duration::from_secs(2), &|f, c| *state.lock().unwrap() = (f, c), &cancel).map(|used| (out, used))
            }
        });
        // show progress while it runs
        cx.spawn({
            let state = state.clone();
            async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                let go_on = this
                    .update(cx, |app, cx| match app.rf.ai.as_mut().filter(|j| j.running()) {
                        Some(j) => {
                            (j.progress, j.credits) = *state.lock().unwrap();
                            cx.notify();
                            true
                        }
                        None => false,
                    })
                    .unwrap_or(false);
                if !go_on {
                    break;
                }
            }
        })
        .detach();
        let pid = p.id.clone();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |app, cx| {
                if app.project.as_ref().map(|p| p.id.as_str()) != Some(pid.as_str()) {
                    return;
                }
                match result {
                    Ok((file, used)) => match media::new_asset(&file) {
                        Ok(mut a) => {
                            a.ai = true;
                            a.name = t!("AI 补镜 · 镜头 {n}.mp4", n = shot + 1);
                            let id = a.id.clone();
                            app.edit_project(cx, |p| p.assets.push(a));
                            app.kick_analysis(cx);
                            if let Some(j) = app.rf.ai.as_mut() {
                                j.asset_id = Some(id);
                                j.progress = 1.;
                                j.credits = used;
                            }
                            app.notify_user(t!("AI 补镜已生成（用了 {used} 积分），确认后点「采用这一镜」", used = used), false, cx);
                        }
                        Err(e) => {
                            app.rf.ai = None;
                            app.notify_user(t!("生成的文件读不了：{e}", e = e), true, cx);
                        }
                    },
                    Err(crate::ai::AiError::Cancelled) => app.rf.ai = None,
                    Err(e) => {
                        app.rf.ai = None;
                        app.notify_user(e.to_string(), true, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn ref_ai_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(j) = self.rf.ai.take() {
            j.cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    /// 采用这一镜: the generated shot fills the shot it was made for (locked, marked AI).
    pub fn ref_ai_adopt(&mut self, cx: &mut Context<Self>) {
        let Some(j) = self.rf.ai.as_ref() else { return };
        let (shot, Some(aid)) = (j.shot, j.asset_id.clone()) else { return };
        let Some(asset) = self.project.as_ref().and_then(|p| p.assets.iter().find(|a| a.id == aid)).cloned() else { return };
        if !asset.is_ready() {
            self.notify_user(t!("AI 补镜还在分析，稍等几秒再采用"), true, cx);
            return;
        }
        self.edit_reference(cx, |_, r| {
            if let Some(s) = r.shots.get_mut(shot) {
                let len = s.duration().min(asset.duration.max(0.2));
                s.fill = Some(crate::core::model::ShotFill { asset_id: asset.id.clone(), segment_id: asset.segments.first().map(|x| x.id.clone()), src_in: 0., src_out: len, locked: true, ai: true });
            }
        });
        self.rf.ai = None;
        self.rf.sel = shot;
        self.notify_user(t!("已采用 AI 补镜，导出时这一镜会标注「AI 生成」"), false, cx);
    }
}


/// A 抖音 link → the work's info and its video downloaded into `dir`. `Err(None)`: not a 抖音 link (let the
/// backend take it apart); `Err(Some(why))`: it is one but could not be fetched.
fn fetch_douyin(remote: &crate::ai::client::RemoteAi, link: &str, dir: &std::path::Path) -> Result<(PathBuf, crate::ai::types::OnlineVideo), Option<String>> {
    use crate::ai::types::LinkResolveRequest;
    use crate::ai::AiError;
    let resp = match remote.resolve_links(&LinkResolveRequest { text: link.to_string(), links: Vec::new(), quality: "default".into() }) {
        Ok(r) => r,
        Err(AiError::Server { code, .. }) if code == "no_links" => return Err(None),
        Err(e) => return Err(Some(e.to_string())),
    };
    let item = resp.items.into_iter().next().ok_or(None)?;
    let video = match (item.ok, item.video) {
        (true, Some(v)) => v,
        _ => return Err(Some(item.error.map(|e| e.message).filter(|m| !m.is_empty()).unwrap_or_else(|| t!("暂时无法读取此链接").into()))),
    };
    let dl = video.download.clone().ok_or_else(|| Some(t!("后端没有给下载地址").to_string()))?;
    std::fs::create_dir_all(dir).map_err(|e| Some(e.to_string()))?;
    let out = dir.join("source.mp4");
    crate::core::download::fetch(&dl.url, &dl.headers, &out, &|_, _| {}, &AtomicBool::new(false)).map_err(|e| Some(t!("下载失败：{e}", e = format!("{e:#}"))))?;
    Ok((out, video))
}

/// Mark everything on a timeline AI just built as not reviewed yet (pinned shots are the user's choice).
pub fn mark_ai(tl: &mut crate::core::model::Timeline) {
    for c in &mut tl.clips {
        c.by_ai = !c.locked;
    }
    for v in &mut tl.voice {
        v.by_ai = true;
    }
}
