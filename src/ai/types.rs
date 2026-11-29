#![allow(dead_code)]
//! Request / response bodies of the AICut backend API (v1). Documented in docs/后端接口.md.
//! Every field the client does not strictly need is optional so the backend can grow without breaking it.

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------- account

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Account {
    pub name: String,
    #[serde(default)]
    pub plan: String,
    #[serde(default)]
    pub plan_expires: Option<String>,
    #[serde(default)]
    pub credits: i64,
    /// Credits held by unfinished long tasks.
    #[serde(default)]
    pub frozen: i64,
}

// ---------------------------------------------------------------- 素材理解
// (most request types below are used once the matching feature is wired to the backend)

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnalyzeSegmentsRequest {
    pub asset: AssetInfo,
    /// "timeline": `segments` are time windows covering the file and the AI decides where to cut
    /// (docs/后端接口.md §2.1); absent: the segments are only described.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub segments: Vec<SegmentFrames>,
    /// Timeline mode: picture changes found on import (cuts near one land on it, frame-exact).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cuts: Vec<f64>,
    /// Low-bitrate mono audio of the whole file (base64 m4a), for speech transcription. Omitted when silent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_base64: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssetInfo {
    pub name: String,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SegmentFrames {
    pub id: String,
    pub start: f64,
    pub end: f64,
    /// JPEG frames, base64, long side 512 px: start, middle and end, plus one every 2 s in long segments.
    pub frames: Vec<String>,
    /// Timeline mode: when each frame is (seconds into the file).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct AnalyzeSegmentsResponse {
    pub segments: Vec<SegmentInsight>,
    /// One paragraph about the whole file.
    #[serde(default)]
    pub summary: String,
    /// Everything said, with times relative to the file.
    #[serde(default)]
    pub transcript: Vec<TranscriptLine>,
    /// Model version, stored with the results.
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub credits_used: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct TranscriptLine {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SegmentInsight {
    pub id: String,
    /// Short name shown on the card, e.g. 「热水沿滤杯绕圈注入」.
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// What is said in this segment, if anything.
    #[serde(default)]
    pub transcript: Option<String>,
    /// 景别: 远景 / 全景 / 中景 / 近景 / 特写.
    #[serde(default)]
    pub shot: String,
    /// 运镜: 固定 / 推 / 拉 / 摇 / 跟 …
    #[serde(default)]
    pub camera: String,
    /// 人物: 「无」「1 人，露脸」…
    #[serde(default)]
    pub people: String,
    /// Text seen in the picture.
    #[serde(default)]
    pub ocr: String,
    /// Watermark / logo and where; empty = none.
    #[serde(default)]
    pub watermark: String,
    /// 清晰 / 模糊 / 抖动 / 过暗
    #[serde(default)]
    pub quality: String,
    /// 用途建议: 开场 / 产品特写 / 使用场景 / 空镜 / 收尾
    #[serde(default, rename = "use")]
    pub use_hint: String,
    /// Timeline mode: where the AI put this segment in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
}

// ---------------------------------------------------------------- 初剪规划

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlanCutRequest {
    pub brief: BriefPayload,
    pub segments: Vec<SegmentPayload>,
    /// When cutting after a reference video: its shot structure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<ReferenceAnalysis>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BriefPayload {
    pub product: String,
    pub selling_points: Vec<String>,
    pub audience: String,
    pub platforms: Vec<String>,
    pub duration: u32,
    /// "9:16" | "1:1" | "16:9"
    pub aspect: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SegmentPayload {
    pub id: String,
    pub asset_id: String,
    pub asset_name: String,
    pub start: f64,
    pub end: f64,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// 必用镜头: must appear in the cut.
    pub pinned: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PlanCutResponse {
    pub clips: Vec<PlannedClip>,
    #[serde(default)]
    pub voice: Vec<PlannedLine>,
    /// Suggested music style for 配乐, e.g. 「轻快原声」.
    #[serde(default)]
    pub music_style: Option<String>,
    #[serde(default)]
    pub credits_used: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PlannedClip {
    pub segment_id: String,
    pub src_in: f64,
    pub src_out: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PlannedLine {
    pub text: String,
    /// Position on the cut's timeline (seconds).
    pub start: f64,
}

// ---------------------------------------------------------------- 配音 / 改写

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SynthesizeRequest {
    pub text: String,
    /// Voice id from the backend, e.g. "zh_female_natural".
    pub voice: String,
    pub speed: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SynthesizeResponse {
    /// MP3 or WAV, base64.
    pub audio_base64: String,
    pub format: String,
    pub duration: f64,
    #[serde(default)]
    pub credits_used: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShortenRequest {
    pub text: String,
    pub max_seconds: f64,
    pub voice: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ShortenResponse {
    pub text: String,
    pub estimated_seconds: f64,
    #[serde(default)]
    pub credits_used: i64,
}

// ---------------------------------------------------------------- 配乐

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MusicRequest {
    pub style: String,
    pub duration: f64,
    pub count: u32,
    /// Where the video will be used, so the backend can check the license, e.g. ["抖音","TikTok"] + "商品推广".
    pub platforms: Vec<String>,
    pub usage: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MusicResponse {
    pub tracks: Vec<MusicTrackInfo>,
    #[serde(default)]
    pub credits_used: i64,
    /// Shown next to 「再生成」 before the user clicks it.
    #[serde(default)]
    pub credits_per_track: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MusicTrackInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub bpm: Option<u32>,
    #[serde(default)]
    pub instruments: String,
    pub url: String,
    pub license: License,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct License {
    /// true only once the backend has confirmed the license covers `usage` on `platforms`.
    /// The client shows 「可商用」 only when this is true.
    pub confirmed: bool,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub licensee: String,
    #[serde(default)]
    pub allowed: Vec<String>,
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default)]
    pub term: String,
    #[serde(default)]
    pub certificate_url: Option<String>,
}

// ---------------------------------------------------------------- AI 补镜 / 长任务

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FillShotRequest {
    /// What the shot should show, e.g. 「杯口蒸汽升起特写，微距，0.5× 慢放」.
    pub description: String,
    pub duration: f64,
    pub aspect: String,
    /// Frames of the user's own footage so the result matches product and light (base64 JPEG).
    pub style_frames: Vec<String>,
    /// Frame of the reference shot being imitated, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_frame: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TaskCreated {
    pub task_id: String,
    #[serde(default)]
    pub credits_estimated: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TaskStatus {
    pub task_id: String,
    /// "queued" | "running" | "succeeded" | "failed"
    pub status: String,
    #[serde(default)]
    pub progress: f32,
    /// For AI 补镜: the generated video.
    #[serde(default)]
    pub result_url: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub credits_used: i64,
}

// ---------------------------------------------------------------- 参考片拆解

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReferenceRequest {
    /// Share link from 抖音 / TikTok …
    pub url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ReferenceAnalysis {
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub platform: String,
    pub duration: f64,
    pub shots: Vec<ReferenceShot>,
    #[serde(default)]
    pub voice: Vec<PlannedLine>,
    /// Low-res copy of the video for the in-app player, if the backend could fetch it.
    #[serde(default)]
    pub preview_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ReferenceShot {
    pub start: f64,
    pub end: f64,
    /// 开场 / 亮相 / 卖点 / 收尾 …
    pub role: String,
    pub description: String,
}

// ---------------------------------------------------------------- 价格 (13)

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Pricing {
    #[serde(default)]
    pub credit_yuan: f64,
    #[serde(default)]
    pub items: Vec<PriceItem>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PriceItem {
    pub code: String,
    #[serde(default)]
    pub name: String,
    /// 「分钟」「次」「条」…
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub price: f64,
    #[serde(default)]
    pub min_charge: f64,
    #[serde(default)]
    pub free_daily: i64,
    #[serde(default)]
    pub round_up: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Free uses left today (when there is a daily allowance).
    #[serde(default)]
    pub free_left: Option<i64>,
}

fn yes() -> bool {
    true
}

impl Pricing {
    pub fn item(&self, code: &str) -> Option<&PriceItem> {
        self.items.iter().find(|i| i.code == code)
    }
    /// Credits for `qty` units (docs/后端接口.md 13): free allowance first, whole units when `round_up`,
    /// rounded up to whole credits, at least `min_charge`. None = the item is switched off.
    pub fn quote(&self, code: &str, qty: f64) -> Option<i64> {
        let it = self.item(code)?;
        if !it.enabled {
            return None;
        }
        let qty = if it.round_up { qty.ceil() } else { qty };
        let free = it.free_left.unwrap_or(0).max(0) as f64;
        let paid = (qty - free).max(0.);
        if paid <= 0. {
            return Some(0);
        }
        Some(((paid * it.price).ceil()).max(it.min_charge.ceil()) as i64)
    }
}

// ---------------------------------------------------------------- 网上视频 (9 关键词搜索, 18 链接解析)

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct VideoAuthor {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub followers: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct VideoStats {
    #[serde(default)]
    pub plays: i64,
    #[serde(default)]
    pub likes: i64,
    #[serde(default)]
    pub comments: i64,
    #[serde(default)]
    pub shares: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct VideoLicense {
    pub name: String,
    #[serde(default)]
    pub url: String,
}

/// Where to fetch the file: straight from the platform's CDN with these headers, until `expires_at`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct VideoDownload {
    pub url: String,
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub quality: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct OnlineVideo {
    /// "douyin" | "pexels"
    pub source: String,
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author: VideoAuthor,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub cover_url: String,
    #[serde(default)]
    pub stats: Option<VideoStats>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub license: Option<VideoLicense>,
    #[serde(default)]
    pub download: Option<VideoDownload>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LinkResolveRequest {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// "default" | "original"
    pub quality: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ResolvedLink {
    pub input: String,
    pub ok: bool,
    #[serde(default)]
    pub video: Option<OnlineVideo>,
    #[serde(default)]
    pub error: Option<ErrorDetail>,
    /// e.g. 原画质拿不到，已改用默认画质
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LinkResolveResponse {
    pub items: Vec<ResolvedLink>,
    #[serde(default)]
    pub credits_used: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VideoSearchRequest {
    /// "douyin" | "stock"
    pub source: String,
    pub query: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days: Option<u32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub duration: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub orientation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VideoSearchResponse {
    pub items: Vec<OnlineVideo>,
    #[serde(default)]
    pub next_page: Option<u32>,
    #[serde(default)]
    pub credits_used: i64,
    #[serde(default)]
    pub cached: bool,
}

// ---------------------------------------------------------------- errors

/// Error body the backend returns with a non-2xx status: `{"error": {"code": "...", "message": "..."}}`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ErrorDetail {
    /// e.g. "unauthorized", "insufficient_credits", "unreadable_link", "rate_limited"
    pub code: String,
    #[serde(default)]
    pub message: String,
}
