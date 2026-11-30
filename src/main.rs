//! AICut — Windows desktop AI video editor (front end, mock data).
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

// first: `t!` (interface language) is used by every module below
#[macro_use]
mod i18n;
mod ai;
mod app;
mod assets;
mod core;
mod cursor;
mod dock;
mod editor_ops;
mod analysis_ops;
mod library_ops;
mod online_ops;
mod perf;
mod project_ops;
mod prompt_cut;
mod reference_ops;
mod screens;
mod source_ops;
mod theme;
mod update_ops;
mod ui;
mod widgets;

use gpui::{prelude::*, px, size, App, Application, Bounds, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions};

use app::{AicutApp, Focus, HomeTab, Overlay, Page, SettingsCat, SideTab};
use theme::ThemeMode;

/// `--theme light|dark`, `--screen home|projects|library|settings…|avatar|tasks|analyze` (workflow pages need a project: `--open-latest`)
/// (used by CI to screenshot specific screens).
fn parse_args() -> (Option<ThemeMode>, Page, Overlay) {
    let args: Vec<String> = std::env::args().collect();
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).map(|s| s.as_str());
    let mode = match get("--theme") {
        Some("light") => Some(ThemeMode::Light),
        Some("dark") => Some(ThemeMode::Dark),
        _ => None,
    };
    let (page, overlay) = match get("--screen").unwrap_or("home") {
        "projects" => (Page::Home(HomeTab::Projects), Overlay::None),
        "library" => (Page::Home(HomeTab::Library), Overlay::None),
        "home" => (Page::Home(HomeTab::Home), Overlay::None),
        "settings" => (Page::Home(HomeTab::Home), Overlay::Settings(SettingsCat::General)),
        "settings-ai" => (Page::Home(HomeTab::Home), Overlay::Settings(SettingsCat::Ai)),
        "settings-library" => (Page::Home(HomeTab::Home), Overlay::Settings(SettingsCat::Library)),
        "settings-export" => (Page::Home(HomeTab::Home), Overlay::Settings(SettingsCat::Export)),
        "settings-keys" => (Page::Home(HomeTab::Home), Overlay::Settings(SettingsCat::Keys)),
        "settings-about" => (Page::Home(HomeTab::Home), Overlay::Settings(SettingsCat::About)),
        "avatar" => (Page::Home(HomeTab::Home), Overlay::AvatarMenu),
        "tasks" => (Page::Home(HomeTab::Library), Overlay::Tasks),
        "analyze" => (Page::Home(HomeTab::Library), Overlay::None),
        _ => (Page::Home(HomeTab::Home), Overlay::None),
    };
    (mode, page, overlay)
}

fn main() {
    env_logger::init();
    perf::start_sampler();
    let (mode, page, overlay) = parse_args();
    // `--lang en`: this run in English (screenshots, CI); the saved choice is not changed
    let lang_flag = std::env::args().skip_while(|a| a != "--lang").nth(1).map(|l| if l.starts_with("en") { i18n::Lang::En } else { i18n::Lang::Zh });
    let screen = std::env::args().skip_while(|a| a != "--screen").nth(1).unwrap_or_default();
    // `--import a.mp4 b.jpg …` creates a project with these files (used by CI to exercise the real pipeline).
    let import: Option<Vec<std::path::PathBuf>> = {
        let a: Vec<String> = std::env::args().collect();
        a.iter().position(|x| x == "--import").map(|i| a[i + 1..].iter().take_while(|x| !x.starts_with("--")).map(Into::into).collect())
    };
    Application::new().with_assets(assets::Assets).run(move |cx: &mut App| {
        widgets::text_input::bind_keys(cx);
        screens::editor_real::bind_keys(cx);
        screens::reference_real::bind_keys(cx);
        screens::assets_real::bind_keys(cx);
        // `--size 1366x728`: open at another size (CI checks small laptop screens).
        let (w, h) = std::env::args()
            .skip_while(|a| a != "--size")
            .nth(1)
            .and_then(|s| s.split_once('x').and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))))
            .unwrap_or((1440., 900.));
        let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
        cx.open_window(
            WindowOptions {
                // `--perf-play` runs while someone may be typing elsewhere: it must not take their keys
                focus: !std::env::args().any(|a| a == "--perf-play"),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("AICut".into()), appears_transparent: true, traffic_light_position: None }),
                window_decorations: Some(WindowDecorations::Client),
                window_min_size: Some(size(px(1180.), px(680.))),
                app_id: Some("ai.aicut.client".into()),
                ..Default::default()
            },
            move |window, cx| {
                cursor::install(window);
                cx.new(|cx| {
                    let mut app = AicutApp::new(mode, page, overlay, cx.focus_handle());
                    if let Some(l) = lang_flag {
                        i18n::set(l);
                    }
                    // 「跟随系统」: start in Windows' mode and follow its changes. Decided before init(), which
                    // gives the text inputs their colours (light text on a light page otherwise).
                    if mode.is_none() && app.settings.theme == "system" {
                        app.follow_system = true;
                        app.mode = app::mode_of(window.appearance());
                    }
                    app.init(cx);
                    let sub = cx.observe_window_appearance(window, |this: &mut AicutApp, window, cx| this.appearance_changed(window, cx));
                    app.subs.push(sub);
                    if let Some(paths) = import.clone() {
                        app.import_paths(paths, cx);
                    }
                    // `--lib-import a.mp4 folder …`: import into the 素材库 only; `--lib-search <prompt>`: search it (CI).
                    let all: Vec<String> = std::env::args().collect();
                    if let Some(i) = all.iter().position(|x| x == "--lib-import") {
                        let paths: Vec<std::path::PathBuf> = all[i + 1..].iter().take_while(|x| !x.starts_with("--")).map(Into::into).collect();
                        app.lib_import(paths, false, cx);
                        app.go(Page::Home(HomeTab::Library), cx);
                    }
                    // `--link-import <share text> [--link-import-now]`, `--find <keywords> [--find-stock] [--find-pick N]` (CI)
                    if let Some(text) = all.iter().position(|x| x == "--link-import").and_then(|i| all.get(i + 1)).cloned() {
                        app.go(Page::Home(HomeTab::Library), cx);
                        app.open_link_import(cx);
                        app.online.link.auto = all.iter().any(|x| x == "--link-import-now");
                        app.inputs().link_text.clone().update(cx, |i, cx| i.set_text(text.clone(), cx));
                        app.link_text_changed(text, cx);
                    }
                    if let Some(q) = all.iter().position(|x| x == "--find").and_then(|i| all.get(i + 1)).cloned() {
                        app.go(Page::Home(HomeTab::Library), cx);
                        app.open_find(all.iter().any(|x| x == "--find-stock"), cx);
                        app.online.find.auto_pick = all.iter().position(|x| x == "--find-pick").and_then(|i| all.get(i + 1)).and_then(|n| n.parse().ok()).unwrap_or(0);
                        app.inputs().find_query.clone().update(cx, |i, cx| i.set_text(q, cx));
                        app.run_find(false, cx);
                    }
                    // `--screen analyze`: the AI 分析 confirmation for every item; `--lib-analyze-all`: confirm it right away (CI)
                    if screen == "analyze" || all.iter().any(|x| x == "--lib-analyze-all") {
                        let ids: Vec<String> = app.lib.items().iter().map(|i| i.id().to_string()).collect();
                        app.ask_analyze(ids, cx);
                        if all.iter().any(|x| x == "--lib-analyze-all") {
                            app.confirm_analyze(cx);
                        }
                    }
                    if all.iter().any(|x| x == "--lib-select") {
                        // the newest video (so `--lib-play` has something to play)
                        let it = app.lib.items().iter().find(|i| i.asset.kind == crate::core::model::AssetKind::Video && i.asset.is_ready()).or(app.lib.items().first());
                        let pick = it.map(|i| (i.id().to_string(), i.asset.duration));
                        app.lib.sel = pick.as_ref().map(|p| p.0.clone());
                        if let Some((id, d)) = pick.filter(|_| all.iter().any(|x| x == "--lib-play")) {
                            app.lib_play(&id, 0., d, cx);
                        }
                    }
                    if let Some(q) = all.iter().position(|x| x == "--lib-search").and_then(|i| all.get(i + 1)).cloned() {
                        app.go(Page::Home(HomeTab::Library), cx);
                        app.inputs().lib_search.clone().update(cx, |i, cx| i.set_text(q.clone(), cx));
                        app.lib_search_now(q, cx);
                        // `--lib-extract N`: tick the first N results and extract them into the newest project (CI)
                        if let Some(n) = all.iter().position(|x| x == "--lib-extract").and_then(|i| all.get(i + 1)).and_then(|n| n.parse::<usize>().ok()) {
                            let hits: Vec<_> = app.lib.hits.iter().take(n).cloned().collect();
                            let pid = app.projects.first().map(|p| p.id.clone());
                            app.extract_hits(hits, pid, cx);
                        }
                    }
                    // `--update-now`: check for an update right away, download it and install it without asking (CI);
                    // `--screen settings-about` shows the result.
                    if all.iter().any(|x| x == "--update-now") {
                        app.up.install_when_ready = all.iter().any(|x| x == "--update-install");
                        app.check_update(true, cx);
                    }
                    // a project file double-clicked in Explorer (installer: .aicut opens with AICut)
                    if let Some(f) = all.iter().skip(1).find(|a| !a.starts_with("--") && a.to_lowercase().ends_with(".aicut")) {
                        app.open_project_path(std::path::Path::new(f), cx);
                    }
                    // `--open-project <folder>`: open a project folder (CI)
                    if let Some(f) = all.iter().position(|x| x == "--open-project").and_then(|i| all.get(i + 1)) {
                        app.open_project_path(std::path::Path::new(f), cx);
                    }
                    // `--new-project-dialog`: show 新建宣传片 (CI screenshot)
                    if all.iter().any(|x| x == "--new-project-dialog") {
                        app.new_project(cx);
                    }
                    // `--open-latest [--generate]`: reopen the most recent project (and plan a first cut) — used by CI.
                    let flags: Vec<String> = std::env::args().collect();
                    // `--perf-play` (AICUT_PERF=1, with --import or --open-latest): what people do, timed on a real
                    // machine with nobody at the keyboard (the window does not take the focus) — once the video is
                    // analysed: play the 原片, stop, cut three times while stopped, play and cut twice while playing,
                    // then make a first cut if there is none, play the 成片, split a clip, play again, quit.
                    if flags.iter().any(|f| f == "--perf-play") {
                        cx.spawn(async move |this, cx| {
                            let ms = |n: u64| std::time::Duration::from_millis(n);
                            let step = |what: &str| log::info!("perf-play: {what}");
                            for _ in 0..600 {
                                cx.background_executor().timer(ms(1000)).await;
                                let ready = this.update(cx, |app, _| {
                                    app.project.as_ref().is_some_and(|p| p.assets.iter().any(|a| a.kind == crate::core::model::AssetKind::Video && a.is_ready() && !a.segments.is_empty()))
                                });
                                if ready.unwrap_or(false) {
                                    break;
                                }
                            }
                            cx.background_executor().timer(ms(3000)).await;
                            this.update(cx, |app, cx| {
                                let seg = app.project.as_ref().and_then(|p| {
                                    p.assets.iter().find(|a| a.kind == crate::core::model::AssetKind::Video && !a.segments.is_empty()).map(|a| a.segments[0].id.clone())
                                });
                                if let Some(id) = seg {
                                    app.work(Focus::Source, cx);
                                    app.src_select(&id, cx);
                                }
                                step(&format!("原片 play ({} segments)", app.src_asset().map_or(0, |a| a.segments.len())));
                                app.src_play(cx);
                            })
                            .ok();
                            cx.background_executor().timer(ms(8000)).await;
                            this.update(cx, |app, cx| {
                                step("原片 stop");
                                app.src_toggle_play(cx);
                            })
                            .ok();
                            cx.background_executor().timer(ms(3000)).await;
                            for t in [3.3, 9.7, 15.1] {
                                this.update(cx, |app, cx| {
                                    step(&format!("cut at {t} (stopped)"));
                                    app.src_seek(t, cx);
                                    app.src_split(cx);
                                })
                                .ok();
                                cx.background_executor().timer(ms(2500)).await;
                            }
                            this.update(cx, |app, cx| {
                                step("原片 play again");
                                app.src_play(cx);
                            })
                            .ok();
                            for _ in 0..2 {
                                cx.background_executor().timer(ms(3000)).await;
                                this.update(cx, |app, cx| {
                                    step(&format!("cut at {:.1} (playing)", app.src.playhead));
                                    app.src_split(cx);
                                })
                                .ok();
                            }
                            cx.background_executor().timer(ms(3000)).await;
                            this.update(cx, |app, cx| {
                                step("原片 stop");
                                app.src_toggle_play(cx);
                            })
                            .ok();
                            cx.background_executor().timer(ms(3000)).await;
                            let empty = this.update(cx, |app, _| app.project.as_ref().is_none_or(|p| p.timeline.clips.is_empty())).unwrap_or(true);
                            if empty {
                                this.update(cx, |app, cx| {
                                    step("first cut");
                                    app.generate_cut(cx)
                                })
                                .ok();
                                for _ in 0..40 {
                                    cx.background_executor().timer(ms(1000)).await;
                                    if this.update(cx, |app, _| app.project.as_ref().is_some_and(|p| !p.timeline.clips.is_empty())).unwrap_or(false) {
                                        break;
                                    }
                                }
                                cx.background_executor().timer(ms(3000)).await;
                            }
                            for round in ["first", "after a split"] {
                                if round == "after a split" {
                                    this.update(cx, |app, cx| {
                                        app.set_playhead(1.5, cx);
                                        step("成片 split at 1.5");
                                        app.split_at_playhead(cx);
                                    })
                                    .ok();
                                    cx.background_executor().timer(ms(3000)).await;
                                }
                                this.update(cx, |app, cx| {
                                    app.work(Focus::Edit, cx);
                                    app.set_playhead(0., cx);
                                    step(&format!("成片 play, {round} ({} clips)", app.project.as_ref().map_or(0, |p| p.timeline.clips.len())));
                                    if !app.is_playing() {
                                        app.toggle_play(cx);
                                    }
                                })
                                .ok();
                                cx.background_executor().timer(ms(8000)).await;
                                this.update(cx, |app, cx| {
                                    step("成片 stop");
                                    if app.is_playing() {
                                        app.toggle_play(cx);
                                    }
                                })
                                .ok();
                                cx.background_executor().timer(ms(3000)).await;
                            }
                            step("done");
                            cx.update(|cx| cx.quit()).ok();
                        })
                        .detach();
                    }
                    if flags.iter().any(|f| f == "--open-latest") {
                        if let Some(id) = app.projects.first().map(|p| p.id.clone()) {
                            app.open_project(&id, cx);
                            if flags.iter().any(|f| f == "--generate") {
                                app.generate_cut(cx);
                            } else if app.project.as_ref().is_some_and(|p| !p.timeline.clips.is_empty()) {
                                app.work(Focus::Edit, cx);
                            }
                            // `--music <file>`: lay a local music file under the timeline (CI covers the mix).
                            if let Some(m) = flags.iter().position(|f| f == "--music").and_then(|i| flags.get(i + 1)) {
                                app.set_music(std::path::PathBuf::from(m), cx);
                            }
                            // `--reference <file>`: take a local video apart as the reference (CI); `--ref-generate`: build the
                            // cut from the saved reference.
                            if let Some(r) = flags.iter().position(|f| f == "--reference").and_then(|i| flags.get(i + 1)) {
                                app.work(Focus::Reference, cx);
                                app.set_reference_file(std::path::PathBuf::from(r), cx);
                            }
                            // `--ref-link <url>`: read a reference link through the backend; `--ai-fill <n>`: AI 补镜 for shot n
                            // (skips the credits confirmation — tests only).
                            if let Some(u) = flags.iter().position(|f| f == "--ref-link").and_then(|i| flags.get(i + 1)).cloned() {
                                app.work(Focus::Reference, cx);
                                app.inputs().ref_link.clone().update(cx, |i, cx| i.set_text(u, cx));
                                app.read_reference_link(cx);
                            }
                            if let Some(n) = flags.iter().position(|f| f == "--ai-fill").and_then(|i| flags.get(i + 1)).and_then(|n| n.parse::<usize>().ok()) {
                                app.work(Focus::Reference, cx);
                                app.ref_select(n.saturating_sub(1), cx);
                                app.start_ai_fill(cx);
                            }
                            if flags.iter().any(|f| f == "--extracts") {
                                app.asset_tab = 1;
                                app.side_tab = SideTab::Assets;
                                app.work(Focus::Source, cx);
                            }
                            // `--prompt-cut "行1|行2|…" [--prompt-cut-all] [--prompt-cut-go]`: 按提示词出初剪 with these lines
                            // (searching the whole library), and cut it (CI).
                            if let Some(text) = flags.iter().position(|f| f == "--prompt-cut").and_then(|i| flags.get(i + 1)).cloned() {
                                let go = flags.iter().any(|f| f == "--prompt-cut-go");
                                app.side_tab = SideTab::Brief;
                                app.work(Focus::Source, cx);
                                let whole = flags.iter().any(|f| f == "--prompt-cut-all");
                                cx.defer_in(window, move |this, window, cx| {
                                    this.pc.whole_library = whole;
                                    this.open_prompt_cut(window, cx);
                                    let lines: Vec<String> = text.split('|').map(|l| l.trim().to_string()).collect();
                                    while this.pc.lines.len() < lines.len() {
                                        this.add_prompt_line(None, false, window, cx);
                                    }
                                    for (i, l) in lines.iter().enumerate() {
                                        let input = this.pc.lines[i].input.clone();
                                        input.update(cx, |inp, cx| inp.set_text(l.clone(), cx));
                                        this.pc.lines[i].text = l.clone();
                                    }
                                    this.prompt_recompute();
                                    if go {
                                        this.generate_prompt_cut(cx);
                                    }
                                    cx.notify();
                                });
                            }
                            if flags.iter().any(|f| f == "--ref-page") {
                                app.work(Focus::Reference, cx);
                            }
                            if flags.iter().any(|f| f == "--ref-generate") {
                                app.generate_from_reference(cx);
                            }
                            // `--ed-search <q> [--ed-search-all]`: the editor's footage panel searching by picture (CI).
                            if let Some(q) = flags.iter().position(|f| f == "--ed-search").and_then(|i| flags.get(i + 1)).cloned() {
                                app.work(Focus::Edit, cx);
                                app.ed.search_whole = flags.iter().any(|f| f == "--ed-search-all");
                                app.inputs().ed_search.clone().update(cx, |i, cx| i.set_text(q.clone(), cx));
                                app.ed_search_changed(q, cx);
                                // `--ed-search-add`: put the first result after the selected clip
                                if flags.iter().any(|f| f == "--ed-search-add") {
                                    app.ed_use_hit(0, false, cx);
                                }
                            }
                            // `--voice-all`: 配音 for every narration line without audio (CI, with the mock backend).
                            if flags.iter().any(|f| f == "--voice-all") {
                                app.work(Focus::Edit, cx);
                                let ids: Vec<String> = app.project.as_ref().map(|p| p.timeline.voice.iter().filter(|v| v.audio.is_none()).map(|v| v.id.clone()).collect()).unwrap_or_default();
                                app.voice_lines(ids, cx);
                            }
                            // `--ed-tab N`: open the properties tab N (1 画面, 2 速度与声音); `--ed-look`: give the first clip a
                            // look (whole picture, 推镜, 暖色, 1.5×) and show it; `--ed-select-all`: select every clip (CI).
                            if let Some(n) = flags.iter().position(|f| f == "--ed-tab").and_then(|i| flags.get(i + 1)).and_then(|n| n.parse::<usize>().ok()) {
                                app.work(Focus::Edit, cx);
                                app.ed.prop_tab = n.min(2);
                            }
                            if flags.iter().any(|f| f == "--ed-look") {
                                app.work(Focus::Edit, cx);
                                app.select_clip(0, cx);
                                app.set_look("调整画面", cx, |l| {
                                    l.fit = crate::core::model::Fit::Fit;
                                    l.motion = crate::core::model::Motion::PushIn;
                                    l.filter = crate::core::model::Filter::Warm;
                                    l.speed = 1.5;
                                });
                                app.ed.prop_tab = 1;
                            }
                            // `--ed-transition`: 叠化 at the first cut, shown in the properties pane (CI)
                            if flags.iter().any(|f| f == "--ed-transition") {
                                app.work(Focus::Edit, cx);
                                app.set_transition(1, Some(crate::core::model::Transition { kind: crate::core::model::TransitionKind::Dissolve, dur: 0.8 }), false, cx);
                                app.pick_transition(1, cx);
                            }
                            // `--ed-text`: a title and a price tag on the timeline, the price tag selected (CI)
                            if flags.iter().any(|f| f == "--ed-text") {
                                app.work(Focus::Edit, cx);
                                app.set_playhead(0.3, cx);
                                app.add_text(crate::core::model::TextStyle::Title, cx);
                                app.set_text_content("周末上山 咖啡也不将就".into(), cx);
                                app.set_playhead(0.6, cx);
                                app.add_text(crate::core::model::TextStyle::Price, cx);
                                app.set_text_content("到手价 ¥99".into(), cx);
                                let i = app.ed.sel_text;
                                if let Some(i) = i {
                                    app.pick_text(i, cx);
                                }
                            }
                            // `--ed-subtitles`: the 字幕 tab with yellow outlined subtitles and the safe area shown (CI)
                            if flags.iter().any(|f| f == "--ed-subtitles") {
                                app.work(Focus::Edit, cx);
                                app.set_subtitle("字幕样式", cx, |s| s.look = crate::core::model::SubtitleLook::Yellow);
                                app.ed.prop_tab = 3;
                                app.ed.safe_area = true;
                                if let Some(v) = app.project.as_ref().and_then(|p| p.timeline.voice.first()).map(|v| v.start + 0.1) {
                                    app.set_playhead(v, cx);
                                }
                            }
                            // `--ed-pip`: the first clip's picture on two 画中画 tracks and its sound on an audio track (CI)
                            if flags.iter().any(|f| f == "--ed-pip") {
                                app.work(Focus::Edit, cx);
                                if let Some(c) = app.project.as_ref().and_then(|p| p.timeline.clips.first().cloned()) {
                                    let len = (c.src_out - c.src_in).min(4.);
                                    app.add_placed(true, c.asset_id.clone(), c.src_in, c.src_in + len, 0.5, Some(1), cx);
                                    app.add_placed(true, c.asset_id.clone(), c.src_in, c.src_in + len * 0.6, 2.0, Some(2), cx);
                                    app.add_placed(false, c.asset_id.clone(), c.src_in, c.src_in + len, 1.0, Some(1), cx);
                                }
                            }
                            if flags.iter().any(|f| f == "--ed-select-all") {
                                app.work(Focus::Edit, cx);
                                app.select_all(cx);
                            }
                            // `--play`: start preview playback in the editor (CI screenshot of a live frame).
                            if flags.iter().any(|f| f == "--play") {
                                app.start_play(cx);
                            }
                            // `--export`: open the export dialog and start right away (CI end-to-end).
                            if flags.iter().any(|f| f == "--export") {
                                app.open_export(cx);
                                app.start_export(cx);
                            }
                        }
                    }
                    app
                })
            },
        )
        .expect("failed to open the AICut window");
        cx.activate(true);
    });
}
