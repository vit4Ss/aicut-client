//! Editing operations on the main video track, plus undo/redo. Clips play back to back, so a clip's
//! position on the timeline is the sum of the durations before it.

use super::model::{audio_key, new_id, pip_key, Anim, Clip, ClipLook, Project, TextAnim, Timeline};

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
    if !can_split(0., off, c.duration()) {
        return None;
    }
    let cut = c.src_in + off * c.look.speed();
    tl.clips[i].src_out = cut;
    tl.clips[i].by_ai = false;
    let mut right = Clip { id: new_id("c"), src_in: cut, transition: None, by_ai: false, ..c };
    split_edge_effects(&mut tl.clips[i].look, &mut right.look);
    tl.clips.insert(i + 1, right);
    Some(i + 1)
}

fn can_split(start: f64, at: f64, end: f64) -> bool {
    at - start >= MIN_CLIP - 1e-9 && end - at >= MIN_CLIP - 1e-9
}

/// Keep entrance/exit effects on the outside edges of the original item.
fn split_edge_effects(left: &mut ClipLook, right: &mut ClipLook) {
    left.fade_out = 0.;
    left.anim_out = Anim::None;
    right.fade_in = 0.;
    right.anim_in = Anim::None;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitTarget {
    Main,
    Overlay(usize),
    Sound(usize),
    Text(usize),
    Caption(usize),
}

/// Split only the chosen item. The right half is selected afterwards. On auxiliary tracks it keeps
/// the item's identity so its inspector follows it through undo and redo.
pub fn split_item(tl: &mut Timeline, target: SplitTarget, at: f64) -> Result<usize, &'static str> {
    let outside = t!("把播放头移到所选片段内，切点两侧各需至少 0.2 秒");
    let locked = t!("这条轨道已锁定，点轨道左边的锁解开");
    match target {
        SplitTarget::Main => {
            if tl.track("main").locked {
                return Err(locked);
            }
            if let Some((i, _)) = clip_at(tl, at) {
                if tl.clips[i].locked {
                    return Err(t!("这个镜头已锁定，先解锁才能分割"));
                }
            }
            split(tl, at).ok_or(outside)
        }
        SplitTarget::Overlay(i) | SplitTarget::Sound(i) => {
            let overlay = matches!(target, SplitTarget::Overlay(_));
            let items = if overlay { &mut tl.overlays } else { &mut tl.sounds };
            let left = items.get_mut(i).ok_or(outside)?;
            let key = if overlay { pip_key(left.track) } else { audio_key(left.track) };
            if tl.tracks.get(&key).is_some_and(|state| state.locked) {
                return Err(locked);
            }
            if !can_split(left.start, at, left.end()) {
                return Err(outside);
            }
            let source_cut = left.src_in + (at - left.start) * left.look.speed();
            let mut right = left.clone();
            left.id = new_id("p");
            right.start = at;
            right.src_in = source_cut;
            left.src_out = source_cut;
            split_edge_effects(&mut left.look, &mut right.look);
            items.insert(i + 1, right);
            Ok(i + 1)
        }
        SplitTarget::Text(i) => {
            if tl.track("text").locked {
                return Err(locked);
            }
            let left = tl.texts.get_mut(i).ok_or(outside)?;
            if !can_split(left.start, at, left.end()) {
                return Err(outside);
            }
            let mut right = left.clone();
            left.id = new_id("t");
            right.duration = left.end() - at;
            right.start = at;
            right.anim_in = TextAnim::None;
            left.duration = at - left.start;
            left.anim_out = TextAnim::None;
            left.by_ai = false;
            right.by_ai = false;
            tl.texts.insert(i + 1, right);
            Ok(i + 1)
        }
        SplitTarget::Caption(i) => {
            let left = tl.captions.get_mut(i).ok_or(outside)?;
            if !can_split(left.start, at, left.end) {
                return Err(outside);
            }
            let mut right = left.clone();
            left.id = new_id("cap");
            right.start = at;
            left.end = at;
            tl.captions.insert(i + 1, right);
            Ok(i + 1)
        }
    }
}

/// Remove a through edit without discarding a transition, an effect, or a shot's AI provenance.
pub fn join_at_cut(tl: &mut Timeline, right_index: usize) -> Result<usize, &'static str> {
    let incompatible = t!("只能合并同一素材中首尾相接、画面和声音设置一致的镜头");
    let left_index = right_index.checked_sub(1).ok_or(incompatible)?;
    let right = tl.clips.get(right_index).ok_or(incompatible)?;
    let left = &tl.clips[left_index];
    if tl.track("main").locked || left.locked || right.locked {
        return Err(t!("请先解锁主轨和切点两侧的镜头"));
    }
    if right.transition.is_some() || left.look.anim_out != Anim::None || right.look.anim_in != Anim::None
        || left.look.fade_out > 0. || right.look.fade_in > 0.
    {
        return Err(t!("切点处有转场、动画或声音淡化，移除后可以合并"));
    }
    let mut look = left.look.clone();
    // The two outer edges may have different effects. Everything else must match.
    look.fade_in = right.look.fade_in;
    look.fade_out = right.look.fade_out;
    look.anim_in = right.look.anim_in;
    look.anim_out = right.look.anim_out;
    if left.asset_id != right.asset_id || (left.src_out - right.src_in).abs() > 1e-6
        || look != right.look || left.ai != right.ai || left.reversed_from != right.reversed_from
    {
        return Err(incompatible);
    }
    let right = tl.clips.remove(right_index);
    let left = &mut tl.clips[left_index];
    left.src_out = right.src_out;
    left.look.fade_out = right.look.fade_out;
    left.look.anim_out = right.look.anim_out;
    left.by_ai = false;
    Ok(left_index)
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

/// What an item on another track sits over: the main clip under its start and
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
    v.extend(tl.captions.iter().map(|o| (4, o.id.clone(), o.start)));
    v
}

/// Where every item sits over the main track now.
pub fn anchors(tl: &Timeline) -> Vec<Anchor> {
    let st = starts(tl);
    items(tl)
        .into_iter()
        .filter_map(|(kind, id, start)| {
            let time = start.max(0.);
            if time >= st[st.len() - 1] {
                return None;
            }
            let i = st.partition_point(|&s| s <= time) - 1;
            Some(Anchor { kind, id, start, clip: tl.clips[i].id.clone(), offset: start - st[i] })
        })
        .collect()
}

/// 联动: after an edit of the main track, items the edit itself did not move follow the clip they were over
/// (by its id). Items whose clip is gone stay where they were.
pub fn relink(tl: &mut Timeline, anchors: &mut [Anchor]) {
    if tl.unlinked || anchors.is_empty() {
        return;
    }
    let starts = starts(tl);
    let clips: std::collections::HashMap<_, _> = tl.clips.iter().map(|c| c.id.as_str()).zip(starts).collect();
    let mut times = std::collections::HashMap::new();
    times.extend(tl.overlays.iter_mut().map(|o| ((0, o.id.as_str()), (&mut o.start, None))));
    times.extend(tl.sounds.iter_mut().map(|o| ((1, o.id.as_str()), (&mut o.start, None))));
    times.extend(tl.texts.iter_mut().map(|o| ((2, o.id.as_str()), (&mut o.start, None))));
    times.extend(tl.voice.iter_mut().map(|o| ((3, o.id.as_str()), (&mut o.start, None))));
    times.extend(tl.captions.iter_mut().map(|c| ((4, c.id.as_str()), (&mut c.start, Some(&mut c.end)))));
    for a in anchors {
        let Some(clip_start) = clips.get(a.clip.as_str()) else { continue };
        let Some((start, end)) = times.remove(&(a.kind, a.id.as_str())) else { continue };
        if (*start - a.start).abs() > 1e-9 {
            continue; // the edit moved the item explicitly
        }
        let next = (clip_start + a.offset).max(0.);
        if let Some(end) = end {
            *end += next - *start;
        }
        *start = next;
        // A trim drag can revisit the same cut repeatedly; keep the anchor on its original clip.
        a.start = next;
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
        let mut before = anchors(&tl);
        // the first clip goes: everything after moves 3 s left, and so do the items over it
        tl.clips.remove(0);
        relink(&mut tl, &mut before);
        assert!((tl.overlays[0].start - 1.0).abs() < 1e-9, "{}", tl.overlays[0].start);
        assert!((tl.texts[0].start - 4.5).abs() < 1e-9);
        // an item the edit moved itself is left alone
        let mut before = anchors(&tl);
        tl.overlays[0].start = 2.5;
        let moved = tl.clips.remove(0);
        tl.clips.push(moved);
        relink(&mut tl, &mut before);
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
    fn split_and_join_a_through_edit_preserve_source_and_outer_effects() {
        use crate::core::model::{Transition, TransitionKind};
        let mut t = tl(&[(0., 1.), (2., 8.)]);
        let c = &mut t.clips[1];
        c.ai = true;
        c.by_ai = true;
        c.look.speed = 2.;
        c.look.fade_in = 0.3;
        c.look.fade_out = 0.4;
        c.look.anim_in = Anim::Left;
        c.look.anim_out = Anim::Fade;
        c.transition = Some(Transition { kind: TransitionKind::Dissolve, dur: 0.5 });
        let before = c.clone();
        let right = split_item(&mut t, SplitTarget::Main, 2.).unwrap();
        assert_eq!(right, 2);
        assert_eq!((t.clips[1].src_out, t.clips[2].src_in, t.duration()), (4., 4., 4.));
        assert_ne!(t.clips[1].id, t.clips[2].id);
        assert_eq!(t.clips[1].transition, before.transition);
        assert_eq!(t.clips[2].transition, None);
        assert_eq!((t.clips[1].look.fade_out, t.clips[2].look.fade_in), (0., 0.));
        assert_eq!((t.clips[1].look.anim_out, t.clips[2].look.anim_in), (Anim::None, Anim::None));
        assert!(t.clips[1].ai && t.clips[2].ai);
        assert_eq!(join_at_cut(&mut t, right), Ok(1));
        let joined = &t.clips[1];
        assert_eq!((&joined.id, joined.src_in, joined.src_out), (&before.id, 2., 8.));
        assert_eq!(joined.look, before.look);
        assert_eq!(joined.transition, before.transition);
        assert!(joined.ai && !joined.by_ai);
    }

    #[test]
    fn joining_refuses_a_real_edit_or_a_lock_without_changing_it() {
        let mut original = tl(&[(0., 3.)]);
        split_item(&mut original, SplitTarget::Main, 1.).unwrap();
        let changes: &[fn(&mut Timeline)] = &[
            |t| t.clips[1].asset_id.push('x'),
            |t| t.clips[1].src_in += 0.01,
            |t| t.clips[1].look.speed = 2.,
            |t| t.clips[1].ai = true,
            |t| t.clips[1].reversed_from = Some(("orig".into(), 0., 3.)),
            |t| t.clips[0].look.fade_out = 0.2,
            |t| t.clips[1].look.anim_in = Anim::Fade,
            |t| t.clips[1].transition = Some(crate::core::model::Transition { kind: crate::core::model::TransitionKind::Slide, dur: 0.5 }),
            |t| t.clips[0].locked = true,
            |t| t.clips[1].locked = true,
            |t| t.tracks.entry("main".into()).or_default().locked = true,
        ];
        for change in changes {
            let mut t = original.clone();
            change(&mut t);
            let before = serde_json::to_value(&t).unwrap();
            assert!(join_at_cut(&mut t, 1).is_err());
            assert_eq!(serde_json::to_value(&t).unwrap(), before);
        }
        assert!(join_at_cut(&mut original, 0).is_err());
        assert!(join_at_cut(&mut original, 2).is_err());
    }

    #[test]
    fn cutting_auxiliary_tracks_never_cuts_the_main_track() {
        use crate::core::model::{Caption, Placed, TextItem, TextStyle};
        let mut t = tl(&[(0., 10.)]);
        let mut item = Placed::new("source", 2, 3., 8., 14.);
        item.look.speed = 2.;
        item.look.fade_in = 0.4;
        item.look.fade_out = 0.3;
        item.x = 0.25;
        item.scale = 0.75;
        t.overlays.push(item.clone());
        t.sounds.push(item.clone());
        let mut title = TextItem::new(TextStyle::Price, 3., "限时优惠");
        title.anim_in = TextAnim::Type;
        title.anim_out = TextAnim::Fade;
        t.texts.push(title);
        t.captions.push(Caption { id: "sub".into(), start: 3., end: 6., text: "第二件半价".into() });

        for (target, key) in [(SplitTarget::Overlay(0), "pip2"), (SplitTarget::Sound(0), "audio2"), (SplitTarget::Text(0), "text"), (SplitTarget::Main, "main")] {
            t.tracks.entry(key.into()).or_default().locked = true;
            assert!(split_item(&mut t, target, 4.).is_err());
            t.tracks.get_mut(key).unwrap().locked = false;
        }
        for target in [SplitTarget::Overlay(0), SplitTarget::Sound(0), SplitTarget::Text(0), SplitTarget::Caption(0)] {
            for at in [2., 3.1, 5.9, 8.] {
                assert!(split_item(&mut t, target, at).is_err());
            }
            assert_eq!(split_item(&mut t, target, 4.), Ok(1));
        }
        for pair in [&t.overlays, &t.sounds] {
            let (left, right) = (&pair[0], &pair[1]);
            assert_ne!(left.id, right.id);
            assert_eq!((left.start, left.src_in, left.src_out), (3., 8., 10.));
            assert_eq!((right.start, right.src_in, right.src_out, right.end()), (4., 10., 14., 6.));
            assert_eq!((left.look.fade_out, right.look.fade_in), (0., 0.));
            assert_eq!((left.look.fade_in, right.look.fade_out), (0.4, 0.3));
            assert_eq!((right.track, right.scale, right.x), (2, 0.75, 0.25));
        }
        assert_eq!((t.texts[0].end(), t.texts[1].start, t.texts[1].end()), (4., 4., 5.5));
        assert_eq!((t.texts[0].anim_out, t.texts[1].anim_in), (TextAnim::None, TextAnim::None));
        assert_eq!((t.captions[0].end, t.captions[1].start, t.captions[1].end), (4., 4., 6.));
        t.captions[1].text = "现在下单".into();
        assert_eq!(t.captions[0].text, "第二件半价");
        assert_eq!(t.clips.len(), 1);
        assert_eq!(t.duration(), 10.);
    }

    #[test]
    fn source_captions_follow_the_clip_at_their_start_only_while_linked() {
        use crate::core::model::Caption;
        let mut t = tl(&[(0., 1.), (4., 7.)]);
        t.captions = vec![
            Caption { id: "first".into(), start: 0.2, end: 0.8, text: "一".into() },
            Caption { id: "second".into(), start: 1., end: 2.5, text: "二".into() },
        ];
        let mut before = anchors(&t);
        move_clip(&mut t, 1, 0);
        t.unlinked = true;
        relink(&mut t, &mut before);
        assert_eq!((t.captions[1].start, t.captions[1].end), (1., 2.5));
        t.unlinked = false;
        relink(&mut t, &mut before);
        assert_eq!((t.captions[1].start, t.captions[1].end), (0., 1.5));
        assert_eq!((t.captions[0].start, t.captions[0].end), (3.2, 3.8));
    }

    #[test]
    fn dragging_a_cut_back_and_forth_keeps_the_original_caption_anchors() {
        use crate::core::model::Caption;
        let mut t = tl(&[(0., 2.), (0., 3.)]);
        t.captions = vec![
            Caption { id: "first".into(), start: 1.5, end: 1.75, text: "一".into() },
            Caption { id: "second".into(), start: 2.5, end: 3., text: "二".into() },
        ];
        let mut linked = anchors(&t);
        for edge in [1., 0.5, 2.25, 2.] {
            t.clips[0].src_out = edge;
            relink(&mut t, &mut linked);
            assert_eq!((t.captions[0].start, t.captions[0].end), (1.5, 1.75));
            assert_eq!((t.captions[1].start, t.captions[1].end), (edge + 0.5, edge + 1.));
        }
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
