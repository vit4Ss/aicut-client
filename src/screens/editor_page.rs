//! 03 初剪编辑台 (design: v3-03 and v3-03m). Material panel / player / properties on top, four-track timeline below.
//! Interactive (mock data): pick a shot, lock/unlock it, shorten line 2, switch to 音频 → AI 配乐, audition and adopt a track.

use gpui::{div, prelude::*, px, relative, Context, Div, FontWeight, ObjectFit, Rgba};

use crate::app::AicutApp;
use crate::ui::HoverFx as _;
use crate::assets::image;
use crate::screens::panels::{material_tabs, pane_header, playhead, prop_tabs, ruler, tool_icon, TRACK_HEAD};
use crate::screens::reference_page::GapChoice;
use crate::theme::{Theme, ThemeMode};
use crate::ui::{badge, button, hint, icon, BtnKind, BtnSize};

const PX: f32 = 80.;
const TOP_H: f32 = 480.;

pub struct Shot {
    pub role: &'static str,
    pub t0: f32,
    pub t1: f32,
    pub title: &'static str,
    pub src: &'static str,
    pub img: &'static str,
    pub ai: bool,
    /// Index into VOICE, if this shot carries a line of narration.
    pub voice: Option<usize>,
}

pub const SHOTS: [Shot; 6] = [
    Shot { role: "开场", t0: 0.0, t1: 2.0, title: "清晨营地与远山", src: "营地实拍 A", img: "mountain_v.jpg", ai: false, voice: Some(0) },
    Shot { role: "亮相", t0: 2.0, t1: 4.5, title: "营地桌面的咖啡套装", src: "营地实拍 A", img: "pack_v.jpg", ai: false, voice: Some(1) },
    Shot { role: "冲煮", t0: 4.5, t1: 7.0, title: "热水沿滤杯绕圈注入", src: "冲煮实拍 B", img: "pour_v.jpg", ai: false, voice: None },
    Shot { role: "卖点", t0: 7.0, t1: 11.0, title: "杯口蒸汽特写", src: "AI 补镜 · 第 1 版", img: "ai_steam_v.jpg", ai: true, voice: Some(2) },
    Shot { role: "细节", t0: 11.0, t1: 13.0, title: "咖啡豆与手磨细节", src: "冲煮实拍 B", img: "beans_v.jpg", ai: false, voice: None },
    Shot { role: "收尾", t0: 13.0, t1: 15.0, title: "滤杯纹理与便携挂扣", src: "品牌图库 C", img: "detail_v.jpg", ai: false, voice: Some(3) },
];

/// (start, end, subtitle text). Line 2 shown here is the shortened version.
pub const VOICE: [(f32, f32, &str); 4] = [
    (0.2, 1.9, "周末上山，咖啡也不将就"),
    (2.1, 4.4, "RIDGE 随行套装，磨豆冲煮一包带走。"),
    (7.2, 10.2, "三分钟，营地也有一杯现冲热咖啡"),
    (13.1, 14.8, "RIDGE，带上好咖啡出发。"),
];
const LINE2_ORIGINAL: &str = "RIDGE 随行咖啡套装，把磨豆、冲煮和收纳都装进一个包里。";

pub struct Track {
    pub name: &'static str,
    pub meta: &'static str,
    /// true = license confirmed to cover 抖音 / TikTok 商品推广.
    pub licensed: bool,
}
pub const CANDIDATES: [Track; 3] = [
    Track { name: "晨光步道", meta: "15 秒 · 92 BPM · 木吉他", licensed: true },
    Track { name: "晨雾营火", meta: "15 秒 · 96 BPM · 吉他 + 轻打击", licensed: true },
    Track { name: "山谷回声", meta: "15 秒 · 88 BPM · 尤克里里", licensed: false },
];

/// Editor UI state kept on the app.
#[derive(Clone, Copy, Debug)]
pub struct EditorState {
    pub shot: usize,
    pub locked: [bool; 6],
    pub line2_short: bool,
    /// 0 = 媒体, 1 = 音频 (AI 配乐)
    pub material: usize,
    /// 0 = 旁白, 1 = 字幕, 2 = 配乐
    pub props: usize,
    pub music_sel: usize,
    /// None = the track AI picked for the first cut (Morning Trail).
    pub music_current: Option<usize>,
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            shot: 1,
            locked: [false, true, true, false, false, false],
            line2_short: true,
            material: 0,
            props: 0,
            music_sel: 1,
            music_current: None,
        }
    }
}

fn shot_image(app: &AicutApp, i: usize) -> (&'static str, &'static str, bool) {
    let s = &SHOTS[i];
    if i == 3 && app.gap_adopted && app.gap_choice == GapChoice::Real {
        return ("cup_v.jpg", "成品咖啡 · 特写", false);
    }
    (s.img, s.title, s.ai)
}

fn theme_suffix(t: &Theme) -> &'static str {
    if t.mode == ThemeMode::Dark { "dark" } else { "light" }
}

fn current_music_name(e: &EditorState) -> &'static str {
    match e.music_current {
        None => "Morning Trail",
        Some(i) => CANDIDATES[i].name,
    }
}

// ---------------------------------------------------------------- material panel

fn sub_list(items: &[&str], t: &Theme) -> Div {
    let mut col = div().w(px(92.)).flex_none().flex().flex_col().gap(px(2.)).p(px(8.)).border_r_1().border_color(t.line);
    for (i, name) in items.iter().enumerate() {
        let mut d = div()
            .h(px(32.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .text_size(px(12.))
            .whitespace_nowrap()
            .text_color(if i == 0 { t.text } else { t.text2 })
            .child(name.to_string());
        if i == 0 {
            d = d.bg(t.raised).font_weight(FontWeight::MEDIUM);
        }
        col = col.child(d);
    }
    col
}

fn media_content(t: &Theme) -> Div {
    let clips: [(&str, &str, &str, bool); 6] = [
        ("mountain_h.jpg", "清晨营地与远山", "2.0s", true),
        ("pack_h.jpg", "营地桌面的咖啡套装", "2.5s", true),
        ("pour_h.jpg", "热水沿滤杯绕圈注入", "4.4s", true),
        ("pour2_h.jpg", "注水后的滤杯近景", "2.4s", false),
        ("cup_h.jpg", "营地桌上的成品咖啡", "5.2s", false),
        ("beans_h.jpg", "咖啡豆与手磨细节", "6.0s", true),
    ];
    let mut grid = div().flex().flex_col().gap(px(10.));
    for row in clips.chunks(2) {
        let mut r = div().flex().gap(px(10.)).items_start();
        for (img, name, dur, used) in row {
            let mut cover = div()
                .relative()
                .h(px(74.))
                .rounded(px(6.))
                .overflow_hidden()
                .child(image(img).size_full().object_fit(ObjectFit::Cover))
                .child(badge(*dur).absolute().right(px(5.)).bottom(px(5.)));
            if *used {
                cover = cover.child(badge("已用").absolute().left(px(5.)).top(px(5.)));
            }
            r = r.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(cover)
                    .child(div().text_size(px(12.)).text_color(t.text2).whitespace_nowrap().child(*name)),
            );
        }
        grid = grid.child(r);
    }
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(12.))
        .py(px(10.))
        .child(
            div()
                .h(px(32.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(8.))
                .bg(t.raised)
                .text_size(px(12.))
                .text_color(t.text3)
                .child(icon("search", 14., t.text3))
                .child("搜画面或口播，如“热水倒进滤杯”"),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(px(12.))
                .child(div().text_color(t.text2).child("24 个片段 · 已用 6 个"))
                .child(div().flex().items_center().gap(px(4.)).text_color(t.text3).child(icon("upload", 13., t.text3)).child("导入")),
        )
        .child(grid)
}

fn music_content(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let e = &app.editor;
    let mut styles = div().flex().flex_wrap().gap(px(6.));
    for (i, s) in ["轻快原声", "温暖民谣", "城市节拍", "舒缓环境"].iter().enumerate() {
        let on = i == 0;
        styles = styles.child(
            div()
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(12.))
                .bg(if on { t.accent_soft } else { t.raised })
                .text_color(if on { t.accent } else { t.text2 })
                .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                .child(s.to_string()),
        );
    }
    let mut list = div().flex().flex_col().gap(px(9.));
    for (i, c) in CANDIDATES.iter().enumerate() {
        let on = i == e.music_sel;
        let tag = if c.licensed {
            div()
                .h(px(20.))
                .px(px(7.))
                .flex()
                .items_center()
                .gap(px(3.))
                .rounded(px(5.))
                .bg(gpui::rgba(0x3dbe7a24))
                .text_color(t.green)
                .text_size(px(12.))
                .child(icon("check", 11., t.green))
                .child("可商用")
        } else {
            div().h(px(20.)).px(px(7.)).flex().items_center().rounded(px(5.)).bg(t.raised2).text_color(t.text2).text_size(px(12.)).child("授权确认中")
        };
        let wave = format!("wave_cand{}_{}.png", i + 1, theme_suffix(t));
        list = list.child(
            div()
                .id(("cand", i))
                .px(px(10.))
                .pt(px(7.))
                .pb(px(8.))
                .rounded(px(8.))
                .bg(t.raised)
                .border_1()
                .border_color(if on { t.accent } else { gpui::transparent_black().into() })
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.editor.music_sel = i;
                    this.editor.props = 2;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .size(px(28.))
                                .flex_none()
                                .rounded_full()
                                .bg(t.text)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(if on { "pause" } else { "play" }, 13., t.bg)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().font_weight(FontWeight::MEDIUM).whitespace_nowrap().child(format!("候选 {} · {}", i + 1, c.name)))
                                .child(hint(c.meta, t).whitespace_nowrap()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_end()
                                .gap(px(3.))
                                .child(tag)
                                .child(div().text_size(px(12.)).text_color(t.accent).child("授权说明")),
                        ),
                )
                .child(image(&wave).w_full().h(px(14.)).mt(px(6.)).object_fit(ObjectFit::Fill)),
        );
    }
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(9.))
        .px(px(12.))
        .py(px(10.))
        .child(styles)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(button("regen-music", "再生成 3 首", Some("sparkles"), BtnKind::Secondary, BtnSize::Sm, t))
                .child(div().text_size(px(12.)).text_color(t.text2).child("预计消耗 15 积分 · 每首 5")),
        )
        .child(
            div()
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .bg(t.raised)
                .text_size(px(12.))
                .text_color(t.text2)
                .child(icon("repeat", 13., t.text2))
                .child("都在镜头 2–4（02.0–11.0）试听，含旁白"),
        )
        .child(list)
        .child(hint("授权确认覆盖当前用途后，才会标「可商用」", t))
}

fn material_pane(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let e = &app.editor;
    // Clickable overlay on the 媒体 / 音频 tabs.
    let mut tab_hits = div().absolute().left(px(8.)).top_0().h(px(58.)).w(px(404.)).flex();
    for i in 0..6usize {
        let mut hit = div().id(("mtab", i)).flex_1().h_full();
        if i <= 1 {
            hit = hit.cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).on_click(cx.listener(move |this, _, _, cx| {
                this.editor.material = i;
                this.editor.props = if i == 1 { 2 } else { 0 };
                cx.notify();
            }));
        }
        tab_hits = tab_hits.child(hit);
    }
    let body = if e.material == 1 {
        div().flex_1().min_h_0().flex().child(sub_list(&["AI 配乐", "音乐库", "音效", "我的音频"], t)).child(music_content(app, t, cx))
    } else {
        div().flex_1().min_h_0().flex().child(sub_list(&["本项目", "云端素材", "参考片"], t)).child(media_content(t))
    };
    div()
        .relative()
        .w(px(420.))
        .flex_none()
        .flex()
        .flex_col()
        .bg(t.panel)
        .border_r_1()
        .border_color(t.line)
        .child(material_tabs(e.material, t))
        .child(body)
        .child(tab_hits)
}

// ---------------------------------------------------------------- player

fn fmt_tc(seconds: f32) -> String {
    let s = seconds as u32;
    let frames = ((seconds - s as f32) * 30.).round() as u32;
    format!("00:00:{:02}:{:02}", s, frames.min(29))
}

fn player_pane(app: &AicutApp, t: &Theme) -> Div {
    let e = &app.editor;
    let music = e.material == 1;
    let (shot_i, at) = if music { (3, 7.6) } else { (e.shot, SHOTS[e.shot].t0 + 1.2) };
    let (img, title, _) = shot_image(app, shot_i);
    let caption: Option<Vec<&str>> = match SHOTS[shot_i].voice {
        Some(1) if !e.line2_short => Some(vec!["RIDGE 随行咖啡套装", "把磨豆、冲煮和收纳都装进一个包里"]),
        Some(1) => Some(vec!["RIDGE 随行套装", "磨豆冲煮一包带走"]),
        Some(2) => Some(vec!["三分钟，营地也有", "一杯现冲热咖啡"]),
        Some(0) => Some(vec!["周末上山，咖啡也不将就"]),
        Some(3) => Some(vec!["RIDGE，带上好咖啡出发。"]),
        _ => None,
    };
    let mut vid = div().relative().w(px(200.)).h(px(356.)).rounded(px(6.)).overflow_hidden().child(image(img).size_full().object_fit(ObjectFit::Cover));
    if music {
        let c = &CANDIDATES[e.music_sel];
        vid = vid.child(
            badge(format!("候选 {} · {}", e.music_sel + 1, c.name)).absolute().left(px(8.)).top(px(8.)).gap(px(4.)).child(icon("music", 11., gpui::rgb(0xffffff))),
        );
    } else if e.locked[shot_i] {
        vid = vid.child(badge("锁定实拍").absolute().left(px(8.)).top(px(8.)).gap(px(4.)).child(icon("lock", 11., gpui::rgb(0xffffff))));
    }
    if let Some(lines) = caption {
        let mut cap = div().absolute().left_0().right_0().bottom(px(56.)).flex().flex_col().items_center().gap(px(4.));
        for l in lines {
            cap = cap.child(
                div()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(gpui::rgba(0x00000080))
                    .text_color(gpui::rgb(0xffffff))
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .child(l),
            );
        }
        vid = vid.child(cap);
    }
    let note = if music {
        format!("试听候选 {} · 镜头 2–4", e.music_sel + 1)
    } else {
        format!("镜头 {} / 6 · {}", shot_i + 1, title)
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .bg(t.bg)
        .child(pane_header("播放器", note, t))
        .child(
            div()
                .flex_1()
                .mx(px(16.))
                .mt(px(12.))
                .rounded(px(8.))
                .bg(t.stage)
                .flex()
                .items_center()
                .justify_center()
                .child(vid),
        )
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
                        .w(px(160.))
                        .flex()
                        .text_size(px(12.))
                        .child(div().text_color(t.accent).font_weight(FontWeight::MEDIUM).child(fmt_tc(at)))
                        .child(div().text_color(t.text3).child(" / 00:00:15:00")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .child(icon("skip_back", 15., t.text2))
                        .child(
                            div()
                                .size(px(32.))
                                .rounded_full()
                                .bg(t.text)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(if music { "pause" } else { "play" }, 13., t.bg)),
                        )
                        .child(icon("skip_fwd", 15., t.text2)),
                )
                .child(
                    div()
                        .w(px(160.))
                        .flex()
                        .justify_end()
                        .items_center()
                        .gap(px(12.))
                        .text_size(px(12.))
                        .text_color(t.text2)
                        .when(music, |d| d.child(div().flex().items_center().gap(px(4.)).text_color(t.accent).child(icon("repeat", 13., t.accent)).child("循环试听")))
                        .when(!music, |d| {
                            d.child(div().flex().items_center().gap(px(4.)).child("适应").child(icon("chev_down", 12., t.text2)))
                                .child(div().flex().items_center().gap(px(4.)).child("9:16").child(icon("chev_down", 12., t.text2)))
                        })
                        .child(icon("fullscreen", 15., t.text2)),
                ),
        )
}

// ---------------------------------------------------------------- properties

fn slider(fill: f32, t: &Theme) -> Div {
    div()
        .relative()
        .w(px(170.))
        .h(px(4.))
        .rounded(px(2.))
        .bg(t.raised2)
        .child(div().h_full().w(relative(fill)).rounded(px(2.)).bg(t.text2))
        .child(div().absolute().top(px(-5.)).left(px(170. * fill - 7.)).size(px(14.)).rounded_full().bg(t.text))
}

fn voice_props(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let e = &app.editor;
    let s = &SHOTS[e.shot];
    let locked = e.locked[e.shot];
    let lock_note = div()
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(7.))
        .bg(t.raised)
        .text_size(px(12.))
        .text_color(t.text2)
        .child(icon(if locked { "lock" } else { "unlock" }, 13., t.text2))
        .child(if locked { "画面已锁定，旁白可编辑" } else { "画面未锁定，重新生成未锁定的镜头时会被替换" });
    let Some(vi) = s.voice else {
        return div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(18.))
            .py(px(14.))
            .child(div().text_size(px(12.)).text_color(t.text2).child(format!("镜头 {} · {} · {}", e.shot + 1, s.title, s.src)))
            .child(lock_note)
            .child(hint("这一镜没有旁白。可以在时间线的旁白轨上点「添加一句」。", t));
    };
    let shot_len = s.t1 - s.t0;
    let (text, dur): (String, f32) = if vi == 1 && !e.line2_short {
        (LINE2_ORIGINAL.into(), 4.1)
    } else {
        (VOICE[vi].2.into(), VOICE[vi].1 - VOICE[vi].0)
    };
    let fits = dur <= shot_len - 0.1;
    let meter_color: Rgba = if fits { t.green } else { t.amber };
    let fill = (dur / shot_len).min(1.0);
    let mut col = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .px(px(18.))
        .py(px(12.))
        .child(div().text_size(px(12.)).text_color(t.text2).child(format!("第 {} 句 · 镜头 {} {}", vi + 1, e.shot + 1, s.title)))
        .child(lock_note)
        .child(
            div()
                .px(px(12.))
                .py(px(10.))
                .rounded(px(8.))
                .bg(t.raised)
                .border_1()
                .border_color(t.accent)
                .text_size(px(14.))
                .child(text),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_size(px(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_color(meter_color)
                                .child(icon(if fits { "check" } else { "alert" }, 14., meter_color))
                                .child(if fits { format!("{dur:.1} 秒，对得上画面") } else { format!("{dur:.1} 秒，超出镜头结尾 1.7 秒") }),
                        )
                        .child(div().text_color(t.text3).child(format!("镜头 {shot_len:.1} 秒"))),
                )
                .child(div().relative().h(px(6.)).rounded(px(3.)).bg(t.raised2).child(div().absolute().left(relative(0.04)).w(relative(fill * 0.92)).h_full().rounded(px(3.)).bg(meter_color))),
        );
    if vi == 1 {
        if e.line2_short {
            col = col.child(
                div()
                    .text_size(px(12.))
                    .text_color(t.text3)
                    .child(div().text_color(t.amber).child("原旁白到 6.2 秒，超出镜头结尾 1.7 秒："))
                    .child(div().line_through().child(LINE2_ORIGINAL)),
            );
        } else {
            col = col.child(hint("这句从 2.1 秒开始，到 6.2 秒结束，镜头在 4.5 秒结束。", t));
        }
    }
    let shorten = if vi == 1 && !e.line2_short {
        button("ai-short", "AI 改短", Some("sparkles"), BtnKind::Outline, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| {
            this.editor.line2_short = true;
            cx.notify();
        }))
    } else if vi == 1 {
        button("undo-short", "恢复原句", Some("undo"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| {
            this.editor.line2_short = false;
            cx.notify();
        }))
    } else {
        button("ai-short", "AI 改短", Some("sparkles"), BtnKind::Ghost, BtnSize::Sm, t)
    };
    col.child(
        div()
            .flex()
            .gap(px(8.))
            .child(button("listen", "试听", Some("headphones"), BtnKind::Secondary, BtnSize::Sm, t))
            .child(button("regen-line", "重新生成这句", Some("refresh"), BtnKind::Secondary, BtnSize::Sm, t))
            .child(shorten),
    )
    .child(div().h(px(1.)).bg(t.line).my(px(2.)))
    .child(
        div()
            .h(px(32.))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(12.))
            .child(div().text_color(t.text2).child("声音"))
            .child(
                div()
                    .w(px(170.))
                    .h(px(30.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(8.))
                    .bg(t.raised)
                    .child("中文女声 · 自然")
                    .child(icon("chev_down", 13., t.text3)),
            ),
    )
    .child(
        div()
            .h(px(32.))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(12.))
            .child(div().text_color(t.text2).child("语速"))
            .child(div().flex().items_center().gap(px(10.)).child(slider(0.5, t)).child(div().w(px(34.)).text_right().child("1.0×"))),
    )
    .child(
        div()
            .h(px(32.))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(12.))
            .child(div().text_color(t.text2).child("音量"))
            .child(div().flex().items_center().gap(px(10.)).child(slider(0.7, t)).child(div().w(px(34.)).text_right().child("0 dB"))),
    )
}

fn music_props(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let e = &app.editor;
    let i = e.music_sel;
    let c = &CANDIDATES[i];
    let adopted = e.music_current == Some(i);
    let row = |k: &str, v: &str| {
        div()
            .flex()
            .gap(px(10.))
            .text_size(px(12.))
            .child(div().w(px(52.)).flex_none().text_color(t.text3).child(k.to_string()))
            .child(div().flex_1().min_w_0().child(v.to_string()))
    };
    let license = if c.licensed {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .rounded(px(8.))
            .bg(t.raised)
            .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child("授权说明"))
            .child(row("来源", "AICut 音乐生成 · 11-26 15:32"))
            .child(row("授权给", "RIDGE 户外旗舰店（本账号）"))
            .child(row("可用于", "抖音、TikTok、视频号的商品推广和广告投放，电商详情页"))
            .child(row("不包括", "电视广告、线下大屏、单独发行音乐"))
            .child(row("期限", "永久，已发布的视频不受影响"))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(t.line)
                    .text_size(px(12.))
                    .child(div().w(px(52.)).flex_none().text_color(t.text3).child("当前用途"))
                    .child(div().flex().items_center().gap(px(4.)).text_color(t.green).child(icon("check", 13., t.green)).child("抖音、TikTok 商品推广，在授权范围内")),
            )
            .child(div().text_size(px(12.)).text_color(t.accent).child("下载授权书 PDF"))
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .rounded(px(8.))
            .bg(t.raised)
            .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child("授权说明 · 确认中"))
            .child(hint("生成服务正在登记这首曲子的授权。确认覆盖「抖音、TikTok 商品推广」之后，才会标「可商用」并允许采用。", t))
    };
    let adopt = if !c.licensed {
        button("adopt-music", "授权确认后才能采用", None, BtnKind::Secondary, BtnSize::Lg, t).w_full().opacity(0.6)
    } else if adopted {
        button("adopt-music", "已采用，配乐轨已替换", Some("check"), BtnKind::Secondary, BtnSize::Lg, t).w_full()
    } else {
        button("adopt-music", format!("采用候选 {}", i + 1), None, BtnKind::Primary, BtnSize::Lg, t).w_full().on_click(cx.listener(move |this, _, _, cx| {
            this.editor.music_current = Some(i);
            cx.notify();
        }))
    };
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .px(px(18.))
        .py(px(12.))
        .child(
            div()
                .flex()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(format!("候选 {} · {}", i + 1, c.name)))
                        .child(hint(format!("{} · 正在试听", c.meta), t)),
                )
                .child(hint(format!("当前：{}", current_music_name(e)), t)),
        )
        .child(license)
        .child(adopt)
        .child(hint("只替换配乐轨，画面、旁白和字幕不变", t).text_center())
}

fn props_pane(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let e = &app.editor;
    let mut tab_hits = div().absolute().left(px(16.)).top_0().h(px(40.)).flex().gap(px(22.));
    for (i, w) in [(0usize, 28.), (1, 28.), (2, 28.)] {
        tab_hits = tab_hits.child(div().id(("ptab", i)).w(px(w)).h_full().cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).on_click(cx.listener(move |this, _, _, cx| {
            this.editor.props = i;
            this.editor.material = if i == 2 { 1 } else { 0 };
            cx.notify();
        })));
    }
    let content = match e.props {
        2 => music_props(app, t, cx),
        1 => div().px(px(18.)).py(px(14.)).child(hint("字幕样式、位置和逐句校对在下一个版本实现。", t)),
        _ => voice_props(app, t, cx),
    };
    div()
        .relative()
        .w(px(400.))
        .flex_none()
        .flex()
        .flex_col()
        .bg(t.panel)
        .border_l_1()
        .border_color(t.line)
        .child(prop_tabs(&["旁白", "字幕", "配乐"], e.props, t))
        .child(content)
        .child(tab_hits)
}

// ---------------------------------------------------------------- timeline

fn timeline(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let e = &app.editor;
    let music = e.material == 1;
    let x = |s: f32| TRACK_HEAD + s * PX;
    let (ys, yv, yo, ym) = (34., 72., 152., 202.);
    let (hs, hv, ho, hm) = (30., 72., 42., 42.);
    let end = ym + hm;
    let sfx = theme_suffix(t);

    let mut area = div().relative().flex_1().min_w_0().h_full();
    for d in ruler(15. * PX, 16., 1, false, t) {
        area = area.child(d);
    }
    // track headers
    let head = |top: f32, h: f32, lead: Div| {
        div()
            .absolute()
            .left_0()
            .top(px(top))
            .w(px(TRACK_HEAD - 8.))
            .h(px(h))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(lead)
            .child(div().flex_1())
            .child(icon("lock", 13., t.text3))
            .child(icon("volume", 13., t.text3))
    };
    area = area
        .child(head(ys, hs, div().child(icon("text", 15., t.text3))))
        .child(head(
            yv,
            hv,
            div()
                .relative()
                .w(px(42.))
                .h(px(hv))
                .rounded(px(6.))
                .overflow_hidden()
                .child(image("pack_v.jpg").size_full().object_fit(ObjectFit::Cover))
                .child(div().absolute().left(px(3.)).right(px(3.)).bottom(px(4.)).flex().justify_center().child(badge("封面"))),
        ))
        .child(head(yo, ho, div().child(icon("mic", 15., t.text3))))
        .child(head(ym, hm, div().child(icon("music", 15., t.text3))));
    if music {
        area = area.child(
            div().absolute().left(px(x(2.0))).top(px(ys - 4.)).w(px(9.0 * PX)).h(px(end - ys + 8.)).rounded(px(6.)).bg(t.accent_soft),
        );
    }
    // subtitles
    for (i, (a, b, text)) in VOICE.iter().enumerate() {
        let (b, text) = if i == 1 && !e.line2_short { (6.2, "RIDGE 随行咖啡套装，把磨豆…") } else { (*b, *text) };
        area = area.child(
            div()
                .absolute()
                .left(px(x(*a) + 1.))
                .top(px(ys))
                .w(px((b - a) * PX - 2.))
                .h(px(hs))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded(px(5.))
                .overflow_hidden()
                .whitespace_nowrap()
                .bg(t.raised)
                .text_size(px(12.))
                .text_color(t.text2)
                .child(icon("text", 11., t.text3))
                .child(div().flex_1().min_w_0().truncate().child(text)),
        );
    }
    // main video track
    for (i, s) in SHOTS.iter().enumerate() {
        let (img, title, ai) = shot_image(app, i);
        let w = (s.t1 - s.t0) * PX - 2.;
        let n = (w / 40.) as usize + 1;
        let sel = i == e.shot && !music;
        let mut clip = div()
            .id(("clip", i))
            .absolute()
            .left(px(x(s.t0) + 1.))
            .top(px(yv))
            .w(px(w))
            .h(px(hv))
            .flex()
            .rounded(px(6.))
            .overflow_hidden()
            .cursor_pointer().hover_fx(6., t.hover_tint)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.editor.shot = i;
                this.editor.material = 0;
                this.editor.props = 0;
                cx.notify();
            }));
        for _ in 0..n {
            clip = clip.child(image(img).w(px(40.)).h(px(hv)).flex_none().object_fit(ObjectFit::Cover));
        }
        let mut tag = badge(if w > 190. { title.to_string() } else { s.role.to_string() }).absolute().left(px(5.)).top(px(5.)).gap(px(3.));
        if e.locked[i] {
            tag = tag.child(icon("lock", 10., gpui::rgb(0xffffff)));
        }
        if ai {
            tag = tag.child("AI 补镜");
        }
        clip = clip.child(tag);
        if sel {
            clip = clip.child(div().absolute().inset_0().rounded(px(6.)).border_2().border_color(t.accent));
        }
        area = area.child(clip);
    }
    area = area.child(div().absolute().left(px(x(15.) + 2.)).top(px(yv)).w(px(1.)).h(px(hv)).bg(t.raised2));
    // voice track (+ ghost of the original line 2)
    if !music && e.line2_short {
        area = area
            .child(div().absolute().left(px(x(2.1))).top(px(yo)).w(px(4.1 * PX)).h(px(ho)).rounded(px(5.)).border_1().border_dashed().border_color(t.amber))
            .child(div().absolute().left(px(x(4.4) + 8.)).top(px(yo + 12.)).text_size(px(12.)).text_color(t.amber).child("原旁白到 6.2 秒"));
    }
    for (i, (a, b, _)) in VOICE.iter().enumerate() {
        let b = if i == 1 && !e.line2_short { 6.2 } else { *b };
        let over = i == 1 && !e.line2_short;
        let sel = !music && SHOTS[e.shot].voice == Some(i);
        let w = (b - a) * PX - 2.;
        area = area.child(
            div()
                .absolute()
                .left(px(x(*a) + 1.))
                .top(px(yo))
                .w(px(w))
                .h(px(ho))
                .px(px(7.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .bg(if over { t.amber_soft } else { t.raised })
                .when(sel, |d| d.border_2().border_color(t.accent))
                .when(over, |d| d.border_1().border_color(t.amber))
                .child(image(&format!("wave_v{}_{sfx}.png", i + 1)).w(px(w - 16.)).h(px(18.)).object_fit(ObjectFit::Fill)),
        );
    }
    // music track
    let label = if music {
        let c = &CANDIDATES[e.music_sel];
        format!("试听中：候选 {} · {}　采用后只替换这条配乐轨，当前为 {}", e.music_sel + 1, c.name, current_music_name(e))
    } else {
        format!("{} · 原声吉他 · 旁白处自动压低", current_music_name(e))
    };
    area = area.child(
        div()
            .absolute()
            .left(px(x(0.) + 1.))
            .top(px(ym))
            .w(px(15. * PX - 2.))
            .h(px(hm))
            .px(px(7.))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(2.))
            .rounded(px(5.))
            .bg(t.raised)
            .when(music, |d| d.border_2().border_color(t.accent))
            .child(div().text_size(px(12.)).text_color(t.text3).whitespace_nowrap().child(label))
            .child(image(&format!("wave_music_{sfx}.png")).w(px(15. * PX - 16.)).h(px(16.)).object_fit(ObjectFit::Fill)),
    );
    let ph = if music { 7.6 } else { SHOTS[e.shot].t0 + 1.2 };
    for d in playhead(x(ph), end, t) {
        area = area.child(d);
    }

    let lock_on = e.locked[e.shot];
    let toolbar = div()
        .h(px(42.))
        .flex_none()
        .px(px(16.))
        .flex()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(t.line)
        .child(
            div()
                .flex()
                .items_center()
                .child(tool_icon("cursor", true, t))
                .child(tool_icon("undo", false, t))
                .child(tool_icon("redo", false, t))
                .child(div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(t.line))
                .child(tool_icon("scissors", false, t))
                .child(tool_icon("trash", false, t))
                .child(tool_icon("swap", false, t))
                .child(
                    div()
                        .id("toggle-lock")
                        .cursor_pointer().hover_fx(6., t.hover_tint)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let i = this.editor.shot;
                            this.editor.locked[i] = !this.editor.locked[i];
                            cx.notify();
                        }))
                        .child(tool_icon(if lock_on { "lock" } else { "unlock" }, lock_on, t)),
                )
                .child(div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(t.line))
                .child(button("regen-unlocked", "重新生成未锁定的镜头", Some("refresh"), BtnKind::Ghost, BtnSize::Sm, t)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(tool_icon("magnet", true, t))
                .child(tool_icon("link", false, t))
                .child(div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(t.line))
                .child(tool_icon("zoom_out", false, t))
                .child(div().w(px(110.)).h(px(4.)).rounded(px(2.)).bg(t.raised2).child(div().w(px(50.)).h_full().rounded(px(2.)).bg(t.text2)))
                .child(tool_icon("zoom_in", false, t)),
        );
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .bg(t.panel)
        .border_t_1()
        .border_color(t.line)
        .child(toolbar)
        .child(div().flex_1().min_h_0().px(px(16.)).flex().child(area))
}

pub fn render(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(div().h(px(TOP_H)).flex_none().flex().child(material_pane(app, t, cx)).child(player_pane(app, t)).child(props_pane(app, t, cx)))
        .child(timeline(app, t, cx))
}
