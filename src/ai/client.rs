//! HTTP client for the AICut backend (JSON over HTTPS, `Authorization: Bearer <token>`).
//! Blocking; call from the background executor.

use std::time::Duration;

use serde::{de::DeserializeOwned, Serialize};

use super::types::*;
use super::AiError;
use crate::core::model::{AssetKind, Project};

#[derive(Clone)]
pub struct RemoteAi {
    base: String,
    token: String,
    agent: ureq::Agent,
}

impl RemoteAi {
    pub fn new(base: &str, token: &str) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(180))
            .user_agent(concat!("AICut/", env!("CARGO_PKG_VERSION")))
            .build();
        Self { base: base.trim_end_matches('/').to_string(), token: token.to_string(), agent }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    fn url(&self, path: &str) -> String {
        format!("{}/v1/{}", self.base, path.trim_start_matches('/'))
    }

    fn auth(&self, req: ureq::Request) -> ureq::Request {
        if self.token.is_empty() {
            req
        } else {
            req.set("Authorization", &format!("Bearer {}", self.token))
        }
    }

    fn get<R: DeserializeOwned>(&self, path: &str) -> Result<R, AiError> {
        let resp = self.auth(self.agent.get(&self.url(path))).call();
        parse(resp)
    }

    fn post<B: Serialize, R: DeserializeOwned>(&self, path: &str, body: &B) -> Result<R, AiError> {
        let value = serde_json::to_value(body).map_err(|e| AiError::BadResponse(e.to_string()))?;
        let resp = self.auth(self.agent.post(&self.url(path))).send_json(value);
        parse(resp)
    }

    pub fn account(&self) -> Result<Account, AiError> {
        self.get("account")
    }
    pub fn analyze_segments(&self, req: &AnalyzeSegmentsRequest) -> Result<AnalyzeSegmentsResponse, AiError> {
        self.post("analyze/segments", req)
    }
    pub fn plan_cut(&self, req: &PlanCutRequest) -> Result<PlanCutResponse, AiError> {
        self.post("cut/plan", req)
    }
    #[allow(dead_code)]
    pub fn synthesize(&self, req: &SynthesizeRequest) -> Result<SynthesizeResponse, AiError> {
        self.post("voice/synthesize", req)
    }
    #[allow(dead_code)]
    pub fn shorten(&self, req: &ShortenRequest) -> Result<ShortenResponse, AiError> {
        self.post("voice/shorten", req)
    }
    #[allow(dead_code)]
    pub fn music(&self, req: &MusicRequest) -> Result<MusicResponse, AiError> {
        self.post("music/generate", req)
    }
    #[allow(dead_code)]
    pub fn fill_shot(&self, req: &FillShotRequest) -> Result<TaskCreated, AiError> {
        self.post("shots/fill", req)
    }
    #[allow(dead_code)]
    pub fn task(&self, id: &str) -> Result<TaskStatus, AiError> {
        self.get(&format!("tasks/{id}"))
    }
    #[allow(dead_code)]
    /// AI 补镜: create the task, poll it every `poll` until it finishes, then save the shot to `out`.
    /// `progress` gets (0..1, estimated credits). Returns the credits used.
    pub fn fill_shot_and_wait(
        &self,
        req: &FillShotRequest,
        out: &std::path::Path,
        poll: Duration,
        progress: &dyn Fn(f32, i64),
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<i64, AiError> {
        use std::sync::atomic::Ordering;
        use std::time::Instant;
        let created = self.fill_shot(req)?;
        progress(0., created.credits_estimated);
        let deadline = Instant::now() + Duration::from_secs(15 * 60);
        loop {
            let until = Instant::now() + poll;
            while Instant::now() < until {
                if cancel.load(Ordering::Relaxed) {
                    return Err(AiError::Cancelled);
                }
                std::thread::sleep(poll.min(Duration::from_millis(50)));
            }
            let st = self.task(&created.task_id)?;
            match st.status.as_str() {
                "succeeded" => {
                    let url = st.result_url.filter(|u| !u.trim().is_empty()).ok_or_else(|| AiError::BadResponse("任务完成了，但没有返回视频地址".into()))?;
                    self.download(&url, out)?;
                    progress(1., created.credits_estimated);
                    return Ok(if st.credits_used > 0 { st.credits_used } else { created.credits_estimated });
                }
                "failed" => return Err(AiError::TaskFailed(st.error.unwrap_or_default())),
                _ => progress(st.progress.clamp(0., 0.99), created.credits_estimated),
            }
            if Instant::now() > deadline {
                return Err(AiError::TaskFailed("等了 15 分钟还没生成完".into()));
            }
        }
    }

    /// Save a file the backend points to (preview video, generated shot). No token is sent: the URL may be a CDN.
    pub fn download(&self, url: &str, out: &std::path::Path) -> Result<u64, AiError> {
        const LIMIT: u64 = 1 << 30;
        let resp = self.agent.get(url).call().map_err(|e| AiError::Network(e.to_string()))?;
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir).map_err(|e| AiError::Network(e.to_string()))?;
        }
        let tmp = out.with_extension("part");
        let mut f = std::fs::File::create(&tmp).map_err(|e| AiError::Network(e.to_string()))?;
        let n = std::io::copy(&mut std::io::Read::take(resp.into_reader(), LIMIT), &mut f).map_err(|e| AiError::Network(e.to_string()))?;
        drop(f);
        if n == 0 {
            std::fs::remove_file(&tmp).ok();
            return Err(AiError::BadResponse("下载到的文件是空的".into()));
        }
        std::fs::rename(&tmp, out).map_err(|e| AiError::Network(e.to_string()))?;
        Ok(n)
    }

    pub fn reference(&self, req: &ReferenceRequest) -> Result<ReferenceAnalysis, AiError> {
        self.post("reference/analyze", req)
    }

    pub fn pricing(&self) -> Result<Pricing, AiError> {
        self.get("pricing")
    }

    /// 抖音 share text → works with download addresses (docs/后端接口.md 18).
    pub fn resolve_links(&self, req: &LinkResolveRequest) -> Result<LinkResolveResponse, AiError> {
        self.post("link/resolve", req)
    }

    /// 关键词搜索 on 抖音 or the stock library (docs/后端接口.md 9).
    pub fn search_videos(&self, req: &VideoSearchRequest) -> Result<VideoSearchResponse, AiError> {
        self.post("videos/search", req)
    }
}

fn parse<R: DeserializeOwned>(resp: Result<ureq::Response, ureq::Error>) -> Result<R, AiError> {
    match resp {
        Ok(r) => r.into_json::<R>().map_err(|e| AiError::BadResponse(e.to_string())),
        Err(ureq::Error::Status(status, r)) => {
            let body: Option<ErrorBody> = r.into_json().ok();
            let (code, message) = body.map(|b| (b.error.code, b.error.message)).unwrap_or_default();
            Err(match (status, code.as_str()) {
                (401, _) | (_, "unauthorized") => AiError::Unauthorized,
                (402, _) | (_, "insufficient_credits") => AiError::InsufficientCredits(message),
                (_, "unreadable_link") => AiError::UnreadableLink(message),
                _ => AiError::Server { status, code, message },
            })
        }
        Err(ureq::Error::Transport(t)) => Err(AiError::Network(t.to_string())),
    }
}

/// The 初剪规划 request for a project: its brief and every analysed picture segment.
pub fn plan_request(p: &Project) -> PlanCutRequest {
    let b = &p.brief;
    PlanCutRequest {
        brief: BriefPayload {
            product: b.product.clone(),
            selling_points: b.selling_points.clone(),
            audience: b.audience.clone(),
            platforms: b.platforms.clone(),
            duration: b.duration,
            aspect: b.aspect.label().to_string(),
        },
        segments: p
            .assets
            .iter()
            .filter(|a| a.is_ready() && a.kind != AssetKind::Audio)
            .flat_map(|a| {
                a.segments.iter().map(move |s| {
                    // AI 分析 results help the planner: the description, plus 景别 and 用途 as tags
                    let mut tags = s.tags.clone();
                    for extra in [&s.shot, &s.use_hint] {
                        if !extra.is_empty() && !tags.contains(extra) {
                            tags.push(extra.clone());
                        }
                    }
                    SegmentPayload {
                        id: s.id.clone(),
                        asset_id: a.id.clone(),
                        asset_name: a.name.clone(),
                        start: s.start,
                        end: s.end,
                        label: s.label.clone(),
                        description: if s.described() { s.description.clone() } else { String::new() },
                        tags,
                        pinned: p.pinned.contains(&s.id),
                    }
                })
            })
            .collect(),
        reference: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    /// A one-shot HTTP server: answers each request with the (status, body) for its path.
    fn serve(routes: Vec<(&'static str, u16, String)>) -> (String, std::thread::JoinHandle<Vec<(String, String, String)>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let n = routes.len();
        let base = addr.clone();
        let mut routes = routes;
        let h = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for stream in listener.incoming().take(n) {
                let mut s = stream.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let (mut len, mut auth) = (0usize, String::new());
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    let lower = h.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                    if lower.starts_with("authorization:") {
                        auth = h["authorization:".len()..].trim().to_string();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                seen.push((path.clone(), auth, String::from_utf8_lossy(&body).to_string()));
                // each route answers once, in order, so a path can return different bodies over time
                let (_, status, resp) = match routes.iter().position(|(p, _, _)| path.ends_with(p)) {
                    Some(i) => routes.remove(i),
                    None => ("", 404, "{}".into()),
                };
                let resp = resp.replace("{ADDR}", &base);
                write!(s, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}", resp.len()).unwrap();
            }
            seen
        });
        (addr, h)
    }

    #[test]
    fn plan_cut_roundtrip_and_errors() {
        let plan = r#"{"clips":[{"segment_id":"s1","src_in":2.0,"src_out":4.5}],"voice":[{"text":"周末上山，咖啡也不将就","start":0.2}],"credits_used":60}"#;
        let (addr, h) = serve(vec![
            ("/v1/cut/plan", 200, plan.into()),
            ("/v1/account", 401, r#"{"error":{"code":"unauthorized","message":"token expired"}}"#.into()),
            ("/v1/music/generate", 402, r#"{"error":{"code":"insufficient_credits","message":"还差 10 积分"}}"#.into()),
        ]);
        let ai = RemoteAi::new(&format!("{addr}/"), "secret-token");
        let req = PlanCutRequest {
            brief: BriefPayload { product: "RIDGE".into(), selling_points: vec![], audience: String::new(), platforms: vec![], duration: 15, aspect: "9:16".into() },
            segments: vec![],
            reference: None,
        };
        let resp = ai.plan_cut(&req).unwrap();
        assert_eq!(resp.clips[0].segment_id, "s1");
        assert_eq!(resp.credits_used, 60);
        assert_eq!(ai.account().unwrap_err(), AiError::Unauthorized);
        let e = ai.music(&MusicRequest { style: "轻快".into(), duration: 15., count: 3, platforms: vec![], usage: "商品推广".into() }).unwrap_err();
        assert_eq!(e, AiError::InsufficientCredits("还差 10 积分".into()));
        let seen = h.join().unwrap();
        assert_eq!(seen[0].0, "/v1/cut/plan");
        assert_eq!(seen[0].1, "Bearer secret-token");
        assert!(seen[0].2.contains("\"aspect\":\"9:16\""));
    }

    #[test]
    fn reference_link_and_preview_download() {
        let analysis = |preview: &str| {
            format!(
                r#"{{"title":"山野手冲日记","author":"@山野慢生活","platform":"抖音","duration":15.0,
                "shots":[{{"start":0.0,"end":2.0,"role":"开场","description":"远山日出远景"}},{{"start":2.0,"end":15.0,"role":"卖点","description":"杯口蒸汽特写"}}],
                "voice":[{{"text":"三分钟，山里也有热咖啡","start":7.3}}],"preview_url":"{preview}"}}"#
            )
        };
        let (addr, h) = serve(vec![("/v1/reference/analyze", 200, analysis("PREVIEW")), ("/files/preview.mp4", 200, "not really a video".into())]);
        let ai = RemoteAi::new(&addr, "secret-token");
        let mut a = ai.reference(&ReferenceRequest { url: "https://v.douyin.com/iRxS8kQf/".into() }).unwrap();
        assert_eq!(a.shots.len(), 2);
        assert_eq!(a.voice[0].start, 7.3);
        assert_eq!(a.preview_url.as_deref(), Some("PREVIEW"));
        a.preview_url = Some(format!("{addr}/files/preview.mp4")); // point back at the mock server
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("ref").join("preview.mp4");
        assert_eq!(ai.download(a.preview_url.as_ref().unwrap(), &out).unwrap(), 18);
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "not really a video");
        let seen = h.join().unwrap();
        assert!(seen[0].2.contains("v.douyin.com"));
        assert_eq!(seen[1].1, "", "no token sent with downloads");

        let (addr, h) = serve(vec![("/v1/reference/analyze", 422, r#"{"error":{"code":"unreadable_link","message":""}}"#.into())]);
        let e = RemoteAi::new(&addr, "t").reference(&ReferenceRequest { url: "x".into() }).unwrap_err();
        assert_eq!(e.to_string(), "暂时无法读取此链接，可导入本地参考片");
        h.join().unwrap();
        let (addr, h) = serve(vec![("/v1/reference/analyze", 422, r#"{"error":{"code":"unreadable_link","message":"视频已被作者删除。"}}"#.into())]);
        let e = RemoteAi::new(&addr, "t").reference(&ReferenceRequest { url: "x".into() }).unwrap_err();
        assert_eq!(e.to_string(), "视频已被作者删除，可导入本地参考片");
        h.join().unwrap();
    }

    #[test]
    fn fill_shot_polls_then_downloads() {
        use std::sync::atomic::AtomicBool;
        let (addr, h) = serve(vec![
            ("/v1/shots/fill", 200, r#"{"task_id":"t1","credits_estimated":20}"#.into()),
            ("/v1/tasks/t1", 200, r#"{"task_id":"t1","status":"queued","progress":0.0}"#.into()),
            ("/v1/tasks/t1", 200, r#"{"task_id":"t1","status":"running","progress":0.4}"#.into()),
            ("/v1/tasks/t1", 200, r#"{"task_id":"t1","status":"succeeded","progress":1.0,"result_url":"{ADDR}/files/fill.mp4","credits_used":18}"#.into()),
            ("/files/fill.mp4", 200, "generated shot".into()),
        ]);
        let ai = RemoteAi::new(&addr, "secret-token");
        let req = FillShotRequest { description: "杯口蒸汽特写".into(), duration: 4., aspect: "9:16".into(), style_frames: vec!["AAAA".into()], reference_frame: None };
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("ai").join("fill.mp4");
        let seen_p = std::sync::Mutex::new(Vec::new());
        let used = ai.fill_shot_and_wait(&req, &out, Duration::from_millis(10), &|p, c| seen_p.lock().unwrap().push((p, c)), &AtomicBool::new(false)).unwrap();
        assert_eq!(used, 18);
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "generated shot");
        let ps: Vec<f32> = seen_p.lock().unwrap().iter().map(|x| x.0).collect();
        assert_eq!(ps, vec![0., 0., 0.4, 1.]);
        let seen = h.join().unwrap();
        assert!(seen[0].2.contains("\"reference_frame\"") == false, "absent reference frame is not sent");
        assert!(seen[0].2.contains("杯口蒸汽特写"));

        let (addr, h) = serve(vec![
            ("/v1/shots/fill", 200, r#"{"task_id":"t2","credits_estimated":20}"#.into()),
            ("/v1/tasks/t2", 200, r#"{"task_id":"t2","status":"failed","error":"画面里没有可参考的产品"}"#.into()),
        ]);
        let e = RemoteAi::new(&addr, "t").fill_shot_and_wait(&req, &out, Duration::from_millis(10), &|_, _| {}, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(e.to_string(), "AI 补镜没有成功：画面里没有可参考的产品");
        h.join().unwrap();

        let (addr, h) = serve(vec![("/v1/shots/fill", 200, r#"{"task_id":"t3","credits_estimated":20}"#.into())]);
        let e = RemoteAi::new(&addr, "t").fill_shot_and_wait(&req, &out, Duration::from_millis(10), &|_, _| {}, &AtomicBool::new(true)).unwrap_err();
        assert_eq!(e, AiError::Cancelled);
        h.join().unwrap();
    }

    #[test]
    fn network_error_is_reported() {
        let ai = RemoteAi::new("http://127.0.0.1:9", "");
        assert!(matches!(ai.account(), Err(AiError::Network(_))));
    }
}
