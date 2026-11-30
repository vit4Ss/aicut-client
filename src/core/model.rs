//! Project data model. Saved as JSON in the local database (aicut.db, see store.rs); a project's own files
//! (配音, AI 补镜…) live in its folder.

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

impl Project {
    /// 比例「原始」: give the frame the shape of the first main-track clip's picture (as turned). True when it
    /// changed.
    pub fn follow_aspect(&mut self) -> bool {
        if !self.brief.aspect_auto {
            return false;
        }
        let Some(c) = self.timeline.clips.first() else { return false };
        let Some(a) = self.assets.iter().find(|a| a.id == c.asset_id) else { return false };
        let (w, h) = if c.look.turns % 2 == 1 { (a.height, a.width) } else { (a.width, a.height) };
        match Aspect::of(w, h) {
            Some(x) if x != self.brief.aspect => {
                self.brief.aspect = x;
                true
            }
            _ => false,
        }
    }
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
    /// 比例「原始」(new projects, like 剪映): the frame takes the shape of the first clip on the main track.
    /// Choosing a ratio turns it off. Projects from before keep the ratio they had.
    #[serde(default)]
    pub aspect_auto: bool,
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
            aspect_auto: true,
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
    /// The ratio nearest to a picture of `w`×`h` (none when the size is not known yet).
    pub fn of(w: u32, h: u32) -> Option<Aspect> {
        if w == 0 || h == 0 {
            return None;
        }
        let r = w as f64 / h as f64;
        Some(if r < 0.8 {
            Aspect::Portrait
        } else if r > 1.25 {
            Aspect::Landscape
        } else {
            Aspect::Square
        })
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
    /// Shot changes found on import (seconds): frame-exact for short videos, at keyframes for long ones.
    /// Nothing is cut at import; these are where 「按画面变化自动切」 cuts, what AI analysis aligns its cuts
    /// to, and where boundaries snap on the 原片时间线.
    #[serde(default)]
    pub cuts: Vec<f64>,
    /// How the segments came about (older imports were cut by picture changes).
    #[serde(default = "CutBy::legacy")]
    pub cut_by: CutBy,
    /// Version of the import analysis that made this record (`media::IMPORT_VERSION`; 0 = before imports
    /// stopped cutting, 0.12.60 and older).
    #[serde(default)]
    pub import_v: u32,
    /// A video read quickly on import and usable already, whose pictures (filmstrip / keyframes), waveform and
    /// picture changes are still being made in the background (`media::analyze_details`).
    #[serde(default)]
    pub details_pending: bool,
}

/// How an asset's segments were made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CutBy {
    /// Not cut: one segment, the whole file (what an import gives).
    #[default]
    Whole,
    /// 按画面变化自动切 (local).
    Scene,
    /// AI analysis chose the segments.
    Ai,
    /// Cut by hand on the 原片时间线.
    Hand,
}

impl CutBy {
    fn legacy() -> Self {
        CutBy::Scene
    }

    pub fn label(self) -> &'static str {
        match self {
            CutBy::Whole => t!("整条，未切分"),
            CutBy::Scene => t!("按画面变化切分"),
            CutBy::Ai => t!("AI 切分"),
            CutBy::Hand => t!("手动切分"),
        }
    }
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
    /// 文字轨: titles, price tags, selling points drawn over the picture.
    #[serde(default)]
    pub texts: Vec<TextItem>,
    /// How the narration subtitles look (属性面板 · 字幕).
    #[serde(default)]
    pub subtitle: SubtitleStyle,
    /// 画中画: pictures over the main track, each at its own time on track 1, 2… (higher is on top).
    #[serde(default)]
    pub overlays: Vec<Placed>,
    /// 音频轨: sounds under the main track (音乐, 音效, 分离出的声音) on track 1, 2….
    #[serde(default)]
    pub sounds: Vec<Placed>,
    /// 静音 / 隐藏 / 锁定 per track, by key: "main", "text", "voice", "music", "pip1"…, "audio1"….
    #[serde(default)]
    pub tracks: std::collections::BTreeMap<String, TrackState>,
    /// 联动 switched off: items on the other tracks stay where they are when main clips move.
    #[serde(default)]
    pub unlinked: bool,
    /// 封面 for the export.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<Cover>,
    /// 字幕 of the footage's own speech.
    #[serde(default)]
    pub captions: Vec<Caption>,
}

/// 字体 for text: Windows' Chinese fonts (other systems use their CJK font).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextFont {
    #[default]
    YaHei,
    Hei,
    Song,
    Kai,
    Fang,
}

impl TextFont {
    pub const ALL: [TextFont; 5] = [TextFont::YaHei, TextFont::Hei, TextFont::Song, TextFont::Kai, TextFont::Fang];

    pub fn label(self) -> &'static str {
        match self {
            TextFont::YaHei => t!("雅黑"),
            TextFont::Hei => t!("黑体"),
            TextFont::Song => t!("宋体"),
            TextFont::Kai => t!("楷体"),
            TextFont::Fang => t!("仿宋"),
        }
    }

    /// The font's name for drawing on screen.
    pub fn family(self) -> &'static str {
        match self {
            TextFont::YaHei => "Microsoft YaHei",
            TextFont::Hei => "SimHei",
            TextFont::Song => "SimSun",
            TextFont::Kai => "KaiTi",
            TextFont::Fang => "FangSong",
        }
    }

    /// Its file in C:\Windows\Fonts (bold YaHei for 雅黑).
    pub fn windows_file(self) -> &'static str {
        match self {
            TextFont::YaHei => "msyhbd.ttc",
            TextFont::Hei => "simhei.ttf",
            TextFont::Song => "simsun.ttc",
            TextFont::Kai => "simkai.ttf",
            TextFont::Fang => "simfang.ttf",
        }
    }
}

/// 文字动画: fade, slide moving left / right / up / down, or 打字机 (letters one after another; 入场 only).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAnim {
    #[default]
    None,
    Fade,
    Left,
    Right,
    Up,
    Down,
    Type,
}

/// 字幕 of what is said in the footage (识别原声 or 导入 SRT), drawn like the narration subtitles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Caption {
    pub id: String,
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// A clip placed at a time on a track other than the main one: 画中画 (a picture over the main track) or a
/// sound under it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub id: String,
    pub asset_id: String,
    /// Track 1, 2…, counting away from the main track.
    #[serde(default = "first_track")]
    pub track: u8,
    /// Where it starts on the timeline (seconds).
    pub start: f64,
    pub src_in: f64,
    pub src_out: f64,
    /// Speed, sound and (画中画) picture settings, as on main clips; fit / zoom / pan / motion do not apply.
    #[serde(default)]
    pub look: ClipLook,
    /// 画中画: centre of the picture as shares of the frame, and its width as a share of the frame's width.
    #[serde(default = "half")]
    pub x: f64,
    #[serde(default = "half")]
    pub y: f64,
    #[serde(default = "pip_width")]
    pub scale: f64,
}

fn first_track() -> u8 {
    1
}
fn pip_width() -> f64 {
    0.5
}

impl Placed {
    pub fn new(asset_id: &str, track: u8, start: f64, src_in: f64, src_out: f64) -> Self {
        Self { id: new_id("p"), asset_id: asset_id.to_string(), track: track.max(1), start: start.max(0.), src_in, src_out, look: ClipLook::default(), x: 0.5, y: 0.5, scale: 0.5 }
    }

    /// Timeline seconds it lasts (its source part at its speed).
    pub fn duration(&self) -> f64 {
        ((self.src_out - self.src_in) / self.look.speed()).max(0.)
    }

    pub fn end(&self) -> f64 {
        self.start + self.duration()
    }
}

/// 静音 / 隐藏 / 锁定 of a whole track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackState {
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub locked: bool,
}

/// 封面: a frame of the cut (its time on the timeline) or a picture file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cover {
    Frame(f64),
    Image(PathBuf),
}

/// Track keys for TrackState.
pub fn pip_key(track: u8) -> String {
    format!("pip{track}")
}
pub fn audio_key(track: u8) -> String {
    format!("audio{track}")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleLook {
    /// 黑底白字 (a translucent plate)
    #[default]
    Plate,
    /// 描边白字
    Outline,
    /// 黄字描边
    Yellow,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitleStyle {
    pub look: SubtitleLook,
    /// Size on top of the default (1 = 3.4% of the frame height).
    pub scale: f64,
    /// Top of the first line, as a share of the frame height.
    pub y: f64,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self { look: SubtitleLook::Plate, scale: 1., y: 0.74 }
    }
}

/// Text presets for 带货 videos.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextStyle {
    /// 大字标题: big white text with a dark outline.
    #[default]
    Title,
    /// 价格贴: white on a red plate.
    Price,
    /// 卖点条: dark text on a yellow plate.
    Point,
    /// 普通文字: smaller white text with an outline.
    Plain,
}

impl TextStyle {
    pub fn label(self) -> &'static str {
        match self {
            TextStyle::Title => t!("大字标题"),
            TextStyle::Price => t!("价格贴"),
            TextStyle::Point => t!("卖点条"),
            TextStyle::Plain => t!("普通文字"),
        }
    }
    /// Font size as a share of the frame height.
    pub fn size(self) -> f64 {
        match self {
            TextStyle::Title => 0.06,
            TextStyle::Price => 0.05,
            TextStyle::Point => 0.038,
            TextStyle::Plain => 0.034,
        }
    }
    /// (text colour, plate colour) as 0xRRGGBB; no plate = outline instead.
    pub fn colours(self) -> (u32, Option<u32>) {
        match self {
            TextStyle::Title => (0xffffff, None),
            TextStyle::Price => (0xffffff, Some(0xe5322d)),
            TextStyle::Point => (0x1a1a1a, Some(0xffd43b)),
            TextStyle::Plain => (0xffffff, None),
        }
    }
    /// Where a new one goes (share of the frame height, centre of the text).
    pub fn default_y(self) -> f64 {
        match self {
            TextStyle::Title => 0.2,
            TextStyle::Price => 0.62,
            TextStyle::Point => 0.5,
            TextStyle::Plain => 0.3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextItem {
    pub id: String,
    /// Timeline start and length, seconds.
    pub start: f64,
    pub duration: f64,
    pub text: String,
    #[serde(default)]
    pub style: TextStyle,
    /// Centre of the text as shares of the frame (0–1).
    #[serde(default = "half")]
    pub x: f64,
    #[serde(default = "half")]
    pub y: f64,
    /// Size on top of the style's (1 = as designed).
    #[serde(default = "one")]
    pub scale: f64,
    /// Text colour override (0xRRGGBB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(default)]
    pub by_ai: bool,
    /// 字体 (the default is 微软雅黑).
    #[serde(default)]
    pub font: TextFont,
    /// 描边: colour (0xRRGGBB) and width as a share of the font size; None = as the style draws it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<(u32, f64)>,
    /// 底色: Some(Some(colour)) a plate, Some(None) no plate, None = as the style draws it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plate: Option<Option<u32>>,
    /// 阴影 under the letters.
    #[serde(default)]
    pub shadow: bool,
    /// 入场 / 出场 动画 and how long each takes.
    #[serde(default)]
    pub anim_in: TextAnim,
    #[serde(default)]
    pub anim_out: TextAnim,
    #[serde(default = "half")]
    pub anim_len: f64,
}

fn half() -> f64 {
    0.5
}

fn one() -> f64 {
    1.
}

impl TextItem {
    pub fn new(style: TextStyle, start: f64, text: &str) -> Self {
        Self {
            id: new_id("t"),
            start,
            duration: 2.5,
            text: text.to_string(),
            style,
            x: 0.5,
            y: style.default_y(),
            scale: 1.,
            color: None,
            by_ai: false,
            font: TextFont::default(),
            stroke: None,
            plate: None,
            shadow: false,
            anim_in: TextAnim::None,
            anim_out: TextAnim::None,
            anim_len: 0.5,
        }
    }

    /// The plate colour it is drawn on, if any.
    pub fn plate_colour(&self) -> Option<u32> {
        self.plate.unwrap_or(self.style.colours().1)
    }

    /// The outline: colour and width share; plated text has none unless one is set.
    pub fn outline(&self) -> Option<(u32, f64)> {
        match self.stroke {
            Some(s) => Some(s).filter(|s| s.1 > 0.001),
            None => self.plate_colour().is_none().then_some((0x000000, 0.08)),
        }
    }
    pub fn end(&self) -> f64 {
        self.start + self.duration
    }
    pub fn text_color(&self) -> u32 {
        self.color.unwrap_or(self.style.colours().0)
    }
}

impl Timeline {
    /// 静音 / 隐藏 / 锁定 of a track ("main", "text", "voice", "music", "pip1", "audio1"…).
    pub fn track(&self, key: &str) -> TrackState {
        self.tracks.get(key).copied().unwrap_or_default()
    }

    /// How many 画中画 / 音频 tracks are in use (the highest track number).
    pub fn pip_tracks(&self) -> u8 {
        self.overlays.iter().map(|o| o.track).max().unwrap_or(0)
    }
    pub fn audio_tracks(&self) -> u8 {
        self.sounds.iter().map(|o| o.track).max().unwrap_or(0)
    }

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
    /// Picture, speed and sound settings (属性面板 · 画面 / 速度 / 声音).
    #[serde(default)]
    pub look: ClipLook,
    /// How the previous clip hands over to this one (none on the first clip = 硬切).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<Transition>,
    /// 倒放: this clip plays a reversed copy; what it showed before (asset, in, out), so 倒放 again puts it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reversed_from: Option<(String, f64, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    /// 叠化: the two pictures blend.
    Dissolve,
    /// 闪白
    FlashWhite,
    /// 黑场
    FadeBlack,
    /// 推移: the next picture pushes in from the right.
    Slide,
}

impl TransitionKind {
    pub fn label(self) -> &'static str {
        match self {
            TransitionKind::Dissolve => t!("叠化"),
            TransitionKind::FlashWhite => t!("闪白"),
            TransitionKind::FadeBlack => t!("黑场"),
            TransitionKind::Slide => t!("推移"),
        }
    }
    /// Blends that show both pictures at once and borrow a little footage past each cut.
    pub fn overlaps(self) -> bool {
        matches!(self, TransitionKind::Dissolve | TransitionKind::Slide)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    /// Seconds, 0.2–1.5. The cut stays where it is: half before it, half after.
    pub dur: f64,
}

impl Clip {
    /// Length on the timeline: the source piece played at the clip's speed.
    pub fn duration(&self) -> f64 {
        (self.src_out - self.src_in).max(0.) / self.look.speed()
    }
}

/// How a clip's picture sits in the output frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// Fill the frame, cutting off what sticks out (default; 横拍转竖屏 crops the sides).
    #[default]
    Fill,
    /// The whole picture, on a blurred copy of itself.
    Fit,
}

/// Slow camera moves made from a still frame size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    #[default]
    None,
    /// 推镜: slowly closer.
    PushIn,
    /// 拉镜: slowly further.
    PullOut,
    PanLeft,
    PanRight,
}

/// Colour presets (滤镜).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    #[default]
    None,
    /// 明亮
    Bright,
    /// 清新
    Fresh,
    /// 暖色
    Warm,
    /// 电影感
    Film,
}

/// Per-clip settings. Defaults change nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipLook {
    pub fit: Fit,
    /// Extra zoom, 1–3.
    pub zoom: f64,
    /// Where the picture sits when it is bigger than the frame: -1 (left / top) … 1 (right / bottom).
    pub pan_x: f64,
    pub pan_y: f64,
    pub motion: Motion,
    /// Playback speed, 0.25–4 (1 = as shot).
    pub speed: f64,
    /// Original sound, 0 (muted) – 2.
    pub volume: f64,
    /// Sound fades at the clip's ends, seconds.
    pub fade_in: f64,
    pub fade_out: f64,
    pub filter: Filter,
    /// -1…1 each; 0 = unchanged.
    pub brightness: f64,
    pub contrast: f64,
    pub saturation: f64,
    /// 镜像: the source mirrored left to right (before it is turned).
    pub flip: bool,
    /// 旋转: quarter turns clockwise, 0–3 (after mirroring).
    pub turns: u8,
    /// 裁剪: the part of the (turned, mirrored) picture kept — x, y, width, height as shares of it; None keeps
    /// all of it.
    pub crop: Option<[f64; 4]>,
    /// 不透明度 of a 画中画, 0–1.
    pub opacity: f64,
    /// 入场 / 出场 动画 and how long each takes (seconds).
    pub anim_in: Anim,
    pub anim_out: Anim,
    pub anim_len: f64,
    /// 调色: 色温 (-1 cool … 1 warm), 锐化 (0–1), 暗角 (0–1), and a LUT (.cube, copied into the project folder).
    pub temp: f64,
    pub sharpen: f64,
    pub vignette: f64,
    pub lut: Option<PathBuf>,
    /// 背景填充 behind a picture shown whole (完整显示).
    pub bg: BgFill,
    /// 降噪 on the sound.
    pub denoise: bool,
}

/// 入场 / 出场 动画: fade, or slide moving left / right / up / down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anim {
    #[default]
    None,
    Fade,
    Left,
    Right,
    Up,
    Down,
}

/// What fills the frame around a picture shown whole.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BgFill {
    #[default]
    Blur,
    Black,
    White,
}

impl Default for ClipLook {
    fn default() -> Self {
        Self {
            fit: Fit::Fill,
            zoom: 1.,
            pan_x: 0.,
            pan_y: 0.,
            motion: Motion::None,
            speed: 1.,
            volume: 1.,
            fade_in: 0.,
            fade_out: 0.,
            filter: Filter::None,
            brightness: 0.,
            contrast: 0.,
            saturation: 0.,
            flip: false,
            turns: 0,
            crop: None,
            opacity: 1.,
            anim_in: Anim::None,
            anim_out: Anim::None,
            anim_len: 0.5,
            temp: 0.,
            sharpen: 0.,
            vignette: 0.,
            lut: None,
            bg: BgFill::Blur,
            denoise: false,
        }
    }
}

/// The smallest crop, as a share of the picture's side.
pub const MIN_CROP: f64 = 0.05;

/// A crop rectangle kept inside the picture and at least MIN_CROP wide and high.
pub fn clamp_crop(r: [f64; 4]) -> [f64; 4] {
    let w = r[2].clamp(MIN_CROP, 1.);
    let h = r[3].clamp(MIN_CROP, 1.);
    [r[0].clamp(0., 1. - w), r[1].clamp(0., 1. - h), w, h]
}

impl ClipLook {
    /// The crop to apply, None when it keeps (nearly) the whole picture.
    pub fn crop_rect(&self) -> Option<[f64; 4]> {
        self.crop.map(clamp_crop).filter(|r| r[2] < 0.999 || r[3] < 0.999)
    }

    /// One more quarter turn clockwise; the crop turns with the picture.
    pub fn turn(&mut self) {
        self.turns = (self.turns + 1) % 4;
        self.crop = self.crop.map(|[x, y, w, h]| [1. - y - h, x, h, w]);
    }

    /// Mirror what is shown left to right; the crop is mirrored with it. The picture is mirrored first and
    /// turned after (see render), and mirroring a turned picture equals turning the mirrored one the other way.
    pub fn mirror(&mut self) {
        self.flip = !self.flip;
        self.turns = (4 - self.turns % 4) % 4;
        self.crop = self.crop.map(|[x, y, w, h]| [1. - x - w, y, w, h]);
    }

    pub fn speed(&self) -> f64 {
        if self.speed.is_finite() && self.speed > 0. {
            self.speed.clamp(0.25, 4.)
        } else {
            1.
        }
    }

    /// Brightness, contrast and saturation for FFmpeg's eq filter (preset + sliders), None when unchanged.
    pub fn eq(&self) -> Option<(f64, f64, f64)> {
        let (pb, pc, ps) = match self.filter {
            Filter::None => (0., 0., 0.),
            Filter::Bright => (0.06, 0.05, 0.1),
            Filter::Fresh => (0.04, -0.02, 0.18),
            Filter::Warm => (0.02, 0.06, 0.12),
            Filter::Film => (-0.03, 0.18, -0.22),
        };
        let b = (pb + self.brightness * 0.25).clamp(-0.5, 0.5);
        let c = (1. + pc + self.contrast * 0.5).clamp(0.3, 2.);
        let s = (1. + ps + self.saturation).clamp(0., 2.5);
        if b.abs() < 1e-6 && (c - 1.).abs() < 1e-6 && (s - 1.).abs() < 1e-6 {
            None
        } else {
            Some((b, c, s))
        }
    }

    /// Warm adds a colour shift on top of eq: (red gain, blue gain).
    pub fn tint(&self) -> Option<(f64, f64)> {
        match self.filter {
            Filter::Warm => Some((1.06, 0.92)),
            Filter::Film => Some((1.02, 0.96)),
            _ => None,
        }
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
    /// 踩点: beat times found in the music (seconds; the music starts with the cut).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beats: Vec<f64>,
}

/// What the project list shows without loading every asset.
#[derive(Clone, Debug)]
#[allow(dead_code)]
#[derive(Serialize, Deserialize)]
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
    /// The project's .aicut file (filled in by `Store::list_projects`).
    #[serde(skip)]
    pub file: PathBuf,
    /// The file is not there (folder moved or deleted, drive not plugged in).
    #[serde(skip)]
    pub missing: bool,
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
        t!("今天 {time}", time = t.format("%H:%M"))
    } else if today.pred_opt() == Some(d) {
        t!("昨天 {time}", time = t.format("%H:%M"))
    } else {
        t!("{m}月{d}日", m = t.format("%-m"), d = t.format("%-d"))
    }
}

pub fn fmt_duration(secs: f64) -> String {
    let s = secs.round() as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 比例「原始」: a new project takes the first main clip's shape (turned clips too); a chosen ratio stays,
    /// and so does the ratio of a project saved before 原始 existed.
    #[test]
    fn the_frame_follows_the_first_main_clip_until_a_ratio_is_chosen() {
        let mut p: Project = serde_json::from_str(r#"{"version":1,"id":"p","name":"x","created":"2026-01-01T00:00:00+08:00","modified":"2026-01-01T00:00:00+08:00"}"#).unwrap();
        assert!(p.brief.aspect_auto && p.brief.aspect == Aspect::Portrait);
        let mut wide = super::super::media::new_asset(std::path::Path::new("wide.mp4")).unwrap();
        (wide.width, wide.height) = (1920, 1080);
        let mut unknown = super::super::media::new_asset(std::path::Path::new("later.mp4")).unwrap();
        (unknown.width, unknown.height) = (0, 0);
        let clip = |a: &Asset| Clip { id: new_id("c"), asset_id: a.id.clone(), src_in: 0., src_out: 2., locked: false, ai: false, by_ai: false, look: ClipLook::default(), transition: None, reversed_from: None };
        p.assets = vec![wide.clone(), unknown.clone()];
        assert!(!p.follow_aspect(), "nothing on the main track yet");
        p.timeline.clips = vec![clip(&unknown), clip(&wide)];
        assert!(!p.follow_aspect(), "size not read yet");
        p.timeline.clips.remove(0);
        assert!(p.follow_aspect());
        assert_eq!(p.brief.aspect, Aspect::Landscape);
        p.timeline.clips[0].look.turns = 1;
        assert!(p.follow_aspect());
        assert_eq!(p.brief.aspect, Aspect::Portrait);
        p.brief.aspect_auto = false;
        p.timeline.clips[0].look.turns = 0;
        assert!(!p.follow_aspect());
        assert_eq!(p.brief.aspect, Aspect::Portrait);
        // a project from before: its brief has no aspect_auto
        let old: Brief = serde_json::from_str(r#"{"product":"","selling_points":[],"audience":"","platforms":[],"duration":15,"aspect":"Portrait"}"#).unwrap();
        assert!(!old.aspect_auto);
        assert_eq!((Aspect::of(1440, 1080), Aspect::of(1080, 1080), Aspect::of(720, 1280)), (Some(Aspect::Landscape), Some(Aspect::Square), Some(Aspect::Portrait)));
    }
}
