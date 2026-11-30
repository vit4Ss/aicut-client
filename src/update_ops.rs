//! 自动更新 on the app: check after start and every few hours, download in the background, then 「重启安装」.
//! Nothing installs without the user's click (except `--update-now`, used by CI).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::Context;

use crate::app::AicutApp;
use crate::core::update::{self, Offer};

/// First check this long after start, then every CHECK_EVERY.
const FIRST_CHECK: Duration = Duration::from_secs(8);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum UpStatus {
    #[default]
    Idle,
    Checking,
    /// No newer build (when the check finished).
    Latest(Instant),
    Available(Offer),
    Downloading(Offer),
    Ready(Offer, PathBuf),
    Failed(String),
}

#[derive(Default)]
pub struct UpdateState {
    pub status: UpStatus,
    /// (done, total) bytes of the running download.
    pub progress: Arc<Mutex<(u64, u64)>>,
    cancel: Arc<AtomicBool>,
    /// Install as soon as the download is ready (CI: `--update-now`).
    pub install_when_ready: bool,
    timer_started: bool,
}

impl UpdateState {
    pub fn percent(&self) -> u32 {
        let (d, t) = *self.progress.lock().unwrap();
        if t == 0 {
            0
        } else {
            ((d as f64 / t as f64) * 100.).min(100.) as u32
        }
    }
}

pub fn human_mb(bytes: u64) -> String {
    format!("{:.0} MB", (bytes as f64 / (1 << 20) as f64).max(1.))
}

impl AicutApp {
    fn update_dir(&self) -> PathBuf {
        self.store.cache_dir.join("updates")
    }

    /// Background checks: shortly after start, then every few hours, while 自动更新 is on.
    pub fn start_update_timer(&mut self, cx: &mut Context<Self>) {
        if self.up.timer_started {
            return;
        }
        self.up.timer_started = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIRST_CHECK).await;
            loop {
                let go = this
                    .update(cx, |app, cx| {
                        if app.settings.update.auto {
                            app.check_update(false, cx);
                        }
                    })
                    .is_ok();
                if !go {
                    return;
                }
                cx.background_executor().timer(CHECK_EVERY).await;
            }
        })
        .detach();
    }

    /// Ask the server for a newer build. `manual`: from 「检查更新」, so say what happened either way.
    pub fn check_update(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(self.up.status, UpStatus::Checking | UpStatus::Downloading(_)) {
            return;
        }
        if let UpStatus::Ready(..) = self.up.status {
            if !manual {
                return; // already downloaded; waiting for 「重启安装」
            }
        }
        let Some(server) = update::server(&self.settings.api.base_url) else {
            if manual {
                self.up.status = UpStatus::Failed(t!("没有更新服务器：先在「AI 与云端」里连接 AICut 后端").into());
                cx.notify();
            }
            return;
        };
        let channel = self.settings.update.channel;
        self.up.status = UpStatus::Checking;
        cx.notify();
        let task = cx.background_executor().spawn(async move { update::check(&server, channel) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            this.update(cx, |app, cx| {
                match r {
                    Ok(None) => {
                        app.up.status = UpStatus::Latest(Instant::now());
                        // an old download is of no use now
                        update::clean(&app.update_dir(), None);
                    }
                    Ok(Some(offer)) => {
                        log::info!("update available: {} ({})", offer.version, offer.channel);
                        let auto = app.settings.update.auto || app.up.install_when_ready;
                        app.up.status = UpStatus::Available(offer);
                        if auto {
                            app.download_update(cx);
                        }
                    }
                    Err(e) => {
                        log::warn!("update check: {e:#}");
                        app.up.status = if manual { UpStatus::Failed(format!("{e:#}")) } else { UpStatus::Idle };
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Download the offered build (resumes a broken download) and check it.
    pub fn download_update(&mut self, cx: &mut Context<Self>) {
        let UpStatus::Available(offer) = self.up.status.clone() else { return };
        self.up.status = UpStatus::Downloading(offer.clone());
        *self.up.progress.lock().unwrap() = (0, offer.size);
        self.up.cancel = Arc::new(AtomicBool::new(false));
        let (progress, cancel, dir) = (self.up.progress.clone(), self.up.cancel.clone(), self.update_dir());
        let o = offer.clone();
        let task = cx.background_executor().spawn(async move {
            let r = update::download(&o, &dir, &|d, t| *progress.lock().unwrap() = (d, t), &cancel);
            if let Ok(p) = &r {
                update::clean(&dir, Some(p));
            }
            r
        });
        // repaint the percentage while it runs
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let running = this.update(cx, |app, cx| {
                cx.notify();
                matches!(app.up.status, UpStatus::Downloading(_))
            });
            if !running.unwrap_or(false) {
                return;
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let r = task.await;
            this.update(cx, |app, cx| {
                match r {
                    Ok(path) => {
                        app.up.status = UpStatus::Ready(offer.clone(), path);
                        if app.up.install_when_ready {
                            return app.install_update(cx);
                        }
                        app.show_install_notice(&offer, cx);
                    }
                    Err(e) if app.up.cancel.load(Ordering::Relaxed) => {
                        let _ = e;
                        app.up.status = UpStatus::Available(offer);
                    }
                    Err(e) => {
                        log::warn!("update download: {e:#}");
                        app.up.status = UpStatus::Failed(t!("新版本没下载成功：{e}", e = format!("{e:#}")));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        self.up.cancel.store(true, Ordering::Relaxed);
        cx.notify();
    }

    fn show_install_notice(&mut self, offer: &Offer, cx: &mut Context<Self>) {
        let id = self.notice.as_ref().map(|n| n.id + 1).unwrap_or(1);
        self.notice = Some(crate::project_ops::Notice {
            text: t!("新版本 {v} 已经下载好了", v = offer.version),
            error: false,
            tasks: false,
            install: true,
            id,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(15)).await;
            this.update(cx, |app, cx| {
                if app.notice.as_ref().is_some_and(|n| n.id == id) {
                    app.notice = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// 「重启安装」: run the downloaded installer silently and quit; it starts AICut again when done.
    pub fn install_update(&mut self, cx: &mut Context<Self>) {
        let UpStatus::Ready(offer, path) = self.up.status.clone() else { return };
        if self.xp.is_running() {
            return self.notify_user(t!("正在导出，导出完再安装更新"), true, cx);
        }
        match update::install(&path) {
            Ok(()) => {
                log::info!("installing {} from {}", offer.version, path.display());
                self.persist_settings();
                cx.quit();
            }
            Err(e) => {
                self.up.status = UpStatus::Failed(format!("{e:#}"));
                self.notify_user(t!("更新没装上：{e}", e = format!("{e:#}")), true, cx);
            }
        }
    }
}
