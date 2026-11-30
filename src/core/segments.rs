//! Editing an asset's segments on the 原片时间线: they always cover the whole file, end to end. Cutting at a
//! time, merging with the next one, moving the boundary between two, cutting at every picture change, back to
//! one whole piece. Pure functions; the UI applies them to the 素材库 item (library_ops) and the project follows.

use std::collections::HashMap;

use super::model::{new_id, Asset, Segment};

/// The shortest segment a cut or a moved boundary may leave (seconds).
pub const MIN_LEN: f64 = 0.4;

/// Generic names (「片段 3」, 「整条素材」) are renumbered after an edit; names the AI or the user gave stay.
fn generic(label: &str) -> bool {
    label == "整条素材" || label.strip_prefix("片段 ").is_some_and(|n| n.trim().parse::<u32>().is_ok())
}

/// A segment's name on screen: the generic names stay Chinese in the data (`generic` reads them back) and are
/// shown in the current language.
pub fn shown_label(label: &str) -> String {
    if label == "整条素材" {
        return t!("整条素材").to_string();
    }
    match label.strip_prefix("片段 ").and_then(|n| n.trim().parse::<u32>().ok()) {
        Some(n) => format!("{} {n}", t!("片段")),
        None => label.to_string(),
    }
}

pub fn renumber(segs: &mut [Segment]) {
    if segs.len() == 1 && generic(&segs[0].label) {
        segs[0].label = "整条素材".into();
        return;
    }
    for (i, s) in segs.iter_mut().enumerate() {
        if generic(&s.label) {
            s.label = format!("片段 {}", i + 1);
        }
    }
}

/// The segment that holds time `t` (the last one for t at the very end).
pub fn index_at(segs: &[Segment], t: f64) -> Option<usize> {
    segs.iter().position(|s| t >= s.start && t < s.end).or_else(|| (!segs.is_empty() && t >= segs[segs.len() - 1].end - 1e-9).then(|| segs.len() - 1))
}

/// Cut the segment under `t` in two. The second half gets a new id and no picture yet; what the AI wrote about
/// the segment stays on both halves. Returns the index of the second half.
pub fn split_at(segs: &mut Vec<Segment>, t: f64) -> Option<usize> {
    let i = index_at(segs, t)?;
    let s = &segs[i];
    if t - s.start < MIN_LEN || s.end - t < MIN_LEN {
        return None;
    }
    let mut second = s.clone();
    second.id = new_id("s");
    second.start = t;
    second.thumb = None;
    segs[i].end = t;
    segs[i].thumb = None;
    segs.insert(i + 1, second);
    renumber(segs);
    Some(i + 1)
}

/// Join segment `i` with the next one (the first one's id, name and description stay).
pub fn merge_next(segs: &mut Vec<Segment>, i: usize) -> bool {
    if i + 1 >= segs.len() {
        return false;
    }
    let next = segs.remove(i + 1);
    segs[i].end = next.end;
    segs[i].thumb = None;
    if segs[i].transcript.is_empty() {
        segs[i].transcript = next.transcript;
    } else if !next.transcript.is_empty() {
        segs[i].transcript = format!("{}{}", segs[i].transcript, next.transcript);
    }
    renumber(segs);
    true
}

/// Where the boundary after segment `i` may go: at least MIN_LEN inside both neighbours.
pub fn boundary_range(segs: &[Segment], i: usize) -> Option<(f64, f64)> {
    (i + 1 < segs.len()).then(|| (segs[i].start + MIN_LEN, segs[i + 1].end - MIN_LEN))
}

/// Move the boundary after segment `i` to `t` (kept inside `boundary_range`).
pub fn move_boundary(segs: &mut [Segment], i: usize, t: f64) -> bool {
    let Some((lo, hi)) = boundary_range(segs, i) else { return false };
    if lo > hi {
        return false;
    }
    let t = t.clamp(lo, hi);
    if (segs[i].end - t).abs() < 1e-6 {
        return false;
    }
    segs[i].end = t;
    segs[i + 1].start = t;
    segs[i].thumb = None;
    segs[i + 1].thumb = None;
    true
}

/// `t` pulled onto the nearest of `points` within `tolerance` seconds.
pub fn snap(t: f64, points: &[f64], tolerance: f64) -> f64 {
    points.iter().copied().filter(|p| (p - t).abs() <= tolerance).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs())).unwrap_or(t)
}

/// Back to one piece: the whole file (keeps the first segment's id).
pub fn whole(a: &Asset) -> Vec<Segment> {
    let mut s = super::media::whole_segment(a);
    if let Some(first) = a.segments.first() {
        s.id = first.id.clone();
    }
    vec![s]
}

/// Segments for the given ranges (fresh ids, no pictures yet).
pub fn from_ranges(asset_id: &str, ranges: &[(f64, f64)]) -> Vec<Segment> {
    let mut segs: Vec<Segment> = ranges
        .iter()
        .enumerate()
        .map(|(i, (a, b))| Segment { id: new_id("s"), asset_id: asset_id.to_string(), start: *a, end: *b, label: format!("片段 {}", i + 1), ..Default::default() })
        .collect();
    renumber(&mut segs);
    segs
}

/// After an edit: each old segment id that is gone → the new segment holding the old one's middle
/// (for the project's 必用镜头 and 参考片 fills).
pub fn remap(old: &[Segment], new: &[Segment]) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for o in old {
        if new.iter().any(|n| n.id == o.id) {
            continue;
        }
        if let Some(i) = index_at(new, (o.start + o.end) / 2.) {
            m.insert(o.id.clone(), new[i].id.clone());
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(d: f64) -> Asset {
        let mut a = super::super::media::new_asset(std::path::Path::new("a.mp4")).unwrap();
        a.duration = d;
        a.segments = vec![super::super::media::whole_segment(&a)];
        a
    }

    fn covers(segs: &[Segment], d: f64) {
        assert_eq!(segs[0].start, 0.);
        assert!((segs.last().unwrap().end - d).abs() < 1e-9);
        for w in segs.windows(2) {
            assert!((w[0].end - w[1].start).abs() < 1e-9, "contiguous: {:?}", segs.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn cut_merge_move() {
        let a = asset(20.);
        let mut s = a.segments.clone();
        assert_eq!(s[0].label, "整条素材");
        assert_eq!(split_at(&mut s, 5.), Some(1));
        assert_eq!(split_at(&mut s, 12.), Some(2));
        covers(&s, 20.);
        assert_eq!(s.iter().map(|x| x.label.as_str()).collect::<Vec<_>>(), ["片段 1", "片段 2", "片段 3"]);
        assert!(split_at(&mut s, 12.2).is_none(), "too close to a cut");
        assert!(split_at(&mut s, 30.).is_none());
        // a name the AI gave survives renumbering
        s[1].label = "热水注入".into();
        assert!(move_boundary(&mut s, 0, 6.5));
        assert_eq!((s[0].end, s[1].start), (6.5, 6.5));
        assert!(move_boundary(&mut s, 0, 100.), "clamped, still moves");
        assert!((s[0].end - (12. - MIN_LEN)).abs() < 1e-9);
        covers(&s, 20.);
        let first = s[0].id.clone();
        assert!(merge_next(&mut s, 0));
        assert_eq!((s.len(), s[0].id.as_str(), s[0].end), (2, first.as_str(), 12.));
        assert!(!merge_next(&mut s, 1));
        covers(&s, 20.);
    }

    #[test]
    fn snapping_and_ranges() {
        assert_eq!(snap(5.03, &[2., 5., 9.], 0.2), 5.);
        assert_eq!(snap(5.5, &[2., 5., 9.], 0.2), 5.5);
        let segs = from_ranges("a", &[(0., 3.), (3., 8.), (8., 10.)]);
        assert_eq!(boundary_range(&segs, 0), Some((MIN_LEN, 8. - MIN_LEN)));
        assert_eq!(boundary_range(&segs, 2), None);
        assert_eq!(index_at(&segs, 3.), Some(1));
        assert_eq!(index_at(&segs, 10.), Some(2));
    }

    #[test]
    fn ids_follow_the_picture() {
        let old = from_ranges("a", &[(0., 4.), (4., 10.)]);
        let mut new = old.clone();
        merge_next(&mut new, 0);
        let m = remap(&old, &new);
        assert_eq!(m.get(&old[1].id), Some(&old[0].id), "the merged-away segment points at the one that took it in");
        assert!(!m.contains_key(&old[0].id));
        let mut a = asset(10.);
        a.segments = old.clone();
        let back = whole(&a);
        assert_eq!((back.len(), back[0].id.as_str(), back[0].label.as_str()), (1, old[0].id.as_str(), "整条素材"));
    }
}
