//! In-app updates: ask the AICut server for the newest installer on the chosen channel (正式版 / 内测版), download
//! it (resumable), check its SHA-256, then run it silently and quit; the installer starts AICut again.
//! Server side: server/internal/releases. Blocking calls; run them on the background executor.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// This build's version: CI sets AICUT_VERSION (0.12.<run number>); local builds use Cargo's.
pub fn current() -> &'static str {
    option_env!("AICUT_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// The commit this build came from (CI), if known.
pub fn commit() -> Option<&'static str> {
    option_env!("AICUT_COMMIT").filter(|c| !c.is_empty())
}

/// Where updates come from: AICUT_UPDATE_URL (tests), else the connected backend, else the address built in
/// by CI. None = no update server.
pub fn server(backend: &str) -> Option<String> {
    let pick = std::env::var("AICUT_UPDATE_URL").ok().filter(|s| !s.trim().is_empty());
    let pick = pick.or_else(|| Some(backend.to_string()).filter(|s| !s.trim().is_empty()));
    let pick = pick.or_else(|| option_env!("AICUT_DEFAULT_UPDATE_URL").map(str::to_string).filter(|s| !s.is_empty()));
    pick.map(|s| s.trim().trim_end_matches('/').to_string())
}

/// The installer kind the server keeps for this machine.
pub fn os_name() -> &'static str {
    if cfg!(all(windows, target_arch = "x86_64")) {
        "windows-x64"
    } else if cfg!(windows) {
        "windows-arm64"
    } else if cfg!(target_os = "macos") {
        "macos-universal"
    } else {
        "linux-x64"
    }
}

/// "0.12.57" → (0, 12, 57).
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches('v');
    let mut it = s.split('.').map(|p| p.parse::<u32>().ok());
    let v = (it.next()??, it.next()??, it.next()??);
    if it.next().is_some() {
        return None;
    }
    Some(v)
}

/// Whether `latest` is newer than `cur` (an unreadable version is never newer).
pub fn newer(latest: &str, cur: &str) -> bool {
    match (parse_version(latest), parse_version(cur)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// 正式版
    #[default]
    Stable,
    /// 内测版: every build from CI, plus the stable ones
    Beta,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
        }
    }
}

/// One installer on the server (GET /v1/app/update → latest).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Offer {
    pub version: String,
    #[serde(default)]
    pub channel: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default)]
    pub notes: String,
    pub url: String,
}

#[derive(Deserialize)]
struct CheckResp {
    #[serde(default)]
    latest: Option<Offer>,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .user_agent(&format!("AICut/{} ({})", current(), os_name()))
        .build()
}

fn net_err(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::Status(s, _) => anyhow!(t!("更新服务器返回 {s}", s = s)),
        ureq::Error::Transport(t) => anyhow!(t!("连不上更新服务器：{e}", e = t)),
    }
}

/// Ask `server` for the newest build on `channel`. Some(offer) only when it is newer than this one.
pub fn check(server: &str, channel: Channel) -> Result<Option<Offer>> {
    let resp = agent()
        .get(&format!("{server}/v1/app/update"))
        .query("os", os_name())
        .query("channel", channel.as_str())
        .query("version", current())
        .call()
        .map_err(net_err)?;
    let body: CheckResp = resp.into_json().context(t!("更新服务器的回答看不懂"))?;
    let Some(mut offer) = body.latest else { return Ok(None) };
    if !newer(&offer.version, current()) {
        return Ok(None);
    }
    if offer.url.starts_with('/') {
        offer.url = format!("{server}{}", offer.url);
    }
    Ok(Some(offer))
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

/// The installer's file name in the update folder.
fn file_name(offer: &Offer) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    let v: String = offer.version.chars().filter(|c| ok(*c)).collect();
    format!("AICut-Setup-{v}.exe")
}

/// Download `offer` into `dir` (picking up a part file left by an earlier try) and check its hash. A file
/// already downloaded and intact is used as is. `progress(done, total)`.
pub fn download(offer: &Offer, dir: &Path, progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let out = dir.join(file_name(offer));
    let want = offer.sha256.to_ascii_lowercase();
    if out.exists() {
        if sha256_file(&out)? == want {
            progress(offer.size, offer.size);
            return Ok(out);
        }
        std::fs::remove_file(&out)?;
    }
    let part = out.with_extension("part");
    // a part file longer than the installer is junk
    if std::fs::metadata(&part).is_ok_and(|m| m.len() >= offer.size) {
        std::fs::remove_file(&part)?;
    }
    let mut tries = 0;
    loop {
        match fetch_part(offer, &part, progress, cancel) {
            Ok(()) => break,
            Err(e) if cancel.load(Ordering::Relaxed) => return Err(e),
            Err(e) => {
                tries += 1;
                if tries >= 4 {
                    return Err(e);
                }
                log::warn!("update download: {e:#}, retrying");
                std::thread::sleep(Duration::from_secs(2 * tries));
            }
        }
    }
    let got = sha256_file(&part)?;
    if got != want {
        std::fs::remove_file(&part).ok();
        bail!(t!("下载的安装包校验不对，已删除，请重新检查更新"));
    }
    std::fs::rename(&part, &out)?;
    Ok(out)
}

/// Fetch the rest of the installer into `part`, resuming from its current length.
fn fetch_part(offer: &Offer, part: &Path, progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<()> {
    let have = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let mut req = agent().get(&offer.url).set("Accept-Encoding", "identity");
    if have > 0 {
        req = req.set("Range", &format!("bytes={have}-"));
    }
    let resp = req.call().map_err(net_err)?;
    let mut f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(part)?;
    let mut done = if resp.status() == 206 {
        f.seek(SeekFrom::Start(have))?;
        have
    } else {
        // the server sent the whole file: start over
        f.set_len(0)?;
        f.seek(SeekFrom::Start(0))?;
        0
    };
    let total = offer.size;
    let mut r = resp.into_reader().take(total.saturating_sub(done) + 1);
    let mut buf = vec![0u8; 256 * 1024];
    let mut last = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!(t!("已取消"));
        }
        let n = r.read(&mut buf).map_err(|e| anyhow!(t!("网络出错：{e}", e = e)))?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n])?;
        done += n as u64;
        if last.elapsed() > Duration::from_millis(200) {
            progress(done, total);
            last = Instant::now();
        }
    }
    f.flush()?;
    if done < total {
        bail!(t!("下载断了（{done} / {total} 字节）", done = done, total = total));
    }
    if done > total {
        bail!(t!("下载到的文件比说好的大"));
    }
    progress(done, total);
    Ok(())
}

/// Remove downloads of other versions (and leftover part files) from the update folder.
pub fn clean(dir: &Path, keep: Option<&Path>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if Some(p.as_path()) != keep && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("AICut-Setup-")) {
            std::fs::remove_file(&p).ok();
        }
    }
}

/// Start the installer silently; it closes AICut if still open, updates it and starts it again. The caller
/// quits right after.
pub fn install(installer: &Path) -> Result<()> {
    if !cfg!(windows) {
        bail!(t!("自动安装只支持 Windows"));
    }
    let mut c = std::process::Command::new(installer);
    c.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/CLOSEAPPLICATIONS", "/RELAUNCH=1"]);
    if let Ok(log) = std::env::var("AICUT_UPDATE_LOG") {
        c.arg(format!("/LOG={log}"));
    }
    c.spawn().with_context(|| t!("启动安装程序失败：{path}", path = installer.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn versions() {
        assert_eq!(parse_version("0.12.57"), Some((0, 12, 57)));
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert!(newer("0.12.10", "0.12.9"));
        assert!(newer("0.13.0", "0.12.99"));
        assert!(!newer("0.12.9", "0.12.9"));
        assert!(!newer("garbage", "0.1.0"));
    }

    #[test]
    fn server_order() {
        // the connected backend wins over the built-in address (env var unset in tests)
        if std::env::var_os("AICUT_UPDATE_URL").is_none() {
            assert_eq!(server(" https://a.example/ ").as_deref(), Some("https://a.example"));
        }
    }

    /// A tiny HTTP server for one file: honours `Range: bytes=N-`, and cuts the first full answer short after
    /// `cut` bytes (a dropped connection). Records the Range headers it saw.
    fn serve(body: Vec<u8>, cut: Option<usize>, requests: usize) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/AICut-Setup.exe", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            for i in 0..requests {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut rd = BufReader::new(s.try_clone().unwrap());
                let mut range = String::new();
                loop {
                    let mut line = String::new();
                    if rd.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("range:") {
                        range = v.trim().to_string();
                    }
                }
                seen2.lock().unwrap().push(range.clone());
                let from: usize = range.strip_prefix("bytes=").and_then(|r| r.trim_end_matches('-').parse().ok()).unwrap_or(0);
                let rest = &body[from..];
                let head = if from > 0 {
                    format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n", rest.len(), from, body.len() - 1, body.len())
                } else {
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len())
                };
                s.write_all(head.as_bytes()).unwrap();
                let send = if i == 0 { cut.map_or(rest, |c| &rest[..c]) } else { rest };
                s.write_all(send).ok();
            }
        });
        (url, seen)
    }

    fn offer_for(body: &[u8], url: String) -> Offer {
        let sha = format!("{:x}", Sha256::digest(body));
        Offer { version: "9.9.9".into(), channel: "beta".into(), size: body.len() as u64, sha256: sha, notes: String::new(), url }
    }

    #[test]
    fn downloads_resume_and_verify() {
        let body: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let dir = tempfile::tempdir().unwrap();
        // the first answer drops after 100 000 bytes; the retry asks for the rest
        let (url, seen) = serve(body.clone(), Some(100_000), 2);
        let offer = offer_for(&body, url);
        let last = Mutex::new((0, 0));
        let path = download(&offer, dir.path(), &|d, t| *last.lock().unwrap() = (d, t), &AtomicBool::new(false)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert_eq!(path.file_name().unwrap(), "AICut-Setup-9.9.9.exe");
        assert_eq!(*last.lock().unwrap(), (300_000, 300_000));
        assert_eq!(*seen.lock().unwrap(), vec!["".to_string(), "bytes=100000-".to_string()]);
        // already there and intact: no request at all
        download(&offer, dir.path(), &|_, _| {}, &AtomicBool::new(false)).unwrap();

        // a wrong hash is refused and nothing is kept
        let dir2 = tempfile::tempdir().unwrap();
        let (url, _) = serve(body.clone(), None, 1);
        let mut bad = offer_for(&body, url);
        bad.sha256 = "00".repeat(32);
        let err = download(&bad, dir2.path(), &|_, _| {}, &AtomicBool::new(false)).unwrap_err();
        assert!(err.to_string().contains("校验"), "{err}");
        assert_eq!(std::fs::read_dir(dir2.path()).unwrap().count(), 0);
    }

    #[test]
    fn clean_keeps_only_the_chosen_file() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["AICut-Setup-0.12.1.exe", "AICut-Setup-0.12.2.part", "AICut-Setup-0.12.3.exe", "other.txt"] {
            std::fs::write(dir.path().join(n), b"x").unwrap();
        }
        let keep = dir.path().join("AICut-Setup-0.12.3.exe");
        clean(dir.path(), Some(&keep));
        let mut left: Vec<String> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, vec!["AICut-Setup-0.12.3.exe", "other.txt"]);
    }
}
