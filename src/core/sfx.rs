//! 音效: short sound effects AICut makes itself with FFmpeg's sound generators (no files to license), saved once
//! into the cache and added to the project like any sound.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{bail, Result};

use super::media::{command, Tools};

/// Name, length (seconds) and how to make it (an FFmpeg lavfi source and filters).
pub const EFFECTS: [(&str, f64, &str); 8] = [
    ("叮", 0.6, "aevalsrc='0.6*sin(2*PI*1320*t)*exp(-6*t)':d=0.6:s=48000"),
    ("嗖", 0.7, "anoisesrc=d=0.7:c=pink:a=0.5:r=48000,highpass=f=400,lowpass=f=4000,afade=t=in:d=0.35,afade=t=out:st=0.35:d=0.35"),
    ("啵", 0.2, "aevalsrc='0.8*sin(2*PI*(700-600*t)*t)*exp(-25*t)':d=0.2:s=48000"),
    ("咚", 0.8, "aevalsrc='0.9*sin(2*PI*55*t)*exp(-5*t)':d=0.8:s=48000"),
    ("叮咚", 1.0, "aevalsrc='0.5*(sin(2*PI*988*t)*exp(-5*t)*lt(t\\,0.35)+sin(2*PI*784*(t-0.35))*exp(-5*(t-0.35))*gte(t\\,0.35))':d=1:s=48000"),
    ("咔嚓", 0.15, "anoisesrc=d=0.15:c=white:a=0.6:r=48000,highpass=f=1500,afade=t=out:d=0.15"),
    ("金币", 0.5, "aevalsrc='0.5*(sin(2*PI*1568*t)*lt(t\\,0.08)+sin(2*PI*2093*t)*gte(t\\,0.08))*exp(-6*t)':d=0.5:s=48000"),
    ("提示", 0.5, "aevalsrc='0.45*(sin(2*PI*880*t)*exp(-8*t)+0.5*sin(2*PI*1760*t)*exp(-10*t))':d=0.5:s=48000"),
];

/// An effect's name on screen (`EFFECTS` keeps the Chinese name: it is also the file name).
pub fn label(name: &str) -> &str {
    match name {
        "叮" => t!("叮"),
        "嗖" => t!("嗖"),
        "啵" => t!("啵"),
        "咚" => t!("咚"),
        "叮咚" => t!("叮咚"),
        "咔嚓" => t!("咔嚓"),
        "金币" => t!("金币"),
        "提示" => t!("提示"),
        _ => name,
    }
}

/// The effect's file in `dir` (made the first time).
pub fn file(tools: &Tools, dir: &Path, k: usize) -> Result<PathBuf> {
    let (name, _, src) = EFFECTS.get(k).copied().ok_or_else(|| anyhow::anyhow!(t!("没有这个音效")))?;
    let out = dir.join(format!("音效 {name}.wav"));
    if out.is_file() {
        return Ok(out);
    }
    std::fs::create_dir_all(dir)?;
    let o = command(&tools.ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", src, "-ac", "2", "-ar", "48000"])
        .arg(&out)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()?;
    if !o.status.success() || !out.is_file() {
        bail!(t!("音效做不出来：{err}", err = String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_effect_is_made() {
        let Ok(tools) = Tools::locate() else { return };
        let d = tempfile::tempdir().unwrap();
        for (k, (name, len, _)) in EFFECTS.iter().enumerate() {
            let f = file(&tools, d.path(), k).unwrap();
            let info = crate::core::media::probe(&tools, &f).unwrap();
            assert!(info.has_audio && (info.duration - len).abs() < 0.08, "{name}: {}", info.duration);
        }
    }
}
