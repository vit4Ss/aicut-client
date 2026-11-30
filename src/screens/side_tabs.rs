//! The workspace's left-panel tabs after 素材, as in 剪映: 音频 (music and sound effects of the project), 文本
//! (text styles), 转场 and 滤镜. They act on the cut (成片).

use gpui::{div, prelude::*, px, Context, Div, FontWeight};

use crate::app::AicutApp;
use crate::core::model::{fmt_duration, AssetKind, AssetStatus, Filter, Project, TextStyle, Transition, TransitionKind};
use crate::core::timeline as tlops;
use crate::theme::Theme;
use crate::ui::HoverFx as _;
use crate::ui::{button, hint, icon, BtnKind, BtnSize};

fn pane(id: &'static str) -> gpui::Stateful<Div> {
    div().id(id).size_full().overflow_y_scroll().flex().flex_col().gap(px(10.)).px(px(14.)).py(px(12.))
}

fn card(id: gpui::ElementId, t: &Theme) -> gpui::Stateful<Div> {
    div().id(id).p(px(10.)).flex().items_center().gap(px(10.)).rounded(px(8.)).bg(t.raised).cursor_pointer().hover_fx(8., t.hover_tint)
}

/// A 花字 preset's name on screen (`editor_ops::TEXT_PRESETS` is a const).
fn preset_name(name: &'static str) -> &'static str {
    match name {
        "白字黑边" => t!("白字黑边"),
        "黄字黑边" => t!("黄字黑边"),
        "白字红底" => t!("白字红底"),
        "黑字黄底" => t!("黑字黄底"),
        "白字黑底" => t!("白字黑底"),
        "红字白边" => t!("红字白边"),
        "综艺描边" => t!("综艺描边"),
        "楷体投影" => t!("楷体投影"),
        _ => name,
    }
}

/// 音频: the project's music and sound effects — import, add at the playhead, drag onto an 音频 track, or make
/// one the 配乐 (lowered while someone speaks).
pub fn audio_pane(_app: &AicutApp, p: &Project, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let sounds: Vec<_> = p.assets.iter().filter(|a| a.kind == AssetKind::Audio).collect();
    let mut body = pane("side-audio").child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(div().text_size(px(12.)).text_color(t.text2).child(t!("本项目的音乐和音效 {n}", n = sounds.len())))
            .child(button("aud-import", t!("导入音乐 / 音效"), Some("upload"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.pick_files(cx)))),
    );
    // 音效: AICut's own short effects
    let mut fx = div().flex().flex_wrap().gap(px(8.));
    for (k, (name, len, _)) in crate::core::sfx::EFFECTS.iter().enumerate() {
        fx = fx.child(
            div()
                .id(("sfx", k))
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(8.))
                .bg(t.raised)
                .cursor_pointer()
                .tooltip(crate::ui::tip(t!("加到播放头处")))
                .hover_fx(8., t.hover_tint)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.work(crate::app::Focus::Edit, cx);
                    this.side_tab = crate::app::SideTab::Audio;
                    this.add_sfx(k, cx);
                }))
                .child(icon("plus", 12., t.accent))
                .child(div().text_size(px(13.)).child(crate::core::sfx::label(*name)))
                .child(hint(format!("{len:.1}s"), t)),
        );
    }
    body = body.child(div().pt(px(4.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(t!("音效"))).child(fx).child(div().pt(px(8.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(t!("音乐")));
    if sounds.is_empty() {
        return body.child(div().pt(px(30.)).flex().flex_col().items_center().gap(px(10.)).child(icon("music", 28., t.text3)).child(hint(t!("导入 mp3、wav、m4a 等音乐和音效，拖到时间线最下面的音频轨，或设为配乐（有人说话时自动压低）。请确认有使用授权。"), t).text_center()));
    }
    let music = p.timeline.music.as_ref().and_then(|m| m.path.clone());
    for a in sounds {
        let ready = !matches!(a.status, AssetStatus::Queued | AssetStatus::Analyzing(_));
        let (aid, aid2, path, dur) = (a.id.clone(), a.id.clone(), a.path.clone(), a.duration);
        let is_music = music.as_ref() == Some(&a.path);
        body = body.child(
            card(gpui::SharedString::from(format!("aud-{}", a.id)).into(), t)
                .on_drag(
                    crate::editor_ops::SegDrag { asset_id: a.id.clone(), start: 0., end: a.duration.max(0.5), label: a.name.clone().into(), thumb: None },
                    {
                        let (bg, fg) = (t.pop_bg, t.text);
                        move |d: &crate::editor_ops::SegDrag, _, _, cx: &mut gpui::App| cx.new(|_| crate::editor_ops::SegGhost { label: d.label.clone(), thumb: None, bg, fg })
                    },
                )
                .child(div().size(px(34.)).flex_none().rounded(px(6.)).bg(t.accent_soft).flex().items_center().justify_center().child(icon("music", 16., t.accent)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_size(px(13.)).truncate().child(a.name.clone()))
                        .child(hint(if ready { fmt_duration(dur) } else { t!("正在读取…").into() }, t)),
                )
                .child(
                    div()
                        .id(gpui::SharedString::from(format!("aud-add-{}", a.id)))
                        .size(px(26.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(t.accent)
                        .tooltip(crate::ui::tip(t!("加到播放头处的音频轨")))
                        .hover_fx(13., gpui::rgba(0xffffff26))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let at = this.ed.playhead;
                            this.work(crate::app::Focus::Edit, cx);
                            this.side_tab = crate::app::SideTab::Audio;
                            this.add_placed(false, aid.clone(), 0., dur.max(0.5), at, None, cx);
                        }))
                        .child(icon("plus", 14., gpui::rgb(0xffffff))),
                )
                .child(
                    div()
                        .id(gpui::SharedString::from(format!("aud-music-{}", aid2)))
                        .flex_none()
                        .px(px(8.))
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .tooltip(crate::ui::tip(t!("设为配乐：铺满整条成片，有人说话时自动压低")))
                        .hover_fx(6., t.hover_tint)
                        .text_color(if is_music { t.accent } else { t.text2 })
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| this.set_music(path.clone(), cx)))
                        .child(if is_music { t!("配乐中") } else { t!("设为配乐") }),
                ),
        );
    }
    body.child(hint(t!("拖到时间线最下面的音频轨（拖动时会多出一条新轨道）；剪辑页右边可以改音量、淡入淡出"), t))
}

/// 文本: the text styles and 花字 (a click puts one at the playhead), and 字幕 (识别原声 / 导入 SRT).
pub fn text_pane(p: &Project, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let mut body = pane("side-text").child(div().text_size(px(12.)).text_color(t.text2).child(t!("点一下加到播放头处，在右边改字")));
    let styles = [
        (TextStyle::Title, t!("大字标题"), t!("片头、卖点大字")),
        (TextStyle::Price, t!("价格贴"), t!("到手价、优惠")),
        (TextStyle::Point, t!("卖点条"), t!("一句卖点，带底色")),
        (TextStyle::Plain, t!("普通文字"), t!("说明、提示")),
    ];
    for (k, (style, name, note)) in styles.into_iter().enumerate() {
        let (fg, plate) = style.colours();
        let mut sample = div().px(px(8.)).py(px(3.)).rounded(px(4.)).text_size(px(14.)).font_weight(FontWeight::BOLD).text_color(gpui::rgb(fg)).child(name);
        if let Some(pc) = plate {
            sample = sample.bg(gpui::rgb(pc));
        }
        body = body.child(
            card(("txt-style", k).into(), t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.work(crate::app::Focus::Edit, cx);
                    this.side_tab = crate::app::SideTab::Text;
                    this.add_text(style, cx);
                }))
                .child(div().w(px(130.)).h(px(44.)).flex_none().rounded(px(6.)).bg(gpui::rgb(0x2a2a2e)).flex().items_center().justify_center().child(sample))
                .child(div().flex().flex_col().gap(px(2.)).child(div().text_size(px(13.)).child(name)).child(hint(note, t))),
        );
    }
    // 花字: ready-made looks
    body = body.child(div().pt(px(8.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(t!("花字")));
    let mut grid = div().flex().flex_wrap().gap(px(8.));
    for (k, (name, _, colour, stroke, plate, shadow, font)) in crate::editor_ops::TEXT_PRESETS.iter().enumerate() {
        let mut sample = div().px(px(6.)).py(px(2.)).rounded(px(3.)).text_size(px(15.)).font_weight(FontWeight::BOLD).font_family(font.family()).text_color(gpui::rgb(colour.unwrap_or(0xffffff))).child(preset_name(*name));
        if let Some(Some(pc)) = plate {
            sample = sample.bg(gpui::rgb(*pc));
        }
        if let Some((sc, sw)) = stroke.filter(|s| s.1 > 0.001) {
            // the outline, roughly: a thin border of its colour
            sample = sample.border_1().border_color(gpui::rgba((sc << 8) | if sw > 0.13 { 0xff } else { 0x99 }));
        }
        if *shadow {
            sample = sample.shadow_md();
        }
        grid = grid.child(
            div()
                .id(("txt-preset", k))
                .w(px(124.))
                .h(px(52.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .bg(gpui::rgb(0x2a2a2e))
                .cursor_pointer()
                .tooltip(crate::ui::tip(t!("加到播放头处")))
                .hover_fx(8., gpui::rgba(0xffffff1f))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.work(crate::app::Focus::Edit, cx);
                    this.side_tab = crate::app::SideTab::Text;
                    this.add_text_preset(k, cx);
                }))
                .child(sample),
        );
    }
    body = body.child(grid);
    // 字幕 of what is said in the footage
    let n = p.timeline.captions.len();
    body.child(div().pt(px(8.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(t!("字幕 {n}", n = n)))
        .child(hint(t!("原声里说的话做成字幕：素材做过「AI 切分」后可以识别；也可以导入 .srt。样式在右边「字幕」标签里和旁白字幕一起设置"), t))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .child(button("cap-speech", t!("识别原声字幕"), Some("captions"), BtnKind::Primary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| {
                    this.work(crate::app::Focus::Edit, cx);
                    this.side_tab = crate::app::SideTab::Text;
                    this.captions_from_speech(cx);
                })))
                .child(button("cap-srt", t!("导入 SRT…"), Some("upload"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.import_srt(cx))))
                .when(n > 0, |d| d.child(button("cap-clear", t!("清空字幕"), Some("trash"), BtnKind::Ghost, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.clear_captions(cx))))),
        )
}

/// The cut a 转场 goes to: the one picked on the timeline, else the one nearest the playhead.
fn target_cut(app: &AicutApp, p: &Project) -> Option<usize> {
    let tl = &p.timeline;
    if tl.clips.len() < 2 {
        return None;
    }
    if let Some(i) = app.ed.sel_transition.filter(|i| *i > 0 && *i < tl.clips.len()) {
        return Some(i);
    }
    let st = tlops::starts(tl);
    (1..tl.clips.len()).min_by(|a, b| (st[*a] - app.ed.playhead).abs().total_cmp(&(st[*b] - app.ed.playhead).abs()))
}

/// 转场: applied to the picked cut (or the one nearest the playhead), or to every cut.
pub fn transitions_pane(app: &AicutApp, p: &Project, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let cut = target_cut(app, p);
    let mut body = pane("side-trans").child(div().text_size(px(12.)).text_color(t.text2).child(match cut {
        Some(i) => t!("用到第 {i} 和第 {j} 个镜头之间（时间线上点切点上的小方块可以换一个）", i = i, j = i + 1),
        None => t!("剪辑里至少要有两个镜头").into(),
    }));
    let cur = cut.and_then(|i| p.timeline.clips[i].transition).map(|t| t.kind);
    let kinds = [(None, t!("硬切"), t!("直接切过去")), (Some(TransitionKind::Dissolve), t!("叠化"), t!("两个画面交叠")), (Some(TransitionKind::FlashWhite), t!("闪白"), t!("白光一闪")), (Some(TransitionKind::FadeBlack), t!("黑场"), t!("暗下去再亮")), (Some(TransitionKind::Slide), t!("推移"), t!("下一个画面推进来"))];
    for (k, (kind, name, note)) in kinds.into_iter().enumerate() {
        let on = cur == kind && cut.is_some();
        body = body.child(
            card(("trans", k).into(), t)
                .when(on, |d| d.border_1().border_color(t.accent))
                .when(cut.is_none(), |d| d.opacity(0.5))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(p) = this.project.as_ref() else { return };
                    let Some(i) = target_cut(this, p) else { return };
                    this.work(crate::app::Focus::Edit, cx);
                    this.side_tab = crate::app::SideTab::Transition;
                    this.set_transition(i, kind.map(|kind| Transition { kind, dur: 0.6 }), false, cx);
                    this.pick_transition(i, cx);
                }))
                .child(div().size(px(34.)).flex_none().rounded(px(6.)).bg(if on { t.accent } else { t.panel }).flex().items_center().justify_center().child(icon("transition", 16., if on { gpui::rgb(0xffffff).into() } else { t.text2 })))
                .child(div().flex().flex_col().gap(px(2.)).child(div().text_size(px(13.)).child(name)).child(hint(note, t))),
        );
    }
    body.when(cut.is_some(), |d| {
        d.child(button("trans-all", t!("当前转场用到全部切点"), Some("check"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| {
            let Some(p) = this.project.as_ref() else { return };
            let Some(i) = target_cut(this, p) else { return };
            let tr = p.timeline.clips[i].transition;
            this.set_transition(i, tr, true, cx);
        })))
    })
}

/// 滤镜: on the selected clips, or on every clip.
pub fn filters_pane(app: &AicutApp, p: &Project, t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    let sel = app.selected();
    let cur = sel.first().and_then(|&i| p.timeline.clips.get(i)).map(|c| c.look.filter);
    let mut body = pane("side-filter").child(div().text_size(px(12.)).text_color(t.text2).child(if sel.is_empty() { t!("先在时间线上选镜头").to_string() } else { t!("用到选中的 {n} 个镜头；亮度、对比度、饱和度在右边「画面」里调", n = sel.len()) }));
    let filters = [(Filter::None, t!("原色"), t!("不加滤镜")), (Filter::Bright, t!("明亮"), t!("提亮，干净")), (Filter::Fresh, t!("清新"), t!("颜色更鲜")), (Filter::Warm, t!("暖色"), t!("偏暖，适合美食和家居")), (Filter::Film, t!("电影感"), t!("对比强，颜色淡"))];
    for (k, (f, name, note)) in filters.into_iter().enumerate() {
        let on = cur == Some(f);
        body = body.child(
            card(("filter", k).into(), t)
                .when(on, |d| d.border_1().border_color(t.accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.work(crate::app::Focus::Edit, cx);
                    this.side_tab = crate::app::SideTab::Filter;
                    this.set_look(t!("滤镜"), cx, move |l| l.filter = f);
                }))
                .child(div().size(px(34.)).flex_none().rounded(px(6.)).bg(if on { t.accent } else { t.panel }).flex().items_center().justify_center().child(icon("filter", 16., if on { gpui::rgb(0xffffff).into() } else { t.text2 })))
                .child(div().flex().flex_col().gap(px(2.)).child(div().text_size(px(13.)).child(name)).child(hint(note, t))),
        );
    }
    body.when(!p.timeline.clips.is_empty(), |d| {
        d.child(button("filter-all", t!("当前滤镜用到全部镜头"), Some("check"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(move |this, _, _, cx| {
            let f = cur.unwrap_or(Filter::None);
            this.edit_timeline(t!("滤镜用到全部镜头"), cx, |tl| {
                for c in tl.clips.iter_mut() {
                    c.look.filter = f;
                }
            });
            this.request_preview(cx);
        })))
    })
}
