//! 04 成片导出 for a real project: export dialog over the dimmed editor → FFmpeg render with real progress →
//! 打开本次成片 / 打开所在文件夹. Earlier exports are listed as 历史样片.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Local;
use gpui::{div, img, prelude::*, px, relative, Context, Div, FontWeight, MouseButton, ObjectFit, PathPromptOptions, Window};

use crate::app::{AicutApp, Overlay};
use crate::ui::HoverFx as _;
use crate::core::model::{friendly_time, ExportRecord};
use crate::core::render::{self, ExportOptions, ExportResult, Resolution};
use crate::screens::assets_real::input_box;
use crate::theme::Theme;
use crate::ui::{button, hint, icon, BtnKind, BtnSize};

#[derive(Clone, Debug)]
pub enum ExportPhase {
    Settings,
    Running { progress: f32, encoder: String },
    Done(ExportResult),
    Failed(String),
}

pub struct ExportUi {
    pub phase: ExportPhase,
    pub resolution: Resolution,
    pub fps: u32,
    pub burn_subs: bool,
    pub srt: bool,
    pub loudnorm: bool,
    pub cancel: Arc<AtomicBool>,
}

impl ExportUi {
    pub fn is_running(&self) -> bool {
        matches!(self.phase, ExportPhase::Running { .. })
    }
}

impl Default for ExportUi {
    fn default() -> Self {
        Self { phase: ExportPhase::Settings, resolution: Resolution::P1080, fps: 30, burn_subs: true, srt: true, loudnorm: true, cancel: Arc::new(AtomicBool::new(false)) }
    }
}

fn human_size(b: u64) -> String {
    if b >= 1 << 30 {
        format!("{:.1} GB", b as f64 / (1u64 << 30) as f64)
    } else {
        format!("{:.1} MB", b as f64 / (1u64 << 20) as f64)
    }
}

impl AicutApp {
    pub fn export_dir(&self) -> PathBuf {
        // by default next to the project, in its own folder
        self.settings.export_dir.clone().unwrap_or_else(|| match &self.project {
            Some(p) => self.store.project_dir(&p.id).join("导出"),
            None => self.store.default_export_dir(),
        })
    }

    pub fn open_export(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.project {
            let name = format!("{}_{}s_{}", p.name, p.brief.duration, p.brief.aspect.label().replace(':', "x"));
            let input = self.inputs().export_name.clone();
            input.update(cx, |i, cx| i.set_text(name, cx));
        }
        self.xp.phase = ExportPhase::Settings;
        let d = &self.settings.export;
        (self.xp.resolution, self.xp.fps, self.xp.burn_subs, self.xp.srt, self.xp.loudnorm) = (d.resolution, d.fps, d.burn_subs, d.srt, d.loudnorm);
        // the cut stops playing; the dialog sits over the workspace
        self.stop_all_playback(cx);
        self.open(Overlay::Export, cx);
    }

    pub fn choose_export_dir(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t!("选择导出位置").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(dir) = paths.into_iter().next() {
                    this.update(cx, |app, cx| {
                        app.settings.export_dir = Some(dir);
                        app.persist_settings();
                        cx.notify();
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    pub fn start_export(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.project.clone() else { return };
        let unconfirmed = unconfirmed_in_cut(self, &p);
        if !unconfirmed.is_empty() {
            self.notify_user(t!("先确认 {n} 条网上素材的授权，或者换掉它们", n = unconfirmed.len()), true, cx);
            return;
        }
        let Some(tools) = self.tools.clone() else {
            self.xp.phase = ExportPhase::Failed(self.tools_error.clone().unwrap_or_else(|| t!("找不到 FFmpeg").into()));
            cx.notify();
            return;
        };
        let name = self.inputs().export_name.read(cx).text().trim().to_string();
        let name = if name.is_empty() { p.name.clone() } else { name };
        let out = render::unique_path(&self.export_dir(), &name, "mp4");
        let opts = ExportOptions { out, resolution: self.xp.resolution, fps: self.xp.fps, burn_subtitles: self.xp.burn_subs, write_srt: self.xp.srt, loudnorm: self.xp.loudnorm };
        // the choices become the defaults for next time (设置 · 导出)
        self.settings.export = crate::core::store::ExportDefaults {
            resolution: self.xp.resolution,
            fps: self.xp.fps,
            burn_subs: self.xp.burn_subs,
            srt: self.xp.srt,
            loudnorm: self.xp.loudnorm,
        };
        self.persist_settings();
        let spec = format!("{} · {}fps", self.xp.resolution.label(), self.xp.fps);
        let work = self.store.cache_dir.join("export").join(&p.id);
        let cancel = Arc::new(AtomicBool::new(false));
        self.xp.cancel = cancel.clone();
        self.xp.phase = ExportPhase::Running { progress: 0., encoder: String::new() };
        cx.notify();

        let progress = Arc::new(Mutex::new((0f32, String::new())));
        let result: Arc<Mutex<Option<anyhow::Result<ExportResult>>>> = Arc::new(Mutex::new(None));
        {
            let (progress, result, cancel) = (progress.clone(), result.clone(), cancel.clone());
            cx.background_executor()
                .spawn(async move {
                    let r = render::export(&tools, &p, &opts, &work, &|f, enc| *progress.lock().unwrap() = (f, enc.to_string()), cancel);
                    *result.lock().unwrap() = Some(r);
                })
                .detach();
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let done = result.lock().unwrap().take();
            let (f, enc) = progress.lock().unwrap().clone();
            let alive = this.update(cx, |app, cx| {
                match done {
                    None => app.xp.phase = ExportPhase::Running { progress: f, encoder: enc },
                    Some(Ok(r)) => {
                        let rec = ExportRecord { path: r.path.clone(), time: Local::now(), spec: spec.clone(), size_bytes: r.size_bytes, duration: r.duration };
                        app.edit_project(cx, |p| p.exports.push(rec));
                        app.xp.phase = ExportPhase::Done(r);
                    }
                    Some(Err(e)) => {
                        let msg = format!("{e:#}");
                        app.xp.phase = if msg.contains("已取消") { ExportPhase::Settings } else { ExportPhase::Failed(msg) };
                    }
                }
                cx.notify();
            });
            if alive.is_err() || !matches!(this.update(cx, |app, _| matches!(app.xp.phase, ExportPhase::Running { .. })), Ok(true)) {
                break;
            }
        })
        .detach();
    }

    pub fn cancel_export(&mut self, cx: &mut Context<Self>) {
        self.xp.cancel.store(true, Ordering::Relaxed);
        cx.notify();
    }
}

fn toggle_row(id: &'static str, on: bool, title: &'static str, note: String, t: &Theme) -> gpui::Stateful<Div> {
    let b = div().size(px(16.)).flex_none().rounded(px(4.)).flex().items_center().justify_center();
    let b = if on { b.bg(t.accent).child(icon("check", 11., gpui::rgb(0xffffff))) } else { b.border_1().border_color(t.text3) };
    div()
        .id(id)
        .min_h(px(32.))
        .flex()
        .items_center()
        .gap(px(8.))
        .cursor_pointer().hover_fx(6., t.hover_tint)
        .child(b)
        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(title))
        .child(hint(note, t))
}

fn chips<T: Copy + PartialEq + 'static>(items: &[(T, String)], cur: T, t: &Theme, cx: &mut Context<AicutApp>, set: fn(&mut AicutApp, T)) -> Div {
    let mut row = div().flex().gap(px(6.));
    for (i, (v, label)) in items.iter().enumerate() {
        let v = *v;
        let on = v == cur;
        row = row.child(
            div()
                .id(gpui::SharedString::from(format!("chip-{label}-{i}")))
                .h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .text_size(px(12.))
                .bg(if on { t.accent_soft } else { t.pop_ctl })
                .text_color(if on { t.accent } else { t.text2 })
                .child(label.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    set(this, v);
                    cx.notify();
                })),
        );
    }
    row
}

fn history(app: &AicutApp, t: &Theme) -> Div {
    let Some(p) = &app.project else { return div() };
    let mut col = div().flex().flex_col().gap(px(8.)).child(crate::ui::label(t!("历史样片"), t));
    let recent: Vec<&ExportRecord> = p.exports.iter().rev().take(3).collect();
    if recent.is_empty() {
        return col.child(hint(t!("还没有导出过"), t));
    }
    for (i, r) in recent.into_iter().enumerate() {
        let (open, exists) = (r.path.clone(), r.path.is_file());
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon("film", 16., t.text3))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(12.)).truncate().child(r.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()))
                        .child(hint(format!("{} · {} · {}{}", r.spec, human_size(r.size_bytes), friendly_time(&r.time), if exists { "" } else { t!(" · 文件已不在") }), t)),
                )
                .when(exists, |d| d.child(div().id(("hist-open", i)).cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_size(px(12.)).text_color(t.accent).child(t!("打开")).on_click(move |_, _, cx| cx.open_with_system(&open)))),
        );
    }
    col
}

fn cover(app: &AicutApp, w: f32, h: f32, t: &Theme) -> Div {
    let mut c = div().relative().w(px(w)).h(px(h)).flex_none().rounded(px(8.)).overflow_hidden().bg(t.stage);
    let poster = app.ed.preview.clone().or_else(|| {
        let p = app.project.as_ref()?;
        let first = p.timeline.clips.first()?;
        p.assets.iter().find(|a| a.id == first.asset_id)?.poster.clone()
    });
    if let Some(f) = poster {
        c = c.child(img(f).size_full().rounded(px(8.)).object_fit(ObjectFit::Cover)).child(crate::ui::corner_mask(8., 0., t.pop_bg));
    }
    c
}

/// 素材库 items used in the cut whose licence is still 未确认: (item id, title, author, clips using it).
pub fn unconfirmed_in_cut(app: &AicutApp, p: &crate::core::model::Project) -> Vec<(String, String, String, usize)> {
    let mut out: Vec<(String, String, String, usize)> = Vec::new();
    for c in &p.timeline.clips {
        let Some(lib) = p.assets.iter().find(|a| a.id == c.asset_id).and_then(|a| a.lib.clone()) else { continue };
        let Some(it) = app.lib.get(&lib).filter(|it| !it.license.cleared()) else { continue };
        match out.iter_mut().find(|x| x.0 == lib) {
            Some(x) => x.3 += 1,
            None => out.push((lib, it.title().to_string(), it.origin.author.clone(), 1)),
        }
    }
    out
}

/// 授权检查 before exporting (docs/产品设计.md 7.0.6): someone else's footage needs the user's word.
fn license_check(app: &AicutApp, items: &[(String, String, String, usize)], t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut b = div()
        .mt(px(6.))
        .p(px(12.))
        .rounded(px(10.))
        .bg(t.amber_soft)
        .border_1()
        .border_color(t.amber)
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(div().flex().items_center().gap(px(8.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(icon("alert", 15., t.amber)).child(t!("成片里有 {n} 条网上的素材还没确认授权", n = items.len())))
        .child(hint(t!("确认是你自己的作品或已获授权后才能导出；也可以回到剪辑把这些片段换掉。"), t));
    for (i, (id, title, author, n)) in items.iter().enumerate() {
        let (a, b2) = (id.clone(), id.clone());
        let who = if author.is_empty() { String::new() } else { format!(" · @{author}") };
        b = b.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .child(div().flex_1().min_w_0().truncate().child(t!("{title}{who} · 用在 {n} 个镜头", title = title, who = who, n = n)))
                .child(button(("lic-mine", i), t!("是我自己的作品"), None, BtnKind::Secondary, BtnSize::Sm, t).bg(t.pop_ctl).on_click(cx.listener(move |this, _, _, cx| {
                    this.lib_set_license(&[a.clone()], crate::core::library::License::MyWork, cx)
                })))
                .child(button(("lic-auth", i), t!("已获授权"), None, BtnKind::Secondary, BtnSize::Sm, t).bg(t.pop_ctl).on_click(cx.listener(move |this, _, _, cx| {
                    this.lib_set_license(&[b2.clone()], crate::core::library::License::Authorized { note: String::new() }, cx)
                }))),
        );
    }
    let _ = app;
    b
}

fn settings_body(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let p = app.project.as_ref().unwrap();
    let (w, h) = render::frame_size(p, app.xp.resolution);
    let total = p.timeline.duration();
    let cues = render::cues(p).len();
    let field = |name: &str, body: Div| div().min_h(px(38.)).flex().items_center().gap(px(12.)).child(div().w(px(72.)).flex_none().text_color(t.text2).child(name.to_string())).child(body);
    let res: Vec<(Resolution, String)> = Resolution::ALL.iter().map(|r| (*r, r.label().to_string())).collect();
    let fps: Vec<(u32, String)> = [24u32, 25, 30, 60].iter().map(|f| (*f, format!("{f}fps"))).collect();
    let dir = app.export_dir();
    let backend = app.ai().is_remote();
    let unconfirmed = unconfirmed_in_cut(app, p);
    let blocked = !unconfirmed.is_empty();
    let est_mb = total * match app.xp.resolution {
        Resolution::P720 => 6.,
        Resolution::P1080 => 10.,
        Resolution::P2160 => 40.,
    } / 8.;
    div()
        .w(px(860.))
        .h(px(600.))
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(div().w(px(270.)).flex_none().flex().flex_col().items_center().gap(px(10.)).pl(px(24.)).py(px(20.)).child(cover(app, 220., 391., t)).child(hint(t!("{n} 个镜头 · {d} 秒", n = p.timeline.clips.len(), d = format!("{:.1}", total)), t)))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .pl(px(28.))
                        .pr(px(28.))
                        .py(px(16.))
                        .child(field(t!("作品名称"), input_box(&app.inputs().export_name, 34., window, cx, t).flex_1()))
                        .child(field(
                            t!("导出至"),
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().flex_1().min_w_0().h(px(34.)).px(px(12.)).flex().items_center().rounded(px(8.)).bg(t.pop_ctl).text_size(px(12.)).child(div().truncate().child(dir.display().to_string())))
                                .child(button("ex-dir", t!("更改"), None, BtnKind::Secondary, BtnSize::Sm, t).bg(t.pop_ctl).on_click(cx.listener(|this, _, _, cx| this.choose_export_dir(cx)))),
                        ))
                        .child(div().h(px(1.)).my(px(6.)).bg(t.pop_line))
                        .child(field(t!("分辨率"), chips(&res, app.xp.resolution, t, cx, |a, v| a.xp.resolution = v).child(hint(format!("{w}×{h} · {}", p.brief.aspect.label()), t))))
                        .child(field(t!("帧率"), chips(&fps, app.xp.fps, t, cx, |a, v| a.xp.fps = v)))
                        .child(field(t!("编码"), div().text_size(px(12.)).text_color(t.text2).child(t!("H.264 · 自动选用显卡加速，不支持时自动换成软件编码"))))
                        .child(div().h(px(1.)).my(px(6.)).bg(t.pop_line))
                        .child(
                            toggle_row("t-burn", app.xp.burn_subs, t!("字幕"), if cues == 0 { t!("没有旁白字幕").into() } else { t!("把 {cues} 句旁白烧录到画面", cues = cues) }, t).on_click(cx.listener(|this, _, _, cx| {
                                this.xp.burn_subs = !this.xp.burn_subs;
                                cx.notify();
                            })),
                        )
                        .child(toggle_row("t-srt", app.xp.srt, t!("SRT 字幕文件"), t!("和视频放在一起，方便平台上传").into(), t).on_click(cx.listener(|this, _, _, cx| {
                            this.xp.srt = !this.xp.srt;
                            cx.notify();
                        })))
                        .child(toggle_row("t-loud", app.xp.loudnorm, t!("响度统一"), t!("-14 LUFS（抖音 / TikTok 推荐）").into(), t).on_click(cx.listener(|this, _, _, cx| {
                            this.xp.loudnorm = !this.xp.loudnorm;
                            cx.notify();
                        })))
                        .when(blocked, |d| d.child(license_check(app, &unconfirmed, t, cx)))
                        .when(!blocked, |d| {
                            d.child(
                                div()
                                    .mt(px(6.))
                                    .p(px(10.))
                                    .rounded(px(10.))
                                    .border_1()
                                    .border_color(t.pop_line)
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(icon("cloud", 15., t.text3))
                                    .child(hint(if backend { t!("云备份将在后端支持后提供") } else { t!("同时备份到云端：需要连接 AICut 后端") }, t)),
                            )
                        }),
                ),
        )
        .child(
            div()
                .h(px(64.))
                .flex_none()
                .px(px(20.))
                .flex()
                .items_center()
                .justify_between()
                .border_t_1()
                .border_color(t.pop_line)
                .child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(t.text3).child(icon("hdd", 14., t.text3)).child(t!("预估大小约 {mb} MB · 在本机用 FFmpeg 导出，不占 AI 积分", mb = format!("{est_mb:.0}"))))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(button("ex-cancel", t!("取消"), None, BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl).w(px(88.)).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::None, cx))))
                        .child(button("ex-go", t!("导出"), None, BtnKind::Primary, BtnSize::Md, t).w(px(96.)).when(blocked, |b| b.opacity(0.5)).on_click(cx.listener(|this, _, _, cx| this.start_export(cx)))),
                ),
        )
}

fn progress_body(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let (title, main): (&str, Div) = match &app.xp.phase {
        ExportPhase::Running { progress, encoder } => {
            let enc_label = match encoder.as_str() {
                "h264_nvenc" => t!("NVIDIA 显卡编码"),
                "h264_qsv" => t!("Intel 核显编码"),
                "h264_amf" => t!("AMD 显卡编码"),
                "h264_mf" => t!("Windows 系统编码"),
                "libx264" => t!("软件编码"),
                "" => t!("准备中"),
                _ => t!("兼容编码"),
            };
            (
                t!("正在导出"),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().h(px(6.)).rounded(px(3.)).bg(t.pop_ctl).child(div().h_full().w(relative(*progress)).rounded(px(3.)).bg(t.accent)))
                    .child(div().flex().justify_between().text_size(px(12.)).child(div().text_color(t.text2).child(format!("{}%", (progress * 100.) as u32))).child(hint(enc_label, t)))
                    .child(hint(t!("导出时可以关掉这个窗口继续剪辑；取消会删掉未完成的文件"), t)),
            )
        }
        ExportPhase::Done(r) => {
            let (open, reveal) = (r.path.clone(), r.path.clone());
            (
                t!("导出完成"),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().text_size(px(12.)).text_color(t.text2).child(format!("{} · {}", r.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), human_size(r.size_bytes))))
                    .child(hint(r.path.parent().map(|d| d.display().to_string()).unwrap_or_default(), t))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(button("open-new", t!("打开本次成片"), Some("play"), BtnKind::Primary, BtnSize::Md, t).on_click(move |_, _, cx| cx.open_with_system(&open)))
                            .child(button("open-folder", t!("打开所在文件夹"), Some("folder_open"), BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl).on_click(move |_, _, cx| cx.reveal_path(&reveal))),
                    )
                    .when_some(r.srt.clone(), |d, s| d.child(hint(t!("字幕文件：{name}", name = s.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()), t)))
                    .when_some(r.cover.clone(), |d, c| d.child(hint(t!("封面：{name}", name = c.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()), t))),
            )
        }
        ExportPhase::Failed(e) => (
            t!("导出失败"),
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(div().px(px(12.)).py(px(9.)).rounded(px(8.)).bg(t.amber_soft).flex().items_start().gap(px(6.)).text_size(px(12.)).text_color(t.amber).child(icon("alert", 14., t.amber)).child(e.clone()))
                .child(button("retry-export", t!("回到导出设置"), None, BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl).on_click(cx.listener(|this, _, _, cx| {
                    this.xp.phase = ExportPhase::Settings;
                    cx.notify();
                }))),
        ),
        ExportPhase::Settings => ("", div()),
    };
    let running = matches!(app.xp.phase, ExportPhase::Running { .. });
    div()
        .w(px(640.))
        .h(px(460.))
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .flex()
                .items_start()
                .gap(px(24.))
                .px(px(26.))
                .pt(px(22.))
                .child(cover(app, 176., 313., t))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(12.)).child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title)).child(main).child(div().h(px(1.)).bg(t.pop_line)).child(history(app, t))),
        )
        .child(
            div().h(px(60.)).flex_none().px(px(20.)).flex().items_center().justify_end().gap(px(8.)).border_t_1().border_color(t.pop_line).child(if running {
                button("cancel-export", t!("取消导出"), None, BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl).on_click(cx.listener(|this, _, _, cx| this.cancel_export(cx)))
            } else {
                button("ex-close", t!("关闭"), None, BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl).on_click(cx.listener(|this, _, _, cx| {
                    this.xp.phase = ExportPhase::Settings;
                    this.open(Overlay::None, cx)
                }))
            }),
        )
}

pub fn render(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let p = app.project.as_ref().expect("real project");
    let body = if p.timeline.clips.is_empty() {
        div().w(px(480.)).p(px(24.)).flex().flex_col().gap(px(12.)).child(hint(t!("时间线是空的：先生成初剪，或者把素材里的片段「+」加进来"), t)).child(
            button("to-editor", t!("回到剪辑"), Some("arrow_left"), BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl).on_click(cx.listener(|this, _, _, cx| this.work(crate::app::Focus::Edit, cx))),
        )
    } else {
        match app.xp.phase {
            ExportPhase::Settings => settings_body(app, window, t, cx),
            _ => progress_body(app, t, cx),
        }
    };
    let modal = div()
        .id("export-modal")
        .occlude()
        .flex()
        .flex_col()
        .bg(t.pop_bg)
        .border_1()
        .border_color(t.pop_line)
        .rounded(px(14.))
        .shadow_lg()
        .overflow_hidden()
        .child(
            div()
                .h(px(52.))
                .flex_none()
                .px(px(20.))
                .flex()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(t.pop_line)
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(t!("导出")))
                .child(div().id("ex-x").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(icon("x", 18., t.text3)).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::None, cx)))),
        )
        .child(body);
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(t.dim)
        .child(div().id("export-backdrop").absolute().inset_0().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
        .child(modal)
}
