//! 01 素材与宣传任务 (design: v3-01). Material panel / 原片回看 / 宣传任务 on top, 原片时间线 below.
//! Mock data; picking a search result updates the player and the timeline.

use gpui::{div, prelude::*, px, Context, Div, FontWeight, ObjectFit};

use crate::app::{AicutApp, Page, Step};
use crate::ui::HoverFx as _;
use crate::assets::image;
use crate::screens::panels::{material_tabs, pane_header, playhead, prop_tabs, ruler, tool_icon, track_head, TRACK_HEAD};
use crate::theme::{Theme, ThemeMode};
use crate::ui::{badge, button, hint, icon, label, BtnKind, BtnSize};

struct SourceFile {
    name: &'static str,
    length: f32,
    duration_label: &'static str,
    frames: &'static [&'static str],
    segments: &'static [(f32, f32, &'static str)],
}

const FILE_B: SourceFile = SourceFile {
    name: "冲煮实拍 B.mp4",
    length: 96.,
    duration_label: "01:36",
    frames: &[
        "beans_v.jpg", "beans_v.jpg", "pour_v.jpg", "pour_v.jpg", "pour_v.jpg", "cup_v.jpg", "detail_v.jpg", "detail_v.jpg", "pack_v.jpg",
        "beans_v.jpg", "beans_v.jpg", "pour_v.jpg", "pour_v.jpg", "cup_v.jpg", "cup_v.jpg", "pack_v.jpg", "pack_v.jpg", "detail_v.jpg",
    ],
    segments: &[
        (3.0, 9.0, "咖啡豆与手磨"),
        (12.2, 16.6, "热水绕圈注入"),
        (16.6, 19.0, "滤杯近景"),
        (24.0, 31.0, "摆放器具"),
        (38.0, 46.0, "口播：选豆"),
        (55.0, 62.0, "倒入杯中"),
        (70.0, 80.0, "口播：收纳"),
    ],
};

const FILE_A: SourceFile = SourceFile {
    name: "营地实拍 A.mp4",
    length: 134.,
    duration_label: "02:14",
    frames: &[
        "mountain_v.jpg", "mountain_v.jpg", "pack_v.jpg", "pack_v.jpg", "mountain_v.jpg", "detail_v.jpg", "cup_v.jpg", "cup_v.jpg",
        "cup_v.jpg", "mountain_v.jpg", "mountain_v.jpg", "pack_v.jpg", "pack_v.jpg", "detail_v.jpg", "detail_v.jpg", "mountain_v.jpg",
        "mountain_v.jpg", "pack_v.jpg",
    ],
    segments: &[
        (0.0, 2.0, "远山"),
        (4.0, 6.5, "桌面套装"),
        (10.0, 16.0, "搭营地"),
        (18.0, 23.2, "成品咖啡"),
        (40.0, 52.0, "口播：出发"),
        (80.0, 95.0, "收拾装备"),
    ],
};

pub struct Clip {
    image: &'static str,
    title: &'static str,
    meta: &'static str,
    score: &'static str,
    dur: &'static str,
    file: &'static SourceFile,
    start: f32,
    end: f32,
    picture: &'static str,
    speech: &'static str,
}

pub const RESULTS: [Clip; 3] = [
    Clip {
        image: "pour_h.jpg",
        title: "热水沿滤杯绕圈注入",
        meta: "B · 00:12.2–16.6",
        score: "96%",
        dur: "4.4s",
        file: &FILE_B,
        start: 12.2,
        end: 16.6,
        picture: "手冲壶从左上方注水，水流沿滤杯绕圈，杯口冒热气。中近景，固定机位。",
        speech: "“水温九十二度左右，沿着滤杯慢慢绕圈。”",
    },
    Clip {
        image: "pour2_h.jpg",
        title: "注水后的滤杯近景",
        meta: "B · 00:16.6–19.0",
        score: "81%",
        dur: "2.4s",
        file: &FILE_B,
        start: 16.6,
        end: 19.0,
        picture: "注水结束，咖啡粉在滤杯里慢慢下沉，近景，热气明显。",
        speech: "这一段没有口播",
    },
    Clip {
        image: "cup_h.jpg",
        title: "营地桌上的成品咖啡",
        meta: "A · 00:18.0–23.2",
        score: "54%",
        dur: "5.2s",
        file: &FILE_A,
        start: 18.0,
        end: 23.2,
        picture: "营地木桌上的一杯成品咖啡，中景，热气较淡。",
        speech: "这一段没有口播",
    },
];

const OTHERS: [(&str, &str, &str); 3] =
    [("mountain_h.jpg", "清晨营地与远山", "2.0s"), ("pack_h.jpg", "营地桌面的咖啡套装", "2.5s"), ("beans_h.jpg", "咖啡豆与手磨细节", "6.0s")];

const TOP_H: f32 = 560.;
const TL_WIDTH: f32 = 1408. - TRACK_HEAD;

fn file_list(app: &AicutApp, t: &Theme) -> Div {
    let current = RESULTS[app.asset_sel].file.name;
    let files: [(&str, &str, &str, Option<u8>); 5] = [
        ("mountain_sq.jpg", "营地实拍 A", "9 段", None),
        ("pour_sq.jpg", "冲煮实拍 B", "7 段", None),
        ("detail_sq.jpg", "品牌图库 C", "8 段", None),
        ("pack_zoom_sq.jpg", "开箱补拍 D", "分析中", Some(68)),
        ("mountain_alt_sq.jpg", "户外口播 E", "上传中", Some(42)),
    ];
    let mut col = div()
        .w(px(150.))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(2.))
        .p(px(8.))
        .border_r_1()
        .border_color(t.line)
        .child(
            div()
                .h(px(32.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(12.))
                .child("全部素材")
                .child(div().text_color(t.text3).font_weight(FontWeight::NORMAL).child("24 段")),
        );
    for (img, name, status, progress) in files {
        let on = current.starts_with(name);
        let status_line = match progress {
            None => div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(div().size(px(6.)).rounded_full().bg(t.green))
                .child(status),
            Some(p) => div().child(format!("{status} {p}%")),
        };
        let mut info = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().text_size(px(12.)).whitespace_nowrap().child(name))
            .child(status_line.text_size(px(12.)).text_color(t.text3));
        if let Some(p) = progress {
            info = info.child(
                div()
                    .mt(px(3.))
                    .h(px(2.))
                    .rounded(px(1.))
                    .bg(t.raised2)
                    .child(div().h_full().w(gpui::relative(p as f32 / 100.)).rounded(px(1.)).bg(t.text2)),
            );
        }
        let mut row = div()
            .min_h(px(44.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .text_color(if on { t.text } else { t.text2 })
            .child(image(img).size(px(28.)).rounded(px(5.)).object_fit(ObjectFit::Cover))
            .child(info);
        if on {
            row = row.bg(t.raised);
        }
        col = col.child(row);
    }
    col.child(div().flex_1())
        .child(button("import", "导入素材", Some("plus"), BtnKind::Secondary, BtnSize::Sm, t).w_full())
        .child(button("cloud-assets", "云端素材", Some("cloud"), BtnKind::Ghost, BtnSize::Sm, t).w_full())
}

fn result_card(i: usize, sel: bool, t: &Theme, cx: &mut Context<AicutApp>) -> impl IntoElement {
    let c = &RESULTS[i];
    div()
        .id(("result", i))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(5.))
        .cursor_pointer().hover_fx(6., t.hover_tint)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.asset_sel = i;
            cx.notify();
        }))
        .child(
            div()
                .relative()
                .h(px(92.))
                .rounded(px(6.))
                .overflow_hidden()
                .border_2()
                .border_color(if sel { t.accent } else { gpui::transparent_black().into() })
                .child(image(c.image).size_full().object_fit(ObjectFit::Cover))
                .child(badge(format!("匹配 {}", c.score)).absolute().left(px(5.)).top(px(5.)))
                .child(badge(c.dur).absolute().right(px(5.)).bottom(px(5.))),
        )
        .child(div().text_size(px(12.)).whitespace_nowrap().text_color(if sel { t.text } else { t.text2 }).child(c.title))
        .child(hint(c.meta, t).whitespace_nowrap())
}

fn material_pane(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut results = div().flex().gap(px(10.)).items_start();
    for i in 0..RESULTS.len() {
        results = results.child(result_card(i, i == app.asset_sel, t, cx));
    }
    let mut others = div().flex().gap(px(10.)).items_start();
    for (img, name, dur) in OTHERS {
        others = others.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .relative()
                        .h(px(88.))
                        .rounded(px(6.))
                        .overflow_hidden()
                        .child(image(img).size_full().object_fit(ObjectFit::Cover))
                        .child(badge(dur).absolute().right(px(5.)).bottom(px(5.))),
                )
                .child(div().text_size(px(12.)).text_color(t.text2).whitespace_nowrap().child(name)),
        );
    }
    let search = div()
        .h(px(34.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(8.))
        .bg(t.raised)
        .border_1()
        .border_color(t.accent)
        .child(icon("search", 15., t.text2))
        .child(div().flex_1().child("热水倒进滤杯的特写"))
        .child(icon("x", 14., t.text3));
    div()
        .w(px(600.))
        .flex_none()
        .flex()
        .flex_col()
        .bg(t.panel)
        .border_r_1()
        .border_color(t.line)
        .child(material_tabs(0, t))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(file_list(app, t))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .px(px(14.))
                        .py(px(10.))
                        .child(search)
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_size(px(12.))
                                .child(div().text_color(t.text2).child("找到 3 个相关片段 · 按画面和口播匹配"))
                                .child(div().flex().items_center().gap(px(4.)).text_color(t.text3).child("全部").child(icon("chev_down", 12., t.text3))),
                        )
                        .child(results)
                        .child(hint("其他片段", t).mt(px(4.)))
                        .child(others),
                ),
        )
}

fn fmt_tc(seconds: f32) -> String {
    let frames = ((seconds.fract()) * 30.).round() as u32;
    let s = seconds as u32;
    format!("00:{:02}:{:02}:{:02}", s / 60, s % 60, frames.min(29))
}

fn player_pane(app: &AicutApp, t: &Theme) -> Div {
    let c = &RESULTS[app.asset_sel];
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .bg(t.bg)
        .child(pane_header("原片回看", format!("{} · {}", c.file.name, c.file.duration_label), t))
        .child(
            div()
                .flex_1()
                .mx(px(14.))
                .mt(px(12.))
                .rounded(px(8.))
                .bg(t.stage)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .w(px(400.))
                        .h(px(225.))
                        .rounded(px(8.))
                        .overflow_hidden()
                        .child(image(c.image).size_full().object_fit(ObjectFit::Cover))
                        .child(badge(format!("片段 00:{:04.1} – 00:{:04.1}", c.start, c.end)).absolute().left(px(8.)).top(px(8.))),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .px(px(16.))
                .pt(px(10.))
                .child(div().text_size(px(12.)).text_color(t.text2).child(c.picture))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(t.text3)
                        .child(icon("mic", 13., t.text3))
                        .child(c.speech),
                ),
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
                        .w(px(130.))
                        .flex()
                        .text_size(px(12.))
                        .child(div().text_color(t.accent).font_weight(FontWeight::MEDIUM).child(fmt_tc(c.start + 1.4)))
                        .child(div().text_color(t.text3).child(format!(" / 00:{}", c.file.duration_label))),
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
                                .child(icon("play", 13., t.bg)),
                        )
                        .child(icon("skip_fwd", 15., t.text2)),
                )
                .child(
                    div()
                        .w(px(130.))
                        .flex()
                        .justify_end()
                        .items_center()
                        .gap(px(12.))
                        .text_size(px(12.))
                        .text_color(t.text2)
                        .child("只播片段")
                        .child(icon("fullscreen", 15., t.text2)),
                ),
        )
}

fn select_box(v: &str, t: &Theme) -> Div {
    div()
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_between()
        .rounded(px(8.))
        .bg(t.raised)
        .text_size(px(12.))
        .child(v.to_string())
        .child(icon("chev_down", 13., t.text3))
}

fn chip(text: &str, t: &Theme) -> Div {
    div().h(px(28.)).px(px(10.)).flex().items_center().rounded(px(6.)).bg(t.raised).text_size(px(12.)).child(text.to_string())
}

fn brief_pane(t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let field = |name: &str, body: Div| div().flex().flex_col().gap(px(7.)).child(label(name.to_string(), t)).child(body);
    div()
        .w(px(380.))
        .flex_none()
        .flex()
        .flex_col()
        .bg(t.panel)
        .border_l_1()
        .border_color(t.line)
        .child(prop_tabs(&["宣传任务", "声音与字幕"], 0, t))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(14.))
                .px(px(18.))
                .pt(px(14.))
                .pb(px(16.))
                .child(field("卖什么", select_box("RIDGE 随行咖啡套装", t)))
                .child(field(
                    "想突出什么",
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(chip("一包带走", t))
                        .child(chip("三分钟现冲", t))
                        .child(chip("户外也能喝好咖啡", t))
                        .child(
                            div()
                                .h(px(28.))
                                .px(px(4.))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(12.))
                                .text_color(t.text3)
                                .child(icon("plus", 13., t.text3))
                                .child("添加"),
                        ),
                ))
                .child(field(
                    "拍给谁看",
                    div()
                        .min_h(px(56.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(t.raised)
                        .text_size(px(12.))
                        .child("周末露营、徒步的城市上班族，25–35 岁，在意装备颜值和便携"),
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(div().flex_1().child(field("发布到", select_box("抖音、TikTok", t))))
                        .child(div().w(px(84.)).child(field("时长", select_box("15 秒", t))))
                        .child(div().w(px(84.)).child(field("画幅", select_box("9:16", t)))),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            button("gen-cut", "生成初剪", Some("sparkles"), BtnKind::Primary, BtnSize::Lg, t)
                                .w_full()
                                .on_click(cx.listener(|this, _, _, cx| this.go(Page::Workflow(Step::Editor), cx))),
                        )
                        .child(
                            button("remix", "用参考片复刻", Some("film"), BtnKind::Secondary, BtnSize::Md, t)
                                .w_full()
                                .h(px(38.))
                                .on_click(cx.listener(|this, _, _, cx| this.go(Page::Workflow(Step::Reference), cx))),
                        )
                        .child(hint("从 24 个片段挑镜头、写旁白、配音乐，约 40 秒", t).text_center()),
                ),
        )
}

fn timeline(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let c = &RESULTS[app.asset_sel];
    let f = c.file;
    let k = TL_WIDTH / f.length;
    let x = |s: f32| TRACK_HEAD + s * k;
    let (ys, yf, ya) = (34., 74., 146.);
    let pinned = app.pinned[app.asset_sel];

    let mut area = div().relative().flex_1().min_w_0().h_full();
    for d in ruler(TL_WIDTH, f.length, 10, true, t) {
        area = area.child(d);
    }
    area = area
        .child(track_head("scissors", "片段", ys, 30., t))
        .child(track_head("film", "画面", yf, 64., t))
        .child(track_head("mic", "口播", ya, 36., t));
    for (a, b, name) in f.segments {
        let w = (b - a) * k - 2.;
        let sel = (*a - c.start).abs() < 0.05;
        let text = if w > 60. { *name } else if sel { "选中" } else { "" };
        area = area.child(
            div()
                .absolute()
                .left(px(x(*a) + 1.))
                .top(px(ys))
                .w(px(w))
                .h(px(30.))
                .px(px(7.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(12.))
                .bg(if sel { t.accent } else { t.raised })
                .text_color(if sel { gpui::rgb(0xffffff) } else { t.text2 })
                .child(text),
        );
    }
    let mut strip = div().absolute().left(px(TRACK_HEAD)).top(px(yf)).w(px(TL_WIDTH)).h(px(64.)).flex().rounded(px(6.)).overflow_hidden();
    for fr in f.frames {
        strip = strip.child(image(fr).flex_1().h(px(64.)).object_fit(ObjectFit::Cover).opacity(0.85));
    }
    let wave = if t.mode == ThemeMode::Dark { "wave_src_dark.png" } else { "wave_src_light.png" };
    area = area
        .child(strip)
        .child(
            div()
                .absolute()
                .left(px(x(c.start)))
                .top(px(yf))
                .w(px((c.end - c.start) * k))
                .h(px(64.))
                .rounded(px(4.))
                .border_2()
                .border_color(t.accent),
        )
        .child(
            div()
                .absolute()
                .left(px(TRACK_HEAD))
                .top(px(ya))
                .w(px(TL_WIDTH))
                .h(px(36.))
                .px(px(7.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .bg(t.raised)
                .child(image(wave).w(px(TL_WIDTH - 14.)).h(px(18.)).object_fit(ObjectFit::Fill)),
        );
    for d in playhead(x(c.start + 1.4), ya + 36., t) {
        area = area.child(d);
    }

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
                .gap(px(12.))
                .child(div().font_weight(FontWeight::MEDIUM).child("原片时间线"))
                .child(hint(format!("{} · AI 拆出 {} 个片段", f.name, f.segments.len()), t)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(button("play-seg", "播放这一段", Some("play"), BtnKind::Secondary, BtnSize::Sm, t))
                .child(
                    button(
                        "pin-seg",
                        if pinned { "已设为必用镜头" } else { "设为必用镜头" },
                        Some(if pinned { "check" } else { "pin" }),
                        if pinned { BtnKind::Outline } else { BtnKind::Secondary },
                        BtnSize::Sm,
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let i = this.asset_sel;
                        this.pinned[i] = !this.pinned[i];
                        cx.notify();
                    })),
                )
                .child(button("add-cand", "加入候选", Some("plus"), BtnKind::Ghost, BtnSize::Sm, t))
                .child(div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(t.line))
                .child(tool_icon("zoom_out", false, t))
                .child(div().w(px(100.)).h(px(4.)).rounded(px(2.)).bg(t.raised2).child(div().w(px(30.)).h_full().rounded(px(2.)).bg(t.text2)))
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
        .child(
            div()
                .h(px(TOP_H))
                .flex_none()
                .flex()
                .child(material_pane(app, t, cx))
                .child(player_pane(app, t))
                .child(brief_pane(t, cx)),
        )
        .child(timeline(app, t, cx))
}
