//! 任务中心 (docs/产品设计.md 6.13): downloads and AI analyses that run in the background, survive a restart
//! (saved in the library database) and are kept for 7 days.

use chrono::{DateTime, Duration, Local};
use serde::{Deserialize, Serialize};

use super::library::{License, Source};
use super::model::new_id;
use crate::ai::types::OnlineVideo;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskKind {
    Download,
    Analyze,
}

impl TaskKind {
    pub fn label(self) -> &'static str {
        match self {
            TaskKind::Download => t!("下载"),
            TaskKind::Analyze => t!("AI 分析"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TaskState {
    Queued,
    Running(f32),
    Done,
    Failed(String),
    Canceled,
}

impl TaskState {
    pub fn active(&self) -> bool {
        matches!(self, TaskState::Queued | TaskState::Running(_))
    }
}

/// What a download fetches and how the result is filed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DownloadJob {
    pub source: Source,
    pub video: OnlineVideo,
    /// "default" | "original"
    #[serde(default)]
    pub quality: String,
    pub license: License,
    /// Add the result to this project when done.
    #[serde(default)]
    pub project: Option<String>,
    /// Automatic retries used.
    #[serde(default)]
    pub retries: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub kind: TaskKind,
    pub title: String,
    pub state: TaskState,
    /// Second line: 「下载中 62% · 18.4 / 29.6 MB」, 「完成 · 分出 11 个片段」 …
    #[serde(default)]
    pub detail: String,
    pub created: DateTime<Local>,
    #[serde(default)]
    pub finished: Option<DateTime<Local>>,
    #[serde(default)]
    pub credits_est: i64,
    #[serde(default)]
    pub credits_used: i64,
    #[serde(default)]
    pub refunded: bool,
    /// The library item analysed, or the one a download produced.
    #[serde(default)]
    pub item: Option<String>,
    #[serde(default)]
    pub download: Option<DownloadJob>,
}

impl Task {
    pub fn download(job: DownloadJob) -> Self {
        let title = if job.video.title.trim().is_empty() { t!("{source} 作品 {id}", source = job.source.label(), id = job.video.id) } else { job.video.title.clone() };
        Task {
            id: new_id("t"),
            kind: TaskKind::Download,
            title,
            state: TaskState::Queued,
            detail: String::new(),
            created: Local::now(),
            finished: None,
            credits_est: 0,
            credits_used: 0,
            refunded: false,
            item: None,
            download: Some(job),
        }
    }

    pub fn analyze(item: &str, title: &str, credits_est: i64) -> Self {
        Task {
            id: new_id("t"),
            kind: TaskKind::Analyze,
            title: title.to_string(),
            state: TaskState::Queued,
            detail: String::new(),
            created: Local::now(),
            finished: None,
            credits_est,
            credits_used: 0,
            refunded: false,
            item: Some(item.to_string()),
            download: None,
        }
    }

    pub fn finish(&mut self, state: TaskState) {
        self.state = state;
        self.finished = Some(Local::now());
    }

    /// Finished more than 7 days ago.
    pub fn expired(&self) -> bool {
        self.finished.is_some_and(|f| Local::now() - f > Duration::days(7))
    }

    /// Same online work.
    pub fn same_work(&self, source: Source, id: &str) -> bool {
        self.download.as_ref().is_some_and(|d| d.source == source && d.video.id == id)
    }
}

/// Load saved tasks: unfinished ones queue again, week-old ones are dropped. Newest first.
pub fn restore(rows: Vec<String>) -> (Vec<Task>, Vec<String>) {
    let mut keep = Vec::new();
    let mut drop = Vec::new();
    for row in rows {
        let Ok(mut t) = serde_json::from_str::<Task>(&row) else { continue };
        if t.expired() {
            drop.push(t.id);
            continue;
        }
        if matches!(t.state, TaskState::Running(_)) {
            t.state = TaskState::Queued;
        }
        keep.push(t);
    }
    keep.sort_by(|a, b| b.created.cmp(&a.created));
    (keep, drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_requeues_and_expires() {
        let job = DownloadJob { source: Source::Douyin, video: OnlineVideo { source: "douyin".into(), id: "7438".into(), title: "周末上山".into(), ..Default::default() }, quality: "default".into(), license: License::Unconfirmed, project: None, retries: 0 };
        let mut running = Task::download(job.clone());
        running.state = TaskState::Running(0.4);
        let mut old = Task::download(job);
        old.finish(TaskState::Done);
        old.finished = Some(Local::now() - Duration::days(8));
        let analyze = Task::analyze("a1", "冲煮实拍 B.mp4", 2);
        let rows = vec![serde_json::to_string(&running).unwrap(), serde_json::to_string(&old).unwrap(), serde_json::to_string(&analyze).unwrap(), "broken".into()];
        let (keep, drop) = restore(rows);
        assert_eq!(drop, [old.id.clone()]);
        assert_eq!(keep.len(), 2);
        let r = keep.iter().find(|t| t.id == running.id).unwrap();
        assert_eq!(r.state, TaskState::Queued);
        assert!(r.same_work(Source::Douyin, "7438"));
        assert!(!r.same_work(Source::Stock, "7438"));
        assert_eq!(r.title, "周末上山");
    }
}
