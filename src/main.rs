//! AICut — Windows desktop AI video editor (front end, mock data).
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod assets;
mod screens;
mod theme;
mod ui;

use gpui::{prelude::*, px, size, App, Application, Bounds, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions};

use app::{AicutApp, HomeTab, Overlay, Page, SettingsCat, Step};
use theme::ThemeMode;

/// `--theme light|dark`, `--screen home|projects|assets|reference|reference-adopted|editor|export|settings|avatar`
/// (used by CI to screenshot specific screens).
fn parse_args() -> (ThemeMode, Page, Overlay, bool) {
    let args: Vec<String> = std::env::args().collect();
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).map(|s| s.as_str());
    let mode = if get("--theme") == Some("light") { ThemeMode::Light } else { ThemeMode::Dark };
    let (page, overlay) = match get("--screen").unwrap_or("home") {
        "projects" => (Page::Home(HomeTab::Projects), Overlay::None),
        "assets" => (Page::Workflow(Step::Assets), Overlay::None),
        "reference" | "reference-adopted" => (Page::Workflow(Step::Reference), Overlay::None),
        "editor" => (Page::Workflow(Step::Editor), Overlay::None),
        "export" => (Page::Workflow(Step::Export), Overlay::None),
        "settings" => (Page::Home(HomeTab::Home), Overlay::Settings(SettingsCat::General)),
        "avatar" => (Page::Home(HomeTab::Home), Overlay::AvatarMenu),
        _ => (Page::Home(HomeTab::Home), Overlay::None),
    };
    let adopted = get("--screen") == Some("reference-adopted");
    (mode, page, overlay, adopted)
}

fn main() {
    env_logger::init();
    let (mode, page, overlay, adopted) = parse_args();
    Application::new().with_assets(assets::Assets).run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("AICut".into()), appears_transparent: true, traffic_light_position: None }),
                window_decorations: Some(WindowDecorations::Client),
                window_min_size: Some(size(px(1280.), px(800.))),
                app_id: Some("ai.aicut.client".into()),
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| {
                    let mut app = AicutApp::new(mode, page, overlay);
                    app.gap_adopted = adopted;
                    app
                })
            },
        )
        .expect("failed to open the AICut window");
        cx.activate(true);
    });
}
