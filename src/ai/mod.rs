//! The AI service seam. With a backend configured (设置 · AI 与云端, or AICUT_API_BASE / AICUT_API_TOKEN),
//! calls go to the AICut backend described in docs/后端接口.md; without one, the local rules stand in where
//! they can (快速初剪) and everything else reports that the backend is needed.

pub mod client;
pub mod types;

use std::fmt;

use crate::core::model::{new_id, AssetKind, Clip, Project, VoiceLine};
use crate::core::{autocut, store::ApiSettings};

pub use client::RemoteAi;

#[derive(Clone, Debug, PartialEq)]
pub enum AiError {
    /// No backend address configured.
    NotConfigured,
    Unauthorized,
    InsufficientCredits(String),
    /// The backend could not read the link; the message is set only when the reason is confirmed.
    UnreadableLink(String),
    Network(String),
    Server { status: u16, code: String, message: String },
    BadResponse(String),
    /// The user stopped a long task.
    Cancelled,
    /// A long task (AI 补镜) failed on the backend; the backend's reason, if any.
    TaskFailed(String),
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AiError::NotConfigured => f.write_str(t!("还没有连接 AICut 后端，请在「设置 · AI 与云端」填写后端地址")),
            AiError::Unauthorized => f.write_str(t!("访问令牌无效或已过期，请在「设置 · AI 与云端」重新填写")),
            AiError::InsufficientCredits(m) if m.is_empty() => f.write_str(t!("AI 积分不足")),
            AiError::InsufficientCredits(m) => f.write_str(&t!("AI 积分不足：{m}", m = m)),
            AiError::UnreadableLink(m) if !m.trim().is_empty() => f.write_str(&t!("{reason}，可导入本地参考片", reason = m.trim().trim_end_matches(['。', '.']))),
            AiError::UnreadableLink(_) => f.write_str(t!("暂时无法读取此链接，可导入本地参考片")),
            AiError::Network(m) => f.write_str(&t!("连不上后端：{m}", m = m)),
            // the backend's own messages for these are written for users (docs/后端接口.md 错误)
            AiError::Server { code, message, .. }
                if !message.trim().is_empty()
                    && matches!(code.as_str(), "service_unavailable" | "daily_limit" | "feature_disabled" | "account_disabled" | "upstream_error" | "not_implemented" | "no_links" | "too_many_links") =>
            {
                write!(f, "{}", message.trim())
            }
            AiError::Server { status, code, message } => {
                f.write_str(&t!("后端返回错误 {status}", status = status))?;
                if !code.is_empty() {
                    f.write_str(&t!("（{code}）", code = code))?;
                }
                if !message.is_empty() {
                    f.write_str(&t!("：{message}", message = message))?;
                }
                Ok(())
            }
            AiError::BadResponse(m) => f.write_str(&t!("后端返回的数据看不懂：{m}", m = m)),
            AiError::Cancelled => f.write_str(t!("已取消")),
            AiError::TaskFailed(m) if m.trim().is_empty() => f.write_str(t!("AI 补镜没有成功")),
            AiError::TaskFailed(m) => f.write_str(&t!("AI 补镜没有成功：{m}", m = m.trim())),
        }
    }
}

impl std::error::Error for AiError {}

#[derive(Clone)]
pub enum Ai {
    Local,
    Remote(RemoteAi),
}

impl Ai {
    /// Environment variables win over settings so testers can point a build at a staging backend.
    pub fn from_settings(api: &ApiSettings) -> Ai {
        let base = std::env::var("AICUT_API_BASE").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| api.base_url.clone());
        let token = std::env::var("AICUT_API_TOKEN").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| api.token.clone());
        if base.trim().is_empty() {
            Ai::Local
        } else {
            Ai::Remote(RemoteAi::new(base.trim(), token.trim()))
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, Ai::Remote(_))
    }

    pub fn describe(&self) -> String {
        match self {
            Ai::Local => t!("未连接后端 · 初剪用本地规则").into(),
            Ai::Remote(r) => t!("后端：{base}", base = r.base()),
        }
    }

    /// 参考片拆解 of a share link (backend only).
    pub fn read_reference(&self, url: &str) -> Result<types::ReferenceAnalysis, AiError> {
        match self {
            Ai::Local => Err(AiError::NotConfigured),
            Ai::Remote(r) => r.reference(&types::ReferenceRequest { url: url.to_string() }),
        }
    }

    /// Narration for a cut that follows a reference: the backend writes lines for the user's product on the
    /// reference's timing. Local: none.
    pub fn reference_voice(&self, project: &Project, reference: &crate::core::model::Reference) -> Result<Vec<VoiceLine>, AiError> {
        match self {
            Ai::Local => Ok(Vec::new()),
            Ai::Remote(r) => {
                let mut req = client::plan_request(project);
                req.reference = Some(crate::core::reference::to_analysis(reference));
                // only the narration is used: the shots come from the user's matches on the reference page
                let resp = r.plan_cut(&req)?;
                Ok(resp
                    .voice
                    .into_iter()
                    .filter(|l| !l.text.trim().is_empty())
                    .map(|l| VoiceLine { id: new_id("v"), start: l.start.max(0.), duration: estimate_speech_seconds(&l.text), text: l.text, audio: None, by_ai: false })
                    .collect())
            }
        }
    }

    /// Plan the first cut. Remote: the backend picks shots and writes narration. Local: rule-based, no narration.
    pub fn plan_cut(&self, project: &Project) -> Result<(Vec<Clip>, Vec<VoiceLine>), AiError> {
        match self {
            Ai::Local => Ok((autocut::build(project), Vec::new())),
            Ai::Remote(r) => {
                let resp = r.plan_cut(&client::plan_request(project))?;
                clips_from_plan(project, resp)
            }
        }
    }
}

/// Map the backend's plan onto the project: segment ids → clips, lines → voice lines.
pub fn clips_from_plan(project: &Project, resp: types::PlanCutResponse) -> Result<(Vec<Clip>, Vec<VoiceLine>), AiError> {
    let mut clips = Vec::new();
    for pc in resp.clips {
        let Some((asset, seg)) = project
            .assets
            .iter()
            .filter(|a| a.kind != AssetKind::Audio)
            .find_map(|a| a.segments.iter().find(|s| s.id == pc.segment_id).map(|s| (a, s)))
        else {
            return Err(AiError::BadResponse(t!("初剪里引用了不存在的片段 {id}", id = pc.segment_id)));
        };
        // Keep the backend inside the segment's source range.
        let src_in = pc.src_in.clamp(seg.start, seg.end);
        let src_out = pc.src_out.clamp(src_in, seg.end.min(asset.duration.max(seg.end)));
        if src_out - src_in < 0.2 {
            continue;
        }
        clips.push(Clip { id: new_id("c"), asset_id: asset.id.clone(), src_in, src_out, locked: project.pinned.contains(&seg.id), ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None });
    }
    let voice = resp
        .voice
        .into_iter()
        .filter(|l| !l.text.trim().is_empty())
        .map(|l| VoiceLine { id: new_id("v"), start: l.start.max(0.), duration: estimate_speech_seconds(&l.text), text: l.text, audio: None, by_ai: false })
        .collect();
    Ok((clips, voice))
}

/// Rough spoken length of promo narration (commercial pace ≈ 6 Chinese characters per second, short pauses).
/// Calibrated on the design's two lines: 2.3 s and 4.1 s.
pub fn estimate_speech_seconds(text: &str) -> f64 {
    let mut s = 0.;
    for ch in text.chars() {
        s += match ch {
            '，' | '、' | ',' => 0.15,
            '。' | '！' | '？' | '!' | '?' | '；' | ';' => 0.1,
            c if c.is_whitespace() => 0.02,
            c if c.is_ascii_alphanumeric() => 0.06,
            _ => 0.16,
        };
    }
    (s * 10.0_f64).round() / 10.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_estimate_is_plausible() {
        // 「RIDGE 随行套装，磨豆冲煮一包带走。」 is about 2.3 s in the design.
        let t = estimate_speech_seconds("RIDGE 随行套装，磨豆冲煮一包带走。");
        assert!((2.0..=2.7).contains(&t), "{t}");
        let long = estimate_speech_seconds("RIDGE 随行咖啡套装，把磨豆、冲煮和收纳都装进一个包里。");
        assert!((3.7..=4.5).contains(&long), "{long}");
    }

    #[test]
    fn plan_maps_onto_segments_and_rejects_unknown_ids() {
        use crate::core::model::*;
        let mut a = crate::core::media::new_asset(std::path::Path::new("x.mp4")).unwrap();
        a.status = AssetStatus::Ready;
        a.duration = 10.;
        a.segments = vec![Segment { id: "s1".into(), asset_id: a.id.clone(), start: 2., end: 6., label: "片段 1".into(), ..Default::default() }];
        let mut p = crate::core::store::Store::at("/nonexistent".into(), "/nonexistent".into(), "/nonexistent".into()).create_project("x").unwrap_or_else(|_| {
            serde_json::from_str::<Project>(&format!(r#"{{"version":1,"id":"p","name":"x","created":"2026-11-27T00:00:00+08:00","modified":"2026-11-27T00:00:00+08:00"}}"#)).unwrap()
        });
        p.assets = vec![a];
        p.pinned = vec!["s1".into()];
        let ok = types::PlanCutResponse {
            clips: vec![types::PlannedClip { segment_id: "s1".into(), src_in: 1.0, src_out: 4.0 }],
            voice: vec![types::PlannedLine { text: "周末上山，咖啡也不将就".into(), start: 0.2 }, types::PlannedLine { text: " ".into(), start: 3. }],
            music_style: None,
            credits_used: 60,
        };
        let (clips, voice) = clips_from_plan(&p, ok).unwrap();
        assert_eq!((clips[0].src_in, clips[0].src_out), (2.0, 4.0), "clamped into the segment");
        assert!(clips[0].locked, "pinned segment stays locked");
        assert_eq!(voice.len(), 1);
        assert!(voice[0].duration > 1.5);
        let bad = types::PlanCutResponse { clips: vec![types::PlannedClip { segment_id: "nope".into(), src_in: 0., src_out: 1. }], voice: vec![], music_style: None, credits_used: 0 };
        assert!(matches!(clips_from_plan(&p, bad), Err(AiError::BadResponse(_))));
    }

    #[test]
    fn local_without_settings() {
        std::env::remove_var("AICUT_API_BASE");
        let ai = Ai::from_settings(&ApiSettings::default());
        assert!(!ai.is_remote());
        let ai = Ai::from_settings(&ApiSettings { base_url: "https://api.example.com".into(), token: "t".into() });
        assert!(ai.is_remote());
    }
}
