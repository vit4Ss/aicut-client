//! 按提示词出初剪 (docs/产品设计.md 6.0.4): the user writes a few lines, one picture each, optionally with a
//! length (「远山日出 2 秒」). Each line gets the best-matching segment that no earlier line uses; the user
//! can switch a line to its 2nd or 3rd candidate; 生成初剪 cuts them in order into the timeline.

use gpui::{AppContext, Context, Entity, Focusable, Subscription, Window};

use crate::app::{AicutApp, Overlay};
use crate::core::model::{new_id, Clip};
use crate::core::search::{self, Hit, Query, Searchable};
use crate::theme::Theme;
use crate::widgets::text_input::{InputEvent, TextInput};

/// Lines without a length use at most this much of their segment.
pub const DEFAULT_SECS: f64 = 5.;
pub const MAX_LINES: usize = 20;
const CANDIDATES: usize = 3;

pub struct PromptLine {
    pub input: Entity<TextInput>,
    pub text: String,
    /// Which candidate the user picked (0 = best).
    pub choice: usize,
    _sub: Subscription,
}

/// What one line came to.
#[derive(Clone, Debug, Default)]
pub struct LinePick {
    pub q: Query,
    /// Up to 3 candidates not used by an earlier line.
    pub cands: Vec<Hit>,
    /// The candidate in use and the stretch of it that goes into the cut.
    pub chosen: Option<(Hit, f64, f64)>,
}

#[derive(Default)]
pub struct PromptCut {
    pub lines: Vec<PromptLine>,
    /// Search the whole library instead of this project's footage.
    pub whole_library: bool,
    pub picks: Vec<LinePick>,
}

/// Splits a line into what to look for and an asked length: 「远山日出 2 秒」 → (远山日出, 2 s).
/// Lengths written as conditions (「3 秒以内」「5 秒以上」「不超过 3 秒」) are left to the search.
pub fn parse_line(line: &str) -> (Query, Option<f64>) {
    let chars: Vec<char> = line.chars().collect();
    let mut secs = None;
    let mut keep = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let num: String = chars[start..i].iter().collect();
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            let unit = if j < chars.len() && chars[j] == '秒' {
                Some(1)
            } else if j < chars.len() && (chars[j] == 's' || chars[j] == 'S') && !chars.get(j + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
                Some(1)
            } else {
                None
            };
            let rest: String = chars[(j + unit.unwrap_or(0)).min(chars.len())..].iter().collect();
            let before: String = chars[..start].iter().collect();
            let condition = ["以内", "之内", "内", "以上", "以下", "到", "-", "~", "～"].iter().any(|w| rest.trim_start().starts_with(w))
                || ["不超过", "超过", "至少", "最多", "大于", "小于"].iter().any(|w| before.trim_end().ends_with(w));
            match (unit, num.parse::<f64>()) {
                (Some(n), Ok(v)) if !condition && secs.is_none() && v > 0. => {
                    secs = Some(v);
                    i = j + n;
                    // 「2 秒左右」: drop the 左右 too
                    let mut k = i;
                    while k < chars.len() && chars[k].is_whitespace() {
                        k += 1;
                    }
                    if chars.get(k) == Some(&'左') && chars.get(k + 1) == Some(&'右') {
                        i = k + 2;
                    }
                }
                _ => keep.push_str(&chars[start..i].iter().collect::<String>()),
            }
            continue;
        }
        keep.push(chars[i]);
        i += 1;
    }
    let keep = keep.trim().trim_end_matches(['，', ',', '、', '。']).trim().to_string();
    (search::parse(&keep), secs)
}

/// Greedy, in line order: each line takes its `choice`-th candidate among the hits no earlier line took.
pub fn assign(hits: &[Vec<Hit>], choices: &[usize]) -> Vec<(Vec<Hit>, Option<Hit>)> {
    let mut used: Vec<(String, String)> = Vec::new();
    let mut out = Vec::new();
    for (i, hs) in hits.iter().enumerate() {
        let cands: Vec<Hit> = hs.iter().filter(|h| !used.iter().any(|(a, b)| *a == h.id && *b == h.seg)).take(CANDIDATES).cloned().collect();
        let chosen = if cands.is_empty() { None } else { cands.get(choices.get(i).copied().unwrap_or(0).min(cands.len() - 1)).cloned() };
        if let Some(h) = &chosen {
            used.push((h.id.clone(), h.seg.clone()));
        }
        out.push((cands, chosen));
    }
    out
}

/// The stretch of a hit that goes into the cut: the asked length (or at most DEFAULT_SECS) from its middle.
pub fn clip_range(h: &Hit, secs: Option<f64>) -> (f64, f64) {
    let len = secs.unwrap_or_else(|| h.duration().min(DEFAULT_SECS)).max(0.5);
    if h.duration() <= len {
        return (h.start, h.end);
    }
    let mid = (h.start + h.end) / 2.;
    (mid - len / 2., mid + len / 2.)
}

impl AicutApp {
    pub fn open_prompt_cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pc.lines.is_empty() {
            for _ in 0..3 {
                self.add_prompt_line(None, false, window, cx);
            }
        }
        self.prompt_recompute();
        self.open(Overlay::PromptCut, cx);
        if let Some(l) = self.pc.lines.iter().find(|l| l.text.trim().is_empty()).or(self.pc.lines.first()) {
            let f = l.input.read(cx).focus_handle(cx);
            window.focus(&f);
        }
    }

    /// A new empty line after `after` (or at the end); focus it when asked.
    pub fn add_prompt_line(&mut self, after: Option<usize>, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.pc.lines.len() >= MAX_LINES {
            return self.notify_user(t!("一次最多 {n} 行", n = MAX_LINES), false, cx);
        }
        let t = Theme::of(self.mode);
        let n = self.pc.lines.len();
        let ph = match n {
            0 => t!("比如：远山日出 2 秒"),
            1 => t!("比如：营地桌上的咖啡套装"),
            2 => t!("比如：热水绕圈注入滤杯"),
            _ => t!("下一个画面，可以带时长"),
        };
        let input = cx.new(|cx| TextInput::new(cx, "", ph, &t));
        let sub = cx.subscribe_in(&input, window, |this, input, e: &InputEvent, window, cx| {
            let Some(i) = this.pc.lines.iter().position(|l| l.input == *input) else { return };
            match e {
                InputEvent::Changed(s) => {
                    this.pc.lines[i].text = s.clone();
                    this.pc.lines[i].choice = 0;
                    this.prompt_recompute();
                    cx.notify();
                }
                InputEvent::Submit(_) => this.add_prompt_line(Some(i), true, window, cx),
                InputEvent::Cancel => {}
            }
        });
        let line = PromptLine { input: input.clone(), text: String::new(), choice: 0, _sub: sub };
        let at = after.map(|i| i + 1).unwrap_or(n).min(n);
        self.pc.lines.insert(at, line);
        if focus {
            let f = input.read(cx).focus_handle(cx);
            window.focus(&f);
        }
        self.prompt_recompute();
        cx.notify();
    }

    pub fn remove_prompt_line(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.pc.lines.len() {
            self.pc.lines.remove(i);
        }
        self.prompt_recompute();
        cx.notify();
    }

    /// 换一个: the next candidate, round and round.
    pub fn next_prompt_choice(&mut self, i: usize, cx: &mut Context<Self>) {
        let n = self.pc.picks.get(i).map(|p| p.cands.len()).unwrap_or(0);
        if let Some(l) = self.pc.lines.get_mut(i) {
            l.choice = if n == 0 { 0 } else { (l.choice + 1) % n };
        }
        self.prompt_recompute();
        cx.notify();
    }

    pub fn set_prompt_scope(&mut self, whole: bool, cx: &mut Context<Self>) {
        self.pc.whole_library = whole;
        for l in &mut self.pc.lines {
            l.choice = 0;
        }
        self.prompt_recompute();
        cx.notify();
    }

    /// Items in scope that AI 分析 has not described yet (found by name only).
    pub fn prompt_unanalyzed(&self) -> Vec<String> {
        let scope = self.scope_ids(self.pc.whole_library);
        self.lib
            .items()
            .iter()
            .filter(|i| scope.as_ref().is_none_or(|s| s.iter().any(|x| x == i.id())))
            .filter(|i| !i.analyzed() && i.asset.kind != crate::core::model::AssetKind::Audio && !i.missing)
            .map(|i| i.id().to_string())
            .collect()
    }

    /// Library items to search: the open project's footage, or (whole) the whole library.
    pub fn scope_ids(&self, whole: bool) -> Option<Vec<String>> {
        if whole {
            return None;
        }
        Some(self.project.as_ref().map(|p| p.assets.iter().filter_map(|a| a.lib.clone()).collect()).unwrap_or_default())
    }

    /// The local prompt search (core::search) over the project's footage or the whole library, for each query.
    pub fn local_search(&self, qs: &[&Query], whole: bool) -> Vec<Vec<Hit>> {
        let scope = self.scope_ids(whole);
        let items: Vec<Searchable> = self
            .lib
            .items()
            .iter()
            .filter(|i| i.asset.is_ready() && !i.missing && i.asset.kind != crate::core::model::AssetKind::Audio)
            .filter(|i| scope.as_ref().is_none_or(|s| s.iter().any(|x| x == i.id())))
            .map(|i| Searchable { id: i.id(), title: i.title(), asset: &i.asset, lines: &i.transcript, analyzed: i.analyzed() })
            .collect();
        qs.iter().map(|q| if q.is_empty() { Vec::new() } else { search::search(&items, q) }).collect()
    }

    pub fn prompt_recompute(&mut self) {
        let parsed: Vec<(Query, Option<f64>)> = self.pc.lines.iter().map(|l| parse_line(&l.text)).collect();
        let hits = self.local_search(&parsed.iter().map(|(q, _)| q).collect::<Vec<_>>(), self.pc.whole_library);
        let choices: Vec<usize> = self.pc.lines.iter().map(|l| l.choice).collect();
        self.pc.picks = assign(&hits, &choices)
            .into_iter()
            .zip(parsed)
            .map(|((cands, chosen), (q, secs))| {
                let chosen = chosen.map(|h| {
                    let (a, b) = clip_range(&h, secs);
                    (h, a, b)
                });
                LinePick { q, cands, chosen }
            })
            .collect();
    }

    // ---- 剪辑页素材面板: search by picture

    pub fn ed_search_changed(&mut self, q: String, cx: &mut Context<Self>) {
        self.ed.search = q;
        self.ed_recompute();
        cx.notify();
    }

    pub fn ed_search_scope(&mut self, whole: bool, cx: &mut Context<Self>) {
        self.ed.search_whole = whole;
        self.ed_recompute();
        cx.notify();
    }

    pub fn ed_recompute(&mut self) {
        let q = search::parse(&self.ed.search);
        let mut hits = self.local_search(&[&q], self.ed.search_whole).pop().unwrap_or_default();
        hits.truncate(60);
        self.ed.hits = hits;
        self.ed.search_q = q;
    }

    /// 加入 (after the selected clip) or 替换 the selected clip with a search result; library footage is
    /// added to the project first.
    pub fn ed_use_hit(&mut self, i: usize, replace: bool, cx: &mut Context<Self>) {
        let Some(h) = self.ed.hits.get(i).cloned() else { return };
        self.add_to_project(std::slice::from_ref(&h.id), cx);
        let Some(aid) = self.project.as_ref().and_then(|p| p.assets.iter().find(|a| a.lib.as_deref() == Some(h.id.as_str()))).map(|a| a.id.clone()) else {
            return self.notify_user(t!("片段没能加进项目"), true, cx);
        };
        if replace {
            self.replace_selected(aid, h.start, h.end, cx);
        } else {
            self.add_segment(aid, h.start, h.end, cx);
        }
    }

    /// Cut the chosen segments in order into the timeline (footage from the library is added to the project).
    pub fn generate_prompt_cut(&mut self, cx: &mut Context<Self>) {
        self.prompt_recompute();
        let chosen: Vec<(String, f64, f64)> = self.pc.picks.iter().filter_map(|p| p.chosen.as_ref().map(|(h, a, b)| (h.id.clone(), *a, *b))).collect();
        if chosen.is_empty() {
            return self.notify_user(t!("每行都还没有找到片段。写得具体一点，或者先给素材做 AI 分析"), true, cx);
        }
        let skipped = self.pc.lines.iter().filter(|l| !l.text.trim().is_empty()).count() - chosen.len();
        let mut ids: Vec<String> = Vec::new();
        for (id, _, _) in &chosen {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        self.add_to_project(&ids, cx);
        let Some(p) = self.project.as_ref() else { return };
        let clips: Vec<Clip> = chosen
            .iter()
            .filter_map(|(id, a, b)| {
                let asset = p.assets.iter().find(|x| x.lib.as_deref() == Some(id.as_str()))?;
                Some(Clip { id: new_id("c"), asset_id: asset.id.clone(), src_in: *a, src_out: *b, locked: false, ai: false, by_ai: false, look: Default::default(), transition: None, reversed_from: None })
            })
            .collect();
        if clips.is_empty() {
            return self.notify_user(t!("片段没能加进项目"), true, cx);
        }
        let n = clips.len();
        let secs: f64 = clips.iter().map(|c| c.src_out - c.src_in).sum();
        let before = p.timeline.clone();
        self.edit_project(cx, |p| {
            p.timeline.clips = clips;
            for c in &mut p.timeline.clips {
                c.by_ai = true; // picked by the search: marked until reviewed
            }
            p.timeline.voice.clear();
        });
        self.reset_editor(cx);
        if !before.clips.is_empty() {
            self.ed.history.record(&before, t!("按提示词出初剪")); // can be undone in the editor
        }
        self.refresh_projects();
        self.open(Overlay::None, cx);
        let more = if skipped > 0 { t!("；{n} 行没找到片段，跳过了", n = skipped) } else { String::new() };
        self.notify_user(t!("按提示词剪好了：{n} 段，共 {secs} 秒{more}", n = n, secs = format!("{secs:.1}"), more = more), skipped > 0, cx);
        self.work(crate::app::Focus::Edit, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: &str, seg: &str, start: f64, end: f64) -> Hit {
        Hit { id: id.into(), seg: seg.into(), start, end, score: 1., reasons: Vec::new() }
    }

    #[test]
    fn lines_and_lengths() {
        let (q, s) = parse_line("远山日出 2 秒");
        assert_eq!((q.text.as_str(), s), ("远山日出", Some(2.)));
        let (q, s) = parse_line("营地桌上的咖啡套装");
        assert_eq!((q.text.as_str(), s), ("营地桌上的咖啡套装", None));
        let (q, s) = parse_line("热水绕圈注入滤杯，1.5秒左右");
        assert_eq!((q.text.as_str(), s), ("热水绕圈注入滤杯", Some(1.5)));
        let (_, s) = parse_line("杯口冒热气的特写 3s");
        assert_eq!(s, Some(3.));
        // conditions stay conditions
        let (q, s) = parse_line("杯口冒热气的特写，3 秒以内");
        assert_eq!((s, q.max_secs), (None, Some(3.)));
        assert_eq!(q.shot.as_deref(), Some("特写"));
        let (_, s) = parse_line("不超过 4 秒的空镜");
        assert_eq!(s, None);
    }

    #[test]
    fn no_segment_twice() {
        let a = hit("A", "a1", 0., 4.);
        let b = hit("A", "a2", 4., 9.);
        let c = hit("B", "b1", 0., 3.);
        // both lines like a1 best; the second gets a2
        let r = assign(&[vec![a.clone(), b.clone()], vec![a.clone(), b.clone(), c.clone()]], &[0, 0]);
        assert_eq!(r[0].1.as_ref().unwrap().seg, "a1");
        assert_eq!(r[1].1.as_ref().unwrap().seg, "a2");
        assert_eq!(r[1].0.len(), 2);
        // 换一个 on line 2: its next candidate; past the end goes to the last one
        let r = assign(&[vec![a.clone()], vec![a.clone(), b.clone(), c.clone()]], &[0, 1]);
        assert_eq!(r[1].1.as_ref().unwrap().seg, "b1");
        let r = assign(&[vec![a.clone()], vec![a.clone()]], &[0, 0]);
        assert!(r[1].1.is_none());
    }

    #[test]
    fn ranges() {
        let h = hit("A", "a1", 10., 20.);
        assert_eq!(clip_range(&h, Some(2.)), (14., 16.));
        assert_eq!(clip_range(&h, None), (12.5, 17.5));
        let short = hit("A", "a1", 1., 2.5);
        assert_eq!(clip_range(&short, Some(4.)), (1., 2.5));
    }
}
