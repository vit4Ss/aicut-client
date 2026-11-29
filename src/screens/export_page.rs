//! 04 成片导出 (design: v3-04a/b/c/d). A 剪映-style export dialog over the dimmed editor.
//! Simulated with a timer: 设置 → 导出中 (local encode) → 完成 (local file ready, cloud backup uploads separately).

use std::time::Duration;

use gpui::{div, prelude::*, px, relative, Context, Div, FontWeight, MouseButton, ObjectFit};

use crate::app::{AicutApp, Page, Step};
use crate::ui::HoverFx as _;
use crate::assets::image;
use crate::theme::Theme;
use crate::ui::{button, hint, icon, BtnKind, BtnSize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExportPhase {
    Settings,
    /// Local encode progress 0..=1.
    Encoding(f32),
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Backup {
    Off,
    /// Upload progress 0..=1.
    Uploading(f32),
    Uploaded,
    Failed,
}

#[derive(Clone, Copy, Debug)]
pub struct ExportState {
    pub phase: ExportPhase,
    /// None = the user has never chosen (first export).
    pub backup_pref: Option<bool>,
    /// The checkbox in this dialog.
    pub backup_checked: bool,
    pub backup: Backup,
    pub burn_subs: bool,
    pub audio_only: bool,
    pub ai_label: bool,
}

impl Default for ExportState {
    fn default() -> Self {
        Self {
            phase: ExportPhase::Settings,
            backup_pref: None,
            backup_checked: false,
            backup: Backup::Off,
            burn_subs: true,
            audio_only: false,
            ai_label: true,
        }
    }
}

const FILE: &str = "RIDGE_随行咖啡_15s.mp4";
const SIZE_MB: f32 = 21.4;

/// Start the simulated export: ~6 s encode, then (if chosen) ~5 s upload.
pub fn start(app: &mut AicutApp, cx: &mut Context<AicutApp>) {
    let x = &mut app.export;
    if x.backup_pref.is_none() {
        x.backup_pref = Some(x.backup_checked);
    }
    x.phase = ExportPhase::Encoding(0.);
    x.backup = Backup::Off;
    cx.notify();
    cx.spawn(async move |this, cx| {
        for i in 1..=60 {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let ok = this.update(cx, |app, cx| {
                if !matches!(app.export.phase, ExportPhase::Encoding(_)) {
                    return false; // cancelled
                }
                app.export.phase = if i == 60 { ExportPhase::Done } else { ExportPhase::Encoding(i as f32 / 60.) };
                if i == 60 && app.export.backup_checked {
                    app.export.backup = Backup::Uploading(0.);
                }
                cx.notify();
                true
            });
            if !matches!(ok, Ok(true)) {
                return;
            }
        }
        for i in 1..=50 {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let ok = this.update(cx, |app, cx| {
                if !matches!(app.export.backup, Backup::Uploading(_)) {
                    return false;
                }
                app.export.backup = if i == 50 { Backup::Uploaded } else { Backup::Uploading(i as f32 / 50.) };
                cx.notify();
                true
            });
            if !matches!(ok, Ok(true)) {
                return;
            }
        }
    })
    .detach();
}

fn retry_backup(app: &mut AicutApp, cx: &mut Context<AicutApp>) {
    app.export.backup = Backup::Uploading(0.);
    cx.notify();
    cx.spawn(async move |this, cx| {
        for i in 1..=50 {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let ok = this.update(cx, |app, cx| {
                app.export.backup = if i == 50 { Backup::Uploaded } else { Backup::Uploading(i as f32 / 50.) };
                cx.notify();
            });
            if ok.is_err() {
                return;
            }
        }
    })
    .detach();
}

fn checkbox(on: bool, t: &Theme) -> Div {
    let b = div().size(px(16.)).flex_none().rounded(px(4.)).flex().items_center().justify_center();
    if on {
        b.bg(t.accent).child(icon("check", 11., gpui::rgb(0xffffff)))
    } else {
        b.border_1().border_color(t.text3)
    }
}

fn select(v: &str, t: &Theme) -> Div {
    div()
        .w(px(200.))
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_between()
        .rounded(px(8.))
        .bg(t.pop_ctl)
        .text_size(px(12.))
        .child(v.to_string())
        .child(icon("chev_down", 13., t.text3))
}

fn field(name: &str, control: Div, note: Option<&str>, t: &Theme) -> Div {
    div()
        .h(px(34.))
        .flex()
        .items_center()
        .gap(px(12.))
        .child(div().w(px(72.)).flex_none().text_color(t.text2).child(name.to_string()))
        .child(control)
        .when_some(note, |d, n| d.child(hint(n.to_string(), t)))
}

/// The finished cover: last shot with caption and brand card.
fn cover(w: f32, h: f32, t: &Theme) -> Div {
    let s = w / 240.;
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .rounded(px(8.))
        .overflow_hidden()
        .bg(t.stage)
        .child(image("detail_v.jpg").size_full().object_fit(ObjectFit::Cover))
        .child(
            div().absolute().left_0().right_0().top(px(h * 0.68)).flex().justify_center().child(
                div()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(gpui::rgba(0x00000080))
                    .text_color(gpui::rgb(0xffffff))
                    .text_size(px(12. * s.max(0.8)))
                    .font_weight(FontWeight::BOLD)
                    .child("RIDGE，带上好咖啡出发。"),
            ),
        )
        .child(
            div()
                .absolute()
                .left(px(10.))
                .right(px(10.))
                .bottom(px(12.))
                .p(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(7.))
                .bg(gpui::rgba(0x0c0c0cb8))
                .child(
                    div()
                        .size(px(24.))
                        .flex_none()
                        .rounded(px(6.))
                        .bg(gpui::rgb(0xffffff))
                        .text_color(gpui::rgb(0x111111))
                        .font_weight(FontWeight::EXTRA_BOLD)
                        .text_size(px(11.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child("R"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(gpui::rgb(0xffffff)).child("RIDGE"))
                        .child(div().text_size(px(10.)).text_color(gpui::rgb(0xdddddd)).child("随行咖啡套装")),
                ),
        )
}

fn bar(p: f32, t: &Theme) -> Div {
    div().h(px(6.)).w_full().rounded(px(3.)).bg(t.pop_ctl).child(div().h_full().w(relative(p.clamp(0., 1.))).rounded(px(3.)).bg(t.accent))
}

fn history(t: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(crate::ui::label("历史样片", t))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon("film", 16., t.text3))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(12.)).child("RIDGE_随行咖啡_15s_样片.mp4"))
                        .child(hint("720P 样片 · 9.6 MB · 今天 14:30", t)),
                )
                .child(div().text_size(px(12.)).text_color(t.accent).child("打开")),
        )
}

fn settings_modal(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let x = &app.export;
    let first = x.backup_pref.is_none();
    let backup_box = div()
        .id("backup-box")
        .mt(px(8.))
        .p(px(10.))
        .px(px(12.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .rounded(px(10.))
        .border_1()
        .border_color(t.pop_line)
        .cursor_pointer().hover_fx(6., t.hover_tint)
        .on_click(cx.listener(|this, _, _, cx| {
            this.export.backup_checked = !this.export.backup_checked;
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(checkbox(x.backup_checked, t))
                        .child("同时备份到云端"),
                )
                .child(div().text_size(px(12.)).text_color(t.accent).child(if first { "首次导出，选一次之后会记住" } else { "已记住你上次的选择" })),
        )
        .child(hint(format!("存到「云端素材 / 成片备份」· 预计占用 {SIZE_MB} MB · 云空间剩余 87.6 GB"), t).pl(px(24.)));
    let toggle = |id: &'static str, on: bool, title: &'static str, note: &'static str, f: fn(&mut AicutApp)| {
        div()
            .id(id)
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer().hover_fx(6., t.hover_tint)
            .on_click(cx.listener(move |this, _, _, cx| {
                f(this);
                cx.notify();
            }))
            .child(checkbox(on, t))
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(hint(note, t))
    };
    div()
        .w(px(860.))
        .h(px(640.))
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    div()
                        .w(px(290.))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(12.))
                        .pl(px(24.))
                        .py(px(20.))
                        .child(cover(240., 427., t))
                        .child(
                            div()
                                .flex()
                                .gap(px(16.))
                                .text_size(px(12.))
                                .text_color(t.text2)
                                .child(div().flex().items_center().gap(px(4.)).child(icon("play", 11., t.text2)).child("预览成片"))
                                .child(div().flex().items_center().gap(px(4.)).child(icon("scissors", 13., t.text2)).child("编辑封面")),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .pl(px(32.))
                        .pr(px(28.))
                        .py(px(16.))
                        .child(field("作品名称", select("RIDGE_随行咖啡_15s", t).w(px(400.)), None, t))
                        .child(field("导出至", select("D:\\AICut 作品\\RIDGE 随行咖啡套装", t).w(px(400.)), None, t))
                        .child(div().h(px(1.)).my(px(8.)).bg(t.pop_line))
                        .child(div().h(px(32.)).flex().items_center().gap(px(8.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(checkbox(true, t)).child("视频"))
                        .child(field("分辨率", select("1080P · 1080×1920", t), Some("9:16 竖屏"), t))
                        .child(field("码率", select("推荐", t), None, t))
                        .child(field("编码", select("H.264", t), Some("NVIDIA 硬件加速"), t))
                        .child(field("格式", select("mp4", t), None, t))
                        .child(field("帧率", select("30fps", t), None, t))
                        .child(div().h(px(1.)).my(px(6.)).bg(t.pop_line))
                        .child(toggle("t-subs", x.burn_subs, "字幕", "烧录到画面，同时导出 SRT 文件", |a| a.export.burn_subs = !a.export.burn_subs))
                        .child(toggle("t-audio", x.audio_only, "音频单独导出", "MP3 · 响度统一到 -14 LUFS", |a| a.export.audio_only = !a.export.audio_only))
                        .child(toggle("t-ai", x.ai_label, "AI 标识", "镜头 4 是 AI 补镜，角落标注「AI 生成」", |a| a.export.ai_label = !a.export.ai_label))
                        .child(backup_box),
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
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(t.text3)
                        .child(icon("hdd", 14., t.text3))
                        .child(format!("预估大小 {SIZE_MB} MB · 本机 FFmpeg 导出，不占 AI 积分")),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            button("ex-cancel", "取消", None, BtnKind::Secondary, BtnSize::Md, t)
                                .w(px(88.))
                                .bg(t.pop_ctl)
                                .on_click(cx.listener(|this, _, _, cx| this.go(Page::Workflow(Step::Editor), cx))),
                        )
                        .child(button("ex-go", "导出", None, BtnKind::Primary, BtnSize::Md, t).w(px(96.)).on_click(cx.listener(|this, _, _, cx| start(this, cx)))),
                ),
        )
}

fn progress_modal(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let x = &app.export;
    let done = x.phase == ExportPhase::Done;
    let p = match x.phase {
        ExportPhase::Encoding(p) => p,
        _ => 1.,
    };
    let frames = (p * 450.) as u32;
    let mid = if done {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .child(div().size(px(44.)).rounded_full().bg(t.green).flex().items_center().justify_center().child(icon("check", 24., gpui::rgb(0xffffff))))
            .child(div().text_size(px(12.)).text_color(gpui::rgb(0xeeeeee)).child("导出完成"))
    } else {
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(div().text_size(px(30.)).font_weight(FontWeight::SEMIBOLD).text_color(gpui::rgb(0xffffff)).child(format!("{}%", (p * 100.) as u32)))
            .child(div().text_size(px(12.)).text_color(gpui::rgb(0xdddddd)).child("导出中"))
    };
    let cover = cover(176., 313., t).child(div().absolute().inset_0().bg(gpui::rgba(0x0000008c)).flex().items_center().justify_center().child(mid));

    let step = |state: u8, name: &str, detail: String| {
        let (ic, c) = match state {
            2 => ("check_circle", t.green),
            1 => ("loader", t.accent),
            _ => ("circle", t.text3),
        };
        div()
            .h(px(24.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.))
            .child(icon(ic, 15., c))
            .child(div().text_color(if state == 0 { t.text3 } else { t.text }).child(name.to_string()))
            .child(div().text_color(t.text3).child(detail))
    };
    let s = |lo: f32, hi: f32| if p >= hi { 2 } else if p >= lo { 1 } else { 0 };

    let main = if !done {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("正在导出"))
                    .child(div().text_size(px(12.)).text_color(t.text2).child(format!("{FILE} · 1080P · 30fps"))),
            )
            .child(bar(p, t))
            .child(hint(format!("剩余约 {} 秒 · 2.4 倍实时速度", ((1. - p) * 6.).ceil() as u32), t))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(step(s(0., 0.25), "合成画面", String::new()))
                    .child(step(s(0.25, 0.4), "混音与响度", String::new()))
                    .child(step(s(0.4, 0.95), "编码 H.264", if (0.4..0.95).contains(&p) { format!("{frames} / 450 帧") } else { String::new() }))
                    .child(step(s(0.95, 1.0), "写入字幕", String::new())),
            )
            .when(x.backup_checked, |d| {
                d.child(div().flex().items_center().gap(px(8.)).text_size(px(12.)).text_color(t.text2).child(icon("cloud", 15., t.text2)).child("云备份：本地文件写完后开始上传"))
            })
            .child(div().h(px(1.)).bg(t.pop_line))
            .child(history(t))
    } else {
        let cloud = match x.backup {
            Backup::Off => div().text_size(px(12.)).text_color(t.text3).child("未备份到云端 · 可在「设置 · 导出」开启"),
            Backup::Uploading(u) => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_size(px(12.))
                        .child(div().flex().items_center().gap(px(6.)).text_color(t.text2).child(icon("cloud", 15., t.text2)).child("云备份 · 上传中"))
                        .child(div().text_color(t.text3).child(format!("{}% · {:.1} / {SIZE_MB} MB", (u * 100.) as u32, u * SIZE_MB))),
                )
                .child(bar(u, t))
                .child(hint("上传在后台进行，关掉窗口也会继续", t)),
            Backup::Uploaded => div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(t.green)
                .child(icon("check_circle", 15., t.green))
                .child("已备份到「云端素材 / 成片备份」"),
            Backup::Failed => div()
                .px(px(12.))
                .py(px(9.))
                .rounded(px(8.))
                .bg(t.amber_soft)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(t.amber).child(icon("alert", 14., t.amber)).child("云备份失败：网络连接中断"))
                        .child(div().text_size(px(12.)).text_color(t.text2).child("本地文件已保存，不受影响")),
                )
                .child(button("retry", "重试", Some("refresh"), BtnKind::Secondary, BtnSize::Sm, t).bg(t.pop_ctl).on_click(cx.listener(|this, _, _, cx| retry_backup(this, cx)))),
        };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("导出完成"))
                    .child(div().text_size(px(12.)).text_color(t.text2).child(format!("{FILE} · 1080P · 30fps · {SIZE_MB} MB")))
                    .child(hint("D:\\AICut 作品\\RIDGE 随行咖啡套装", t)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(button("open-new", "打开本次成片", Some("play"), BtnKind::Primary, BtnSize::Md, t))
                    .child(button("open-folder", "打开所在文件夹", Some("folder_open"), BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl)),
            )
            .child(cloud)
            .child(div().h(px(1.)).bg(t.pop_line))
            .child(history(t))
    };
    let foot = if done {
        div()
            .flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(hint(
                match x.backup_pref {
                    Some(true) => "已记住你的选择：导出后自动备份到云端，可在「设置 · 导出」修改",
                    _ => "已记住你的选择：导出后不备份到云端，可在「设置 · 导出」修改",
                },
                t,
            ))
            .child(
                button("ex-close", "关闭", None, BtnKind::Secondary, BtnSize::Md, t)
                    .bg(t.pop_ctl)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.export.phase = ExportPhase::Settings;
                        this.export.backup_checked = this.export.backup_pref.unwrap_or(false);
                        this.go(Page::Workflow(Step::Editor), cx)
                    })),
            )
    } else {
        div()
            .flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(hint("导出完成后会提醒你，可以先关掉这个窗口继续剪辑", t))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(button("bg-export", "后台导出", None, BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl))
                    .child(
                        button("cancel-export", "取消导出", None, BtnKind::Secondary, BtnSize::Md, t)
                            .bg(t.pop_ctl)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export.phase = ExportPhase::Settings;
                                cx.notify();
                            })),
                    ),
            )
    };
    div()
        .w(px(640.))
        .h(px(520.))
        .flex()
        .flex_col()
        .child(div().flex_1().flex().items_start().gap(px(24.)).px(px(26.)).pt(px(22.)).child(cover).child(main))
        .child(div().h(px(64.)).flex_none().px(px(20.)).flex().items_center().border_t_1().border_color(t.pop_line).child(foot))
}

/// Renders the editor (dimmed) with the export dialog on top.
pub fn render(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let body = match app.export.phase {
        ExportPhase::Settings => settings_modal(app, t, cx),
        _ => progress_modal(app, t, cx),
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
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("导出"))
                .child(
                    div()
                        .id("ex-x")
                        .cursor_pointer().hover_fx(6., t.hover_tint)
                        .on_click(cx.listener(|this, _, _, cx| this.go(Page::Workflow(Step::Editor), cx)))
                        .child(icon("x", 18., t.text3)),
                ),
        )
        .child(body);
    div()
        .size_full()
        .relative()
        .child(crate::screens::editor_page::render(app, t, cx))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(t.dim)
                .child(div().id("export-backdrop").absolute().inset_0().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
                .child(modal),
        )
}
