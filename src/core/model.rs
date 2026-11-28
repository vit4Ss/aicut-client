//! Project data model. Saved as `project.json` inside each project folder.

use std::path::PathBuf;

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

pub const PROJECT_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub id: String,
    pub name: String,
    pub created: DateTime<Local>,
    pub modified: DateTime<Local>,
    #[serde(default)]
    pub brief: Brief,
    #[serde(default)]
    pub assets: Vec<Asset>,
    /// Segment ids the user marked as 必用镜头.
    #[serde(default)]
    pub pinned: Vec<String>,
    #[serde(default)]
    pub timeline: Timeline,
    /// Finished exports, newest last.
    #[serde(default)]
    pub exports: Vec<ExportRecord>,
    /// 参考片复刻: the reference video's shot structure and how each shot is filled.
    #[serde(default)]
    pub reference: Option<Reference>,
    /// 提取的片段: ranges taken from the 素材库 by prompt search (docs/产品设计.md 7.0.5).
    #[serde(default)]
    pub extracts: Vec<Extract>,
}

/// A range of one asset the user extracted into the project. Nothing is copied or re-encoded.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Extract {
    pub id: String,
    /// Project asset id.
    pub asset_id: String,
    pub start: f64,
    pub end: f64,
    /// What the segment shows (AI description or segment label) when it was extracted.
    #[serde(default)]
    pub label: String,
    /// The prompt it was found with, empty when added by hand.
    #[serde(default)]
    pub prompt: String,
    pub time: DateTime<Local>,
}

impl Extract {
    pub fn duration(&self) -> f64 {
        (self.end - self.start).max(0.)
    }
}

/// A reference video taken apart into shots. Only its rhythm, shots and camera language are used; the cut is
/// made from the user's own footage (and AI shots they accept).
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Reference {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    /// 「本地视频」, 「抖音」, …
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub link: Option<String>,
    /// Local copy for the player: the imported file, or the backend's preview download.
    #[serde(default)]
    pub video: Option<PathBuf>,
    pub duration: f64,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub has_audio: bool,
    pub shots: Vec<RefShot>,
    /// The reference's narration (backend analysis only), for timing; never copied into the cut.
    #[serde(default)]
    pub voice: Vec<RefLine>,
    /// The backend described each shot; false = local analysis (rhythm only).
    #[serde(default)]
    pub described: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RefShot {
    pub start: f64,
    pub end: f64,
    /// 开场 / 亮相 / 卖点 / 收尾 …; empty when unknown.
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub thumb: Option<PathBuf>,
    /// What plays here in the user's cut.
    #[serde(default)]
    pub fill: Option<ShotFill>,
}

impl RefShot {
    pub fn duration(&self) -> f64 {
        (self.end - self.start).max(0.)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ShotFill {
    pub asset_id: String,
    #[serde(default)]
    pub segment_id: Option<String>,
    pub src_in: f64,
    pub src_out: f64,
    /// Chosen by the user: re-matching keeps it.
    #[serde(default)]
    pub locked: bool,
    /// An AI-generated shot the user accepted.
    #[serde(default)]
    pub ai: bool,
}

impl ShotFill {
    pub fn duration(&self) -> f64 {
        (self.src_out - self.src_in).max(0.)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RefLine {
    pub text: String,
    pub start: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExportRecord {
    pub path: PathBuf,
    pub time: DateTime<Local>,
    /// e.g. "1080P · 30fps"
    pub spec: String,
    pub size_bytes: u64,
    pub duration: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Brief {
    pub product: String,
    pub selling_points: Vec<String>,
    pub audience: String,
    pub platforms: Vec<String>,
    /// Target length in seconds.
    pub duration: u32,
    pub aspect: Aspect,
}

impl Default for Brief {
    fn default() -> Self {
        Self {
            product: String::new(),
            selling_points: Vec::new(),
            audience: String::new(),
            platforms: vec!["抖音".into(), "TikTok".into()],
            duration: 15,
            aspect: Aspect::Portrait,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aspect {
    Portrait,
    Square,
    Landscape,
}

impl Aspect {
    pub const ALL: [Aspect; 3] = [Aspect::Portrait, Aspect::Square, Aspect::Landscape];
    pub fn label(self) -> &'static str {
        match self {
            Aspect::Portrait => "9:16",
            Aspect::Square => "1:1",
            Aspect::Landscape => "16:9",
        }
    }
    /// Output size at 1080p.
    #[allow(dead_code)] // used by the exporter (next version)
    pub fn size_1080(self) -> (u32, u32) {
        match self {
            Aspect::Portrait => (1080, 1920),
            Aspect::Square => (1080, 1080),
            Aspect::Landscape => (1920, 1080),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetKind {
    Video,
    Image,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AssetStatus {
    /// Waiting to be analysed.
    Queued,
    /// Reading file info, extracting frames, finding shot boundaries. Progress 0..=1.
    Analyzing(f32),
    Ready,
    Error(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Asset {
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    pub kind: AssetKind,
    pub status: AssetStatus,
    #[serde(default)]
    pub size_bytes: u64,
    /// Seconds; 0 for images.
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: f64,
    #[serde(default)]
    pub has_audio: bool,
    /// Poster frame (cached jpg).
    #[serde(default)]
    pub poster: Option<PathBuf>,
    /// Evenly spaced frames for the filmstrip.
    #[serde(default)]
    pub filmstrip: Vec<PathBuf>,
    /// Audio waveform image (transparent PNG), if the file has sound.
    #[serde(default)]
    pub waveform: Option<PathBuf>,
    #[serde(default)]
    pub segments: Vec<Segment>,
    /// Generated by AI 补镜. Only used where the user adopted it; exports label it 「AI 生成」.
    #[serde(default)]
    pub ai: bool,
    /// The 素材库 item this asset comes from (None = belongs to this project only, e.g. AI 补镜 results).
    /// The library owns the analysis; the project keeps a copy that is refreshed when the project opens.
    #[serde(default)]
    pub lib: Option<String>,
}

impl Asset {
    pub fn is_ready(&self) -> bool {
        self.status == AssetStatus::Ready
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Segment {
    pub id: String,
    pub asset_id: String,
    pub start: f64,
    pub end: f64,
    /// Short label; local analysis names it 「片段 N」, AI analysis describes the picture in a few words.
    pub label: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub thumb: Option<PathBuf>,
    // ---- AI analysis (empty until the segment is analysed; docs/产品设计.md 7.0.3)
    /// One sentence about the picture.
    #[serde(default)]
    pub description: String,
    /// 景别: 远景 / 全景 / 中景 / 近景 / 特写.
    #[serde(default)]
    pub shot: String,
    /// 运镜: 固定 / 推 / 拉 / 摇 / 跟 …
    #[serde(default)]
    pub camera: String,
    /// 人物: 「无」, 「1 人，露脸」 …
    #[serde(default)]
    pub people: String,
    /// Text seen in the picture.
    #[serde(default)]
    pub ocr: String,
    /// Watermark or logo and where, empty = none.
    #[serde(default)]
    pub watermark: String,
    /// 清晰 / 模糊 / 抖动 / 过暗
    #[serde(default)]
    pub quality: String,
    /// 用途建议: 开场 / 产品特写 / 使用场景 / 空镜 / 收尾
    #[serde(default)]
    pub use_hint: String,
    /// What is said during the segment.
    #[serde(default)]
    pub transcript: String,
}

impl Segment {
    pub fn duration(&self) -> f64 {
        (self.end - self.start).max(0.)
    }
    /// AI analysis has described this segment.
    pub fn described(&self) -> bool {
        !self.description.is_empty()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Timeline {
    pub clips: Vec<Clip>,
    #[serde(default)]
    pub voice: Vec<VoiceLine>,
    #[serde(default)]
    pub music: Option<MusicTrack>,
}

impl Timeline {
    pub fn duration(&self) -> f64 {
        self.clips.iter().map(|c| c.duration()).sum()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clip {
    pub id: String,
    pub asset_id: String,
    /// Source in/out points in seconds (for images: 0..duration).
    pub src_in: f64,
    pub src_out: f64,
    #[serde(default)]
    pub locked: bool,
    /// Produced by AI 补镜 rather than the user's own footage.
    #[serde(default)]
    pub ai: bool,
    /// Put here or changed by an AI step (生成初剪, 按提示词出初剪, 换镜头…) and not reviewed yet: the
    /// timeline marks it until the user keeps it or edits it by hand.
    #[serde(default)]
    pub by_ai: bool,
}

impl Clip {
    pub fn duration(&self) -> f64 {
        (self.src_out - self.src_in).max(0.)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VoiceLine {
    pub id: String,
    /// Position on the timeline in seconds.
    pub start: f64,
    pub text: String,
    /// Spoken length in seconds (estimated until a voice file exists).
    pub duration: f64,
    #[serde(default)]
    pub audio: Option<PathBuf>,
    /// Written or changed by AI (生成初剪, AI 改短) and not reviewed yet.
    #[serde(default)]
    pub by_ai: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MusicTrack {
    pub name: String,
    pub path: Option<PathBuf>,
    /// Volume in dB applied under narration.
    #[serde(default)]
    pub duck_db: f32,
}

/// What the project list shows without loading every asset.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ProjectSummary {
    pub id: String,
    /// 素材库 item ids this project uses.
    pub libs: Vec<String>,
    pub name: String,
    pub dir: PathBuf,
    pub modified: DateTime<Local>,
    pub cover: Option<PathBuf>,
    pub asset_count: usize,
    pub duration: f64,
    pub aspect: Aspect,
}

/// Short id: timestamp + counter, sortable and unique within a session.
pub fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}{}{:04x}", Local::now().format("%y%m%d%H%M%S"), n & 0xffff)
}

pub fn kind_for_path(path: &std::path::Path) -> Option<AssetKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mov" | "m4v" | "mkv" | "avi" | "webm" | "mts" | "m2ts" | "flv" | "wmv" | "3gp" => Some(AssetKind::Video),
        "jpg" | "jpeg" | "png" | "webp" | "bmp" | "heic" => Some(AssetKind::Image),
        "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" => Some(AssetKind::Audio),
        _ => None,
    }
}

/// Human-friendly "今天 14:32 / 昨天 18:05 / 11月21日".
pub fn friendly_time(t: &DateTime<Local>) -> String {
    let today = Local::now().date_naive();
    let d = t.date_naive();
    if d == today {
        format!("今天 {}", t.format("%H:%M"))
    } else if today.pred_opt() == Some(d) {
        format!("昨天 {}", t.format("%H:%M"))
    } else {
        format!("{}月{}日", t.format("%-m"), t.format("%-d"))
    }
}

pub fn fmt_duration(secs: f64) -> String {
    let s = secs.round() as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}
