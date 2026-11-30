//! 提示词搜索 on this computer (docs/产品设计.md 7.0.4): 「杯口冒热气的特写，3 秒以内」 → segments ranked by how
//! well their AI description, tags, 口播 and on-screen text match, with the reasons shown to the user.
//!
//! The prompt is split here into meaning + conditions (时长, 景别, quoted 口播). When the backend can turn
//! prompts into vectors this module adds that score; the conditions and reasons stay the same.

use std::collections::HashSet;

use super::library::Line;
use super::model::{Asset, AssetKind, Segment};

pub const SHOTS: [&str; 6] = ["大特写", "特写", "近景", "中景", "全景", "远景"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// The prompt without its conditions: what the picture should show.
    pub text: String,
    pub max_secs: Option<f64>,
    pub min_secs: Option<f64>,
    /// 景别 asked for.
    pub shot: Option<String>,
    /// Exact words that must be spoken (「“三分钟”」).
    pub quote: Option<String>,
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.quote.is_none() && self.shot.is_none() && self.max_secs.is_none() && self.min_secs.is_none()
    }
    /// Conditions read from the prompt, for the chips above the results (「时长 ≤ 3 秒」「景别：特写」).
    pub fn chips(&self) -> Vec<String> {
        let mut v = Vec::new();
        match (self.min_secs, self.max_secs) {
            (Some(a), Some(b)) => v.push(t!("时长 {a}–{b} 秒", a = num(a), b = num(b))),
            (None, Some(b)) => v.push(t!("时长 ≤ {b} 秒", b = num(b))),
            (Some(a), None) => v.push(t!("时长 ≥ {a} 秒", a = num(a))),
            _ => {}
        }
        if let Some(s) = &self.shot {
            v.push(t!("景别：{s}", s = s));
        }
        if let Some(q) = &self.quote {
            v.push(t!("口播：「{q}」", q = q));
        }
        v
    }
}

fn num(x: f64) -> String {
    if (x - x.round()).abs() < 1e-6 {
        format!("{}", x.round() as i64)
    } else {
        format!("{x:.1}")
    }
}

/// Split a prompt into meaning and conditions.
pub fn parse(prompt: &str) -> Query {
    let mut q = Query::default();
    let mut text = prompt.trim().to_string();

    // quoted words must be spoken
    for (open, close) in [('“', '”'), ('"', '"'), ('「', '」'), ('『', '』'), ('‘', '’')] {
        if let Some(a) = text.find(open) {
            let after = a + open.len_utf8();
            if let Some(b) = text[after..].find(close) {
                let phrase = text[after..after + b].trim().to_string();
                if !phrase.is_empty() {
                    q.quote = Some(phrase);
                }
                text.replace_range(a..after + b + close.len_utf8(), " ");
                break;
            }
        }
    }

    // 时长: 「3 秒以内」「不超过 3 秒」「5 秒以上」「2-4 秒」「3s 内」
    let chars: Vec<char> = text.chars().collect();
    let mut cut: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let s = i;
        while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
            i += 1;
        }
        let n1: f64 = chars[s..i].iter().collect::<String>().parse().unwrap_or(0.);
        let mut j = i;
        let skip_ws = |j: &mut usize| {
            while *j < chars.len() && chars[*j].is_whitespace() {
                *j += 1;
            }
        };
        skip_ws(&mut j);
        // range 「2-4 秒」「2 到 4 秒」
        let mut n2 = None;
        if j < chars.len() && matches!(chars[j], '-' | '~' | '～' | '—' | '到' | '至') {
            let mut k = j + 1;
            skip_ws(&mut k);
            let s2 = k;
            while k < chars.len() && (chars[k].is_ascii_digit() || chars[k] == '.') {
                k += 1;
            }
            if k > s2 {
                n2 = chars[s2..k].iter().collect::<String>().parse::<f64>().ok();
                j = k;
                skip_ws(&mut j);
            }
        }
        let unit = if j < chars.len() && chars[j] == '秒' {
            1
        } else if j + 1 < chars.len() && chars[j] == '分' && chars[j + 1] == '钟' {
            2
        } else if j < chars.len() && (chars[j] == 's' || chars[j] == 'S') {
            1
        } else {
            0
        };
        if unit == 0 {
            continue;
        }
        let scale = if chars[j] == '分' { 60. } else { 1. };
        let mut end = j + unit;
        let rest: String = chars[end..].iter().take(3).collect();
        let before: String = chars[s.saturating_sub(3)..s].iter().collect();
        let mut start = s;
        let (lo, hi) = if let Some(b) = n2 {
            (Some(n1 * scale), Some(b * scale))
        } else if let Some(sfx) = ["以内", "之内", "以下", "内"].iter().find(|x| rest.starts_with(*x)) {
            end += sfx.chars().count();
            (None, Some(n1 * scale))
        } else if let Some(sfx) = ["以上", "多"].iter().find(|x| rest.starts_with(*x)) {
            end += sfx.chars().count();
            (Some(n1 * scale), None)
        } else if let Some(pfx) = ["不超过", "最多", "小于", "少于", "短于"].iter().find(|x| before.ends_with(*x)) {
            start -= pfx.chars().count();
            (None, Some(n1 * scale))
        } else if let Some(pfx) = ["超过", "至少", "大于", "多于", "长于"].iter().find(|x| before.ends_with(*x)) {
            start -= pfx.chars().count();
            (Some(n1 * scale), None)
        } else if rest.starts_with("左右") {
            end += 2;
            (Some((n1 - 1.).max(0.5) * scale), Some((n1 + 1.) * scale))
        } else {
            // 「3 秒的」: about that long
            (Some((n1 * 0.7).max(0.5) * scale), Some(n1 * 1.3 * scale))
        };
        q.min_secs = lo.filter(|x| *x > 0.);
        q.max_secs = hi.filter(|x| *x > 0.);
        cut = Some((start, end));
        break;
    }
    if let Some((a, b)) = cut {
        let mut c = chars.clone();
        c.drain(a..b);
        text = c.into_iter().collect();
    }

    // 景别 (the word also stays in the text: it helps the description match)
    if let Some(s) = SHOTS.iter().find(|s| text.contains(*s)) {
        q.shot = Some(if *s == "大特写" { "特写".into() } else { s.to_string() });
    }

    let cleaned: String = text
        .chars()
        .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    q.text = cleaned.trim_end_matches(['的', '了']).trim().to_string();
    q
}

/// One thing that can be searched: a library item (or a project asset) with its spoken lines.
pub struct Searchable<'a> {
    /// Library item id (or project asset id).
    pub id: &'a str,
    pub title: &'a str,
    pub asset: &'a Asset,
    pub lines: &'a [Line],
    /// AI analysis done: descriptions are there.
    pub analyzed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub id: String,
    pub seg: String,
    /// Suggested range (the segment, or the part of it that fits the 时长 condition).
    pub start: f64,
    pub end: f64,
    pub score: f64,
    /// (kind, text): ("画面", "杯口蒸汽特写，逆光"), ("景别", "特写"), ("口播", "“三分钟出一杯”"), ("名称", …)
    pub reasons: Vec<(String, String)>,
}

impl Hit {
    pub fn duration(&self) -> f64 {
        (self.end - self.start).max(0.)
    }
    /// Why this matched, as one sentence (detail panel 「为什么匹配」).
    pub fn why(&self, q: &Query) -> String {
        let mut parts: Vec<String> = Vec::new();
        for (k, v) in &self.reasons {
            parts.push(match k.as_str() {
                "画面" => t!("画面是{v}", v = v),
                "景别" => t!("景别是{v}", v = v),
                "口播" => t!("口播说到{v}", v = v),
                "文字" => t!("画面里有文字「{v}」", v = v),
                "标签" => t!("标签有{v}", v = v),
                _ => t!("{k}：{v}", k = reason_label(k), v = v),
            });
        }
        match (q.min_secs, q.max_secs) {
            (_, Some(b)) => parts.push(t!("时长 {d} 秒，符合「{b} 秒以内」", d = format!("{:.1}", self.duration()), b = num(b))),
            (Some(a), None) => parts.push(t!("时长 {d} 秒，符合「{a} 秒以上」", d = format!("{:.1}", self.duration()), a = num(a))),
            _ => {}
        }
        if parts.is_empty() {
            t!("名称和标签里有相近的词").into()
        } else {
            parts.join(t!("；")) + t!("。")
        }
    }
}

/// A reason's kind (the first of each pair in `Hit::reasons`, kept in Chinese as data) on screen.
pub fn reason_label(k: &str) -> &str {
    match k {
        "画面" => t!("画面"),
        "景别" => t!("景别"),
        "口播" => t!("口播"),
        "文字" => t!("文字"),
        "标签" => t!("标签"),
        "名称" => t!("名称"),
        _ => k,
    }
}

fn bigrams(s: &str) -> Vec<(char, char)> {
    let chars: Vec<char> = s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect();
    let mut seen = HashSet::new();
    chars.windows(2).map(|w| (w[0], w[1])).filter(|b| seen.insert(*b)).collect()
}

/// Share of the query's character pairs found in `doc` (0..1). Works for Chinese without a tokenizer.
pub fn coverage(query: &str, doc: &str) -> f64 {
    let q = bigrams(query);
    if q.is_empty() {
        // one-character queries: plain containment
        return if !query.is_empty() && doc.contains(query.trim()) { 1. } else { 0. };
    }
    let d: HashSet<(char, char)> = bigrams(doc).into_iter().collect();
    q.iter().filter(|b| d.contains(b)).count() as f64 / q.len() as f64
}

/// Spoken text inside a range: the segment's own transcript, else the item's lines that overlap it.
fn spoken(seg: &Segment, lines: &[Line]) -> String {
    if !seg.transcript.is_empty() {
        return seg.transcript.clone();
    }
    lines.iter().filter(|l| l.end > seg.start && l.start < seg.end).map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// The part of a segment that fits the 时长 condition: the middle `max` seconds of a longer segment.
fn fit_range(seg: &Segment, q: &Query) -> Option<(f64, f64)> {
    let d = seg.duration();
    if let Some(min) = q.min_secs {
        if d + 0.05 < min {
            return None;
        }
    }
    match q.max_secs {
        Some(max) if d > max + 0.05 => {
            let mid = (seg.start + seg.end) / 2.;
            Some((mid - max / 2., mid + max / 2.))
        }
        _ => Some((seg.start, seg.end)),
    }
}

fn clip_text(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= n {
        s.to_string()
    } else {
        c[..n].iter().collect::<String>() + "…"
    }
}

/// Rank the segments of `items` for a query. Unanalysed items only match on their names.
pub fn search(items: &[Searchable], q: &Query) -> Vec<Hit> {
    let mut hits = Vec::new();
    if q.is_empty() {
        return hits;
    }
    for it in items {
        if it.asset.kind == AssetKind::Audio && q.quote.is_none() {
            continue;
        }
        let title_cov = if q.text.is_empty() { 0. } else { coverage(&q.text, it.title) };
        for seg in &it.asset.segments {
            let Some((start, end)) = fit_range(seg, q) else { continue };
            let mut reasons: Vec<(String, String)> = Vec::new();
            let mut score = 0.;
            if let Some(want) = &q.shot {
                if !seg.shot.is_empty() {
                    if !seg.shot.contains(want.as_str()) {
                        continue;
                    }
                    reasons.push(("景别".into(), seg.shot.clone()));
                    score += 0.15;
                }
            }
            let said = spoken(seg, it.lines);
            if let Some(quote) = &q.quote {
                if !said.contains(quote.as_str()) {
                    continue;
                }
                reasons.push(("口播".into(), format!("“{}”", clip_text(quote, 16))));
                score += 1.;
            }
            if !q.text.is_empty() {
                let picture = format!("{} {} {} {}", seg.description, seg.label, seg.use_hint, seg.camera);
                let pic = coverage(&q.text, &picture);
                let tags = coverage(&q.text, &seg.tags.join(" "));
                let ocr = coverage(&q.text, &seg.ocr);
                let talk = if q.quote.is_none() { coverage(&q.text, &said) } else { 0. };
                let best = pic.max(tags * 0.9).max(ocr * 0.7).max(talk * 0.6).max(title_cov * 0.5);
                if best < 0.25 {
                    continue;
                }
                score += best;
                if pic >= 0.25 && !seg.description.is_empty() {
                    reasons.insert(0, ("画面".into(), clip_text(&seg.description, 20)));
                } else if pic >= 0.25 {
                    reasons.insert(0, ("画面".into(), seg.label.clone()));
                }
                if tags >= 0.25 && pic < 0.25 {
                    reasons.push(("标签".into(), seg.tags.iter().take(3).cloned().collect::<Vec<_>>().join(t!("、"))));
                }
                if ocr >= 0.4 {
                    reasons.push(("文字".into(), clip_text(&seg.ocr, 12)));
                }
                if talk >= 0.4 && q.quote.is_none() {
                    reasons.push(("口播".into(), format!("“{}”", clip_text(&said, 14))));
                }
                if reasons.is_empty() || (title_cov * 0.5 >= best && title_cov >= 0.5) {
                    if !reasons.iter().any(|r| r.0 == "名称") {
                        reasons.push(("名称".into(), it.title.to_string()));
                    }
                }
            }
            if !it.analyzed {
                score *= 0.6; // names say less than descriptions
            }
            score += match seg.quality.as_str() {
                "清晰" => 0.05,
                "" => 0.,
                _ => -0.1,
            };
            hits.push(Hit { id: it.id.to_string(), seg: seg.id.clone(), start, end, score, reasons });
        }
    }
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.start.total_cmp(&b.start)));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_conditions() {
        let q = parse("杯口冒热气的特写，3 秒以内");
        assert_eq!(q.max_secs, Some(3.));
        assert_eq!(q.min_secs, None);
        assert_eq!(q.shot.as_deref(), Some("特写"));
        assert_eq!(q.text, "杯口冒热气的特写");
        assert_eq!(q.chips(), ["时长 ≤ 3 秒", "景别：特写"]);

        assert_eq!(parse("不超过2.5秒的注水").max_secs, Some(2.5));
        assert_eq!(parse("注水").max_secs, None);
        let q = parse("远景的山，5 秒以上");
        assert_eq!((q.min_secs, q.max_secs, q.shot.as_deref()), (Some(5.), None, Some("远景")));
        let q = parse("2-4秒 磨豆");
        assert_eq!((q.min_secs, q.max_secs), (Some(2.), Some(4.)));
        assert_eq!(q.text, "磨豆");
        let q = parse("说了“三分钟”的镜头");
        assert_eq!(q.quote.as_deref(), Some("三分钟"));
        assert_eq!(q.text, "说了 的镜头");
        assert!(parse("  ").is_empty());
        assert_eq!(parse("1 分钟以内的开箱").max_secs, Some(60.));
    }

    fn seg(id: &str, s: f64, e: f64, desc: &str, shot: &str, tags: &[&str]) -> Segment {
        Segment {
            id: id.into(),
            asset_id: "a".into(),
            start: s,
            end: e,
            label: "片段".into(),
            description: desc.into(),
            shot: shot.into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn ranks_by_description_and_applies_conditions() {
        let mut a = crate::core::media::new_asset(std::path::Path::new("山野手冲日记.mp4")).unwrap();
        a.segments = vec![
            seg("s1", 0., 2.4, "远山日出，云海", "远景", &["日出", "空镜"]),
            seg("s2", 7., 10., "杯口蒸汽特写，逆光", "特写", &["蒸汽", "咖啡杯"]),
            seg("s3", 12., 20., "杯口冒热气，热水倒入", "特写", &["热气"]),
            seg("s4", 20., 23., "杯口冒热气的近景", "近景", &["热气"]),
        ];
        let lines = vec![Line { start: 12., end: 15., text: "三分钟出一杯好咖啡".into() }];
        let items = [Searchable { id: "it1", title: "山野手冲日记", asset: &a, lines: &lines, analyzed: true }];

        let q = parse("杯口冒热气的特写，3 秒以内");
        let hits = search(&items, &q);
        let ids: Vec<&str> = hits.iter().map(|h| h.seg.as_str()).collect();
        assert_eq!(ids, ["s3", "s2"], "近景 s4 and 远景 s1 are filtered out");
        assert_eq!((hits[0].start, hits[0].end), (14.5, 17.5), "an 8 s segment is cut to its middle 3 s");
        assert_eq!(hits[0].reasons[0], ("画面".to_string(), "杯口冒热气，热水倒入".to_string()));
        assert!(hits[0].why(&q).contains("符合「3 秒以内」"));

        let hits = search(&items, &parse("“三分钟”"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seg, "s3");
        assert_eq!(hits[0].reasons[0].0, "口播");

        assert!(search(&items, &parse("磨豆机")).is_empty());
    }

    #[test]
    fn unanalysed_items_match_by_name_only() {
        let mut a = crate::core::media::new_asset(std::path::Path::new("磨豆特写.mov")).unwrap();
        a.segments = vec![seg("s1", 0., 3., "", "", &[])];
        let items = [Searchable { id: "x", title: "磨豆特写.mov", asset: &a, lines: &[], analyzed: false }];
        let hits = search(&items, &parse("磨豆"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].reasons[0].0, "名称");
        assert!(search(&items, &parse("热水注入")).is_empty());
    }
}
