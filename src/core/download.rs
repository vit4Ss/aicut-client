//! Downloads of online videos straight from the platform's CDN (抖音) or the stock library (Pexels), never
//! through the AICut server: streamed to `<file>.part` and renamed when complete, with progress and cancel.
//! Blocking; run on the background executor.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};

/// Why a download stopped.
#[derive(Debug, PartialEq)]
pub enum Stop {
    Cancelled,
    /// The address no longer works (expired or refused): ask the backend for a fresh one.
    Expired,
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Stop::Cancelled => f.write_str(t!("已取消")),
            Stop::Expired => f.write_str(t!("下载地址过期了")),
        }
    }
}

impl std::error::Error for Stop {}

/// Fetch `url` into `out`. `progress(done, total)` (total 0 when unknown). Returns the size.
pub fn fetch(url: &str, headers: &BTreeMap<String, String>, out: &Path, progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<u64> {
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(60)).build();
    let mut req = agent.get(url);
    let mut has_ua = false;
    for (k, v) in headers {
        has_ua |= k.eq_ignore_ascii_case("user-agent");
        req = req.set(k, v);
    }
    if !has_ua {
        req = req.set("User-Agent", concat!("AICut/", env!("CARGO_PKG_VERSION")));
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(403 | 404 | 410, _)) => return Err(Stop::Expired.into()),
        Err(ureq::Error::Status(s, _)) => bail!(t!("服务器返回 {s}", s = s)),
        Err(ureq::Error::Transport(t)) => bail!(t!("网络出错：{e}", e = t)),
    };
    if resp.content_type().starts_with("text/") || resp.content_type().contains("json") {
        return Err(Stop::Expired.into()); // an error page instead of the video
    }
    let total: u64 = resp.header("Content-Length").and_then(|s| s.parse().ok()).unwrap_or(0);
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = out.with_extension("part");
    let result = (|| -> Result<u64> {
        let mut f = std::fs::File::create(&tmp)?;
        let mut r = resp.into_reader().take(8 << 30);
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        let mut last = std::time::Instant::now();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Stop::Cancelled.into());
            }
            let n = r.read(&mut buf).map_err(|e| anyhow!(t!("网络出错：{e}", e = e)))?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n])?;
            done += n as u64;
            if last.elapsed() > Duration::from_millis(150) {
                progress(done, total);
                last = std::time::Instant::now();
            }
        }
        f.flush()?;
        if done == 0 {
            bail!(t!("下载到的文件是空的"));
        }
        if total > 0 && done < total {
            bail!(t!("下载不完整（{done} / {total} 字节）", done = done, total = total));
        }
        progress(done, total.max(done));
        Ok(done)
    })();
    match result {
        Ok(n) => {
            std::fs::rename(&tmp, out)?;
            Ok(n)
        }
        Err(e) => {
            std::fs::remove_file(&tmp).ok();
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    /// One-shot HTTP server: answers each request with (status, content-type, body); returns the request headers.
    fn serve(replies: Vec<(u16, &'static str, Vec<u8>)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, ct, body) in replies {
                let (mut s, _) = l.accept().unwrap();
                let mut rd = BufReader::new(s.try_clone().unwrap());
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    rd.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    head.push_str(&line);
                }
                seen.push(head);
                write!(s, "HTTP/1.1 {status} X\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                s.write_all(&body).unwrap();
            }
            seen
        });
        (addr, h)
    }

    #[test]
    fn downloads_with_headers_and_reports_progress() {
        let body: Vec<u8> = (0..600_000u32).map(|i| (i % 7) as u8).collect();
        let (addr, h) = serve(vec![(200, "video/mp4", body.clone())]);
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("抖音").join("作者").join("周末.mp4");
        let mut headers = BTreeMap::new();
        headers.insert("Referer".to_string(), "https://www.douyin.com/".to_string());
        let last = std::sync::Mutex::new((0, 0));
        let n = fetch(&format!("{addr}/v.mp4"), &headers, &out, &|a, b| *last.lock().unwrap() = (a, b), &AtomicBool::new(false)).unwrap();
        assert_eq!(n, 600_000);
        assert_eq!(std::fs::read(&out).unwrap(), body);
        assert_eq!(*last.lock().unwrap(), (600_000, 600_000));
        assert!(!out.with_extension("part").exists());
        let head = h.join().unwrap();
        assert!(head[0].contains("Referer: https://www.douyin.com/"));
        assert!(head[0].contains("User-Agent: AICut/"));
    }

    #[test]
    fn expired_cancelled_and_error_pages() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("x.mp4");
        let (addr, h) = serve(vec![(403, "text/plain", b"denied".to_vec()), (200, "text/html", b"<html>".to_vec()), (200, "video/mp4", vec![1; 1000])]);
        let none = BTreeMap::new();
        let e = fetch(&addr, &none, &out, &|_, _| {}, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(e.downcast_ref::<Stop>(), Some(&Stop::Expired));
        let e = fetch(&addr, &none, &out, &|_, _| {}, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(e.downcast_ref::<Stop>(), Some(&Stop::Expired), "an HTML page is not the video");
        let e = fetch(&addr, &none, &out, &|_, _| {}, &AtomicBool::new(true)).unwrap_err();
        assert_eq!(e.downcast_ref::<Stop>(), Some(&Stop::Cancelled));
        assert!(!out.exists() && !out.with_extension("part").exists());
        h.join().unwrap();
    }
}
