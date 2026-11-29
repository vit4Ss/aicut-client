//! 02 参考片复刻 for a real project: import a reference (local video, or a link through the backend), then
//! reference player / 补这一镜 (footage for the selected shot) / shot properties on top, 分镜对照 below.

use gpui::{actions, div, img, prelude::*, px, Context, Div, FontWeight, KeyBinding, MouseButton, MouseDownEvent, ObjectFit, SharedString, Window};

use crate::app::{AicutApp, Page, Step};
use crate::ui::HoverFx as _;
use crate::core::model::{Project, RefShot, Reference};
use crate::core::reference as refops;
use crate::screens::assets_real::input_box;
use crate::screens::panels::{track_head, TRACK_HEAD};
use crate::theme::Theme;
use crate::ui::{badge, button, hint, icon, label, BtnKind, BtnSize};

actions!(reference, [RefPlayPause, RefPrevShot, RefNextShot]);

pub fn bind_keys(cx: &mut gpui::App) {
    cx.bind_keys([
        KeyBinding::new("space", RefPlayPause, Some("Reference")),
        KeyBinding::new("left", RefPrevShot, Some("Reference")),
        KeyBinding::new("right", RefNextShot, Some("Reference")),
    ]);
}

/// Window x where the scrollable track area starts (page padding + header column).
const AREA_X: f32 = 16. + TRACK_HEAD;

fn tc(t: f64) -> String {
    let s = t.max(0.);
    format!("{:02}:{:02}", (s / 60.).floor() as u64, (s % 60.).floor() as u64)
}

/// File name without extension, for short labels.
fn stem(name: &str) -> String {
    std::path::Path::new(name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| name.to_string())
}

fn shot_title(i: usize, s: &RefShot) -> String {
    if s.role.is_empty() {
        format!("镜头 {}", i + 1)
    } else {
        format!("镜头 {} · {}", i + 1, s.role)
    }
}

/// Size of a frame with the reference's aspect that fits in (w, h).
fn fit(r_w: u32, r_h: u32, w: f32, h: f32) -> (f32, f32) {
    let (rw, rh) = (r_w.max(1) as f32, r_h.max(1) as f32);
    let k = (w / rw).min(h / rh);
    (rw * k, rh * k)
}

/// Pixels per second on the comparison timeline: fill the panel's width, but no less than 24 px/s.
fn zoom(app: &AicutApp, r: &Reference) -> f32 {
    let w = app.rf.tl_w.get();
    let avail = if w > 0. { w } else { 1440. } - 32. - TRACK_HEAD - 24.;
    (avail / r.duration.max(1.) as f32).clamp(24., 160.)
}

// ---------------------------------------------------------------- import screen

fn import_screen(app: &AicutApp, p: &Project, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let remote = app.ai().is_remote();
    let busy = app.rf.busy.clone();
    let mut card = div()
        .w(px(560.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .p(px(24.))
        .rounded(px(12.))
        .bg(t.panel)
        .border_1()
        .border_color(t.line)
        .child(label("粘贴链接", t))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().child(input_box(&app.inputs().ref_link, 40., window, cx, t)))
                .child(
                    button("ref-read", "读取链接", Some("link"), BtnKind::Secondary, BtnSize::Lg, t)
                        .when(busy.is_some(), |b| b.opacity(0.5))
                        .on_click(cx.listener(|this, _, _, cx| this.read_reference_link(cx))),
                ),
        )
        .child(hint(if remote { "由 AICut 后端读取视频并拆解镜头、旁白" } else { "读取链接需要连接 AICut 后端（设置 · AI 与云端）；没连接时可以导入本地参考片" }, t))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().h(px(1.)).bg(t.line))
                .child(div().text_size(px(12.)).text_color(t.text3).child("或"))
                .child(div().flex_1().h(px(1.)).bg(t.line)),
        )
        .child(
            button("ref-local", "导入本地参考片", Some("upload"), BtnKind::Primary, BtnSize::Lg, t)
                .w_full()
                .when(busy.is_some(), |b| b.opacity(0.5))
                .on_click(cx.listener(|this, _, _, cx| this.ref_pick_file(cx))),
        )
        .child(hint("mp4、mov 等视频文件，也可以直接拖进窗口。本地拆解会找出每个镜头的切换点和时长。", t));
    if let Some(b) = busy {
        card = card.child(div().flex().items_center().gap(px(8.)).text_size(px(12.)).text_color(t.accent).child(icon("loader", 14., t.accent)).child(b));
    }
    if let Some(e) = &app.rf.error {
        card = card.child(
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .p(px(10.))
                .rounded(px(8.))
                .bg(t.amber_soft)
                .text_size(px(12.))
                .text_color(t.text)
                .child(icon("alert", 14., t.amber))
                .child(div().flex_1().min_w_0().child(e.clone())),
        );
    }
    let ready = p.assets.iter().any(|a| a.is_ready());
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(18.))
        .child(div().size(px(52.)).rounded_full().bg(t.accent_soft).flex().items_center().justify_center().child(icon("film", 24., t.accent)))
        .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child("用参考片复刻"))
        .child(div().w(px(560.)).text_center().text_size(px(13.)).text_color(t.text2).child("参考片用于分析节奏、分镜和镜头语言。成片使用你的素材，以及你确认采用的 AI 补镜。"))
        .child(card)
        .child(
            div()
                .flex()
                .gap(px(18.))
                .text_size(px(12.))
                .child(div().id("ref-back").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_color(t.text2).child("回到素材页").on_click(cx.listener(|this, _, _, cx| this.go(Page::Workflow(Step::Assets), cx))))
                .when(ready, |d| {
                    d.child(div().id("ref-skip").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_color(t.accent).child("跳过这一步，直接生成初剪").on_click(cx.listener(|this, _, _, cx| this.generate_cut(cx))))
                }),
        )
}

// ---------------------------------------------------------------- player

fn ref_player(app: &AicutApp, r: &Reference, area: crate::core::layout::Rect, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    // the video fills the panel: strip, its own header 40, margins, controls
    let (fw, fh) = fit(r.width, r.height, (area.w - 40.).max(120.), (area.h - crate::dock::STRIP - 40. - 46. - 28.).max(90.));
    let mut frame = div().relative().w(px(fw)).h(px(fh)).rounded(px(8.)).overflow_hidden().bg(gpui::rgb(0x000000));
    if let Some(f) = &app.rf.frame {
        frame = frame.child(img(f.clone()).size_full().object_fit(ObjectFit::Fill));
    } else if let Some(s) = &app.rf.still {
        frame = frame.child(img(s.clone()).size_full().object_fit(ObjectFit::Cover));
    }
    let source = if r.author.is_empty() { r.platform.clone() } else { format!("{} · {}", r.platform, r.author) };
    if !source.is_empty() {
        frame = frame.child(badge(source).absolute().left(px(8.)).top(px(8.)));
    }
    if let Some(l) = r.voice.iter().rev().find(|l| l.start <= app.rf.playhead && app.rf.playhead < l.start + 2.5) {
        frame = frame.child(
            div().absolute().left(px(6.)).right(px(6.)).bottom(px(fh * 0.12)).flex().justify_center().child(
                div().px(px(8.)).py(px(3.)).rounded(px(5.)).bg(gpui::rgba(0x00000080)).text_color(gpui::rgb(0xffffff)).text_size(px(13.)).font_weight(FontWeight::BOLD).child(l.text.clone()),
            ),
        );
    }
    let playing = app.ref_is_playing();
    let can_play = r.video.as_ref().is_some_and(|v| v.is_file());
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(t.bg)
        .child(
            div()
                .h(px(40.))
                .flex_none()
                .px(px(14.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .border_b_1()
                .border_color(t.line)
                .text_size(px(12.))
                .text_color(t.text2)
                .child(div().flex_1().min_w_0().truncate().child(format!("参考视频 · {}", r.title)))
                .child(
                    div()
                        .id("ref-change")
                        .flex_none()
                        .cursor_pointer().hover_fx(6., t.hover_tint)
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(icon("swap", 13., t.text2))
                        .child("更换")
                        .on_click(cx.listener(|this, _, window, cx| this.ref_replace(window, cx))),
                ),
        )
        .child(div().flex_1().mx(px(14.)).mt(px(12.)).rounded(px(8.)).bg(t.stage).flex().items_center().justify_center().child(frame))
        .child(
            div()
                .h(px(46.))
                .flex_none()
                .px(px(16.))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .w(px(90.))
                        .flex()
                        .text_size(px(12.))
                        .child(div().text_color(t.accent).font_weight(FontWeight::MEDIUM).child(tc(app.rf.playhead)))
                        .child(div().text_color(t.text3).child(format!(" / {}", tc(r.duration)))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .child(div().id("ref-prev").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(icon("skip_back", 15., t.text2)).on_click(cx.listener(|this, _, _, cx| step_shot(this, -1, cx))))
                        .child(
                            div()
                                .id("ref-play")
                                .cursor_pointer().hover_fx(6., t.hover_tint)
                                .size(px(32.))
                                .rounded_full()
                                .bg(if can_play { t.accent } else { t.raised2 })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(if playing { "pause" } else { "play" }, 14., gpui::rgb(0xffffff)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    window.focus(&this.editor_focus);
                                    this.ref_toggle_play(cx)
                                })),
                        )
                        .child(div().id("ref-next").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(icon("skip_fwd", 15., t.text2)).on_click(cx.listener(|this, _, _, cx| step_shot(this, 1, cx)))),
                )
                .child(div().w(px(90.)).flex().justify_end().child(hint(if can_play { "空格 播放" } else { "无预览视频" }, t))),
        )
}

fn step_shot(app: &mut AicutApp, dir: i32, cx: &mut Context<AicutApp>) {
    let n = app.project.as_ref().and_then(|p| p.reference.as_ref()).map(|r| r.shots.len()).unwrap_or(0);
    if n == 0 {
        return;
    }
    let to = (app.rf.sel as i32 + dir).clamp(0, n as i32 - 1) as usize;
    app.ref_select(to, cx);
}

// ---------------------------------------------------------------- 补这一镜

fn cover(p: &Project, thumb: Option<std::path::PathBuf>, w: f32, t: &Theme) -> Div {
    let (aw, ah) = p.brief.aspect.size_1080();
    let h = w * ah as f32 / aw as f32;
    let mut c = div().relative().w(px(w)).h(px(h)).flex_none().rounded(px(8.)).overflow_hidden().bg(t.raised2);
    if let Some(th) = thumb {
        c = c.child(img(th).size_full().object_fit(ObjectFit::Cover));
    }
    c
}

/// 补这一镜 and the note for its strip.
fn fill_pane(app: &AicutApp, p: &Project, r: &Reference, t: &Theme, cx: &mut Context<AicutApp>) -> (Div, String) {
    let i = app.rf.sel.min(r.shots.len().saturating_sub(1));
    let s = &r.shots[i];
    let d = s.duration();
    let ranked = refops::ranked(p, r, i);
    let current = s.fill.as_ref().and_then(|f| ranked.iter().find(|(c, _, _)| f.segment_id.as_ref() == Some(&c.segment_id)).map(|(c, _, _)| (f, c)));
    let note = match &s.fill {
        Some(f) if f.locked => "已锁定 · 重新匹配不会改动".to_string(),
        Some(_) => "已自动匹配，可以换一段".to_string(),
        None => "你的素材里没有合适的镜头".to_string(),
    };

    // left: what plays here now
    let (cw, small) = (150., 104.);
    let now = match current {
        Some((f, c)) => {
            let shorter = d - f.duration();
            div()
                .w(px(cw))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(label("现在用的", t))
                .child(
                    cover(p, c.thumb.clone(), cw, t)
                        .border_2()
                        .border_color(t.accent)
                        .when(f.locked, |d| d.child(badge("已锁定").absolute().left(px(6.)).top(px(6.))))
                        .when(f.ai, |d| d.child(badge("AI 生成").absolute().right(px(6.)).bottom(px(6.)))),
                )
                .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).truncate().child(c.label.clone()))
                .child(hint(c.asset_name.clone(), t).truncate())
                .child(if shorter > 0.05 {
                    div().text_size(px(12.)).text_color(t.amber).child(format!("比参考短 {shorter:.1} 秒"))
                } else {
                    div().text_size(px(12.)).text_color(t.green).child(format!("{:.1} 秒，长度够", f.duration()))
                })
        }
        None => div()
            .w(px(cw))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(label("现在用的", t))
            .child({
                let (aw, ah) = p.brief.aspect.size_1080();
                div()
                    .w(px(cw))
                    .h(px(cw * ah as f32 / aw as f32))
                    .rounded(px(8.))
                    .border_2()
                    .border_color(t.amber)
                    .bg(t.amber_soft)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(t.amber)
                    .child(icon("alert", 18., t.amber))
                    .child("待补")
            })
            .child(hint("从右边挑一段，或等后端接入后用 AI 补一镜", t)),
    };

    // right: every other piece of footage, best first
    let mut row = div().flex().gap(px(12.)).pr(px(12.));
    let mut shown = 0;
    for (c, _score, used) in ranked.iter() {
        if current.as_ref().is_some_and(|(_, cur)| cur.segment_id == c.segment_id) {
            continue;
        }
        shown += 1;
        let fit = c.fit(d);
        let meta = if c.still {
            "图片 · 可任意时长".to_string()
        } else if fit >= 0.999 {
            format!("{:.1} 秒 · 够长", c.len())
        } else {
            format!("{:.1} 秒 · 短 {:.1} 秒", c.len(), d - c.len())
        };
        let seg = c.segment_id.clone();
        let mut cv = cover(p, c.thumb.clone(), small, t);
        if *used {
            cv = cv.child(badge("别处已用").absolute().left(px(5.)).top(px(5.)));
        }
        if c.pinned {
            cv = cv.child(badge("必用").absolute().right(px(5.)).top(px(5.)));
        }
        if c.ai {
            cv = cv.child(badge("AI").absolute().right(px(5.)).bottom(px(5.)));
        }
        row = row.child(
            div()
                .id(SharedString::from(format!("cand-{}", c.segment_id)))
                .w(px(small))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(4.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .child(cv)
                .child(div().text_size(px(12.)).truncate().child(c.label.clone()))
                .child(div().text_size(px(12.)).text_color(t.text3).truncate().child(stem(&c.asset_name)))
                .child(div().text_size(px(12.)).text_color(if fit >= 0.999 { t.text3 } else { t.amber }).truncate().child(meta))
                .child(div().text_size(px(12.)).text_color(t.accent).child("用这段"))
                .on_click(cx.listener(move |this, _, _, cx| this.ref_use(seg.clone(), cx))),
        );
    }
    // AI 补镜 stays in view on the right (backend task, adopted by hand)
    let ai_card = ai_card(app, p, i, d, small, t, cx);
    let cands = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(label(if shown > 0 { format!("换成其他片段 · {shown} 段，越靠前越合适") } else { "没有其他片段了".to_string() }, t))
        .child(div().id("ref-cands").w_full().overflow_x_scroll().track_scroll(&app.rf.cands_scroll).child(row));

    let locked = s.fill.as_ref().is_some_and(|f| f.locked);
    let actions = div()
        .flex()
        .gap(px(8.))
        .when(s.fill.is_some(), |d| {
            d.child(
                button("ref-lock", if locked { "解锁这一镜" } else { "锁定这一镜" }, Some(if locked { "unlock" } else { "lock" }), BtnKind::Secondary, BtnSize::Sm, t)
                    .on_click(cx.listener(|this, _, _, cx| this.ref_toggle_lock(cx))),
            )
            .child(button("ref-clear", "清空这一镜", Some("x"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.ref_clear(cx))))
        });

    let strip_note = format!("{} · {:.1}–{:.1} 秒 · {note}", shot_title(i, s), s.start, s.end);
    let body = div()
        .size_full()
        .flex()
        .flex_col()
        .bg(t.bg)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .px(px(18.))
                .pt(px(16.))
                .flex()
                .gap(px(18.))
                .child(now)
                .child(div().w(px(1.)).bg(t.line))
                .child(cands)
                .child(div().w(px(1.)).bg(t.line))
                .child(ai_card),
        )
        .child(div().px(px(18.)).pb(px(14.)).child(actions));
    (body, strip_note)
}

fn ai_card(app: &AicutApp, p: &Project, shot: usize, d: f64, w: f32, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let remote = app.ai().is_remote();
    let (aw, ah) = p.brief.aspect.size_1080();
    let h = w * ah as f32 / aw as f32;
    let job = app.rf.ai.as_ref();
    let frame = div().relative().w(px(w)).h(px(h)).rounded(px(8.)).overflow_hidden().border_1().border_color(t.line).bg(t.raised).flex().flex_col().items_center().justify_center().gap(px(6.));
    let col = div().w(px(w)).flex_none().flex().flex_col().gap(px(4.)).child(label("或者", t));
    match job {
        // generated for this shot: preview it, then adopt
        Some(j) if j.shot == shot && !j.running() => {
            let asset = j.asset_id.as_ref().and_then(|id| p.assets.iter().find(|a| &a.id == id));
            let ready = asset.is_some_and(|a| a.is_ready());
            let mut f = frame;
            if let Some(poster) = asset.and_then(|a| a.poster.clone()) {
                f = f.child(img(poster).absolute().inset_0().size_full().object_fit(ObjectFit::Cover));
            } else {
                f = f.child(icon("loader", 18., t.text3)).child(hint("分析中…", t));
            }
            f = f.border_2().border_color(t.accent).child(badge("AI").absolute().left(px(5.)).top(px(5.)));
            col.child(f)
                .child(div().text_size(px(12.)).truncate().child(format!("已生成 · {} 积分", j.credits)))
                .child(
                    div()
                        .id("ai-adopt")
                        .cursor_pointer().hover_fx(6., t.hover_tint)
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if ready { t.accent } else { t.text3 })
                        .child("采用这一镜")
                        .on_click(cx.listener(|this, _, _, cx| this.ref_ai_adopt(cx))),
                )
                .child(div().id("ai-again").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_size(px(12.)).text_color(t.text3).child("重新生成").on_click(cx.listener(|this, _, window, cx| this.ref_ai_fill(window, cx))))
        }
        // generating for this shot
        Some(j) if j.shot == shot => col
            .child(
                frame
                    .child(icon("sparkles", 18., t.accent))
                    .child(div().text_size(px(12.)).text_color(t.accent).child(format!("生成中 {}%", (j.progress * 100.).round() as u32)))
                    .child(div().w(px(w - 24.)).h(px(4.)).rounded(px(2.)).bg(t.raised2).child(div().h_full().w(gpui::relative(j.progress.max(0.03))).rounded(px(2.)).bg(t.accent))),
            )
            .child(div().text_size(px(12.)).truncate().child(if j.credits > 0 { format!("约 {} 积分", j.credits) } else { "已提交".to_string() }))
            .child(div().id("ai-cancel").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_size(px(12.)).text_color(t.text2).child("取消").on_click(cx.listener(|this, _, _, cx| this.ref_ai_cancel(cx)))),
        // busy with another shot
        Some(j) if j.running() => col
            .child(frame.child(icon("sparkles", 18., t.text3)).child(div().text_size(px(12.)).text_color(t.text3).child("AI 补一镜")))
            .child(hint(format!("镜头 {} 正在生成，完成后再来", j.shot + 1), t)),
        _ if remote => col
            .child(
                div()
                    .id("ai-fill")
                    .cursor_pointer().hover_fx(6., t.hover_tint)
                    .child(frame.child(icon("sparkles", 18., t.accent)).child(div().text_size(px(12.)).text_color(t.accent).child("AI 补一镜")))
                    .on_click(cx.listener(|this, _, window, cx| this.ref_ai_fill(window, cx))),
            )
            .child(div().text_size(px(12.)).truncate().child(format!("照参考生成 {d:.1} 秒")))
            .child(hint("消耗 AI 积分，确认后才采用", t)),
        _ => col
            .child(frame.child(icon("sparkles", 18., t.text3)).child(div().text_size(px(12.)).text_color(t.text3).child("AI 补一镜")))
            .child(div().text_size(px(12.)).truncate().child(format!("照参考生成 {d:.1} 秒")))
            .child(hint("需要连接后端", t)),
    }
}

// ---------------------------------------------------------------- properties

fn shot_props(app: &AicutApp, p: &Project, r: &Reference, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let i = app.rf.sel.min(r.shots.len().saturating_sub(1));
    let s = &r.shots[i];
    let matched = r.shots.iter().filter(|s| s.fill.is_some()).count();
    let locked = r.shots.iter().filter(|s| s.fill.as_ref().is_some_and(|f| f.locked)).count();
    let missing = r.shots.len() - matched;
    let kv = |k: &str, v: String, color: Option<gpui::Rgba>| {
        div().flex().justify_between().text_size(px(12.)).child(div().text_color(t.text2).child(k.to_string())).child(div().when_some(color, |d, c| d.text_color(c)).child(v))
    };
    let about = if r.described && !s.description.is_empty() {
        s.description.clone()
    } else {
        format!("本地拆解只看节奏：这一镜 {:.1} 秒", s.duration())
    };
    let mine = match &s.fill {
        Some(f) => {
            let name = p.assets.iter().find(|a| a.id == f.asset_id).map(|a| a.name.clone()).unwrap_or_else(|| "素材已移除".into());
            let seg = f.segment_id.as_ref().and_then(|id| p.assets.iter().flat_map(|a| a.segments.iter()).find(|x| &x.id == id)).map(|x| x.label.clone()).unwrap_or_default();
            let status = if f.ai { ("已采用 AI 补镜 · 导出时标注「AI 生成」", t.accent) } else if f.locked { ("已锁定", t.accent) } else { ("已匹配", t.green) };
            (status, format!("{name} · {seg} · {:.1}–{:.1} 秒", f.src_in, f.src_out))
        }
        None => (("待补", t.amber), "生成初剪时先用最接近的片段占位".to_string()),
    };
    let gen_label = if app.rf.generating { "正在生成…" } else { "按这个结构生成初剪" };
    let foot = match (locked, missing) {
        (0, 0) => "每一镜都会按参考片的时长剪进初剪".to_string(),
        (l, 0) => format!("锁定的 {l} 镜按你的选择，其余按匹配结果"),
        (0, m) => format!("待补的 {m} 镜先用相近片段占位，之后可在编辑台替换"),
        (l, m) => format!("锁定的 {l} 镜不会改动；待补的 {m} 镜先用相近片段占位"),
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(11.))
                .px(px(18.))
                .pt(px(12.))
                .pb(px(14.))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .justify_between()
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(shot_title(i, s)))
                        .child(hint(format!("{:.1}–{:.1} · {:.1} 秒", s.start, s.end, s.duration()), t)),
                )
                .child(div().flex().flex_col().gap(px(4.)).child(label("参考片这一镜", t)).child(div().text_size(px(13.)).child(about)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(label("你的素材", t))
                        .child(div().text_size(px(13.)).text_color(mine.0 .1).child(mine.0 .0))
                        .child(hint(mine.1, t)),
                )
                .child(div().h(px(1.)).bg(t.line))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(label("整条参考片", t))
                        .child(kv("已匹配", format!("{matched} 镜"), None))
                        .child(kv("已锁定", format!("{locked} 镜"), None))
                        .child(kv("待补", format!("{missing} 镜"), (missing > 0).then_some(t.amber)))
                        .child(hint(refops::rhythm_summary(r), t).mt(px(2.)))
                        .when_some(refops::longest_shot(r), |d, (li, len)| d.child(hint(format!("最长：{}，{len:.1} 秒", shot_title(li, &r.shots[li])), t))),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            button("ref-gen", gen_label, Some("sparkles"), BtnKind::Primary, BtnSize::Lg, t)
                                .w_full()
                                .when(app.rf.generating, |b| b.opacity(0.6))
                                .on_click(cx.listener(|this, _, _, cx| this.generate_from_reference(cx))),
                        )
                        .child(hint(foot, t).text_center())
                        .child(
                            div()
                                .id("ref-rematch")
                                .cursor_pointer().hover_fx(6., t.hover_tint)
                                .flex()
                                .justify_center()
                                .gap(px(4.))
                                .text_size(px(12.))
                                .text_color(t.accent)
                                .child(icon("refresh", 12., t.accent))
                                .child("重新匹配（锁定的镜头不变）")
                                .on_click(cx.listener(|this, _, _, cx| this.ref_rematch(cx))),
                        ),
                ),
        )
}

// ---------------------------------------------------------------- 分镜对照

fn x_to_time(app: &AicutApp, r: &Reference, x: f32) -> f64 {
    let scroll = f32::from(app.rf.tl_scroll.offset().x);
    ((x - app.rf.tl_x.get() - AREA_X - scroll) / zoom(app, r)).max(0.) as f64
}

fn compare_timeline(app: &AicutApp, p: &Project, r: &Reference, area: crate::core::layout::Rect, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    app.rf.tl_x.set(area.x);
    app.rf.tl_w.set(area.w);
    let z = zoom(app, r);
    let x = |s: f64| s as f32 * z;
    let width = (x(r.duration) + 40.).max(area.w - 32. - TRACK_HEAD);
    let (yr, ym, yv, h) = (32., 104., 176., 64.);
    let has_voice = !r.voice.is_empty();
    let end = if has_voice { yv + 30. } else { ym + h };

    let mut content = div().relative().w(px(width)).h_full();
    let step = [1u32, 2, 5, 10, 15, 30, 60].into_iter().find(|s| *s as f32 * z >= 48.).unwrap_or(60);
    let mut sec = 0u32;
    while (sec as f64) <= r.duration + 0.001 {
        content = content
            .child(div().absolute().top(px(4.)).left(px(x(sec as f64) + 4.)).text_size(px(12.)).text_color(t.text3).child(format!("{:02}:{:02}", sec / 60, sec % 60)))
            .child(div().absolute().top(px(18.)).left(px(x(sec as f64))).w(px(1.)).h(px(6.)).bg(t.raised2));
        sec += step;
    }
    content = content.child(
        div()
            .id("ref-ruler")
            .absolute()
            .left_0()
            .top_0()
            .w(px(width))
            .h(px(26.))
            .cursor_pointer().hover_fx(6., t.hover_tint)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
                let Some(r) = this.project.as_ref().and_then(|p| p.reference.clone()) else { return };
                let t = x_to_time(this, &r, f32::from(e.position.x));
                this.ref_seek(t, cx);
            })),
    );
    let strip = |id: SharedString, a: f64, b: f64, top: f32, thumb: Option<std::path::PathBuf>, tag: String, sel: bool, locked: bool| {
        let w = (x(b) - x(a) - 2.).max(4.);
        let tile = h * 9. / 16.;
        let n = (w / tile).ceil().max(1.) as usize;
        let mut s = div().id(id).absolute().left(px(x(a) + 1.)).top(px(top)).w(px(w)).h(px(h)).flex().rounded(px(6.)).overflow_hidden().cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).bg(t.raised2);
        if let Some(th) = thumb {
            for _ in 0..n {
                s = s.child(img(th.clone()).w(px(tile)).h(px(h)).flex_none().object_fit(ObjectFit::Cover));
            }
        }
        let b = badge(tag).absolute().left(px(4.)).top(px(4.)).gap(px(3.)).max_w(px((w - 8.).max(10.))).overflow_hidden();
        s = s.child(if locked { b.child(icon("lock", 10., gpui::rgb(0xffffff))) } else { b });
        if sel {
            s = s.child(div().absolute().inset_0().rounded(px(6.)).border_2().border_color(t.accent));
        }
        s
    };
    for (i, s) in r.shots.iter().enumerate() {
        let sel = i == app.rf.sel;
        let tag = if x(s.end) - x(s.start) > 90. { shot_title(i, s) } else { (i + 1).to_string() };
        content = content.child(strip(SharedString::from(format!("rs-{i}")), s.start, s.end, yr, s.thumb.clone(), tag, sel, false).on_click(cx.listener(move |this, _, _, cx| this.ref_select(i, cx))));
        match &s.fill {
            Some(f) => {
                let seg = f.segment_id.as_ref().and_then(|id| p.assets.iter().flat_map(|a| a.segments.iter()).find(|x| &x.id == id));
                let thumb = seg.and_then(|x| x.thumb.clone()).or_else(|| p.assets.iter().find(|a| a.id == f.asset_id).and_then(|a| a.poster.clone()));
                let asset_name = p.assets.iter().find(|a| a.id == f.asset_id).map(|a| stem(&a.name)).unwrap_or_default();
                let name = seg.map(|x| x.label.clone()).unwrap_or_default();
                let w = x(s.end) - x(s.start);
                let tag = if w > 170. { format!("{name} · {asset_name}") } else if w > 90. { name } else { (i + 1).to_string() };
                content = content.child(strip(SharedString::from(format!("rm-{i}")), s.start, s.end, ym, thumb, tag, sel, f.locked).on_click(cx.listener(move |this, _, _, cx| this.ref_select(i, cx))));
            }
            None => {
                let w = (x(s.end) - x(s.start) - 2.).max(4.);
                content = content.child(
                    div()
                        .id(SharedString::from(format!("rm-{i}")))
                        .absolute()
                        .left(px(x(s.start) + 1.))
                        .top(px(ym))
                        .w(px(w))
                        .h(px(h))
                        .rounded(px(6.))
                        .border_2()
                        .border_color(if sel { t.accent } else { t.amber })
                        .bg(t.amber_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .overflow_hidden()
                        .cursor_pointer().hover_fx(6., t.hover_tint)
                        .text_size(px(12.))
                        .text_color(t.amber)
                        .child(icon("alert", 14., t.amber))
                        .when(w > 120., |d| d.child("待补 · 在上方选一段"))
                        .on_click(cx.listener(move |this, _, _, cx| this.ref_select(i, cx))),
                );
            }
        }
    }
    if has_voice {
        for (k, l) in r.voice.iter().enumerate() {
            let next = r.voice.get(k + 1).map(|n| n.start).unwrap_or(r.duration);
            let b = next.min(l.start + 4.).max(l.start + 0.5);
            content = content.child(
                div()
                    .absolute()
                    .left(px(x(l.start) + 1.))
                    .top(px(yv))
                    .w(px((x(b) - x(l.start) - 2.).max(8.)))
                    .h(px(30.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded(px(5.))
                    .overflow_hidden()
                    .bg(t.raised)
                    .text_size(px(12.))
                    .text_color(t.text2)
                    .child(icon("text", 11., t.text3))
                    .child(div().flex_1().min_w_0().truncate().child(l.text.clone())),
            );
        }
    }
    let ph = x(app.rf.playhead);
    content = content
        .child(div().absolute().top(px(6.)).left(px(ph - 1.)).w(px(2.)).h(px(end - 6.)).bg(t.text))
        .child(div().absolute().top(px(2.)).left(px(ph - 6.)).size(px(12.)).rounded(px(3.)).bg(t.text));

    let mut heads = div().relative().w(px(TRACK_HEAD)).flex_none().h_full().child(track_head("link", "参考片", yr, h, t)).child(track_head("film", "我的素材", ym, h, t));
    if has_voice {
        heads = heads.child(track_head("mic", "参考旁白", yv, 30., t));
    }
    let matched = r.shots.iter().filter(|s| s.fill.is_some()).count();
    let locked = r.shots.iter().filter(|s| s.fill.as_ref().is_some_and(|f| f.locked)).count();
    let missing = r.shots.len() - matched;
    let toolbar = div()
        .h(px(42.))
        .flex_none()
        .px(px(16.))
        .flex()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(t.line)
        .child(div().flex().items_center().gap(px(12.)).child(div().font_weight(FontWeight::MEDIUM).child("分镜对照")).child(hint("参考片和你的素材按时间对齐，点一镜在上方换素材", t)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(16.))
                .text_size(px(12.))
                .child(div().text_color(t.text2).child(format!("已匹配 {matched}")))
                .child(div().flex().items_center().gap(px(4.)).text_color(t.text2).child(icon("lock", 12., t.text2)).child(format!("已锁定 {locked}")))
                .child(div().text_color(if missing > 0 { t.amber } else { t.text3 }).child(format!("待补 {missing}"))),
        );
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(toolbar)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .px(px(16.))
                .flex()
                .child(heads)
                .child(div().id("ref-tl").flex_1().min_w_0().h_full().overflow_x_scroll().track_scroll(&app.rf.tl_scroll).child(content)),
        )
}

pub fn render(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::AnyElement {
    let p = app.project.clone().expect("real project");
    let Some(r) = p.reference.clone().filter(|r| !r.shots.is_empty()) else {
        return import_screen(app, &p, window, t, cx).into_any_element();
    };
    div()
        .id("reference-root")
        .key_context("Reference")
        .track_focus(&app.editor_focus)
        .size_full()
        .flex()
        .flex_col()
        .on_action(cx.listener(|this, _: &RefPlayPause, _, cx| this.ref_toggle_play(cx)))
        .on_action(cx.listener(|this, _: &RefPrevShot, _, cx| step_shot(this, -1, cx)))
        .on_action(cx.listener(|this, _: &RefNextShot, _, cx| step_shot(this, 1, cx)))
        .capture_any_mouse_down(cx.listener(|this, _, window, _| window.focus(&this.editor_focus)))
        .child({
            use crate::dock::{Panel, PageKind};
            let page = PageKind::Reference;
            let (fill, fill_note) = fill_pane(app, &p, &r, t, cx);
            let panels = vec![
                Panel::new("ref_player", "参考片", "play", ref_player(app, &r, app.panel_rect(page, "ref_player", window), t, cx)),
                Panel::new("fill", "补这一镜", "film", fill).note(fill_note),
                Panel::new("shot", "镜头与节奏", "clock", shot_props(app, &p, &r, t, cx)),
                Panel::new("compare", "分镜对照", "scissors", compare_timeline(app, &p, &r, app.panel_rect(page, "compare", window), t, cx)),
            ];
            crate::dock::render(app, page, panels, window, t, cx)
        })
        .into_any_element()
}
