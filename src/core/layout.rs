//! Panel layout of a workflow page (素材 / 参考片复刻 / 剪辑). Four slots: left, centre and right on top, the
//! bottom one across the whole width; each holds one panel. Dragging a panel onto another swaps the two,
//! dragging the bars between slots resizes them, side and bottom panels fold away. Sizes are shares of the
//! page, so a layout fills any window; minimum sizes keep every panel usable on small screens.

use serde::{Deserialize, Serialize};

/// Thickness of the bars between slots.
pub const SPLIT: f32 = 6.;
/// A folded side panel's width, a folded bottom panel's height.
pub const BAR: f32 = 36.;
pub const MIN_SIDE: f32 = 240.;
pub const MIN_CENTER: f32 = 320.;
pub const MIN_TOP: f32 = 220.;
pub const MIN_BOTTOM: f32 = 150.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Left = 0,
    Center = 1,
    Right = 2,
    Bottom = 3,
}

impl Slot {
    pub const ALL: [Slot; 4] = [Slot::Left, Slot::Center, Slot::Right, Slot::Bottom];
}

/// The bars that resize: right of the left slot, left of the right slot, above the bottom slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    Left,
    Right,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// The panel in each slot: left, centre, right, bottom.
    pub panels: [String; 4],
    /// Shares of the page: width of the left and right slots, height of the bottom slot.
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
    /// Folded slots (the centre never is).
    #[serde(default)]
    pub folded: [bool; 4],
}

impl Layout {
    pub fn new(panels: [&str; 4], left: f32, right: f32, bottom: f32) -> Self {
        Self { panels: panels.map(String::from), left, right, bottom, folded: [false; 4] }
    }

    pub fn slot_of(&self, panel: &str) -> Option<Slot> {
        self.panels.iter().position(|p| p == panel).map(|i| Slot::ALL[i])
    }

    pub fn panel(&self, s: Slot) -> &str {
        &self.panels[s as usize]
    }

    /// Swap two panels' places. Both slots open up (a panel never arrives folded).
    pub fn swap(&mut self, a: &str, b: &str) -> bool {
        let (Some(sa), Some(sb)) = (self.slot_of(a), self.slot_of(b)) else { return false };
        if sa == sb {
            return false;
        }
        self.panels.swap(sa as usize, sb as usize);
        self.folded[sa as usize] = false;
        self.folded[sb as usize] = false;
        true
    }

    pub fn toggle_fold(&mut self, s: Slot) {
        if s != Slot::Center {
            self.folded[s as usize] = !self.folded[s as usize];
        }
    }

    pub fn is_folded(&self, s: Slot) -> bool {
        s != Slot::Center && self.folded[s as usize]
    }

    /// A saved layout that still fits this page's panels (an update may add or rename one), else `default`.
    pub fn checked(saved: Option<&Layout>, default: &Layout) -> Layout {
        match saved {
            Some(l) => {
                let mut a: Vec<&String> = l.panels.iter().collect();
                let mut b: Vec<&String> = default.panels.iter().collect();
                a.sort();
                b.sort();
                let shares_ok = [l.left, l.right, l.bottom].iter().all(|v| v.is_finite() && *v > 0. && *v < 1.);
                if a == b && shares_ok {
                    l.clone()
                } else {
                    default.clone()
                }
            }
            None => default.clone(),
        }
    }

    /// Where the slots go on a page of `w` × `h` (left, centre, right, bottom).
    pub fn rects(&self, w: f32, h: f32) -> [Rect; 4] {
        let bh = if self.folded[3] { BAR } else { (self.bottom * h).clamp(MIN_BOTTOM.min(h * 0.4), (h - MIN_TOP - SPLIT).max(MIN_BOTTOM.min(h * 0.4))) };
        let top = (h - bh - SPLIT).max(0.);
        let side = |share: f32, folded: bool| if folded { BAR } else { (share * w).max(MIN_SIDE) };
        let (mut lw, mut rw) = (side(self.left, self.folded[0]), side(self.right, self.folded[2]));
        let avail = (w - 2. * SPLIT).max(0.);
        // the centre keeps its minimum: open sides give way, in proportion
        if lw + rw + MIN_CENTER > avail {
            let fixed = if self.folded[0] { lw } else { 0. } + if self.folded[2] { rw } else { 0. };
            let flex = lw + rw - fixed;
            if flex > 0. {
                let k = ((avail - MIN_CENTER - fixed) / flex).clamp(0., 1.);
                if !self.folded[0] {
                    lw = (lw * k).max(BAR);
                }
                if !self.folded[2] {
                    rw = (rw * k).max(BAR);
                }
            }
        }
        let cw = (avail - lw - rw).max(0.);
        [
            Rect { x: 0., y: 0., w: lw, h: top },
            Rect { x: lw + SPLIT, y: 0., w: cw, h: top },
            Rect { x: lw + SPLIT + cw + SPLIT, y: 0., w: rw, h: top },
            Rect { x: 0., y: top + SPLIT, w, h: bh },
        ]
    }

    /// The bars between slots, and whether each can be dragged (not next to a folded slot).
    pub fn bars(&self, w: f32, h: f32) -> [(Bar, Rect, bool); 3] {
        let r = self.rects(w, h);
        [
            (Bar::Left, Rect { x: r[0].w, y: 0., w: SPLIT, h: r[0].h }, !self.folded[0]),
            (Bar::Right, Rect { x: r[2].x - SPLIT, y: 0., w: SPLIT, h: r[2].h }, !self.folded[2]),
            (Bar::Bottom, Rect { x: 0., y: r[3].y - SPLIT, w, h: SPLIT }, !self.folded[3]),
        ]
    }

    /// The layout after dragging `bar` by `d` px from where it was in `start`.
    pub fn dragged(start: &Layout, bar: Bar, d: f32, w: f32, h: f32) -> Layout {
        let r = start.rects(w, h);
        let mut l = start.clone();
        let w = w.max(1.);
        let h = h.max(1.);
        match bar {
            Bar::Left => {
                let max = (w - 2. * SPLIT - r[2].w - MIN_CENTER).max(MIN_SIDE);
                l.left = (r[0].w + d).clamp(MIN_SIDE, max) / w;
            }
            Bar::Right => {
                let max = (w - 2. * SPLIT - r[0].w - MIN_CENTER).max(MIN_SIDE);
                l.right = (r[2].w - d).clamp(MIN_SIDE, max) / w;
            }
            Bar::Bottom => {
                let max = (h - MIN_TOP - SPLIT).max(MIN_BOTTOM);
                l.bottom = (r[3].h - d).clamp(MIN_BOTTOM, max) / h;
            }
        }
        l
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Layout {
        Layout::new(["material", "player", "props", "timeline"], 0.26, 0.25, 0.4)
    }

    fn fills(r: &[Rect; 4], w: f32, h: f32) {
        // top row: left | bar | centre | bar | right = full width; top + bar + bottom = full height
        assert!((r[0].w + SPLIT + r[1].w + SPLIT + r[2].w - w).abs() < 0.01, "{r:?}");
        assert!((r[2].x + r[2].w - w).abs() < 0.01);
        assert!((r[0].h + SPLIT + r[3].h - h).abs() < 0.01);
        assert_eq!(r[3].w, w);
    }

    #[test]
    fn fills_any_window() {
        for (w, h) in [(1180., 636.), (1440., 856.), (1920., 1036.), (2560., 1396.), (3840., 2116.)] {
            let r = editor().rects(w, h);
            fills(&r, w, h);
            assert!(r[1].w >= MIN_CENTER - 0.01 && r[0].w >= MIN_SIDE.min(r[0].w) && r[3].h >= MIN_BOTTOM);
            // shares hold on big screens: nothing stays a fixed pixel size
            if w >= 1440. {
                assert!((r[0].w / w - 0.26).abs() < 0.001 && (r[3].h / h - 0.4).abs() < 0.001, "{w}: {r:?}");
            }
        }
    }

    #[test]
    fn small_windows_keep_the_centre() {
        let mut l = editor();
        l.left = 0.45;
        l.right = 0.45;
        let r = l.rects(1180., 636.);
        fills(&r, 1180., 636.);
        assert!((r[1].w - MIN_CENTER).abs() < 0.01, "{r:?}");
    }

    #[test]
    fn swap_and_fold() {
        let mut l = editor();
        l.toggle_fold(Slot::Left);
        assert!(l.is_folded(Slot::Left));
        let r = l.rects(1440., 856.);
        assert_eq!(r[0].w, BAR);
        fills(&r, 1440., 856.);
        assert!(l.swap("timeline", "material"));
        assert_eq!(l.panel(Slot::Left), "timeline");
        assert_eq!(l.panel(Slot::Bottom), "material");
        assert!(!l.is_folded(Slot::Left), "a panel never arrives folded");
        assert!(!l.swap("player", "player") && !l.swap("player", "nope"));
        l.toggle_fold(Slot::Center);
        assert!(!l.is_folded(Slot::Center), "the centre does not fold");
        l.toggle_fold(Slot::Bottom);
        let r = l.rects(1440., 856.);
        assert_eq!(r[3].h, BAR);
        fills(&r, 1440., 856.);
    }

    #[test]
    fn dragging_bars() {
        let l = editor();
        let (w, h) = (1440., 856.);
        let r0 = l.rects(w, h);
        let l2 = Layout::dragged(&l, Bar::Left, 100., w, h);
        assert!((l2.rects(w, h)[0].w - (r0[0].w + 100.)).abs() < 0.01);
        let l3 = Layout::dragged(&l, Bar::Right, -50., w, h);
        assert!((l3.rects(w, h)[2].w - (r0[2].w + 50.)).abs() < 0.01, "dragging the right bar left widens the right slot");
        let l4 = Layout::dragged(&l, Bar::Bottom, -80., w, h);
        assert!((l4.rects(w, h)[3].h - (r0[3].h + 80.)).abs() < 0.01);
        // limits
        let big = Layout::dragged(&l, Bar::Left, 5000., w, h);
        let r = big.rects(w, h);
        assert!((r[1].w - MIN_CENTER).abs() < 0.5, "{r:?}");
        let small = Layout::dragged(&l, Bar::Bottom, 5000., w, h);
        assert!((small.rects(w, h)[3].h - MIN_BOTTOM).abs() < 0.5);
        for b in [Bar::Left, Bar::Right, Bar::Bottom] {
            fills(&Layout::dragged(&l, b, -3000., w, h).rects(w, h), w, h);
        }
    }

    #[test]
    fn saved_layouts_must_still_fit() {
        let d = editor();
        let mut moved = d.clone();
        moved.swap("player", "props");
        assert_eq!(Layout::checked(Some(&moved), &d), moved);
        let old = Layout::new(["material", "player", "inspector", "timeline"], 0.3, 0.3, 0.4);
        assert_eq!(Layout::checked(Some(&old), &d), d, "a panel was renamed: back to the default");
        let mut broken = d.clone();
        broken.left = f32::NAN;
        assert_eq!(Layout::checked(Some(&broken), &d), d);
        assert_eq!(Layout::checked(None, &d), d);
        let back: Layout = serde_json::from_str(&serde_json::to_string(&moved).unwrap()).unwrap();
        assert_eq!(back, moved);
    }
}
