//! 设置 modal (design: 07 设置 · *). 常规 is live (theme switch works); other categories follow.

use gpui::{div, prelude::*, px, Context, Div, FontWeight, IntoElement, MouseButton, Rgba, Window};

use crate::app::{AicutApp, Overlay, SettingsCat};
use crate::theme::{Theme, ThemeMode};
use crate::ui::{button, hint, icon, BtnKind, BtnSize};

const CATS: [(SettingsCat, &str, &str); 7] = [
    (SettingsCat::General, "cpu", "常规"),
    (SettingsCat::Edit, "scissors", "剪辑"),
    (SettingsCat::Ai, "sparkles", "AI 与云端"),
    (SettingsCat::Export, "download", "导出"),
    (SettingsCat::Perf, "hdd", "性能"),
    (SettingsCat::Keys, "type", "快捷键"),
    (SettingsCat::About, "info", "关于 AICut"),
];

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
    let left = match desc {
        Some(d) => div().flex().flex_col().gap(px(4.)).child(title.to_string()).child(hint(d.to_string(), t)),
        None => div().child(title.to_string()),
    };
    let mut r = div().min_h(px(56.)).flex().items_center().justify_between().gap(px(16.)).child(left).child(control);
    if !last {
        r = r.border_b_1().border_color(t.pop_line);
    }
    r
}

fn select(value: &str, w: f32, t: &Theme) -> Div {
    div()
        .w(px(w))
        .h(px(34.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_between()
        .rounded(px(8.))
        .bg(t.pop_ctl)
        .text_size(px(12.))
        .child(value.to_string())
        .child(icon("chev_down", 14., t.text3))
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
    let opts: [(&str, Option<ThemeMode>); 3] = [("深色", Some(ThemeMode::Dark)), ("浅色", Some(ThemeMode::Light)), ("跟随系统", None)];
    let mut pick = div().flex().gap(px(12.));
    for (i, (name, mode)) in opts.into_iter().enumerate() {
        let on = mode == Some(app.mode);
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
            .cursor_pointer()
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
        if let Some(m) = mode {
            card = card.on_click(cx.listener(move |this, _, _, cx| this.set_mode(m, cx)));
        }
        pick = pick.child(card);
    }
    div()
        .flex()
        .flex_col()
        .gap(px(22.))
        .child(div().flex().flex_col().gap(px(12.)).child(crate::ui::label("外观", t)).child(pick))
        .child(
            div()
                .flex()
                .flex_col()
                .child(row("界面语言", None, select("简体中文", 180., t), false, t))
                .child(row("项目保存位置", Some("D:\\AICut 作品"), button("s-path", "更改", None, BtnKind::Secondary, BtnSize::Sm, t), false, t))
                .child(row("缓存", Some("预览和代理文件占用 3.2 GB"), button("s-cache", "清理缓存", None, BtnKind::Secondary, BtnSize::Sm, t), false, t))
                .child(row("自动保存", None, select("每 1 分钟", 180., t), false, t))
                .child(row("启动时打开上次的项目", None, switch(true, t), false, t))
                .child(row("有新版本时提醒我", None, switch(true, t), true, t)),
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
    let env_note = std::env::var("AICUT_API_BASE").ok().filter(|v| !v.is_empty()).map(|v| format!("环境变量 AICUT_API_BASE={v} 正在生效，会覆盖这里的地址"));
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("AICut 后端"))
                .child(hint("素材理解、AI 初剪、配音、配乐、AI 补镜和参考片拆解都由后端完成。没连接时，生成初剪用本地规则（必用镜头优先、凑满时长，不写旁白）。", t)),
        )
        .child(field("后端地址", crate::screens::assets_real::input_box(&app.inputs().api_base, 34., window, cx, t)))
        .child(field("访问令牌", crate::screens::assets_real::input_box(&app.inputs().api_token, 34., window, cx, t)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(button("test-api", "测试连接", Some("link"), BtnKind::Secondary, BtnSize::Sm, t).on_click(cx.listener(|this, _, _, cx| this.test_backend(cx))))
                .child(status),
        )
        .when_some(env_note, |d, n| d.child(hint(n, t)))
        .child(div().h(px(1.)).bg(t.pop_line))
        .child(hint("接口约定见程序目录下的「后端接口.md」：GET /v1/account、POST /v1/cut/plan、/v1/analyze/segments、/v1/voice/synthesize、/v1/voice/shorten、/v1/music/generate、/v1/shots/fill、/v1/reference/analyze、GET /v1/tasks/{id}。", t))
}

pub fn render(app: &AicutApp, cat: SettingsCat, window: &Window, t: &Theme, cx: &mut Context<AicutApp>) -> Div {
    let mut nav = div().w(px(200.)).flex_none().flex().flex_col().gap(px(4.)).p(px(12.)).border_r_1().border_color(t.pop_line);
    for (i, (c, ic, name)) in CATS.into_iter().enumerate() {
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
            .hover(|s| s.bg(t.pop_ctl))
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
        SettingsCat::Ai => ai_backend(app, window, t, cx),
        _ => div().text_color(t.text2).child("这个分类的设置项在下一个版本实现。"),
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
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("设置"))
                .child(
                    div()
                        .id("settings-close")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.open(Overlay::None, cx)))
                        .child(icon("x", 18., t.text3)),
                ),
        )
        .child(div().flex_1().min_h_0().flex().child(nav).child(div().flex_1().px(px(32.)).py(px(20.)).child(content)));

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
