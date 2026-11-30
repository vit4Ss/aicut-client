//! 踩点: the beats of a piece of music, for markers on the 配乐 and for cutting on the beat. The sound is read
//! as mono PCM through FFmpeg; onsets are where the energy rises (energy flux); the tempo is the strongest
//! period of the onset curve between 70 and 180 BPM; the beats are that grid, placed where it meets the most
//! onsets.

use std::path::Path;
use std::process::Stdio;

use anyhow::{bail, Result};

use super::media::{command, Tools};

const RATE: f64 = 11025.;
const HOP: usize = 256;

/// Beat times (seconds from the start of the file), up to `max_secs` into it.
pub fn detect(tools: &Tools, path: &Path, max_secs: f64) -> Result<Vec<f64>> {
    let o = command(&tools.ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-t", &format!("{:.1}", max_secs.max(1.))])
        .arg("-i")
        .arg(path)
        .args(["-ac", "1", "-ar", "11025", "-f", "f32le", "-"])
        .stderr(Stdio::piped())
        .output()?;
    if !o.status.success() {
        bail!(t!("读不了这段声音：{err}", err = String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("")));
    }
    let pcm: Vec<f32> = o.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    Ok(beats_in(&pcm))
}

/// Beats in mono PCM at 11025 Hz.
pub fn beats_in(pcm: &[f32]) -> Vec<f64> {
    let hop_s = HOP as f64 / RATE;
    let frames = pcm.len() / HOP;
    if frames < 16 {
        return Vec::new();
    }
    // energy per hop (log), then its rises
    let e: Vec<f64> = (0..frames).map(|i| (pcm[i * HOP..(i + 1) * HOP].iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / HOP as f64 + 1e-9).ln()).collect();
    let mut onset: Vec<f64> = (0..frames).map(|i| if i == 0 { 0. } else { (e[i] - e[i - 1]).max(0.) }).collect();
    // remove the slowly changing part (about half a second around each hop)
    let w = (0.5 / hop_s) as usize;
    let base: Vec<f64> = (0..frames).map(|i| {
        let (a, b) = (i.saturating_sub(w), (i + w).min(frames - 1));
        onset[a..=b].iter().sum::<f64>() / (b - a + 1) as f64
    }).collect();
    for (o, b) in onset.iter_mut().zip(&base) {
        *o = (*o - b).max(0.);
    }
    // the tempo: the lag (70–180 BPM) where the onset curve repeats best
    let (lo, hi) = ((60. / 180. / hop_s) as usize, (60. / 70. / hop_s) as usize);
    let score = |lag: usize| (lag..frames).map(|i| onset[i] * onset[i - lag]).sum::<f64>() / (frames - lag) as f64;
    let Some(lag) = (lo..=hi.min(frames / 2)).max_by(|a, b| score(*a).total_cmp(&score(*b))) else { return Vec::new() };
    // refine to a fractional period around the best lag
    let period = {
        let (a, b, c) = (score(lag.saturating_sub(1).max(1)), score(lag), score(lag + 1));
        let d = a - 2. * b + c;
        lag as f64 + if d.abs() > 1e-12 { 0.5 * (a - c) / d } else { 0. }
    };
    // the phase where the grid lands on the most onset
    let at = |pos: f64| onset.get(pos.round() as usize).copied().unwrap_or(0.);
    let steps = (period.ceil() as usize).max(1);
    let best = (0..steps)
        .map(|k| {
            let mut s = 0.;
            let mut pos = k as f64;
            while pos < frames as f64 {
                s += at(pos).max(at(pos - 1.)).max(at(pos + 1.));
                pos += period;
            }
            (k, s)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k)
        .unwrap_or(0);
    let mut out = Vec::new();
    let mut pos = best as f64;
    while pos < frames as f64 {
        out.push(pos * hop_s);
        pos += period;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_beat_of_a_click_track() {
        // clicks at 120 BPM starting at 0.25 s, with a quieter hum under them
        let mut pcm = vec![0f32; (RATE * 8.) as usize];
        for (i, s) in pcm.iter_mut().enumerate() {
            let t = i as f64 / RATE;
            *s = (0.05 * (2. * std::f64::consts::PI * 110. * t).sin()) as f32;
            let since = (t - 0.25).rem_euclid(0.5);
            if t >= 0.25 && since < 0.03 {
                *s += (0.8 * (-since * 120.).exp() * (2. * std::f64::consts::PI * 1500. * t).sin()) as f32;
            }
        }
        let b = beats_in(&pcm);
        assert!(b.len() >= 14 && b.len() <= 17, "{} beats", b.len());
        let gaps: Vec<f64> = b.windows(2).map(|w| w[1] - w[0]).collect();
        let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
        assert!((mean - 0.5).abs() < 0.02, "beat every {mean:.3} s");
        // on the clicks (within a hop or two)
        assert!(b.iter().all(|t| ((t - 0.25).rem_euclid(0.5)).min(0.5 - (t - 0.25).rem_euclid(0.5)) < 0.06), "{b:?}");
    }

    #[test]
    fn reads_a_real_file() {
        let Ok(tools) = Tools::locate() else { return };
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("beat.wav");
        // a beep every 0.6 s (100 BPM)
        let st = command(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "aevalsrc='sin(2*PI*1000*t)*lt(mod(t\\,0.6)\\,0.04)':d=6:s=44100"])
            .arg(&f)
            .status()
            .unwrap();
        assert!(st.success());
        let b = detect(&tools, &f, 60.).unwrap();
        let gaps: Vec<f64> = b.windows(2).map(|w| w[1] - w[0]).collect();
        let mean = gaps.iter().sum::<f64>() / gaps.len().max(1) as f64;
        assert!((mean - 0.6).abs() < 0.03, "every {mean:.3} s ({} beats)", b.len());
    }
}
