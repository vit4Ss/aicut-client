#!/usr/bin/env python3
"""A stand-in for the AICut backend (docs/后端接口.md), for testing the client without the real service.

    python scripts/mock_backend.py --port 8765 --fill <generated-shot.mp4> --preview <reference.mp4> \
        --sample <any.mp4> --cover <any.jpg>

Then point the client at it: 设置 · AI 与云端 → http://127.0.0.1:8765 (any token), or set AICUT_API_BASE.
Implements: account, reference/analyze (link → shots + voice + preview_url), cut/plan (narration only),
shots/fill + tasks/{id} (a few polls, then the --fill file), pricing, link/resolve and videos/search
(downloads serve --sample with the work id appended, so every work is a different file; covers serve --cover).
Links containing "bad" are private, "gone" deleted.
"""

import argparse
import hashlib
import json
import os
import re
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ARGS = None
TASKS = {}
TITLES = ["周末，带杯好咖啡上山", "一包装下整套咖啡器具", "手冲咖啡的三个误区", "山里的早晨", "露营早餐三件套", "折叠滤杯挂扣细节", "磨豆的声音太治愈了", "营地成品咖啡"]
AUTHORS = ["山野慢生活", "装备控阿杰", "咖啡研究所", "周末去露营"]


def work_id(link):
    m = re.search(r"/video/(\d+)", link)
    return m.group(1) if m else str(int(hashlib.md5(link.encode()).hexdigest()[:12], 16))


def video(base, vid, n, source="douyin", download=False):
    v = {"source": source, "id": vid, "title": TITLES[n % len(TITLES)], "duration": 15.0 + n % 4 * 7,
         "width": 1080, "height": 1920, "author": {"name": AUTHORS[n % len(AUTHORS)], "followers": 800 + n * 1000},
         "cover_url": f"{base}/files/cover.jpg?{vid}", "link": f"https://www.douyin.com/video/{vid}",
         "stats": {"plays": 50000 + n * 7000, "likes": 3000 + n * 500, "comments": 40, "shares": 90}}
    if source == "pexels":
        v.update({"title": ["woman pouring coffee", "steaming cup of coffee", "mountain sunrise", "coffee beans close up"][n % 4],
                  "width": 2160, "height": 3840, "link": f"https://www.pexels.com/video/{vid}/",
                  "license": {"name": "Pexels 许可（可商用，无需署名）", "url": "https://www.pexels.com/zh-cn/license/"}})
        v["author"] = {"name": ["Anna", "Taryn", "Pressmaster"][n % 3], "url": "https://www.pexels.com/@x"}
    if download or source == "pexels":
        v["download"] = {"url": f"{base}/files/dl/{vid}.mp4", "quality": "default", "width": 1080, "height": 1920,
                         "expires_at": "2030-01-01T00:00:00Z", "headers": {"Referer": "https://www.douyin.com/"}}
    return v


def send_json(h, status, body):
    data = json.dumps(body, ensure_ascii=False).encode("utf-8")
    h.send_response(status)
    h.send_header("Content-Type", "application/json; charset=utf-8")
    h.send_header("Content-Length", str(len(data)))
    h.end_headers()
    h.wfile.write(data)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        print("mock:", self.command, self.path, flush=True)

    def base(self):
        return f"http://{self.headers.get('Host')}"

    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return json.loads(self.rfile.read(n) or b"{}")

    def do_GET(self):
        if self.path == "/v1/account":
            return send_json(self, 200, {"name": "测试账号", "plan": "试用版", "credits": 980})
        if self.path == "/v1/pricing":
            return send_json(self, 200, {"credit_yuan": 0.1, "items": [
                {"code": "analyze", "name": "AI 分析素材", "unit": "分钟", "price": 1, "min_charge": 1, "round_up": True, "enabled": True},
                {"code": "video_search", "name": "关键词搜索", "unit": "次", "price": 0, "free_daily": 50, "free_left": 48, "enabled": True},
                {"code": "link_resolve", "name": "抖音链接解析", "unit": "条", "price": 0, "free_daily": 100, "free_left": 96, "enabled": True},
                {"code": "original_quality", "name": "抖音原画质", "unit": "条", "price": 1, "min_charge": 1, "enabled": True}]})
        if self.path.startswith("/files/dl/") or self.path.startswith("/files/cover.jpg"):
            path = ARGS.sample if self.path.startswith("/files/dl/") else ARGS.cover
            if not path or not os.path.isfile(path):
                return send_json(self, 404, {})
            data = open(path, "rb").read()
            if self.path.startswith("/files/dl/"):
                data += b"\0" * 64 + self.path.encode()  # a different file per work
            self.send_response(200)
            self.send_header("Content-Type", "video/mp4" if self.path.startswith("/files/dl/") else "image/jpeg")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        # in-app updater: offers --release (an installer) as version --release-version on every channel
        if self.path.startswith("/v1/app/update"):
            if not ARGS.release or not os.path.isfile(ARGS.release):
                return send_json(self, 200, {"update": False, "latest": None})
            data = open(ARGS.release, "rb").read()
            return send_json(self, 200, {"update": True, "latest": {
                "version": ARGS.release_version, "channel": "beta", "size": len(data),
                "sha256": hashlib.sha256(data).hexdigest(), "notes": "测试更新",
                "url": f"/v1/app/download/windows-x64/{ARGS.release_version}/AICut-Setup.exe"}})
        if self.path.startswith("/v1/app/download/"):
            data = open(ARGS.release, "rb").read()
            start = 0
            rng = self.headers.get("Range") or ""
            if rng.startswith("bytes="):
                start = int(rng[6:].split("-")[0] or 0)
            self.send_response(206 if start else 200)
            if start:
                self.send_header("Content-Range", f"bytes {start}-{len(data) - 1}/{len(data)}")
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(len(data) - start))
            self.end_headers()
            self.wfile.write(data[start:])
            return
        if self.path.startswith("/v1/tasks/"):
            tid = self.path.rsplit("/", 1)[-1]
            n = TASKS.get(tid)
            if n is None:
                return send_json(self, 404, {"error": {"code": "not_found", "message": ""}})
            TASKS[tid] = n + 1
            if n < 3:
                return send_json(self, 200, {"task_id": tid, "status": "running", "progress": round(0.25 * (n + 1), 2)})
            return send_json(self, 200, {"task_id": tid, "status": "succeeded", "progress": 1.0, "result_url": f"{self.base()}/files/fill.mp4", "credits_used": 20})
        if self.path in ("/files/fill.mp4", "/files/preview.mp4"):
            path = ARGS.fill if self.path.endswith("fill.mp4") else ARGS.preview
            if not path or not os.path.isfile(path):
                return send_json(self, 404, {})
            data = open(path, "rb").read()
            self.send_response(200)
            self.send_header("Content-Type", "video/mp4")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        send_json(self, 404, {"error": {"code": "not_found", "message": self.path}})

    def do_POST(self):
        req = self.body()
        if self.path == "/v1/reference/analyze":
            if "bad" in req.get("url", ""):
                return send_json(self, 422, {"error": {"code": "unreadable_link", "message": ""}})
            return send_json(self, 200, {
                "title": "山野手冲日记", "author": "@山野慢生活", "platform": "抖音", "duration": 15.0,
                "shots": [
                    {"start": 0.0, "end": 2.0, "role": "开场", "description": "远山日出远景，固定机位，交代户外"},
                    {"start": 2.0, "end": 4.5, "role": "亮相", "description": "营地桌面上的咖啡套装，产品亮相"},
                    {"start": 4.5, "end": 7.0, "role": "冲煮", "description": "热水沿滤杯绕圈注入"},
                    {"start": 7.0, "end": 11.0, "role": "卖点", "description": "杯口蒸汽升起特写，微距，0.5× 慢放"},
                    {"start": 11.0, "end": 13.0, "role": "细节", "description": "咖啡豆与手磨特写"},
                    {"start": 13.0, "end": 15.0, "role": "收尾", "description": "滤杯纹理，品牌字卡收尾"},
                ],
                "voice": [{"text": "周末，带杯好咖啡", "start": 0.3}, {"text": "三分钟，山里也有热咖啡", "start": 7.3}],
                "preview_url": f"{self.base()}/files/preview.mp4" if ARGS.preview else None,
            })
        if self.path == "/v1/link/resolve":
            links = req.get("links") or re.findall(r"https?://[\x21-\x7e]*douyin\.com[\x21-\x7e]*", req.get("text", ""))
            if not links:
                return send_json(self, 400, {"error": {"code": "no_links", "message": "没找到抖音链接"}})
            items = []
            for i, link in enumerate(dict.fromkeys(links)):
                if "bad" in link:
                    items.append({"input": link, "ok": False, "error": {"code": "private", "message": "作者设为私密，无法导入"}})
                elif "gone" in link:
                    items.append({"input": link, "ok": False, "error": {"code": "gone", "message": "作品不存在、已删除，或因版权限制无法观看"}})
                else:
                    vid = work_id(link)
                    items.append({"input": link, "ok": True, "video": video(self.base(), vid, int(vid) % 8, download=True)})
            return send_json(self, 200, {"items": items, "credits_used": 0})
        if self.path == "/v1/videos/search":
            src = req.get("source", "douyin")
            page = req.get("page") or 1
            seed = int(hashlib.md5((req.get("query", "") + src).encode()).hexdigest()[:6], 16)
            if src == "stock":
                items = [video(self.base(), str(seed + page * 100 + i), i, "pexels") for i in range(8)]
                return send_json(self, 200, {"items": items, "next_page": page + 1 if page < 3 else None, "credits_used": 0, "cached": False})
            items = [video(self.base(), str(7400000000000000000 + seed * 10 + i), i) for i in range(8)]
            for i, it in enumerate(items):
                if i % 3 == 0:
                    it["tags"] = ["低粉爆款"]
            return send_json(self, 200, {"items": items, "credits_used": 0, "cached": False})
        if self.path == "/v1/analyze/segments":
            bank = [("远山日出，云海翻涌", "远景", ["日出", "远山", "空镜"], "开场"),
                    ("营地桌面上的咖啡套装，晨光", "中景", ["咖啡套装", "营地"], "产品特写"),
                    ("热水沿滤杯绕圈注入，杯口冒热气", "特写", ["注水", "滤杯", "热气"], "使用场景"),
                    ("杯口冒出的蒸汽特写，逆光", "特写", ["蒸汽", "热气", "咖啡杯"], "产品特写"),
                    ("咖啡豆倒进手摇磨豆机，手部特写", "特写", ["磨豆", "咖啡豆"], "使用场景"),
                    ("折叠滤杯挂扣细节", "近景", ["滤杯", "细节"], "产品特写")]
            asset = req.get("asset", {})
            base = int(hashlib.md5(asset.get("name", "").encode()).hexdigest()[:4], 16)
            segs, lines = [], []
            if req.get("mode") == "timeline":
                # the AI decides the cuts: one piece per window, plus a cut at a picture change inside a window
                cuts = sorted(req.get("cuts", []))
                pieces = []
                for w in req.get("segments", []):
                    inner = [c for c in cuts if w["start"] + 0.5 < c < w["end"] - 0.5]
                    bounds = [w["start"]] + inner[:1] + [w["end"]]
                    pieces += list(zip(bounds, bounds[1:]))
                for i, (a, b) in enumerate(pieces):
                    d, shot, tags, use = bank[(base + i) % len(bank)]
                    segs.append({"id": f"t{i + 1:03d}", "start": a, "end": b, "label": d.split("，")[0], "description": d, "tags": tags,
                                 "shot": shot, "camera": "固定", "people": "无", "quality": "清晰", "use": use})
                frames = sum(len(s.get("frames", [])) for s in req.get("segments", []))
                times_ok = all(len(s.get("times", [])) == len(s.get("frames", [])) for s in req.get("segments", []))
                print(f"mock: analyze timeline {asset.get('name')} windows={len(req.get('segments', []))} cuts={len(cuts)} frames={frames} times_ok={times_ok} -> {len(segs)} segments", flush=True)
                used = max(1, -(-int(asset.get("duration", 0)) // 60))
                return send_json(self, 200, {"segments": segs, "summary": "户外营地手冲咖啡：" + "、".join(x["label"] for x in segs[:4]),
                                             "transcript": [], "model": "mock-1", "credits_used": used})
            for i, s in enumerate(req.get("segments", [])):
                d, shot, tags, use = bank[(base + i) % len(bank)]
                said = "三分钟，山里也有热咖啡" if (i == 0 and req.get("audio_base64")) else None
                segs.append({"id": s["id"], "label": d.split("，")[0], "description": d, "tags": tags, "shot": shot,
                             "camera": "固定", "people": "无", "quality": "清晰", "use": use, "transcript": said})
                if said:
                    lines.append({"start": s["start"], "end": min(s["end"], s["start"] + 2.5), "text": said})
            frames = sum(len(s.get("frames", [])) for s in req.get("segments", []))
            print(f"mock: analyze {asset.get('name')} segments={len(segs)} frames={frames} audio={'yes' if req.get('audio_base64') else 'no'}", flush=True)
            used = max(1, -(-int(asset.get("duration", 0)) // 60))
            return send_json(self, 200, {"segments": segs, "summary": "户外营地手冲咖啡：" + "、".join(x["label"] for x in segs[:4]),
                                         "transcript": lines, "model": "mock-1", "credits_used": used})
        if self.path == "/v1/voice/synthesize":
            # silence as long as the line would take to say (16 kHz mono 16-bit WAV)
            import base64, io, wave
            secs = max(0.5, len(req.get("text", "")) / 6)
            buf = io.BytesIO()
            with wave.open(buf, "wb") as w:
                w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000)
                w.writeframes(b"\x00\x00" * int(16000 * secs))
            return send_json(self, 200, {"audio_base64": base64.b64encode(buf.getvalue()).decode(), "format": "wav",
                                         "duration": round(secs, 2), "credits_used": 2})
        if self.path == "/v1/voice/shorten":
            n = max(2, int(float(req.get("max_seconds", 2)) * 6))
            text = req.get("text", "")[: n - 1].rstrip("，,。") + "。"
            return send_json(self, 200, {"text": text, "estimated_seconds": round(len(text) / 6, 1), "credits_used": 0})
        if self.path == "/v1/cut/plan":
            product = req.get("brief", {}).get("product") or "这套装备"
            return send_json(self, 200, {"clips": [], "voice": [
                {"text": f"周末上山，{product}一包带走", "start": 0.3},
                {"text": "三分钟，现冲一杯热咖啡", "start": 7.2},
            ], "credits_used": 10})
        if self.path == "/v1/shots/fill":
            tid = f"t{len(TASKS) + 1}"
            TASKS[tid] = 0
            print("mock: fill request", json.dumps({k: (v if k not in ("style_frames", "reference_frame") else f"<{len(v) if v else 0}>") for k, v in req.items()}, ensure_ascii=False), flush=True)
            return send_json(self, 200, {"task_id": tid, "credits_estimated": 20})
        send_json(self, 404, {"error": {"code": "not_found", "message": self.path}})


def main():
    global ARGS
    # Windows redirects stdout in the ANSI code page; the requests contain Chinese
    sys.stdout.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=8765)
    ap.add_argument("--fill", help="video returned by AI 补镜")
    ap.add_argument("--preview", help="video returned as the reference preview")
    ap.add_argument("--sample", help="video served for every online download")
    ap.add_argument("--cover", help="image served as every cover")
    ap.add_argument("--release", help="installer offered by /v1/app/update")
    ap.add_argument("--release-version", default="99.0.0")
    ARGS = ap.parse_args()
    ThreadingHTTPServer(("127.0.0.1", ARGS.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
