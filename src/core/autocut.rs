//! Local quick first cut, used until the cloud AI service is connected.
//! Rule: 必用镜头 first (in the order they were pinned), then the remaining segments in file order,
//! each shortened to a fair share of the target length, until the target length is filled.

use super::model::{new_id, Clip, Project, Segment};

/// Longest a single shot may run in a short promo.
const MAX_SHOT: f64 = 4.0;
const MIN_SHOT: f64 = 1.2;

pub fn build(project: &Project) -> Vec<Clip> {
    let target = project.brief.duration.max(5) as f64;
    let all: Vec<&Segment> = project
        .assets
        .iter()
        .filter(|a| a.is_ready() && a.kind != super::model::AssetKind::Audio && !a.ai)
        .flat_map(|a| a.segments.iter())
        .collect();
    if all.is_empty() {
        return Vec::new();
    }
    let mut order: Vec<&Segment> = project.pinned.iter().filter_map(|id| all.iter().copied().find(|s| &s.id == id)).collect();
    for s in &all {
        if !order.iter().any(|o| o.id == s.id) {
            order.push(s);
        }
    }
    // How long each shot gets: spread the target over the shots we have, within MIN..MAX.
    let share = (target / order.len() as f64).clamp(MIN_SHOT, MAX_SHOT);
    let mut picked: Vec<(&Segment, Clip)> = Vec::new();
    let mut total = 0.;
    for s in order {
        if total >= target - 0.05 {
            break;
        }
        let pinned = project.pinned.contains(&s.id);
        let want = if pinned { s.duration().min(MAX_SHOT) } else { share };
        let len = want.min(s.duration()).min(target - total);
        if len < 0.5 {
            continue;
        }
        // Take the middle of the segment: the start often still carries the previous shot's motion.
        let src_in = s.start + ((s.duration() - len) / 2.).max(0.);
        picked.push((s, Clip { id: new_id("c"), asset_id: s.asset_id.clone(), src_in, src_out: src_in + len, locked: pinned, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None }));
        total += len;
    }
    // Not enough footage at the fair share: let shots grow inside their own segment,
    // first up to MAX_SHOT each, then (only if still short) as long as the segment allows.
    for cap in [MAX_SHOT, f64::INFINITY] {
        for (seg, clip) in picked.iter_mut() {
            let missing = target - total;
            if missing < 0.05 {
                break;
            }
            let room = (seg.duration().min(cap) - clip.duration()).max(0.);
            let add = room.min(missing);
            if add <= 0. {
                continue;
            }
            let after = (seg.end - clip.src_out).min(add / 2. + (add / 2. - (clip.src_in - seg.start)).max(0.));
            let before = add - after;
            clip.src_in -= before;
            clip.src_out += after;
            total += add;
        }
    }
    picked.into_iter().map(|(_, c)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::*;
    use chrono::Local;

    fn project(segs: &[(f64, f64)], pinned: &[usize], target: u32) -> Project {
        let segments: Vec<Segment> = segs
            .iter()
            .enumerate()
            .map(|(i, (a, b))| Segment { id: format!("s{i}"), asset_id: "a1".into(), start: *a, end: *b, label: String::new(), ..Default::default() })
            .collect();
        let mut asset = crate::core::media::new_asset(std::path::Path::new("x.mp4")).unwrap();
        asset.id = "a1".into();
        asset.status = AssetStatus::Ready;
        asset.segments = segments;
        Project {
            version: 1,
            id: "p".into(),
            name: "t".into(),
            created: Local::now(),
            modified: Local::now(),
            brief: Brief { duration: target, ..Default::default() },
            assets: vec![asset],
            pinned: pinned.iter().map(|i| format!("s{i}")).collect(),
            timeline: Default::default(),
            exports: Vec::new(),
            reference: None,
            extracts: Vec::new(),
        }
    }

    #[test]
    fn fills_target_with_pinned_first() {
        let p = project(&[(0., 6.), (6., 9.), (9., 20.), (20., 22.), (22., 30.)], &[3], 15);
        let clips = build(&p);
        let total: f64 = clips.iter().map(|c| c.duration()).sum();
        assert!((total - 15.).abs() < 0.06, "total {total}");
        assert_eq!(clips[0].src_in, 20., "pinned segment comes first");
        assert!(clips[0].locked);
        assert!(clips.iter().all(|c| c.duration() <= MAX_SHOT + 1e-9 && c.src_out <= 30. + 1e-9));
        let segs = &p.assets[0].segments;
        for c in &clips {
            assert!(segs.iter().any(|s| c.src_in >= s.start - 1e-9 && c.src_out <= s.end + 1e-9), "clip stays inside one segment: {c:?}");
        }
    }

    #[test]
    fn short_footage_gives_short_cut_and_empty_gives_nothing() {
        let p = project(&[(0., 3.)], &[], 15);
        let clips = build(&p);
        assert_eq!(clips.len(), 1);
        assert!((clips[0].duration() - 3.).abs() < 1e-9);
        assert!(build(&project(&[], &[], 15)).is_empty());
    }
}
