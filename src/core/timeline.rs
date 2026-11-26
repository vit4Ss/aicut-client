//! Editing operations on the main video track, plus undo/redo. Clips play back to back, so a clip's
//! position on the timeline is the sum of the durations before it.

use super::model::{new_id, Clip, Project, Timeline};

/// Shortest clip the editor allows (seconds).
pub const MIN_CLIP: f64 = 0.2;

/// Timeline start of every clip, plus the total length as the last element.
pub fn starts(t: &Timeline) -> Vec<f64> {
    let mut out = Vec::with_capacity(t.clips.len() + 1);
    let mut acc = 0.;
    for c in &t.clips {
        out.push(acc);
        acc += c.duration();
    }
    out.push(acc);
    out
}

/// Which clip plays at timeline time `t`, and how far into it (seconds). The end of the timeline maps to the last clip.
pub fn clip_at(tl: &Timeline, t: f64) -> Option<(usize, f64)> {
    let s = starts(tl);
    if tl.clips.is_empty() {
        return None;
    }
    let t = t.clamp(0., *s.last().unwrap());
    for i in 0..tl.clips.len() {
        if t < s[i + 1] || i + 1 == tl.clips.len() {
            return Some((i, t - s[i]));
        }
    }
    None
}

/// Source time (in the clip's asset) shown at timeline time `t`.
pub fn source_time_at(tl: &Timeline, t: f64) -> Option<(usize, f64)> {
    clip_at(tl, t).map(|(i, off)| (i, (tl.clips[i].src_in + off).min(tl.clips[i].src_out)))
}

/// Split the clip under timeline time `t`. Returns the index of the new right-hand clip.
/// Refuses when either half would be shorter than MIN_CLIP.
pub fn split(tl: &mut Timeline, t: f64) -> Option<usize> {
    let (i, off) = clip_at(tl, t)?;
    let c = tl.clips[i].clone();
    if off < MIN_CLIP || c.duration() - off < MIN_CLIP {
        return None;
    }
    let cut = c.src_in + off;
    tl.clips[i].src_out = cut;
    let right = Clip { id: new_id("c"), src_in: cut, ..c };
    tl.clips.insert(i + 1, right);
    Some(i + 1)
}

/// Move the in point by `delta` seconds, staying inside the source and keeping MIN_CLIP. Returns the applied delta.
pub fn trim_in(tl: &mut Timeline, i: usize, delta: f64, source_len: f64) -> f64 {
    let c = &mut tl.clips[i];
    let new_in = (c.src_in + delta).clamp(0., (c.src_out - MIN_CLIP).max(0.)).min(source_len);
    let applied = new_in - c.src_in;
    c.src_in = new_in;
    applied
}

/// Move the out point by `delta` seconds, staying inside the source and keeping MIN_CLIP. Returns the applied delta.
pub fn trim_out(tl: &mut Timeline, i: usize, delta: f64, source_len: f64) -> f64 {
    let c = &mut tl.clips[i];
    let new_out = (c.src_out + delta).clamp(c.src_in + MIN_CLIP, source_len.max(c.src_in + MIN_CLIP));
    let applied = new_out - c.src_out;
    c.src_out = new_out;
    applied
}

/// Swap clip `i` with its neighbour (`-1` left, `+1` right). Returns the clip's new index.
pub fn shift(tl: &mut Timeline, i: usize, dir: i32) -> usize {
    let j = i as i64 + dir as i64;
    if j < 0 || j as usize >= tl.clips.len() {
        return i;
    }
    tl.clips.swap(i, j as usize);
    j as usize
}

/// Insert a piece of a source after clip `after` (None = at the end). Returns its index.
pub fn insert(tl: &mut Timeline, after: Option<usize>, asset_id: &str, src_in: f64, src_out: f64) -> usize {
    let c = Clip { id: new_id("c"), asset_id: asset_id.to_string(), src_in, src_out: src_out.max(src_in + MIN_CLIP), locked: false, ai: false };
    let at = after.map(|i| (i + 1).min(tl.clips.len())).unwrap_or(tl.clips.len());
    tl.clips.insert(at, c);
    at
}

/// Replace what clip `i` shows, keeping its length when the new source is long enough.
pub fn replace(tl: &mut Timeline, i: usize, asset_id: &str, seg_start: f64, seg_end: f64) {
    let c = &mut tl.clips[i];
    let want = c.duration();
    let len = want.min((seg_end - seg_start).max(MIN_CLIP));
    let src_in = seg_start + ((seg_end - seg_start - len) / 2.).max(0.);
    c.asset_id = asset_id.to_string();
    c.src_in = src_in;
    c.src_out = src_in + len;
    c.ai = false;
}

/// Source length of the clip's asset (images: their still duration).
pub fn source_len(p: &Project, asset_id: &str) -> f64 {
    p.assets.iter().find(|a| a.id == asset_id).map(|a| if a.duration > 0. { a.duration } else { 3. }).unwrap_or(0.)
}

/// Snapshot-based undo history for the timeline.
#[derive(Default, Debug)]
pub struct History {
    undo: Vec<Timeline>,
    redo: Vec<Timeline>,
}

impl History {
    const LIMIT: usize = 100;

    /// Call before changing the timeline.
    pub fn record(&mut self, before: &Timeline) {
        self.undo.push(before.clone());
        if self.undo.len() > Self::LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    pub fn undo(&mut self, current: &Timeline) -> Option<Timeline> {
        let prev = self.undo.pop()?;
        self.redo.push(current.clone());
        Some(prev)
    }
    pub fn redo(&mut self, current: &Timeline) -> Option<Timeline> {
        let next = self.redo.pop()?;
        self.undo.push(current.clone());
        Some(next)
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tl(lens: &[(f64, f64)]) -> Timeline {
        Timeline {
            clips: lens.iter().map(|(a, b)| Clip { id: new_id("c"), asset_id: "a".into(), src_in: *a, src_out: *b, locked: false, ai: false }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn positions_and_lookup() {
        let t = tl(&[(0., 2.), (10., 12.5), (5., 6.)]);
        assert_eq!(starts(&t), vec![0., 2., 4.5, 5.5]);
        assert_eq!(clip_at(&t, 0.), Some((0, 0.)));
        assert_eq!(clip_at(&t, 3.), Some((1, 1.)));
        assert_eq!(clip_at(&t, 5.5), Some((2, 1.)), "end maps to last clip");
        assert_eq!(source_time_at(&t, 3.), Some((1, 11.)));
        assert!(clip_at(&Timeline::default(), 1.).is_none());
    }

    #[test]
    fn split_keeps_total_and_refuses_tiny_halves() {
        let mut t = tl(&[(0., 2.), (10., 12.5)]);
        assert_eq!(split(&mut t, 3.0), Some(2));
        assert_eq!(t.clips.len(), 3);
        assert_eq!((t.clips[1].src_in, t.clips[1].src_out), (10., 11.));
        assert_eq!((t.clips[2].src_in, t.clips[2].src_out), (11., 12.5));
        assert!((t.duration() - 4.5).abs() < 1e-9);
        assert_eq!(split(&mut t, 2.05), None, "0.05 s piece is too short");
    }

    #[test]
    fn trims_stay_inside_source() {
        let mut t = tl(&[(1., 3.)]);
        assert_eq!(trim_in(&mut t, 0, -5., 10.), -1.);
        assert_eq!(t.clips[0].src_in, 0.);
        trim_in(&mut t, 0, 10., 10.);
        assert!((t.clips[0].src_in - (3. - MIN_CLIP)).abs() < 1e-9);
        assert!((trim_out(&mut t, 0, 100., 10.) - 7.).abs() < 1e-9);
        assert_eq!(t.clips[0].src_out, 10.);
        trim_out(&mut t, 0, -100., 10.);
        assert!((t.clips[0].duration() - MIN_CLIP).abs() < 1e-9);
    }

    #[test]
    fn shift_insert_replace_and_history() {
        let mut t = tl(&[(0., 1.), (2., 3.)]);
        let mut h = History::default();
        h.record(&t);
        assert_eq!(shift(&mut t, 0, 1), 1);
        assert_eq!(t.clips[0].src_in, 2.);
        assert_eq!(shift(&mut t, 1, 1), 1, "can't move past the end");
        let i = insert(&mut t, Some(0), "b", 4., 6.);
        assert_eq!(i, 1);
        assert_eq!(t.clips[1].asset_id, "b");
        replace(&mut t, 1, "c", 10., 11.);
        assert_eq!((t.clips[1].src_in, t.clips[1].src_out), (10., 11.), "shorter source: clip shrinks to fit");
        let undone = h.undo(&t).unwrap();
        assert_eq!(undone.clips.len(), 2);
        assert!(h.can_redo());
        let redone = h.redo(&undone).unwrap();
        assert_eq!(redone.clips.len(), 3);
    }
}
