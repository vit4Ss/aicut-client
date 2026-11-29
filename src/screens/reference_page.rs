//! 02 参考片复刻 (design: v3-02). Reference player / 补这一镜 / 镜头属性 on top, 分镜对照 timeline below.
//! Picking 现有实拍 or AI 补镜 and adopting it fills the gap on the 我的素材 track.

use gpui::{div, prelude::*, px, Context, Div, FontWeight, ObjectFit};

use crate::app::{AicutApp, Page, Step};
use crate::ui::HoverFx as _;
use crate::assets::image;
use crate::screens::panels::{pane_header, playhead, prop_tabs, ruler, tool_icon, track_head, TRACK_HEAD};
use crate::theme::Theme;
use crate::ui::{badge, button, hint, icon, label, BtnKind, BtnSize};

const PX: f32 = 80.;
const TOP_H: f32 = 520.;

/// Which candidate fills the missing 卖点 shot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapChoice {
    Real,
    Ai,
}

const REF_SHOTS: [(f32, f32, &str, &str); 6] = [
    (0.0, 2.0, "开场", "ref_mountain_v.jpg"),
    (2.0, 4.5, "亮相", "ref_pack_v.jpg"),
    (4.5, 7.0, "冲煮", "ref_pour_v.jpg"),
    (7.0, 11.0, "卖点 · 蒸汽特写", "ref_steam_v.jpg"),
    (11.0, 13.0, "细节", "ref_beans_v.jpg"),
    (13.0, 15.0, "收尾", "ref_detail_v.jpg"),
];
/// (start, end, title, image, locked). `None` image = the missing shot.
const MINE: [(f32, f32, &str, Option<&str>, bool); 6] = [
    (0.0, 2.0, "清晨营地", Some("mountain_v.jpg"), false),
    (2.0, 4.5, "营地桌面的咖啡套装", Some("pack_v.jpg"), true),
    (4.5, 7.0, "热水沿滤杯绕圈注入", Some("pour_v.jpg"), true),
    (7.0, 11.0, "", None, false),
    (11.0, 13.0, "咖啡豆与手磨", Some("beans_v.jpg"), false),
    (13.0, 15.0, "滤杯纹理", Some("detail_v.jpg"), false),
];
const REF_VOICE: [(f32, f32, &str); 4] =
    [(0.3, 1.9, "周末，带杯好咖啡"), (2.2, 4.4, "这个包，装下整套手冲"), (7.3, 10.5, "三分钟，山里也有热咖啡"), (13.1, 14.8, "山野手冲，随身出发")];

fn ref_player(t: &Theme) -> Div {
    div()
        .w(px(340.))
        .flex_none()
        .flex()
        .flex_col()
        .bg(t.bg)
        .border_r_1()
        .border_color(t.line)
        .child(
            div()
                .h(px(40.))
                .flex_none()
                .px(px(14.))
                .flex()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(t.line)
                .text_size(px(12.))
                .text_color(t.text2)
                .child("参考视频 · 山野手冲日记")
                .child(div().flex().items_center().gap(px(4.)).child(icon("swap", 13., t.text2)).child("更换")),
        )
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
                        .w(px(216.))
                        .h(px(384.))
                        .rounded(px(8.))
                        .overflow_hidden()
                        .child(image("ref_steam_v.jpg").size_full().object_fit(ObjectFit::Cover))
                        .child(badge("抖音 · 124.6 万赞").absolute().left(px(8.)).top(px(8.)))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom(px(42.))
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(5.))
                                        .bg(gpui::rgba(0x00000080))
                                        .text_color(gpui::rgb(0xffffff))
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::BOLD)
                                        .child("三分钟，山里也有热咖啡"),
                                ),
                        ),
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
                        .flex()
                        .text_size(px(12.))
                        .child(div().text_color(t.accent).font_weight(FontWeight::MEDIUM).child("00:00:08:12"))
                        .child(div().text_color(t.text3).child(" / 00:15")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.))
                        .child(icon("skip_back", 15., t.text2))
                        .child(div().size(px(32.)).rounded_full().bg(t.text).flex().items_center().justify_center().child(icon("play", 13., t.bg)))
                        .child(icon("skip_fwd", 15., t.text2)),
                )
                .child(div().text_size(px(12.)).text_color(t.text2).child("0.5×")),
        )
}

fn candidate(
    id: &'static str,
    img: &'static str,
    ai: bool,
    title: &'static str,
    lines: [&'static str; 2],
    selected: bool,
    adopted: bool,
    t: &Theme,
) -> gpui::Stateful<Div> {
    let mut cover = div()
        .relative()
        .w(px(176.))
        .h(px(313.))
        .rounded(px(8.))
        .overflow_hidden()
        .border_2()
        .border_color(if selected { t.accent } else { gpui::transparent_black().into() })
        .child(image(img).size_full().object_fit(ObjectFit::Cover));
    if ai {
        cover = cover.child(
            div()
                .absolute()
                .left(px(8.))
                .top(px(8.))
                .h(px(18.))
                .px(px(5.))
                .rounded(px(4.))
                .bg(gpui::rgb(0xf2f2f2))
                .text_color(gpui::rgb(0x111111))
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .flex()
                .items_center()
                .child("AI"),
        );
    }
    if selected && !adopted {
        cover = cover.child(
            div()
                .absolute()
                .left(px(66.))
                .top(px(134.))
                .size(px(40.))
                .rounded_full()
                .bg(gpui::rgba(0x0000008c))
                .flex()
                .items_center()
                .justify_center()
                .child(icon("play", 16., gpui::rgb(0xffffff))),
        );
    }
    let status = if adopted {
        div().flex().items_center().gap(px(4.)).text_size(px(12.)).text_color(t.green).child(icon("check_circle", 13., t.green)).child("已采用")
    } else if selected {
        div().text_size(px(12.)).text_color(t.accent).child("正在预览 · 还没采用")
    } else {
        hint(lines[1], t)
    };
    div()
        .id(id)
        .w(px(250.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .cursor_pointer().hover_fx(6., t.hover_tint)
        .child(cover)
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(hint(lines[0], t).text_center())
                .child(status),
        )
}

fn gap_pane(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let sel = app.gap_choice;
    let adopted = app.gap_adopted;
    let real = candidate(
        "cand-real",
        "cup_v.jpg",
        false,
        "用现有实拍替代",
        ["营地桌上的成品咖啡 · 相似度 64%", "裁成特写，0.8× 慢放"],
        sel == GapChoice::Real,
        adopted && sel == GapChoice::Real,
        t,
    )
    .on_click(cx.listener(|this, _, _, cx| {
        this.gap_choice = GapChoice::Real;
        this.gap_adopted = false;
        cx.notify();
    }));
    let ai = candidate(
        "cand-ai",
        "ai_steam_v.jpg",
        true,
        "AI 补一镜",
        ["照参考构图，用你的杯子和光线生成 4 秒", "已生成 · 消耗 20 积分"],
        sel == GapChoice::Ai,
        adopted && sel == GapChoice::Ai,
        t,
    )
    .on_click(cx.listener(|this, _, _, cx| {
        this.gap_choice = GapChoice::Ai;
        this.gap_adopted = false;
        cx.notify();
    }));
    let adopt_label = if adopted { "已采用，可以换另一个" } else if sel == GapChoice::Ai { "采用这一镜" } else { "用这段" };
    let actions = div()
        .flex()
        .gap(px(8.))
        .child(button("regen", "再生成", Some("refresh"), BtnKind::Secondary, BtnSize::Sm, t).when(sel != GapChoice::Ai, |b| b.opacity(0.4)))
        .child(
            button("adopt", adopt_label, Some("check"), if adopted { BtnKind::Secondary } else { BtnKind::Outline }, BtnSize::Sm, t)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.gap_adopted = true;
                    cx.notify();
                })),
        );
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .bg(t.bg)
        .child(pane_header(
            "补这一镜 · 镜头 4 卖点 · 07.0–11.0",
            if adopted { "已补上，可以生成初剪" } else { "你的素材里没有蒸汽特写" },
            t,
        ))
        .child(div().flex_1().flex().items_center().justify_center().gap(px(40.)).child(real).child(ai))
        .child(div().pb(px(18.)).flex().justify_center().child(actions))
}

fn shot_props(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let missing = if app.gap_adopted { 0 } else { 1 };
    let kv = |k: &str, v: String, color: Option<gpui::Rgba>| {
        div()
            .flex()
            .justify_between()
            .text_size(px(12.))
            .child(div().text_color(t.text2).child(k.to_string()))
            .child(div().when_some(color, |d, c| d.text_color(c)).child(v))
    };
    let mine_line = if app.gap_adopted {
        match app.gap_choice {
            GapChoice::Ai => ("已用 AI 补镜", "杯口蒸汽特写 · 4.0 秒，导出时标注「AI 生成」"),
            GapChoice::Real => ("已用现有实拍", "营地桌上的成品咖啡，裁成特写并慢放"),
        }
    } else {
        ("缺少", "只有成品咖啡中景，没有蒸汽特写")
    };
    div()
        .w(px(360.))
        .flex_none()
        .flex()
        .flex_col()
        .bg(t.panel)
        .border_l_1()
        .border_color(t.line)
        .child(prop_tabs(&["镜头", "节奏"], 0, t))
        .child(
            div()
                .flex_1()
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
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("镜头 4 · 卖点"))
                        .child(hint("07.0–11.0 · 4.0 秒", t)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(label("参考片这一镜", t))
                        .child("杯口蒸汽升起特写")
                        .child(hint("微距 · 0.5× 慢放 · 环境音渐弱", t)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(label("你的素材", t))
                        .child(div().text_color(if app.gap_adopted { t.green } else { t.amber }).child(mine_line.0))
                        .child(hint(mine_line.1, t)),
                )
                .child(div().h(px(1.)).bg(t.line))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(label("整条参考片", t))
                        .child(kv("已匹配", format!("{} 镜", 4 - missing), None))
                        .child(kv("已锁定", "2 镜".into(), None))
                        .child(kv("待补", format!("{missing} 镜"), (missing > 0).then_some(t.amber)))
                        .child(hint("远景开场，第 2 秒亮出产品，第 7 秒切蒸汽特写并放慢，品牌字卡收尾。", t).mt(px(2.))),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            button("gen-structure", "按这个结构生成初剪", Some("sparkles"), BtnKind::Primary, BtnSize::Lg, t)
                                .w_full()
                                .on_click(cx.listener(|this, _, _, cx| this.go(Page::Workflow(Step::Editor), cx))),
                        )
                        .child(
                            hint(
                                if app.gap_adopted { "锁定的 2 镜不会改动" } else { "锁定的 2 镜不会改动；待补的先用成品咖啡占位" },
                                t,
                            )
                            .text_center(),
                        ),
                ),
        )
}

fn compare_timeline(app: &AicutApp, t: &Theme) -> Div {
    let x = |s: f32| TRACK_HEAD + s * PX;
    let (yr, ym, yv, h) = (34., 106., 178., 64.);
    let mut area = div().relative().flex_1().min_w_0().h_full();
    for d in ruler(15. * PX, 16., 1, false, t) {
        area = area.child(d);
    }
    area = area
        .child(track_head("link", "参考片", yr, h, t))
        .child(track_head("film", "我的素材", ym, h, t))
        .child(track_head("mic", "参考旁白", yv, 30., t));
    let strip = |a: f32, b: f32, img: &'static str, top: f32, tag: String, locked: bool| {
        let w = (b - a) * PX - 2.;
        let n = (w / 36.) as usize + 1;
        let mut s = div().absolute().left(px(x(a) + 1.)).top(px(top)).w(px(w)).h(px(h)).flex().rounded(px(6.)).overflow_hidden();
        for _ in 0..n {
            s = s.child(image(img).w(px(36.)).h(px(h)).flex_none().object_fit(ObjectFit::Cover));
        }
        let b = badge(tag).absolute().left(px(5.)).top(px(5.)).gap(px(3.));
        s.child(if locked { b.child(icon("lock", 10., gpui::rgb(0xffffff))) } else { b })
    };
    for (a, b, name, img) in REF_SHOTS {
        area = area.child(strip(a, b, img, yr, name.to_string(), false));
    }
    for (a, b, title, img, locked) in MINE {
        match img {
            Some(img) => {
                let w = (b - a) * PX;
                let tag = if w > 190. { title.to_string() } else { title.chars().take(4).collect() };
                area = area.child(strip(a, b, img, ym, tag, locked));
            }
            None if app.gap_adopted => {
                let (img, tag) = match app.gap_choice {
                    GapChoice::Ai => ("ai_steam_v.jpg", "AI 补镜 · 杯口蒸汽"),
                    GapChoice::Real => ("cup_v.jpg", "成品咖啡 · 特写"),
                };
                area = area.child(strip(a, b, img, ym, tag.to_string(), false));
            }
            None => {
                area = area.child(
                    div()
                        .absolute()
                        .left(px(x(a) + 1.))
                        .top(px(ym))
                        .w(px((b - a) * PX - 2.))
                        .h(px(h))
                        .rounded(px(6.))
                        .border_2()
                        .border_color(t.accent)
                        .bg(t.amber_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(t.amber)
                        .child(icon("alert", 14., t.amber))
                        .child("缺少素材 · 在上方选补法"),
                );
            }
        }
    }
    for (a, b, text) in REF_VOICE {
        area = area.child(
            div()
                .absolute()
                .left(px(x(a) + 1.))
                .top(px(yv))
                .w(px((b - a) * PX - 2.))
                .h(px(30.))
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
    for d in playhead(x(8.4), yv + 30., t) {
        area = area.child(d);
    }
    let missing = if app.gap_adopted { 0 } else { 1 };
    let toolbar = div()
        .h(px(42.))
        .flex_none()
        .px(px(16.))
        .flex()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(t.line)
        .child(div().flex().items_center().gap(px(12.)).child(div().font_weight(FontWeight::MEDIUM).child("分镜对照")).child(hint("参考片和你的素材按时间对齐", t)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(16.))
                .text_size(px(12.))
                .child(div().text_color(t.text2).child(if app.gap_adopted { "已匹配 4" } else { "已匹配 3" }))
                .child(div().flex().items_center().gap(px(4.)).text_color(t.text2).child(icon("lock", 12., t.text2)).child("已锁定 2"))
                .child(div().text_color(if missing > 0 { t.amber } else { t.text3 }).child(format!("待补 {missing}")))
                .child(div().w(px(1.)).h(px(18.)).bg(t.line))
                .child(tool_icon("zoom_out", false, t))
                .child(div().w(px(100.)).h(px(4.)).rounded(px(2.)).bg(t.raised2).child(div().w(px(45.)).h_full().rounded(px(2.)).bg(t.text2)))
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
        .child(div().h(px(TOP_H)).flex_none().flex().child(ref_player(t)).child(gap_pane(app, t, cx)).child(shot_props(app, t, cx)))
        .child(compare_timeline(app, t))
}
