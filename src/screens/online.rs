//! 从抖音链接导入 / 关键词搜索 dialogs and the 任务中心 drawer (docs/产品设计.md 6.0.2, 6.13).

use gpui::{div, img, prelude::*, px, relative, Context, Div, FontWeight, MouseButton, ObjectFit, SharedString, Window};

use crate::app::{AicutApp, Overlay};
use crate::core::tasks::{TaskKind, TaskState};
use crate::screens::assets_real::input_box;
use crate::theme::Theme;
use crate::ui::HoverFx as _;
use crate::ui::{badge, button, checkbox, hint, icon, soft, tag, BtnKind, BtnSize};

/// Dimmed backdrop + centred dialog with a title bar.
pub fn dialog(id: &'static str, title: &'static str, w: f32, body: Div, foot: Div, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let modal = div()
        .id(id)
        .occlude()
        .w(px(w))
        .max_h(px(760.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(t.pop_bg)
        .border_1()
        .border_color(t.pop_line)
        .rounded(px(14.))
        .shadow_lg()
        .child(
            div()
                .h(px(56.))
                .flex_none()
                .px(px(22.))
                .flex()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(t.pop_line)
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().id("dlg-close").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(icon("x", 18., t.text3)).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::None, cx)))),
        )
        .child(div().flex_1().min_h_0().px(px(22.)).py(px(16.)).flex().flex_col().gap(px(14.)).child(body))
        .child(div().flex_none().px(px(22.)).py(px(14.)).border_t_1().border_color(t.pop_line).flex().items_center().gap(px(10.)).child(foot));
    div()
        .absolute()
        .top(px(44.))
        .left_0()
        .w_full()
        .bottom_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(t.dim)
        .child(div().id("dlg-backdrop").absolute().inset_0().on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.open(Overlay::None, cx))))
        .child(modal)
}

fn radio(on: bool, t: &Theme) -> Div {
    let d = div().size(px(16.)).flex_none().rounded_full().border_1().flex().items_center().justify_center();
    if on {
        d.border_color(t.accent).child(div().size(px(8.)).rounded_full().bg(t.accent))
    } else {
        d.border_color(t.text3)
    }
}

fn not_connected(t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    div()
        .p(px(14.))
        .rounded(px(10.))
        .bg(t.amber_soft)
        .flex()
        .items_center()
        .gap(px(10.))
        .text_size(px(13.))
        .child(icon("alert", 16., t.amber))
        .child(div().flex_1().text_color(t.text2).child("链接导入和关键词搜索要通过 AICut 后端，还没有连接。"))
        .child(div().id("go-settings").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_color(t.accent).child("去设置").on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(crate::app::SettingsCat::Ai), cx))))
}

fn fmt_count(n: i64) -> String {
    if n >= 10_000 {
        format!("{:.1}万", n as f64 / 10_000.)
    } else {
        n.to_string()
    }
}

// ---------------------------------------------------------------- 抖音链接

pub fn link_dialog(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let m = &app.online.link;
    let remote = app.ai().is_remote();
    let mut body = div().flex().flex_col().gap(px(12.));
    if !remote {
        body = body.child(not_connected(t, cx));
    }
    body = body
        .child(hint("可以一次粘贴多条分享文本，最多 50 条，程序自己找出链接", t))
        .child(input_box(&app.inputs().link_text, 44., window, cx, t));
    if let Some(e) = &m.error {
        body = body.child(div().text_size(px(12.)).text_color(t.amber).child(e.clone()));
    }
    let ok = m.rows.iter().filter(|r| app.link_row_block(r).is_none()).count();
    if m.resolving {
        body = body.child(div().flex().items_center().gap(px(8.)).text_size(px(13.)).text_color(t.text2).child(icon("loader", 14., t.text3)).child("正在读取作品信息…"));
    } else if !m.rows.is_empty() {
        let left = app.online.pricing.as_ref().and_then(|p| p.item("link_resolve")).and_then(|i| i.free_left);
        body = body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(13.))
                .child(div().font_weight(FontWeight::MEDIUM).child(format!("识别到 {} 条 · {ok} 条可以导入", m.rows.len())))
                .when_some(left, |d, n| d.child(hint(format!("读取作品信息免费，今天还能读 {n} 条"), t))),
        );
        let mut list = div().id("link-rows").max_h(px(300.)).overflow_y_scroll().flex().flex_col();
        for (i, r) in m.rows.iter().enumerate() {
            let block = app.link_row_block(r);
            let (title, sub) = match &r.video {
                Some(v) => (v.title.clone(), format!("@{} · {}", v.author.name, crate::core::model::fmt_duration(v.duration))),
                None => (r.input.trim_start_matches("https://").to_string(), String::new()),
            };
            let cover = r.video.as_ref().and_then(|v| app.online.find.covers.get(&v.cover_url).cloned());
            let thumb = match cover {
                Some(p) => div().w(px(36.)).h(px(56.)).flex_none().rounded(px(5.)).overflow_hidden().child(img(p).size_full().rounded(px(5.)).object_fit(ObjectFit::Cover)),
                None => div().w(px(36.)).h(px(56.)).flex_none().rounded(px(5.)).bg(t.raised2).flex().items_center().justify_center().child(icon(if r.ok { "film" } else { "link" }, 14., t.text3)),
            };
            let state = match &block {
                None => div().flex().items_center().gap(px(4.)).text_color(t.green).child(icon("check_circle", 13., t.green)).child("可以导入"),
                Some(why) if r.ok => div().text_color(t.text3).child(why.clone()),
                Some(why) => div().flex().items_center().gap(px(4.)).text_color(t.amber).child(icon("alert", 13., t.amber)).child(why.clone()),
            };
            list = list.child(
                div()
                    .id(("link-row", i))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(t.pop_line)
                    .child(thumb)
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.)).child(div().text_size(px(13.)).truncate().child(title)).child(hint(sub, t)))
                    .child(div().flex_none().text_size(px(12.)).child(state)),
            );
        }
        body = body.child(list);
    }
    // options
    let orig_price = app.price_of("original_quality").map(|p| format!("每条 {} 积分", p.round() as i64)).unwrap_or_else(|| "按条收积分".into());
    let opt = |id: &'static str, on: bool, title: &'static str, sub: String| {
        div().id(id).flex().items_center().gap(px(8.)).cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(radio(on, t)).child(div().text_size(px(13.)).child(title)).child(hint(sub, t))
    };
    body = body
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(18.))
                .child(div().w(px(40.)).text_size(px(12.)).text_color(t.text3).child("画质"))
                .child(opt("q-default", !m.original, "默认画质", "通常是 1080p，和 App 里一样".into()).on_click(cx.listener(|this, _, _, cx| {
                    this.online.link.original = false;
                    cx.notify();
                })))
                .child(opt("q-orig", m.original, "原画质", orig_price).on_click(cx.listener(|this, _, _, cx| {
                    this.online.link.original = true;
                    cx.notify();
                }))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(18.))
                .child(div().w(px(40.)).text_size(px(12.)).text_color(t.text3).child("授权"))
                .child(opt("l-unconfirmed", !m.mine, "未确认", "都可以分析和剪辑，导出前再确认".into()).on_click(cx.listener(|this, _, _, cx| {
                    this.online.link.mine = false;
                    cx.notify();
                })))
                .child(opt("l-mine", m.mine, "都是我自己的作品", String::new()).on_click(cx.listener(|this, _, _, cx| {
                    this.online.link.mine = true;
                    cx.notify();
                }))),
        );
    if let Some(p) = &app.project {
        body = body.child(
            div()
                .id("link-into")
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .text_size(px(13.))
                .child(checkbox(m.into_project, 16., t))
                .child(format!("同时加入当前项目「{}」", p.name))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.online.link.into_project = !this.online.link.into_project;
                    cx.notify();
                })),
        );
    }
    let foot = div()
        .flex_1()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(div().flex_1().child(hint("视频直接从抖音下载到这台电脑，在任务中心排队；下完自动读信息、切片段", t)))
        .child(button("link-cancel", "取消", None, BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::None, cx))))
        .child(
            button("link-import", if ok > 0 { format!("导入 {ok} 条") } else { "导入".into() }, None, BtnKind::Primary, BtnSize::Md, t)
                .when(ok == 0, |b| b.opacity(0.5))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if ok > 0 {
                        this.import_links(cx)
                    }
                })),
        );
    dialog("link-dialog", "从抖音链接导入", 720., body, foot, t, cx)
}

// ---------------------------------------------------------------- 关键词搜索

fn chip_row(label: &'static str, opts: &[(&'static str, &'static str)], cur: &'static str, t: &Theme, cx: &mut Context<AicutApp>, set: fn(&mut AicutApp, &'static str)) -> Div {
    let mut row = div().flex().items_center().gap(px(6.)).child(div().w(px(56.)).text_size(px(12.)).text_color(t.text3).child(label));
    for (val, name) in opts {
        let on = *val == cur;
        let val = *val;
        row = row.child(
            div()
                .id(SharedString::from(format!("chip-{label}-{val}")))
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(13.))
                .text_size(px(12.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .when(on, |d| d.bg(t.accent_soft).text_color(t.accent))
                .when(!on, |d| d.bg(t.pop_ctl).text_color(t.text2))
                .child(*name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    set(this, val);
                    this.run_find(false, cx);
                    cx.notify();
                })),
        );
    }
    row
}

pub fn find_dialog(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let f = &app.online.find;
    let remote = app.ai().is_remote();
    let mut tabs = div().flex().gap(px(6.));
    for (i, (stock, name)) in [(false, "抖音"), (true, "正版素材库")].into_iter().enumerate() {
        let on = f.stock == stock;
        tabs = tabs.child(
            div()
                .id(("find-tab", i))
                .h(px(30.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .text_size(px(13.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .when(on, |d| d.bg(t.pop_ctl).font_weight(FontWeight::SEMIBOLD))
                .when(!on, |d| d.text_color(t.text2))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| this.find_switch(stock, cx))),
        );
    }
    let mut body = div().flex().flex_col().gap(px(12.)).child(tabs);
    if !remote {
        body = body.child(not_connected(t, cx));
    }
    body = body.child(
        div()
            .flex()
            .gap(px(10.))
            .child(input_box(&app.inputs().find_query, 40., window, cx, t).flex_1())
            .child(button("find-go", if f.searching { "搜索中…" } else { "搜索" }, Some("search"), BtnKind::Primary, BtnSize::Md, t).h(px(40.)).on_click(cx.listener(|this, _, _, cx| this.run_find(false, cx)))),
    );
    if f.stock {
        body = body
            .child(chip_row("横竖屏", &[("", "不限"), ("portrait", "竖屏"), ("landscape", "横屏"), ("square", "方形")], f.orientation, t, cx, |a, v| a.online.find.orientation = v))
            .child(chip_row("时长", &[("", "不限"), ("0-15", "15 秒内"), ("15-60", "15–60 秒"), ("60-120", "1–2 分钟")], f.duration, t, cx, |a, v| a.online.find.duration = v))
            .child(hint("Pexels 正版素材，可以商用，不用署名；导入后授权记为「可商用」", t));
    } else {
        let days = match f.days {
            1 => "1",
            7 => "7",
            30 => "30",
            _ => "",
        };
        body = body
            .child(chip_row("发布时间", &[("", "不限"), ("1", "一天内"), ("7", "一周内"), ("30", "一个月内")], days, t, cx, |a, v| a.online.find.days = v.parse().unwrap_or(0)))
            .child(chip_row("类型", &[("", "综合"), ("low_fans", "低粉爆款"), ("high_likes", "高点赞率"), ("high_completion", "高完播率")], f.label, t, cx, |a, v| a.online.find.label = v))
            .child(chip_row("时长", &[("", "不限"), ("0-15", "15 秒内"), ("15-60", "15–60 秒"), ("60-120", "1–2 分钟")], f.duration, t, cx, |a, v| a.online.find.duration = v));
    }
    if let Some(e) = &f.error {
        body = body.child(div().text_size(px(12.)).text_color(t.amber).child(e.clone()));
    }
    // results
    let gap: f32 = 10.;
    let w: f32 = ((960.0_f32 - 44. - 12. - gap * 4.) / 5.).floor();
    let mut grid = div().flex().flex_wrap().gap(px(gap));
    for (i, v) in f.items.iter().enumerate() {
        let picked = f.picked.contains(&v.id);
        let have = app.find_have(v);
        let mut cover = div().relative().w_full().h(px(if f.stock { w * 0.75 } else { w * 1.33 })).rounded(px(8.)).overflow_hidden().bg(t.pop_ctl);
        if let Some(p) = f.covers.get(&v.cover_url) {
            cover = cover.child(img(p.clone()).size_full().rounded(px(8.)).object_fit(ObjectFit::Cover)).child(crate::ui::corner_mask(8., 0., t.pop_bg));
        }
        cover = cover.child(badge(crate::core::model::fmt_duration(v.duration)).absolute().bottom(px(6.)).right(px(6.)));
        if have {
            cover = cover.child(badge("已在素材库").absolute().top(px(6.)).left(px(6.)));
        } else {
            cover = cover.child(div().absolute().top(px(6.)).right(px(6.)).child(checkbox(picked, 18., t)));
        }
        if let Some(tg) = v.tags.first() {
            cover = cover.child(tag(tg.clone(), gpui::rgb(0xffffff), gpui::rgba(0xe0503ce6)).absolute().bottom(px(6.)).left(px(6.)));
        }
        let meta = if f.stock {
            v.license.as_ref().map(|l| l.name.clone()).unwrap_or_else(|| "可商用".into())
        } else {
            let s = v.stats.clone().unwrap_or_default();
            format!("@{} · {} 赞", v.author.name, fmt_count(s.likes))
        };
        let id = v.id.clone();
        grid = grid.child(
            div()
                .id(("find-item", i))
                .w(px(w))
                .flex()
                .flex_col()
                .gap(px(5.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .when(picked, |d| d.opacity(1.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !have {
                        this.find_toggle(&id, cx)
                    }
                }))
                .child(cover.border_2().border_color(if picked { t.accent } else { gpui::transparent_black().into() }))
                .child(div().text_size(px(12.)).line_clamp(2).child(if v.title.is_empty() { "（无标题）".to_string() } else { v.title.clone() }))
                .child(div().text_size(px(12.)).text_color(t.text3).truncate().child(meta)),
        );
    }
    let mut results = div().id("find-results").h(px(360.)).overflow_y_scroll().child(grid);
    if f.items.is_empty() && !f.searching {
        results = results.child(div().pt(px(120.)).flex().justify_center().child(hint(if f.query.is_empty() { "输入关键词，比如：露营咖啡" } else { "没有搜到，换个关键词试试" }, t)));
    }
    if f.searching && f.items.is_empty() {
        results = results.child(div().pt(px(120.)).flex().justify_center().child(hint("正在搜索…", t)));
    }
    if f.next_page.is_some() && !f.items.is_empty() {
        results = results.child(div().py(px(12.)).flex().justify_center().child(button("find-more", if f.searching { "加载中…" } else { "加载更多" }, None, BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.run_find(true, cx)))));
    }
    body = body.child(results);
    let n = f.picked.iter().filter(|id| f.items.iter().any(|v| &v.id == *id && !app.find_have(v))).count();
    let mut foot = div().flex_1().flex().items_center().gap(px(10.));
    if let Some(p) = &app.project {
        foot = foot.child(
            div()
                .id("find-into")
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .text_size(px(13.))
                .child(checkbox(f.into_project, 16., t))
                .child(format!("同时加入「{}」", p.name))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.online.find.into_project = !this.online.find.into_project;
                    cx.notify();
                })),
        );
    }
    foot = foot
        .child(div().flex_1().child(hint(if f.stock { "" } else { "抖音作品授权记为「未确认」，导出前再确认" }, t)))
        .child(button("find-cancel", "取消", None, BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::None, cx))))
        .child(
            button("find-import", if n > 0 { format!("加入素材库（{n} 条）") } else { "加入素材库".into() }, None, BtnKind::Primary, BtnSize::Md, t)
                .when(n == 0, |b| b.opacity(0.5))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if n > 0 {
                        this.import_found(cx)
                    }
                })),
        );
    dialog("find-dialog", "关键词搜索", 960., body, foot, t, cx)
}

// ---------------------------------------------------------------- AI 分析 confirmation

pub fn analyze_dialog(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let ids = &app.online.analyze_ask;
    let total = app.analyze_quote(ids);
    let mut list = div().id("an-list").max_h(px(300.)).overflow_y_scroll().flex().flex_col();
    for (i, id) in ids.iter().enumerate() {
        let Some(it) = app.lib.get(id) else { continue };
        list = list.child(
            div()
                .id(("an-row", i))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .border_b_1()
                .border_color(t.pop_line)
                .text_size(px(13.))
                .child(div().flex_1().min_w_0().truncate().child(it.title().to_string()))
                .child(hint(format!("{} · {} 段", crate::core::model::fmt_duration(it.asset.duration), it.asset.segments.len()), t))
                .child(div().w(px(70.)).flex().justify_end().text_color(t.text2).child(app.analyze_price(id).map(|c| format!("{c} 积分")).unwrap_or_else(|| "—".into()))),
        );
    }
    let balance = app.online.account.as_ref().map(|a| a.credits);
    let short = matches!((total, balance), (Some(c), Some(b)) if c > b);
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(div().text_size(px(13.)).text_color(t.text2).child("分析后，每个片段都有画面描述、标签和口播文字，就能按「杯口冒热气的特写」这样的话搜到。结果存在素材库里，所有项目都能用，不用重复分析。"))
        .child(list)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(13.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(match total {
                    Some(c) => format!("共 {} 条 · 预计 {c} 积分", ids.len()),
                    None => format!("共 {} 条 · 价格读取中…", ids.len()),
                }))
                .when_some(balance, |d, b| d.child(hint(format!("余额 {} 积分", group_digits(b)), t))),
        )
        .child(hint("只上传关键帧和压缩后的声音，不上传整条视频。失败自动退回积分。", t));
    if short {
        body = body.child(div().text_size(px(12.)).text_color(t.amber).child("积分不够，先少选几条，或者充值后再分析"));
    }
    let foot = div()
        .flex_1()
        .flex()
        .justify_end()
        .gap(px(10.))
        .child(button("an-cancel", "取消", None, BtnKind::Secondary, BtnSize::Md, t).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::None, cx))))
        .child(
            button("an-go", match total { Some(c) => format!("确认分析 · {c} 积分"), None => "确认分析".into() }, Some("sparkles"), BtnKind::Primary, BtnSize::Md, t)
                .when(short, |b| b.opacity(0.5))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !short {
                        this.confirm_analyze(cx)
                    }
                })),
        );
    dialog("analyze-dialog", "AI 分析素材", 560., body, foot, t, cx)
}

// ---------------------------------------------------------------- 任务中心

pub fn tasks_drawer(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let st = &app.online;
    let running = st.tasks.iter().filter(|x| x.state.active()).count();
    let failed = st.tasks.iter().filter(|x| matches!(x.state, TaskState::Failed(_))).count();
    let tabs = [("全部".to_string(), 0), (format!("进行中 {running}"), 1), ("已完成".into(), 2), (format!("失败 {failed}"), 3)];
    let mut tabbar = div().flex().gap(px(6.)).px(px(18.)).pb(px(12.));
    for (label, i) in tabs {
        let on = st.task_tab == i;
        tabbar = tabbar.child(
            div()
                .id(("task-tab", i))
                .h(px(28.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .text_size(px(13.))
                .cursor_pointer().hover_fx(6., t.hover_tint)
                .when(on, |d| d.bg(t.accent_soft).text_color(t.accent).font_weight(FontWeight::MEDIUM))
                .when(!on, |d| d.text_color(t.text2))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.online.task_tab = i;
                    cx.notify();
                })),
        );
    }
    let mut list = div().id("task-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col();
    let shown: Vec<_> = st
        .tasks
        .iter()
        .filter(|x| match st.task_tab {
            1 => x.state.active(),
            2 => x.state == TaskState::Done,
            3 => matches!(x.state, TaskState::Failed(_)),
            _ => true,
        })
        .collect();
    for x in &shown {
        let (state_text, color): (String, gpui::Rgba) = match &x.state {
            TaskState::Queued => {
                let pos = st.tasks.iter().rev().filter(|y| y.kind == x.kind && y.state == TaskState::Queued).position(|y| y.id == x.id).unwrap_or(0) + 1;
                (format!("排队第 {pos}"), t.text3)
            }
            TaskState::Running(_) => (if x.detail.is_empty() { "进行中".into() } else { x.detail.clone() }, t.text2),
            TaskState::Done => (if x.detail.is_empty() { "完成".into() } else { format!("完成 · {}", x.detail) }, t.green),
            TaskState::Failed(e) => (format!("失败：{e}"), t.amber),
            TaskState::Canceled => ("已取消".into(), t.text3),
        };
        let mut info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(div().flex().items_center().gap(px(8.)).child(div().flex_1().min_w_0().text_size(px(13.)).font_weight(FontWeight::MEDIUM).truncate().child(x.title.clone())).child(hint(x.kind.label(), t)))
            .child(div().text_size(px(12.)).text_color(color).line_clamp(2).child(state_text));
        if let TaskState::Running(p) = x.state {
            info = info.child(div().h(px(3.)).rounded(px(2.)).bg(t.raised2).child(div().h_full().w(relative(p.max(0.02))).rounded(px(2.)).bg(t.accent)));
        }
        let credits = if x.credits_used > 0 {
            format!("用了 {} 积分", x.credits_used)
        } else if x.refunded && x.credits_est > 0 {
            format!("{} 积分已退回", x.credits_est)
        } else if x.credits_est > 0 {
            format!("预计 {} 积分", x.credits_est)
        } else {
            String::new()
        };
        let id = x.id.clone();
        let action: Option<gpui::Stateful<Div>> = match &x.state {
            TaskState::Queued | TaskState::Running(_) => Some(div().id(SharedString::from(format!("tc-{id}"))).cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_color(t.accent).child("取消").on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| this.cancel_task(&id, cx)
            }))),
            TaskState::Failed(_) | TaskState::Canceled => Some(div().id(SharedString::from(format!("tr-{id}"))).cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_color(t.accent).child("重试").on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| this.retry_task(&id, cx)
            }))),
            TaskState::Done if x.item.is_some() => Some(div().id(SharedString::from(format!("tv-{id}"))).cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).text_color(t.accent).child("查看").on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| this.show_task_item(&id, cx)
            }))),
            _ => None,
        };
        info = info.child(div().flex().items_center().justify_between().text_size(px(12.)).child(div().text_color(t.text3).child(credits)).children(action));
        list = list.child(
            div()
                .px(px(18.))
                .py(px(14.))
                .flex()
                .gap(px(12.))
                .border_b_1()
                .border_color(t.pop_line)
                .child(
                    div()
                        .size(px(32.))
                        .flex_none()
                        .rounded(px(8.))
                        .bg(t.pop_ctl)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(if x.kind == TaskKind::Download { "download" } else { "sparkles" }, 15., t.text2)),
                )
                .child(info),
        );
    }
    if shown.is_empty() {
        list = list.child(div().pt(px(80.)).flex().justify_center().child(hint("没有任务", t)));
    }
    let panel = div()
        .id("tasks-drawer")
        .occlude()
        .absolute()
        .top(px(44.))
        .right_0()
        .bottom_0()
        .w(px(420.))
        .flex()
        .flex_col()
        .bg(t.pop_bg)
        .border_l_1()
        .border_color(t.pop_line)
        .shadow_lg()
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            if this.overlay == Overlay::Tasks {
                this.online.drawer_closed = Some(std::time::Instant::now());
                this.open(Overlay::None, cx);
            }
        }))
        .child(
            div()
                .h(px(56.))
                .flex_none()
                .px(px(18.))
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("任务中心"))
                .child(div().id("tasks-close").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(icon("x", 18., t.text3)).on_click(cx.listener(|this, _, _, cx| this.open(Overlay::None, cx)))),
        )
        .child(tabbar)
        .child(div().h(px(1.)).bg(t.pop_line))
        .child(list)
        .child(div().flex_none().px(px(18.)).py(px(12.)).border_t_1().border_color(t.pop_line).child(hint("只保留最近 7 天 · 关掉软件，下次打开接着下", t)));
    div().absolute().inset_0().child(panel)
}

/// Title bar items: 任务中心 (with the number of running tasks) and the credit balance.
pub fn titlebar_items(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let n = app.active_tasks();
    let open = app.overlay == Overlay::Tasks;
    let mut tasks = div()
        .id("tb-tasks")
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(7.))
        .text_size(px(13.))
        .text_color(t.text2)
        .cursor_pointer()
        .hover_fx(7., t.hover_tint)
        .when(open, |d| d.bg(t.raised))
        .occlude() // not part of the title bar drag area
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|this, _, _, cx| {
            let just_closed = this.online.drawer_closed.take().is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(250));
            let next = if this.overlay == Overlay::Tasks || just_closed { Overlay::None } else { Overlay::Tasks };
            this.open(next, cx)
        }))
        .child(icon("list", 15., t.text2))
        .child("任务中心");
    if n > 0 {
        tasks = tasks.child(div().min_w(px(18.)).h(px(18.)).px(px(5.)).rounded(px(9.)).bg(t.accent).text_color(t.on_accent).text_size(px(11.)).flex().items_center().justify_center().child(n.to_string()));
    }
    let mut row = div().flex().items_center().gap(px(6.));
    // a downloaded update: one click installs it; one found but not downloaded: open 设置 · 关于
    match &app.up.status {
        crate::update_ops::UpStatus::Ready(o, _) => {
            row = row.child(
                div()
                    .id("tb-update")
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(7.))
                    .text_size(px(13.))
                    .text_color(t.accent)
                    .cursor_pointer()
                    .hover_fx(7., t.hover_tint)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(crate::app::SettingsCat::About), cx)))
                    .child(icon("download", 15., t.accent))
                    .child(format!("新版本 {} · 重启安装", o.version)),
            );
        }
        crate::update_ops::UpStatus::Available(o) if !app.settings.update.auto => {
            row = row.child(
                div()
                    .id("tb-update")
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(7.))
                    .text_size(px(13.))
                    .text_color(t.text2)
                    .cursor_pointer()
                    .hover_fx(7., t.hover_tint)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::Settings(crate::app::SettingsCat::About), cx)))
                    .child(icon("download", 15., t.text2))
                    .child(format!("有新版本 {}", o.version)),
            );
        }
        _ => {}
    }
    row = row.child(tasks);
    if let Some(a) = &app.online.account {
        row = row.child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(8.))
                .text_size(px(13.))
                .text_color(t.text2)
                .child(icon("sparkles", 14., t.text2))
                .child(format!("{} 积分", group_digits(a.credits))),
        );
    }
    let _ = soft;
    row
}

pub fn group_digits(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}
