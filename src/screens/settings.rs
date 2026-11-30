//! 设置 modal (design: 07 设置 · *): 常规, 素材库, AI 与云端, 快捷键, 关于. Categories not built yet are not shown.

use gpui::{div, prelude::*, px, Context, Div, FontWeight, IntoElement, MouseButton, Rgba, Window};

use crate::app::{AicutApp, Overlay, SettingsCat};
use crate::theme::{Theme, ThemeMode};
use crate::ui::HoverFx as _;
use crate::ui::{button, hint, icon, BtnKind, BtnSize};

fn cats() -> [(SettingsCat, &'static str, &'static str); 6] {
    [
        (SettingsCat::General, "cpu", t!("常规")),
        (SettingsCat::Library, "folder_open", t!("素材库")),
        (SettingsCat::Export, "download", t!("导出")),
        (SettingsCat::Ai, "sparkles", t!("AI 与云端")),
        (SettingsCat::Keys, "type", t!("快捷键")),
        (SettingsCat::About, "info", t!("关于 AICut")),
    ]
}

/// A miniature window used in the 外观 picker.
fn mini(dark: bool, accent: Rgba) -> Div {
    let (bg, pn, ln) = if dark {
        (gpui::rgb(0x141414), gpui::rgb(0x222222), gpui::rgb(0x2e2e2e))
    } else {
        (gpui::rgb(0xf3f3f2), gpui::rgb(0xffffff), gpui::rgb(0xe3e3e1))
    };
    div()
        .flex_1()
        .h_full()
        .rounded(px(6.))
        .bg(bg)
        .flex()
        .gap(px(4.))
        .p(px(5.))
        .child(div().w(px(22.)).h_full().rounded(px(3.)).bg(pn))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().h(px(16.)).rounded(px(3.)).bg(ln))
                .child(div().flex_1().rounded(px(3.)).bg(pn))
                .child(div().h(px(7.)).w(px(40.)).rounded(px(2.)).bg(accent)),
        )
}

fn row(title: &str, desc: Option<&str>, control: impl IntoElement, last: bool, t: &Theme) -> Div {
    // the text column takes the room left by the control and wraps; the control keeps its width
    let left = match desc {
        Some(d) => div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(title.to_string()).child(hint(d.to_string(), t)),
        None => div().flex_1().min_w_0().child(title.to_string()),
    };
    let mut r = div().min_h(px(56.)).py(px(8.)).flex().items_center().justify_between().gap(px(16.)).child(left).child(div().flex_none().child(control));
    if !last {
        r = r.border_b_1().border_color(t.pop_line);
    }
    r
}

/// 「更改」 + 「打开文件夹」 for a folder 设置 can move.
fn folder_controls(app: &AicutApp, loc: crate::core::store::Location, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let (cid, oid) = match loc {
        crate::core::store::Location::Projects => ("s-projects-change", "s-projects"),
        crate::core::store::Location::Library => ("s-lib-change", "s-lib-dir"),
        crate::core::store::Location::Cache => ("s-cache-change", "s-cache"),
    };
    let busy = app.moving_location;
    div()
        .flex()
        .gap(px(8.))
        .child(
            button(cid, if busy && loc != crate::core::store::Location::Projects { t!("正在移动…") } else { t!("更改") }, None, BtnKind::Secondary, BtnSize::Sm, t)
                .when(!busy, |b| b.on_click(cx.listener(move |this, _, _, cx| this.change_location(loc, cx)))),
        )
        .child(open_folder(oid, app.store.dir(loc).to_path_buf(), t))
}

fn open_folder(id: &'static str, path: std::path::PathBuf, t: &Theme) -> gpui::Stateful<Div> {
    button(id, t!("打开文件夹"), Some("folder_open"), BtnKind::Secondary, BtnSize::Sm, t).on_click(move |_, _, cx| {
        std::fs::create_dir_all(&path).ok();
        cx.open_with_system(&path);
    })
}

/// A row of choices; the current one is filled.
fn chips<T: Copy + PartialEq + 'static>(
    id: &'static str,
    opts: &[(&'static str, T)],
    cur: T,
    t: &Theme,
    cx: &mut Context<AicutApp>,
    set: fn(&mut crate::core::store::Settings, T),
) -> Div {
    let mut r = div().flex().gap(px(6.));
    for (i, (label, v)) in opts.iter().copied().enumerate() {
        let on = v == cur;
        r = r.child(
            div()
                .id((id, i))
                .h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .text_size(px(12.))
                .cursor_pointer()
                .bg(if on { t.accent } else { t.pop_ctl })
                .text_color(if on { gpui::rgb(0xffffff).into() } else { t.text2 })
                .when(!on, |d| d.hover_fx(7., t.hover_tint))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.update_settings(|s| set(s, v), cx))),
        );
    }
    r
}

fn switch(on: bool, t: &Theme) -> Div {
    div()
        .w(px(36.))
        .h(px(20.))
        .rounded_full()
        .p(px(2.))
        .flex()
        .when(on, |d| d.justify_end())
        .bg(if on { t.accent } else { t.raised2 })
        .child(div().size(px(16.)).rounded_full().bg(gpui::rgb(0xffffff)))
}

fn general(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let opts: [(&str, Option<ThemeMode>); 3] = [(t!("深色"), Some(ThemeMode::Dark)), (t!("浅色"), Some(ThemeMode::Light)), (t!("跟随系统"), None)];
    let mut pick = div().flex().gap(px(12.));
    for (i, (name, mode)) in opts.into_iter().enumerate() {
        let on = match mode {
            Some(m) => !app.follow_system && m == app.mode,
            None => app.follow_system,
        };
        let preview = match mode {
            Some(ThemeMode::Dark) => div().size_full().flex().child(mini(true, t.accent)),
            Some(ThemeMode::Light) => div().size_full().flex().child(mini(false, t.accent)),
            None => div().size_full().flex().gap(px(5.)).child(mini(true, t.accent)).child(mini(false, t.accent)),
        };
        let mut card = div()
            .id(("theme", i))
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .cursor_pointer().hover_fx(6., t.hover_tint)
            .child(
                div()
                    .w_full()
                    .h(px(84.))
                    .p(px(8.))
                    .rounded(px(10.))
                    .border_2()
                    .border_color(if on { t.accent } else { t.pop_line })
                    .child(preview),
            )
            .child(div().text_size(px(12.)).text_color(if on { t.text } else { t.text2 }).child(name));
        card = match mode {
            Some(m) => card.on_click(cx.listener(move |this, _, _, cx| this.set_mode(m, cx))),
            None => card.on_click(cx.listener(|this, _, window, cx| this.follow_system_theme(window, cx))),
        };
        pick = pick.child(card);
    }
    // 界面语言: each in its own name; switching applies at once (everything is looked up while drawing)
    let mut langs = div().flex().gap(px(8.));
    for (i, l) in crate::i18n::Lang::ALL.into_iter().enumerate() {
        let on = app.settings.language == l;
        langs = langs.child(
            button(("lang", i), l.name(), on.then_some("check"), if on { BtnKind::Outline } else { BtnKind::Secondary }, BtnSize::Sm, t).on_click(cx.listener(move |this, _, _, cx| {
                crate::i18n::set(l);
                log::info!("language: {l:?}");
                this.update_settings(|s| s.language = l, cx);
                this.relabel_inputs(cx);
            })),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(22.))
        .child(div().flex().flex_col().gap(px(12.)).child(crate::ui::label(t!("外观"), t)).child(pick))
        .child(div().flex().flex_col().child(row(t!("界面语言"), None, langs, true, t)))
        .child(
            div()
                .flex()
                .flex_col()
                .child(row(
                    t!("新项目默认位置"),
                    Some(&t!("每个项目是一个文件夹，新建时默认放在这里（新建时也可以另选）：{dir}", dir = app.store.projects_dir.display())),
                    folder_controls(app, crate::core::store::Location::Projects, t, cx),
                    false,
                    t,
                ))
                .child(row(
                    t!("缓存"),
                    Some(&t!("缩略图、波形和预览文件，删掉会重新生成：{dir}", dir = app.store.cache_dir.display())),
                    folder_controls(app, crate::core::store::Location::Cache, t, cx),
                    false,
                    t,
                ))
                .child(row(t!("自动保存"), Some(t!("每次改动马上存进项目文件夹里的 .aicut 文件，不用手动保存")), div().text_size(px(12.)).text_color(t.text3).child(t!("已开启")), true, t)),
        )
}

fn ai_backend(app: &AicutApp, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let ai = app.ai();
    let field = |name: &str, body: Div| div().flex().flex_col().gap(px(6.)).child(crate::ui::label(name.to_string(), t)).child(body);
    let status = match &app.api_status {
        None => hint(ai.describe(), t),
        Some(Ok(m)) => div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(t.green).child(icon("check_circle", 14., t.green)).child(m.clone()),
        Some(Err(m)) => div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(t.amber).child(icon("alert", 14., t.amber)).child(m.clone()),
    };
    let env_note = std::env::var("AICUT_API_BASE").ok().filter(|v| !v.is_empty()).map(|v| t!("环境变量 AICUT_API_BASE={v} 正在生效，会覆盖这里的地址", v = v));
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t!("AICut 后端")))
                .child(hint(t!("素材理解、AI 初剪、配音、配乐、AI 补镜和参考片拆解都由后端完成。没连接时，生成初剪用本地规则（必用镜头优先、凑满时长，不写旁白）。"), t)),
        )
        .child(field(t!("后端地址"), crate::screens::assets_real::input_box(&app.inputs().api_base, 34., window, cx, t)))
        .child(field(t!("访问令牌"), crate::screens::assets_real::input_box(&app.inputs().api_token, 34., window, cx, t)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(button("test-api", t!("测试连接"), Some("link"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.test_backend(cx))))
                .child(status),
        )
        .when_some(env_note, |d, n| d.child(hint(n, t)))
}

fn human_bytes(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.1} GB", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.0} MB", n / 1e6)
    } else {
        format!("{:.0} KB", n / 1e3)
    }
}

fn library(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let ls = app.settings.library.clone();
    let items = app.lib.items();
    let missing = items.iter().filter(|i| i.missing).count();
    let owned = app.lib.lib.as_ref().map(|l| l.download_bytes()).unwrap_or(0);
    let mut usage = t!("{n} 条素材", n = items.len());
    if owned > 0 {
        usage.push_str(&t!("；下载和复制进来的文件占 {size}", size = human_bytes(owned)));
    }
    if missing > 0 {
        usage.push_str(&t!("；{missing} 条找不到文件", missing = missing));
    }
    let clean = if missing > 0 {
        button("s-lib-missing", t!("移除找不到文件的记录"), None, BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.lib_remove_missing(cx))).into_any_element()
    } else {
        div().into_any_element()
    };
    let price = app.online.pricing.as_ref().and_then(|p| p.quote("analyze", 1.)).map(|c| t!("按价格表扣积分（1 分钟的视频约 {c} 积分）", c = c)).unwrap_or_else(|| t!("按价格表扣积分").into());
    let auto_desc = if app.ai().is_remote() {
        t!("新导入、新下载的视频读完片段后自动分析，之后就能按画面搜到。{price}", price = price)
    } else {
        t!("需要先在「AI 与云端」里连接后端").to_string()
    };
    let mut auto = div().flex().flex_col().child(row(
        t!("导入后自动 AI 分析"),
        Some(&auto_desc),
        div().id("s-auto").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(switch(ls.auto_analyze, t)).on_click(cx.listener(|this, _, _, cx| this.update_settings(|s| s.library.auto_analyze = !s.library.auto_analyze, cx))),
        !ls.auto_analyze,
        t,
    ));
    if ls.auto_analyze {
        auto = auto.child(row(
            t!("每天最多自动分析"),
            Some(t!("超过以后不再自动分析，可以勾选后手动分析")),
            chips("s-daily", &[(t!("10 条"), 10), (t!("20 条"), 20), (t!("50 条"), 50), (t!("不限"), 0)], ls.auto_daily, t, cx, |s, v| s.library.auto_daily = v),
            true,
            t,
        ));
    }
    div()
        .flex()
        .flex_col()
        .child(row(t!("素材库位置"), Some(&app.store.library_dir.display().to_string()), folder_controls(app, crate::core::store::Location::Library, t, cx), false, t))
        .child(row(t!("占用"), Some(&usage), clean, false, t))
        .child(auto)
        .child(div().h(px(1.)).bg(t.pop_line))
        .child(row(
            t!("导入本地文件时"),
            Some(if ls.copy_local { t!("复制一份到「素材库\\本地导入」，原文件挪走或删掉也不影响") } else { t!("原地引用，不复制；原文件挪走后可以重新定位") }),
            chips("s-copy", &[(t!("原地引用"), false), (t!("复制进素材库"), true)], ls.copy_local, t, cx, |s, v| s.library.copy_local = v),
            false,
            t,
        ))
        .child(row(
            t!("同时下载"),
            Some(t!("抖音和正版素材同时下载几条")),
            chips("s-dl", &[(t!("1 条"), 1), (t!("2 条"), 2), (t!("3 条"), 3), (t!("5 条"), 5)], ls.downloads, t, cx, |s, v| s.library.downloads = v),
            true,
            t,
        ))
}

/// A switch that flips one setting.
fn toggle(id: &'static str, on: bool, f: fn(&mut crate::core::store::Settings), t: &Theme, cx: &mut Context<AicutApp>) -> gpui::Stateful<Div> {
    div().id(id).cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(switch(on, t)).on_click(cx.listener(move |this, _, _, cx| this.update_settings(f, cx)))
}

fn export(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    use crate::core::render::Resolution;
    let d = app.settings.export.clone();
    let dir = app.export_dir();
    div()
        .flex()
        .flex_col()
        .child(row(
            t!("导出位置"),
            Some(&match &app.settings.export_dir {
                Some(d) => d.display().to_string(),
                None => t!("每个项目文件夹里的「导出」").to_string(),
            }),
            div()
                .flex()
                .gap(px(8.))
                .child(button("s-ex-dir", t!("更改"), None, BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.choose_export_dir(cx))))
                .child(open_folder("s-ex-open", dir.clone(), t)),
            false,
            t,
        ))
        .child(row(
            t!("默认分辨率"),
            None,
            chips("s-ex-res", &[("720P", Resolution::P720), ("1080P", Resolution::P1080), ("4K", Resolution::P2160)], d.resolution, t, cx, |s, v| s.export.resolution = v),
            false,
            t,
        ))
        .child(row(t!("默认帧率"), None, chips("s-ex-fps", &[("24", 24u32), ("25", 25), ("30", 30), ("60", 60)], d.fps, t, cx, |s, v| s.export.fps = v), false, t))
        .child(row(t!("把旁白字幕烧录到画面"), None, toggle("s-ex-burn", d.burn_subs, |s| s.export.burn_subs = !s.export.burn_subs, t, cx), false, t))
        .child(row(t!("同时导出 SRT 字幕文件"), Some(t!("和视频放在一起，方便平台上传")), toggle("s-ex-srt", d.srt, |s| s.export.srt = !s.export.srt, t, cx), false, t))
        .child(row(t!("响度统一"), Some(t!("-14 LUFS（抖音 / TikTok 推荐）")), toggle("s-ex-loud", d.loudnorm, |s| s.export.loudnorm = !s.export.loudnorm, t, cx), false, t))
        .child(row(t!("编码"), Some(t!("H.264，自动用显卡加速，不支持时换成软件编码")), div(), true, t))
        .child(div().pt(px(12.)).child(hint(t!("导出弹窗里改过的选项会记下来，下次导出默认就是它们。"), t)))
}

fn keys(t: &Theme) -> Div {
    let group = |title: &str, list: &[(&str, &str)]| {
        let mut g = div().flex().flex_col().gap(px(2.)).child(div().pb(px(6.)).child(crate::ui::label(title.to_string(), t)));
        for (k, what) in list {
            g = g.child(
                div()
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.pop_line)
                    .text_size(px(13.))
                    .child(what.to_string())
                    .child(div().px(px(8.)).py(px(2.)).rounded(px(5.)).bg(t.pop_ctl).text_size(px(12.)).text_color(t.text2).child(k.to_string())),
            );
        }
        g
    };
    div()
        .flex()
        .flex_col()
        .gap(px(20.))
        .child(group(
            t!("剪辑"),
            &[
                (t!("空格"), t!("播放 / 暂停")),
                ("← / →", t!("上一帧 / 下一帧")),
                ("↑ / ↓", t!("上一个 / 下一个片段")),
                ("Ctrl + B", t!("在播放头处分割所选片段")),
                ("Ctrl + Shift + B", t!("合并主轨切点两侧的连续镜头")),
                ("Delete", t!("删除选中的片段")),
                ("Ctrl + Z", t!("撤销")),
                ("Ctrl + Shift + Z / Ctrl + Y", t!("重做")),
            ],
        ))
        .child(group(t!("参考片"), &[(t!("空格"), t!("播放 / 暂停")), ("← / →", t!("上一镜 / 下一镜"))]))
        .child(hint(t!("首版只能查看，不能修改。"), t))
}

fn about(app: &AicutApp, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    use crate::core::update::{self, Channel};
    use crate::update_ops::{human_mb, UpStatus};
    let mut version = format!("AICut {}", update::current());
    if let Some(c) = update::commit() {
        version.push_str(&t!("（{commit}）", commit = &c[..c.len().min(7)]));
    }
    let check = |label: &'static str| {
        button("s-up-check", label, Some("refresh"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.check_update(true, cx))).into_any_element()
    };
    let (desc, control) = match &app.up.status {
        UpStatus::Idle => (t!("检查服务器上有没有新版本").to_string(), check(t!("检查更新"))),
        UpStatus::Checking => (t!("正在检查…").to_string(), div().text_size(px(12.)).text_color(t.text2).child(t!("检查中")).into_any_element()),
        UpStatus::Latest(at) => {
            let mins = at.elapsed().as_secs() / 60;
            let when = if mins == 0 { t!("刚刚").to_string() } else { t!("{mins} 分钟前", mins = mins) };
            (t!("已经是最新版本（{when}检查）", when = when), check(t!("再检查一次")))
        }
        UpStatus::Available(o) => (
            notes_line(&t!("发现新版本 {version}", version = o.version), &o.notes),
            button("s-up-dl", t!("下载（{size}）", size = human_mb(o.size)), Some("download"), BtnKind::Primary, BtnSize::Sm, t)
                .on_click(cx.listener(|this, _, _, cx| this.download_update(cx)))
                .into_any_element(),
        ),
        UpStatus::Downloading(o) => (
            t!("正在下载 {version}：{pct}%", version = o.version, pct = app.up.percent()),
            button("s-up-cancel", t!("取消"), None, BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.cancel_update_download(cx))).into_any_element(),
        ),
        UpStatus::Ready(o, _) => (
            notes_line(&t!("新版本 {version} 已下载好，安装时 AICut 会关掉再自己打开（项目已自动保存）", version = o.version), &o.notes),
            button("s-up-install", t!("重启并安装"), Some("refresh"), BtnKind::Primary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.install_update(cx))).into_any_element(),
        ),
        UpStatus::Failed(e) => (e.clone(), check(t!("重试"))),
    };
    let up = app.settings.update.clone();
    div()
        .flex()
        .flex_col()
        .child(row(&version, Some(&desc), control, false, t))
        .child(row(
            t!("自动更新"),
            Some(if up.auto { t!("启动后和每隔几小时检查一次，有新版本就在后台下好；装不装由你点") } else { t!("只在你点「检查更新」时检查") }),
            div().id("s-up-auto").cursor_pointer().hover_anim(|d, p| d.opacity(1. - 0.32 * p)).child(switch(up.auto, t)).on_click(cx.listener(|this, _, _, cx| this.update_settings(|s| s.update.auto = !s.update.auto, cx))),
            false,
            t,
        ))
        .child(row(
            t!("更新通道"),
            Some(if up.channel == Channel::Beta { t!("内测版：每次构建都会推送，新功能先到，偶尔会有问题") } else { t!("正式版：只推送确认过的版本") }),
            chips("s-up-ch", &[(t!("正式版"), Channel::Stable), (t!("内测版"), Channel::Beta)], up.channel, t, cx, |s, v| s.update.channel = v),
            true,
            t,
        ))
}

/// "发现新版本 x：first line of the notes".
fn notes_line(head: &str, notes: &str) -> String {
    match notes.lines().map(str::trim).find(|l| !l.is_empty()) {
        Some(l) => t!("{head}：{notes}", head = head, notes = l.chars().take(80).collect::<String>()),
        None => head.to_string(),
    }
}

pub fn render(app: &AicutApp, cat: SettingsCat, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut nav = div().w(px(200.)).flex_none().flex().flex_col().gap(px(4.)).p(px(12.)).border_r_1().border_color(t.pop_line);
    for (i, (c, ic, name)) in cats().into_iter().enumerate() {
        let on = c == cat;
        let mut item = div()
            .id(("settings-cat", i))
            .h(px(38.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(8.))
            .text_size(px(13.))
            .text_color(if on { t.text } else { t.text2 })
            .cursor_pointer()
            .hover_fx(7., t.hover_tint)
            .on_click(cx.listener(move |this, _, _, cx| this.open(Overlay::Settings(c), cx)))
            .child(icon(ic, 16., if on { t.text } else { t.text2 }))
            .child(name);
        if on {
            item = item.bg(t.pop_ctl).font_weight(FontWeight::MEDIUM);
        }
        nav = nav.child(item);
    }
    let content = match cat {
        SettingsCat::General => general(app, t, cx),
        SettingsCat::Library => library(app, t, cx),
        SettingsCat::Export => export(app, t, cx),
        SettingsCat::Ai => ai_backend(app, window, t, cx),
        SettingsCat::Keys => keys(t),
        SettingsCat::About => about(app, t, cx),
    };
    let modal = div()
        .id("settings-modal")
        .occlude()
        .w(px(920.))
        .h(px(640.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(t.pop_bg)
        .border_1()
        .border_color(t.pop_line)
        .rounded(px(16.))
        .shadow_lg()
        .child(
            div()
                .h(px(56.))
                .flex_none()
                .px(px(24.))
                .flex()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(t.pop_line)
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(t!("设置")))
                .child(
                    div()
                        .id("settings-close")
                        .cursor_pointer().hover_fx(6., t.hover_tint)
                        .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::None, cx)))
                        .child(icon("x", 18., t.text3)),
                ),
        )
        .child(div().flex_1().min_h_0().flex().child(nav).child(div().id("settings-body").flex_1().min_w_0().min_h_0().overflow_y_scroll().px(px(32.)).py(px(20.)).child(content.w_full())));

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
        .child(
            div()
                .id("settings-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.open(Overlay::None, cx))),
        )
        .child(modal)
}
