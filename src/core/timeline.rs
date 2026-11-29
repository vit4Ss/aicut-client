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
    clip_at(tl, t).map(|(i, off)| (i, (tl.clips[i].src_in + off * tl.clips[i].look.speed()).min(tl.clips[i].src_out)))
}

/// Split the clip under timeline time `t`. Returns the index of the new right-hand clip.
/// Refuses when either half would be shorter than MIN_CLIP.
pub fn split(tl: &mut Timeline, t: f64) -> Option<usize> {
    let (i, off) = clip_at(tl, t)?;
    let c = tl.clips[i].clone();
    if off < MIN_CLIP || c.duration() - off < MIN_CLIP {
        return None;
    }
    let cut = c.src_in + off * c.look.speed();
    tl.clips[i].src_out = cut;
    let right = Clip { id: new_id("c"), src_in: cut, ..c };
    tl.clips.insert(i + 1, right);
    Some(i + 1)
}

/// Move the in point by `delta` timeline seconds (the source moves `delta × speed`), staying inside the source
/// and keeping MIN_CLIP. Returns the applied source delta.
pub fn trim_in(tl: &mut Timeline, i: usize, delta: f64, source_len: f64) -> f64 {
    let c = &mut tl.clips[i];
    let sp = c.look.speed();
    let new_in = (c.src_in + delta * sp).clamp(0., (c.src_out - MIN_CLIP * sp).max(0.)).min(source_len);
    let applied = new_in - c.src_in;
    c.src_in = new_in;
    applied
}

/// Move the out point by `delta` timeline seconds (see trim_in). Returns the applied source delta.
pub fn trim_out(tl: &mut Timeline, i: usize, delta: f64, source_len: f64) -> f64 {
    let c = &mut tl.clips[i];
    let sp = c.look.speed();
    let new_out = (c.src_out + delta * sp).clamp(c.src_in + MIN_CLIP * sp, source_len.max(c.src_in + MIN_CLIP * sp));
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
    let c = Clip { id: new_id("c"), asset_id: asset_id.to_string(), src_in, src_out: src_out.max(src_in + MIN_CLIP), locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None };
    let at = after.map(|i| (i + 1).min(tl.clips.len())).unwrap_or(tl.clips.len());
    tl.clips.insert(at, c);
    at
}

/// Replace what clip `i` shows, keeping its length when the new source is long enough.
pub fn replace(tl: &mut Timeline, i: usize, asset_id: &str, seg_start: f64, seg_end: f64) {
    let c = &mut tl.clips[i];
    let want = c.src_out - c.src_in; // same source length: the clip keeps its timeline length at its speed
    let len = want.min((seg_end - seg_start).max(MIN_CLIP));
    let src_in = seg_start + ((seg_end - seg_start - len) / 2.).max(0.);
    c.asset_id = asset_id.to_string();
    c.src_in = src_in;
    c.src_out = src_in + len;
    c.ai = false;
}

/// How far a clip of this asset may reach into it: a video's length; an image (photos, 定格) can be shown for as
/// long as the user wants.
pub fn source_len(p: &Project, asset_id: &str) -> f64 {
    p.assets
        .iter()
        .find(|a| a.id == asset_id)
        .map(|a| if a.kind == crate::core::model::AssetKind::Image { 3600. } else if a.duration > 0. { a.duration } else { 3. })
        .unwrap_or(0.)
}

/// Move clip `from` so it lands at boundary `to` (0 = first … len = after the last), counted on the timeline
/// before the move. Returns the clip's new index.
pub fn move_clip(tl: &mut Timeline, from: usize, to: usize) -> usize {
    if from >= tl.clips.len() {
        return from;
    }
    let c = tl.clips.remove(from);
    let at = if to > from { to - 1 } else { to }.min(tl.clips.len());
    tl.clips.insert(at, c);
    at
}

/// The boundary (0..=len) nearest timeline time `t`: where a dragged clip would drop.
pub fn drop_index(tl: &Timeline, t: f64) -> usize {
    let s = starts(tl);
    (0..s.len()).min_by(|&a, &b| (s[a] - t).abs().total_cmp(&(s[b] - t).abs())).unwrap_or(0)
}

/// Remove the clips at these indices (any order, duplicates ignored); locked ones stay. Returns how many went.
pub fn remove_many(tl: &mut Timeline, idx: &[usize]) -> usize {
    let mut v: Vec<usize> = idx.iter().copied().filter(|&i| i < tl.clips.len() && !tl.clips[i].locked).collect();
    v.sort_unstable();
    v.dedup();
    for &i in v.iter().rev() {
        tl.clips.remove(i);
    }
    v.len()
}

/// Insert copies of `clips` (new ids, not locked, not marked as AI's) at index `at`. Returns their indices.
pub fn insert_clips(tl: &mut Timeline, at: usize, clips: &[Clip]) -> std::ops::Range<usize> {
    let at = at.min(tl.clips.len());
    for (k, c) in clips.iter().enumerate() {
        tl.clips.insert(at + k, Clip { id: new_id("c"), locked: false, by_ai: false, ..c.clone() });
    }
    at..at + clips.len()
}

/// Times things snap to: clip boundaries and narration starts / ends.
pub fn snap_points(tl: &Timeline) -> Vec<f64> {
    let mut v = starts(tl);
    for l in &tl.voice {
        v.push(l.start);
        v.push(l.start + l.duration);
    }
    // 踩点: the music's beats
    if let Some(m) = &tl.music {
        v.extend(m.beats.iter().copied());
    }
    v
}

/// `t` moved onto the nearest of `points` when closer than `tol` seconds.
pub fn snap(t: f64, points: &[f64], tol: f64) -> f64 {
    points.iter().copied().filter(|p| (p - t).abs() <= tol).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs())).unwrap_or(t)
}

/// How many clips and lines AI placed or changed that nobody has reviewed yet.
pub fn ai_marks(tl: &Timeline) -> usize {
    tl.clips.iter().filter(|c| c.by_ai).count() + tl.voice.iter().filter(|v| v.by_ai).count()
}

/// Snapshot-based undo history for the timeline. Every step has a name (「分割」「生成初剪」…), so undo can
/// say what it takes back; AI steps are steps like any other.
#[derive(Default, Debug)]
pub struct History {
    undo: Vec<(Timeline, String)>,
    redo: Vec<(Timeline, String)>,
}

impl History {
    const LIMIT: usize = 100;

    /// Call before changing the timeline.
    pub fn record(&mut self, before: &Timeline, label: &str) {
        self.undo.push((before.clone(), label.to_string()));
        if self.undo.len() > Self::LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    pub fn undo(&mut self, current: &Timeline) -> Option<(Timeline, String)> {
        let (prev, label) = self.undo.pop()?;
        self.redo.push((current.clone(), label.clone()));
        Some((prev, label))
    }
    pub fn redo(&mut self, current: &Timeline) -> Option<(Timeline, String)> {
        let (next, label) = self.redo.pop()?;
        self.undo.push((current.clone(), label.clone()));
        Some((next, label))
    }
    /// Forget the last recorded step (a drag that ended up changing nothing).
    pub fn pop_last(&mut self) {
        self.undo.pop();
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|(_, l)| l.as_str())
    }
    #[allow(dead_code)]
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|(_, l)| l.as_str())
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

// ---------------------------------------------------------------- other tracks

/// What an item on another track (画中画, sound, text, narration) sits over: the main clip under its start and
/// how far into it, so 联动 can move it with that clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    kind: u8,
    id: String,
    start: f64,
    clip: String,
    offset: f64,
}

fn items(tl: &Timeline) -> Vec<(u8, String, f64)> {
    let mut v: Vec<(u8, String, f64)> = Vec::new();
    v.extend(tl.overlays.iter().map(|o| (0, o.id.clone(), o.start)));
    v.extend(tl.sounds.iter().map(|o| (1, o.id.clone(), o.start)));
    v.extend(tl.texts.iter().map(|o| (2, o.id.clone(), o.start)));
    v.extend(tl.voice.iter().map(|o| (3, o.id.clone(), o.start)));
    v
}

/// Where every item sits over the main track now.
pub fn anchors(tl: &Timeline) -> Vec<Anchor> {
    let st = starts(tl);
    items(tl)
        .into_iter()
        .filter_map(|(kind, id, start)| {
            let (i, _) = clip_at(tl, start.max(0.))?;
            // past the last clip's end there is nothing to follow
            (start < st[st.len() - 1]).then(|| Anchor { kind, id, start, clip: tl.clips[i].id.clone(), offset: start - st[i] })
        })
        .collect()
}

/// 联动: after an edit of the main track, items the edit itself did not move follow the clip they were over
/// (by its id). Items whose clip is gone stay where they were.
pub fn relink(tl: &mut Timeline, before: &[Anchor]) {
    let st = starts(tl);
    let pos: std::collections::HashMap<&str, f64> = tl.clips.iter().enumerate().map(|(i, c)| (c.id.as_str(), st[i])).collect();
    let target = |a: &Anchor, now: f64| -> Option<f64> {
        if (now - a.start).abs() > 1e-9 {
            return None; // the edit moved it on purpose
        }
        pos.get(a.clip.as_str()).map(|s| (s + a.offset).max(0.))
    };
    let pos_of = |kind: u8, id: &str| before.iter().find(|a| a.kind == kind && a.id == id);
    for o in tl.overlays.iter_mut() {
        if let Some(t) = pos_of(0, &o.id).and_then(|a| target(a, o.start)) {
            o.start = t;
        }
    }
    for o in tl.sounds.iter_mut() {
        if let Some(t) = pos_of(1, &o.id).and_then(|a| target(a, o.start)) {
            o.start = t;
        }
    }
    for o in tl.texts.iter_mut() {
        if let Some(t) = pos_of(2, &o.id).and_then(|a| target(a, o.start)) {
            o.start = t;
        }
    }
    for o in tl.voice.iter_mut() {
        if let Some(t) = pos_of(3, &o.id).and_then(|a| target(a, o.start)) {
            o.start = t;
        }
    }
}

/// The lowest track (1, 2…) where `start..start + len` is free among `list`, ignoring item `skip`.
pub fn free_track(list: &[super::model::Placed], start: f64, len: f64, skip: Option<&str>) -> u8 {
    (1u8..=250)
        .find(|&tr| !list.iter().any(|o| Some(o.id.as_str()) != skip && o.track == tr && o.start < start + len - 1e-6 && start < o.end() - 1e-6))
        .unwrap_or(1)
}

/// Whether item `id` fits on `track` at `start` without covering another one.
pub fn fits(list: &[super::model::Placed], id: &str, track: u8, start: f64, len: f64) -> bool {
    !list.iter().any(|o| o.id != id && o.track == track && o.start < start + len - 1e-6 && start < o.end() - 1e-6)
}

#[cfg(test)]
mod tests {
    #[test]
    fn linked_items_follow_their_clip() {
        use crate::core::model::{Placed, TextItem};
        let mut tl = Timeline::default();
        for (i, d) in [3., 4., 2.].iter().enumerate() {
            insert(&mut tl, if i == 0 { None } else { Some(i - 1) }, "a", 0., *d);
        }
        // a picture-in-picture 1 s into the second clip (starts at 4 s), a text on the third (7.5 s)
        tl.overlays.push(Placed::new("b", 1, 4.0, 0., 1.));
        tl.texts.push(TextItem::new(crate::core::model::TextStyle::Title, 7.5, "x"));
        let before = anchors(&tl);
        // the first clip goes: everything after moves 3 s left, and so do the items over it
        tl.clips.remove(0);
        relink(&mut tl, &before);
        assert!((tl.overlays[0].start - 1.0).abs() < 1e-9, "{}", tl.overlays[0].start);
        assert!((tl.texts[0].start - 4.5).abs() < 1e-9);
        // an item the edit moved itself is left alone
        let before = anchors(&tl);
        tl.overlays[0].start = 2.5;
        let moved = tl.clips.remove(0);
        tl.clips.push(moved);
        relink(&mut tl, &before);
        assert!((tl.overlays[0].start - 2.5).abs() < 1e-9);
    }

    #[test]
    fn new_items_take_the_first_free_track() {
        use crate::core::model::Placed;
        let mut l = vec![Placed::new("a", 1, 0., 0., 4.)];
        assert_eq!(free_track(&l, 2., 1., None), 2, "track 1 is busy 0–4 s");
        assert_eq!(free_track(&l, 4., 1., None), 1, "free after it");
        l.push(Placed::new("b", 2, 1., 0., 2.));
        assert_eq!(free_track(&l, 1.5, 1., None), 3);
        let id = l[0].id.clone();
        assert!(fits(&l, &id, 1, 3., 1.), "an item does not block itself");
        assert!(!fits(&l, &id, 2, 0.5, 1.));
    }

    use super::*;

    fn tl(lens: &[(f64, f64)]) -> Timeline {
        Timeline {
            clips: lens.iter().map(|(a, b)| Clip { id: new_id("c"), asset_id: "a".into(), src_in: *a, src_out: *b, locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None }).collect(),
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
        h.record(&t, "移动镜头");
        assert_eq!(shift(&mut t, 0, 1), 1);
        assert_eq!(t.clips[0].src_in, 2.);
        assert_eq!(shift(&mut t, 1, 1), 1, "can't move past the end");
        let i = insert(&mut t, Some(0), "b", 4., 6.);
        assert_eq!(i, 1);
        assert_eq!(t.clips[1].asset_id, "b");
        replace(&mut t, 1, "c", 10., 11.);
        assert_eq!((t.clips[1].src_in, t.clips[1].src_out), (10., 11.), "shorter source: clip shrinks to fit");
        let (undone, _) = h.undo(&t).unwrap();
        assert_eq!(undone.clips.len(), 2);
        assert!(h.can_redo());
        let (redone, _) = h.redo(&undone).unwrap();
        assert_eq!(redone.clips.len(), 3);
    }

    #[test]
    fn move_drop_copy_and_snap() {
        let mut t = tl(&[(0., 1.), (0., 2.), (0., 3.)]); // starts 0, 1, 3, end 6
        let ids: Vec<String> = t.clips.iter().map(|c| c.id.clone()).collect();
        assert_eq!(drop_index(&t, 2.6), 2);
        assert_eq!(drop_index(&t, 5.0), 3);
        // first clip to the end
        assert_eq!(move_clip(&mut t, 0, 3), 2);
        assert_eq!(t.clips.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), vec![ids[1].clone(), ids[2].clone(), ids[0].clone()]);
        // and back to the front
        assert_eq!(move_clip(&mut t, 2, 0), 0);
        assert_eq!(t.clips[0].id, ids[0]);
        // dropping where it already is changes nothing
        assert_eq!(move_clip(&mut t, 1, 2), 1);
        assert_eq!(t.clips[1].id, ids[1]);

        // copies get new ids and lose lock / AI marks; locked clips survive a multi-delete
        t.clips[0].locked = true;
        t.clips[1].by_ai = true;
        let copy = vec![t.clips[0].clone(), t.clips[1].clone()];
        let r = insert_clips(&mut t, 3, &copy);
        assert_eq!(r, 3..5);
        assert!(t.clips[3].id != ids[0] && !t.clips[3].locked && !t.clips[4].by_ai);
        assert_eq!(remove_many(&mut t, &[4, 0, 3, 3]), 2);
        assert_eq!(t.clips.len(), 3);
        assert!(t.clips[0].locked);

        let pts = snap_points(&t);
        assert_eq!(snap(1.07, &pts, 0.1), 1.0);
        assert_eq!(snap(1.5, &pts, 0.1), 1.5);
    }

    #[test]
    fn history_names_its_steps() {
        let mut h = History::default();
        let a = tl(&[(0., 1.)]);
        let b = tl(&[(0., 2.)]);
        h.record(&a, "生成初剪");
        assert_eq!(h.undo_label(), Some("生成初剪"));
        let (back, label) = h.undo(&b).unwrap();
        assert_eq!((back.clips[0].src_out, label.as_str()), (1., "生成初剪"));
        assert_eq!(h.redo_label(), Some("生成初剪"));
        assert_eq!(h.redo(&back).unwrap().0.clips[0].src_out, 2.);
    }

    #[test]
    fn speed_changes_timeline_length_not_the_source() {
        let mut t = tl(&[(0., 4.), (10., 12.)]);
        t.clips[0].look.speed = 2.;
        assert_eq!(t.clips[0].duration(), 2.);
        assert_eq!(starts(&t), vec![0., 2., 4.]);
        // 1 s into the fast clip is 2 s into its source
        assert_eq!(source_time_at(&t, 1.), Some((0, 2.)));
        let r = split(&mut t, 1.).unwrap();
        assert_eq!((t.clips[0].src_out, t.clips[r].src_in), (2., 2.));
        assert_eq!(t.clips[r].look.speed, 2., "both halves keep the speed");
        // trimming by 0.5 timeline seconds moves the source by 1 s
        trim_out(&mut t, 0, -0.5, 100.);
        assert_eq!(t.clips[0].src_out, 1.);
    }
}
