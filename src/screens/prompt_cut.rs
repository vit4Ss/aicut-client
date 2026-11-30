//! 按提示词出初剪 dialog (docs/产品设计.md 6.0.4): one line per picture, the segment each line got,
//! 换一个 for the 2nd / 3rd candidate, then 生成初剪.

use gpui::{div, img, prelude::*, px, Context, Div, FontWeight, ObjectFit, Window};

use crate::app::AicutApp;
use crate::screens::assets_real::input_box;
use crate::screens::online::dialog;
use crate::theme::Theme;
use crate::ui::HoverFx as _;
use crate::ui::{button, hint, icon, BtnKind, BtnSize};

fn fmt_secs(s: f64) -> String {
    let m = (s / 60.).floor() as u64;
    format!("{:02}:{:04.1}", m, s - m as f64 * 60.)
}

fn chip(id: &'static str, label: &'static str, on: bool, t: &Theme) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .text_size(px(12.))
        .cursor_pointer().hover_fx(6., t.hover_tint)
        .bg(if on { t.accent } else { t.pop_ctl })
        .text_color(if on { gpui::rgb(0xffffff).into() } else { t.text2 })
        .child(label)
}

pub fn render(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let pc = &app.pc;
    let mut rows = div().id("pc-rows").flex_1().min_h_0().max_h(px(430.)).overflow_y_scroll().flex().flex_col().gap(px(8.));
    for (i, line) in pc.lines.iter().enumerate() {
        let pick = pc.picks.get(i).cloned().unwrap_or_default();
        let found: Div = match (&pick.chosen, line.text.trim().is_empty()) {
            (_, true) => div().flex_1().min_w_0().text_size(px(12.)).text_color(t.text3).child(t!("写一个画面")),
            (None, false) => div().flex_1().min_w_0().text_size(px(12.)).text_color(t.amber).child(t!("没找到合适的片段，换个说法试试")),
            (Some((h, a, b)), false) => {
                let it = app.lib.get(&h.id);
                let seg = it.and_then(|it| it.asset.segments.iter().find(|s| s.id == h.seg));
                let pic = seg.and_then(|s| s.thumb.clone()).or_else(|| it.and_then(|it| it.asset.poster.clone()));
                let label = seg.map(|s| if s.described() { s.description.clone() } else { crate::core::segments::shown_label(&s.label) }).unwrap_or_default();
                let title = it.map(|it| it.title().to_string()).unwrap_or_default();
                let thumb = match pic {
                    Some(p) => div().w(px(80.)).h(px(46.)).flex_none().rounded(px(5.)).overflow_hidden().bg(t.stage).child(img(p).size_full().rounded(px(5.)).object_fit(ObjectFit::Cover)),
                    None => div().w(px(80.)).h(px(46.)).flex_none().rounded(px(5.)).bg(t.stage).flex().items_center().justify_center().child(icon("film", 16., t.text3)),
                };
                let rank = pick.cands.iter().position(|c| c.id == h.id && c.seg == h.seg).unwrap_or(0) + 1;
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(thumb)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_size(px(12.)).truncate().child(label))
                            .child(div().text_size(px(11.)).text_color(t.text3).truncate().child(t!("{title} · {a}–{b} · {d} 秒", title = title, a = fmt_secs(*a), b = fmt_secs(*b), d = format!("{:.1}", b - a))))
                            .child(div().text_size(px(11.)).text_color(t.text3).truncate().child(h.why(&pick.q))),
                    )
                    .when(pick.cands.len() > 1, |d| {
                        d.child(
                            div()
                                .id(("pc-next", i))
                                .flex_none()
                                .h(px(26.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .rounded(px(6.))
                                .bg(t.pop_ctl)
                                .text_size(px(12.))
                                .cursor_pointer()
                                .hover_fx(7., t.hover_tint)
                                .child(icon("refresh", 12., t.text2))
                                .child(t!("换一个 {rank}/{total}", rank = rank, total = pick.cands.len()))
                                .on_click(cx.listener(move |this, _, _, cx| this.next_prompt_choice(i, cx))),
                        )
                    })
            }
        };
        rows = rows.child(
            div()
                .id(("pc-line", i))
                .flex()
                .items_center()
                .gap(px(10.))
                .p(px(8.))
                .rounded(px(10.))
                .bg(t.raised)
                .child(div().w(px(22.)).flex_none().text_size(px(12.)).text_color(t.text3).child(format!("{}", i + 1)))
                .child(div().w(px(250.)).flex_none().child(input_box(&line.input, 34., window, cx, t)))
                .child(found)
                .child(
                    div()
                        .id(("pc-del", i))
                        .flex_none()
                        .p(px(4.))
                        .cursor_pointer().hover_fx(6., t.hover_tint)
                        .child(icon("x", 14., t.text3))
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_prompt_line(i, cx))),
                ),
        );
    }
    let unanalyzed = app.prompt_unanalyzed();
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(div().text_size(px(13.)).text_color(t.text2).child(t!("每行写一个画面，可以带时长，比如「远山日出 2 秒」。程序按顺序给每行找最合适的片段，同一段不重复用；没写时长的每行最多用 5 秒。在一行里按回车，下面加一行。")))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(hint(t!("从哪里找"), t))
                .child(chip("pc-scope-p", t!("本项目的素材"), !pc.whole_library, t).on_click(cx.listener(|this, _, _, cx| this.set_prompt_scope(false, cx))))
                .child(chip("pc-scope-l", t!("整个素材库"), pc.whole_library, t).on_click(cx.listener(|this, _, _, cx| this.set_prompt_scope(true, cx)))),
        )
        .child(rows)
        .child(
            div().flex().child(
                button("pc-add", t!("加一行"), Some("plus"), BtnKind::Secondary, BtnSize::Sm, t)
                    .bg(t.pop_ctl)
                    .on_click(cx.listener(|this, _, window, cx| this.add_prompt_line(None, true, window, cx))),
            ),
        );
    if !unanalyzed.is_empty() {
        let n = unanalyzed.len();
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .p(px(10.))
                .rounded(px(8.))
                .bg(t.raised)
                .text_size(px(12.))
                .child(icon("info", 14., t.text3))
                .child(div().flex_1().text_color(t.text2).child(t!("{n} 条素材还没 AI 分析，按画面找不到，只能按名称找", n = n)))
                .child(
                    div()
                        .id("pc-analyze")
                        .cursor_pointer().hover_fx(6., t.hover_tint)
                        .text_color(t.accent)
                        .child(t!("AI 分析这 {n} 条", n = n))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let ids = this.prompt_unanalyzed();
                            this.ask_analyze(ids, cx);
                        })),
                ),
        );
    }
    let chosen: Vec<f64> = pc.picks.iter().filter_map(|p| p.chosen.as_ref().map(|(_, a, b)| b - a)).collect();
    let total: f64 = chosen.iter().sum();
    let has_cut = app.project.as_ref().is_some_and(|p| !p.timeline.clips.is_empty());
    let foot = div()
        .flex_1()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .flex_1()
                .text_size(px(12.))
                .text_color(t.text2)
                .child(if chosen.is_empty() { t!("还没有找到片段").to_string() } else { t!("{n} 段，共 {d} 秒{more}", n = chosen.len(), d = format!("{:.1}", total), more = if has_cut { t!(" · 会替换现在的剪辑，可以撤销") } else { "" }) }),
        )
        .child(button("pc-cancel", t!("取消"), None, BtnKind::Secondary, BtnSize::Md, t).bg(t.pop_ctl).on_click(cx.listener(|this, _, _, cx| this.open(crate::app::Overlay::None, cx))))
        .child(
            button("pc-go", t!("生成初剪"), Some("sparkles"), BtnKind::Primary, BtnSize::Md, t)
                .when(chosen.is_empty(), |b| b.opacity(0.5))
                .on_click(cx.listener(|this, _, _, cx| this.generate_prompt_cut(cx))),
        );
    dialog("pc-dialog", t!("按提示词出初剪"), 900., body.font_weight(FontWeight::NORMAL), foot, t, cx)
}
