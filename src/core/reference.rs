//! 参考片复刻: take a reference video apart into shots, match each shot with a piece of the user's own footage,
//! and build a first cut that follows the reference's structure and rhythm.
//!
//! Local analysis only sees the rhythm (where the cuts are); with the backend the shots also get roles and
//! descriptions, which the matcher compares with the footage's labels and tags.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

use super::media::{self, Tools};
use super::model::{new_id, AssetKind, Clip, Project, RefLine, RefShot, Reference, ShotFill};

/// Shots shorter than this are merged into their neighbour (flash frames, transitions).
const MIN_SHOT: f64 = 0.4;
/// A segment must be at least this share of the shot's length to count as a match.
const MIN_FIT: f64 = 0.5;

/// Shot boundaries from scene-cut times: (start, end) pairs covering [0, duration].
pub fn shots_from_cuts(duration: f64, cuts: &[f64]) -> Vec<(f64, f64)> {
    if duration <= 0. {
        return Vec::new();
    }
    let mut bounds: Vec<f64> = std::iter::once(0.).chain(cuts.iter().copied().filter(|&c| c > 0.05 && c < duration - 0.05)).chain(std::iter::once(duration)).collect();
    bounds.sort_by(|a, b| a.partial_cmp(b).unwrap());
    bounds.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
    let mut out: Vec<(f64, f64)> = Vec::new();
    for w in bounds.windows(2) {
        let (a, b) = (w[0], w[1]);
        match out.last_mut() {
            // a too-short piece joins the previous shot
            Some(last) if b - a < MIN_SHOT => last.1 = b,
            _ => out.push((a, b)),
        }
    }
    // a too-short first shot joins the next one
    if out.len() > 1 && out[0].1 - out[0].0 < MIN_SHOT {
        let first = out.remove(0);
        out[0].0 = first.0;
    }
    out
}

/// Roles local analysis can tell from rhythm alone: the opening, the ending, and the longest shot in between.
fn rhythm_roles(shots: &mut [RefShot]) {
    let n = shots.len();
    if n == 0 {
        return;
    }
    if n == 1 {
        shots[0].role = "整段".into();
        return;
    }
    shots[0].role = "开场".into();
    shots[n - 1].role = "收尾".into();
    if n >= 3 {
        let mut lens: Vec<f64> = shots.iter().map(|s| s.duration()).collect();
        lens.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let median = lens[n / 2];
        let (i, longest) = shots[1..n - 1].iter().enumerate().map(|(i, s)| (i + 1, s.duration())).fold((0, 0.), |m, x| if x.1 > m.1 { x } else { m });
        if longest >= median * 1.3 {
            shots[i].role = "重点".into();
        }
    }
}

/// Take a local video apart: probe, find the cuts, one thumbnail per shot (into `cache`).
pub fn analyze_local(tools: &Tools, path: &Path, cache: &Path, progress: &dyn Fn(f32)) -> Result<Reference> {
    if !path.is_file() {
        bail!(t!("找不到文件：{path}", path = path.display()));
    }
    if matches!(super::model::kind_for_path(path), Some(AssetKind::Image | AssetKind::Audio)) {
        bail!(t!("参考片需要是视频文件"));
    }
    progress(0.05);
    let info = media::probe(tools, path)?;
    if !info.has_video || info.duration <= 0. {
        bail!(t!("读不到这个视频的画面"));
    }
    let (w, h) = info.display_size();
    progress(0.15);
    let cuts = media::detect_scenes(tools, path)?;
    progress(0.6);
    let mut shots: Vec<RefShot> = shots_from_cuts(info.duration, &cuts)
        .into_iter()
        .map(|(start, end)| RefShot { start, end, role: String::new(), description: String::new(), thumb: None, fill: None })
        .collect();
    rhythm_roles(&mut shots);
    let mut r = Reference {
        id: new_id("r"),
        title: path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "参考片".into()),
        author: String::new(),
        platform: "本地视频".into(),
        link: None,
        video: Some(path.to_path_buf()),
        duration: info.duration,
        width: w,
        height: h,
        has_audio: info.has_audio,
        shots,
        voice: Vec::new(),
        described: false,
    };
    make_thumbs(tools, &mut r, cache, &|f| progress(0.6 + 0.4 * f));
    progress(1.);
    Ok(r)
}

/// One frame from the middle of each shot (skipped quietly when the video is not available).
pub fn make_thumbs(tools: &Tools, r: &mut Reference, cache: &Path, progress: &dyn Fn(f32)) {
    let Some(video) = r.video.clone().filter(|v| v.is_file()) else { return };
    let n = r.shots.len().max(1);
    for (k, s) in r.shots.iter_mut().enumerate() {
        let out = cache.join(format!("shot_{k:02}.jpg"));
        let at = (s.start + s.end) / 2.;
        if media::extract_frame(tools, &video, at, 360, &out).is_ok() {
            s.thumb = Some(out);
        }
        progress((k + 1) as f32 / n as f32);
    }
}

/// The backend's analysis of a link, as a reference (no local video until the preview is downloaded).
pub fn from_backend(a: crate::ai::types::ReferenceAnalysis, link: &str) -> Reference {
    let mut shots: Vec<RefShot> = a
        .shots
        .into_iter()
        .filter(|s| s.end > s.start)
        .map(|s| RefShot { start: s.start.max(0.), end: s.end, role: s.role, description: s.description, thumb: None, fill: None })
        .collect();
    shots.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
    let duration = if a.duration > 0. { a.duration } else { shots.last().map(|s| s.end).unwrap_or(0.) };
    Reference {
        id: new_id("r"),
        title: if a.title.trim().is_empty() { "参考片".into() } else { a.title },
        author: a.author,
        platform: a.platform,
        link: Some(link.to_string()),
        video: None,
        duration,
        width: 1080,
        height: 1920,
        has_audio: true,
        shots,
        voice: a.voice.into_iter().map(|l| RefLine { text: l.text, start: l.start }).collect(),
        described: true,
    }
}

// ---------------------------------------------------------------- matching

/// A piece of the user's footage that can fill a shot.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub asset_id: String,
    pub asset_name: String,
    pub segment_id: String,
    pub label: String,
    pub start: f64,
    pub end: f64,
    pub still: bool,
    pub pinned: bool,
    /// Position in the footage (asset order, then time): keeps the story order when nothing else decides.
    pub order: usize,
    pub thumb: Option<PathBuf>,
    /// AI-generated footage: offered for manual choice only, never matched automatically.
    pub ai: bool,
    text: String,
}

impl Candidate {
    pub fn len(&self) -> f64 {
        (self.end - self.start).max(0.)
    }
    /// How much of a `d`-second shot this piece covers (stills stretch to any length).
    pub fn fit(&self, d: f64) -> f64 {
        if self.still || d <= 0. {
            1.
        } else {
            (self.len() / d).min(1.)
        }
    }
}

pub fn candidates(p: &Project) -> Vec<Candidate> {
    let mut out = Vec::new();
    for a in p.assets.iter().filter(|a| a.is_ready() && a.kind != AssetKind::Audio) {
        for s in &a.segments {
            out.push(Candidate {
                asset_id: a.id.clone(),
                asset_name: a.name.clone(),
                segment_id: s.id.clone(),
                label: s.label.clone(),
                start: s.start,
                end: s.end,
                still: a.kind == AssetKind::Image,
                pinned: p.pinned.contains(&s.id),
                order: out.len(),
                thumb: s.thumb.clone().or_else(|| a.poster.clone()),
                ai: a.ai,
                text: format!("{} {}", s.label, s.tags.join(" ")),
            });
        }
    }
    out
}

fn bigrams(s: &str) -> HashSet<(char, char)> {
    let chars: Vec<char> = s.chars().filter(|c| c.is_alphanumeric()).collect();
    chars.windows(2).map(|w| (w[0], w[1])).collect()
}

/// Overlap of two descriptions (0..1), by character pairs — works for Chinese without a tokenizer.
pub fn text_sim(a: &str, b: &str) -> f64 {
    let (x, y) = (bigrams(a), bigrams(b));
    if x.is_empty() || y.is_empty() {
        return 0.;
    }
    let common = x.intersection(&y).count() as f64;
    common / (x.len().min(y.len()) as f64)
}

/// How well a candidate fills a shot.
pub fn score(shot: &RefShot, c: &Candidate) -> f64 {
    c.fit(shot.duration()) + 1.5 * text_sim(&shot.description, &c.text) + if c.pinned { 0.2 } else { 0. }
}

/// The part of the candidate that plays for the shot: the middle `d` seconds, or all of it when shorter.
pub fn fill_from(c: &Candidate, d: f64, locked: bool) -> ShotFill {
    let (src_in, src_out) = if c.still {
        (0., d)
    } else if c.len() >= d {
        let a = c.start + (c.len() - d) / 2.;
        (a, a + d)
    } else {
        (c.start, c.end)
    };
    ShotFill { asset_id: c.asset_id.clone(), segment_id: Some(c.segment_id.clone()), src_in, src_out, locked, ai: c.ai }
}

fn is_key_role(role: &str) -> bool {
    ["亮相", "卖点", "重点", "产品"].iter().any(|k| role.contains(k))
}

/// Fill every shot that is not locked. 必用镜头 go first, to the shots they fit best (key shots preferred);
/// the rest are filled in time order, preferring footage that comes next in the material.
pub fn match_shots(p: &Project, r: &Reference) -> Vec<Option<ShotFill>> {
    let cands: Vec<Candidate> = candidates(p).into_iter().filter(|c| !c.ai).collect();
    let mut out: Vec<Option<ShotFill>> = r.shots.iter().map(|s| s.fill.clone().filter(|f| f.locked && p.assets.iter().any(|a| a.id == f.asset_id))).collect();
    let mut used: HashSet<String> = out.iter().flatten().filter_map(|f| f.segment_id.clone()).collect();

    for c in cands.iter().filter(|c| c.pinned) {
        if used.contains(&c.segment_id) {
            continue;
        }
        let best = r
            .shots
            .iter()
            .enumerate()
            .filter(|(i, s)| out[*i].is_none() && c.fit(s.duration()) >= MIN_FIT)
            .map(|(i, s)| (i, score(s, c) + if is_key_role(&s.role) { 0.3 } else { 0. }))
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        if let Some((i, _)) = best {
            out[i] = Some(fill_from(c, r.shots[i].duration(), false));
            used.insert(c.segment_id.clone());
        }
    }

    let mut last_order: Option<usize> = None;
    for (i, s) in r.shots.iter().enumerate() {
        if let Some(f) = &out[i] {
            if let Some(c) = cands.iter().find(|c| Some(&c.segment_id) == f.segment_id.as_ref()) {
                last_order = Some(c.order);
            }
            continue;
        }
        let best = cands
            .iter()
            .filter(|c| !used.contains(&c.segment_id) && c.fit(s.duration()) >= MIN_FIT)
            .map(|c| {
                let next = match last_order {
                    Some(l) if c.order > l => 0.25 - 0.01 * (c.order - l - 1) as f64,
                    Some(_) => 0.,
                    None => 0.25 - 0.01 * c.order as f64,
                };
                (c, score(s, c) + next.max(0.))
            })
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        if let Some((c, _)) = best {
            out[i] = Some(fill_from(c, s.duration(), false));
            used.insert(c.segment_id.clone());
            last_order = Some(c.order);
        }
    }
    out
}

/// Candidates for one shot, best first (already-used ones last).
pub fn ranked(p: &Project, r: &Reference, shot: usize) -> Vec<(Candidate, f64, bool)> {
    let s = &r.shots[shot];
    let used: HashSet<String> = r.shots.iter().enumerate().filter(|(i, _)| *i != shot).filter_map(|(_, s)| s.fill.as_ref().and_then(|f| f.segment_id.clone())).collect();
    let mut v: Vec<(Candidate, f64, bool)> = candidates(p).into_iter().map(|c| (score(s, &c), used.contains(&c.segment_id), c)).map(|(sc, u, c)| (c, sc, u)).collect();
    v.sort_by(|a, b| a.2.cmp(&b.2).then(b.1.partial_cmp(&a.1).unwrap()));
    v
}

#[derive(Debug, Default)]
pub struct Built {
    pub clips: Vec<Clip>,
    /// Shots with no fill that got the closest footage as a stand-in.
    pub placeholders: usize,
    /// Shots left out because there is no footage at all.
    pub skipped: usize,
}

/// The first cut: one clip per shot, in the reference's order.
pub fn build_timeline(p: &Project, r: &Reference) -> Built {
    let cands: Vec<Candidate> = candidates(p).into_iter().filter(|c| !c.ai).collect();
    let mut b = Built::default();
    for s in &r.shots {
        let fill = s.fill.clone().filter(|f| p.assets.iter().any(|a| a.id == f.asset_id));
        let fill = match fill {
            Some(f) => f,
            None => match cands.iter().max_by(|x, y| score(s, x).partial_cmp(&score(s, y)).unwrap()) {
                Some(c) => {
                    b.placeholders += 1;
                    fill_from(c, s.duration(), false)
                }
                None => {
                    b.skipped += 1;
                    continue;
                }
            },
        };
        if fill.duration() < 0.1 {
            b.skipped += 1;
            continue;
        }
        b.clips.push(Clip { id: new_id("c"), asset_id: fill.asset_id, src_in: fill.src_in, src_out: fill.src_out, locked: fill.locked, ai: fill.ai, by_ai: false, look: Default::default(), transition: None, reversed_from: None });
    }
    b
}

/// One-line description of the rhythm: shot count, average length, pace.
pub fn rhythm_summary(r: &Reference) -> String {
    let n = r.shots.len();
    if n == 0 {
        return t!("没有拆出镜头").into();
    }
    let avg = r.duration / n as f64;
    let pace = if avg < 1.5 { t!("快节奏") } else if avg < 3. { t!("中等节奏") } else { t!("慢节奏") };
    t!("{n} 镜 · 平均 {avg} 秒一切 · {pace}", n = n, avg = format!("{avg:.1}"), pace = pace)
}

/// The longest shot (index, seconds) — usually where the reference slows down to sell.
pub fn longest_shot(r: &Reference) -> Option<(usize, f64)> {
    r.shots.iter().enumerate().map(|(i, s)| (i, s.duration())).max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
}

/// The reference as the backend's plan request expects it.
pub fn to_analysis(r: &Reference) -> crate::ai::types::ReferenceAnalysis {
    crate::ai::types::ReferenceAnalysis {
        title: r.title.clone(),
        author: r.author.clone(),
        platform: r.platform.clone(),
        duration: r.duration,
        shots: r.shots.iter().map(|s| crate::ai::types::ReferenceShot { start: s.start, end: s.end, role: s.role.clone(), description: s.description.clone() }).collect(),
        voice: r.voice.iter().map(|l| crate::ai::types::PlannedLine { text: l.text.clone(), start: l.start }).collect(),
        preview_url: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::media::command;
    use crate::core::model::*;

    #[test]
    fn cuts_become_shots_without_slivers() {
        assert_eq!(shots_from_cuts(10., &[2., 2.2, 5., 9.9]), vec![(0., 2.2), (2.2, 5.), (5., 10.)]);
        assert_eq!(shots_from_cuts(6., &[0.2, 3.]), vec![(0., 3.), (3., 6.)], "leading flash joins the first shot");
        assert_eq!(shots_from_cuts(4., &[]), vec![(0., 4.)]);
        assert!(shots_from_cuts(0., &[1.]).is_empty());
    }

    fn shot(a: f64, b: f64, role: &str, desc: &str) -> RefShot {
        RefShot { start: a, end: b, role: role.into(), description: desc.into(), thumb: None, fill: None }
    }

    fn project(segs: &[(&str, f64, f64, &str)], pinned: &[&str]) -> Project {
        let mut p: Project = serde_json::from_str(r#"{"version":1,"id":"p","name":"测试","created":"2026-11-27T00:00:00+08:00","modified":"2026-11-27T00:00:00+08:00"}"#).unwrap();
        let mut a: Asset = serde_json::from_value(serde_json::json!({
            "id": "a1", "name": "营地.mp4", "path": "/x/营地.mp4", "kind": "Video", "status": "Ready", "duration": 60.0
        }))
        .unwrap();
        a.segments = segs.iter().map(|(id, s, e, label)| Segment { id: (*id).into(), asset_id: "a1".into(), start: *s, end: *e, label: (*label).into(), ..Default::default() }).collect();
        p.assets = vec![a];
        p.pinned = pinned.iter().map(|s| s.to_string()).collect();
        p
    }

    fn reference(shots: Vec<RefShot>) -> Reference {
        let duration = shots.last().map(|s| s.end).unwrap_or(0.);
        Reference { id: "r".into(), title: "参考".into(), duration, width: 1080, height: 1920, shots, ..Default::default() }
    }

    #[test]
    fn matching_keeps_story_order_and_uses_pinned_on_key_shots() {
        let p = project(&[("s1", 0., 3., "片段 1"), ("s2", 3., 5., "片段 2"), ("s3", 5., 9., "片段 3"), ("s4", 9., 12., "片段 4")], &["s4"]);
        let mut r = reference(vec![shot(0., 2., "开场", ""), shot(2., 4., "", ""), shot(4., 8., "重点", ""), shot(8., 10., "收尾", "")]);
        r.shots[2].description.clear();
        let m = match_shots(&p, &r);
        let ids: Vec<_> = m.iter().map(|f| f.as_ref().and_then(|f| f.segment_id.clone()).unwrap_or_default()).collect();
        // s4 (pinned, 3 s) goes to the 4 s key shot; the rest follow the footage order
        assert_eq!(ids, vec!["s1", "s2", "s4", "s3"]);
        let f = m[0].as_ref().unwrap();
        assert!((f.src_in - 0.5).abs() < 1e-9 && (f.src_out - 2.5).abs() < 1e-9, "middle 2 s of a 3 s piece");
        assert!((m[2].as_ref().unwrap().duration() - 3.).abs() < 1e-9, "a shorter piece plays whole");
    }

    #[test]
    fn locked_fills_survive_and_missing_shots_stay_empty() {
        let p = project(&[("s1", 0., 1.0, "片段 1"), ("s2", 1., 5., "片段 2")], &[]);
        let mut r = reference(vec![shot(0., 3., "", ""), shot(3., 6., "", ""), shot(6., 9., "", "")]);
        r.shots[1].fill = Some(ShotFill { asset_id: "a1".into(), segment_id: Some("s2".into()), src_in: 1.5, src_out: 4.5, locked: true, ai: false });
        let m = match_shots(&p, &r);
        assert_eq!(m[1], r.shots[1].fill, "locked fill kept as is");
        assert!(m[0].is_none(), "1 s piece is too short for a 3 s shot");
        assert!(m[2].is_none(), "s2 is taken by the locked shot");
        // building still gives a full cut: missing shots get the closest footage as a stand-in
        for (s, f) in r.shots.iter_mut().zip(m) {
            s.fill = f;
        }
        let b = build_timeline(&p, &r);
        assert_eq!(b.clips.len(), 3);
        assert_eq!(b.placeholders, 2);
        assert!(b.clips[1].locked);
    }

    #[test]
    fn descriptions_steer_the_match() {
        let p = project(&[("s1", 0., 4., "远山日出 远景"), ("s2", 4., 8., "杯口 蒸汽 特写")], &[]);
        let r = reference(vec![shot(0., 3., "卖点", "杯口蒸汽升起特写"), shot(3., 6., "开场", "远山日出远景")]);
        let m = match_shots(&p, &r);
        assert_eq!(m[0].as_ref().unwrap().segment_id.as_deref(), Some("s2"));
        assert_eq!(m[1].as_ref().unwrap().segment_id.as_deref(), Some("s1"));
        assert!(text_sim("杯口蒸汽升起特写", "杯口 蒸汽 特写") > 0.5);
        assert_eq!(text_sim("", "杯口"), 0.);
    }

    #[test]
    fn ranked_puts_used_footage_last() {
        let p = project(&[("s1", 0., 3., "片段 1"), ("s2", 3., 6., "片段 2")], &[]);
        let mut r = reference(vec![shot(0., 3., "", ""), shot(3., 6., "", "")]);
        r.shots[1].fill = Some(ShotFill { asset_id: "a1".into(), segment_id: Some("s1".into()), src_in: 0., src_out: 3., locked: false, ai: false });
        let v = ranked(&p, &r, 0);
        assert_eq!(v[0].0.segment_id, "s2");
        assert!(v[1].2, "s1 is used by shot 2");
    }

    #[test]
    fn analyzes_a_local_video() {
        let Ok(tools) = Tools::locate() else { return };
        let dir = tempfile::tempdir().unwrap();
        let v = dir.path().join("参考 片.mp4");
        // three hard cuts: red 2 s, testsrc 1.5 s, blue 3 s (9:16)
        let s = command(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=red:s=360x640:d=2:r=30", "-f", "lavfi", "-i", "testsrc2=s=360x640:d=1.5:r=30", "-f", "lavfi", "-i", "color=c=blue:s=360x640:d=3:r=30"])
            .args(["-filter_complex", "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]", "-map", "[v]", "-c:v", "mpeg4", "-q:v", "4"])
            .arg(&v)
            .status()
            .unwrap();
        assert!(s.success());
        let r = analyze_local(&tools, &v, &dir.path().join("cache"), &|_| {}).unwrap();
        assert_eq!(r.title, "参考 片");
        assert!(r.height > r.width && !r.has_audio);
        let bounds: Vec<(f64, f64)> = r.shots.iter().map(|s| (s.start, s.end)).collect();
        assert_eq!(bounds.len(), 3, "{bounds:?}");
        assert!((bounds[1].0 - 2.0).abs() < 0.1 && (bounds[2].0 - 3.5).abs() < 0.1, "{bounds:?}");
        assert_eq!((r.shots[0].role.as_str(), r.shots[2].role.as_str()), ("开场", "收尾"));
        assert!(r.shots.iter().all(|s| s.thumb.as_ref().is_some_and(|t| t.is_file())));
        assert!(rhythm_summary(&r).starts_with("3 镜"));
        assert_eq!(longest_shot(&r).map(|x| x.0), Some(2));
    }
}
