#!/usr/bin/env python3
"""A stand-in for the AICut backend (docs/后端接口.md), for testing the client without the real service.

    python scripts/mock_backend.py --port 8765 --fill <generated-shot.mp4> --preview <reference.mp4>

Then point the client at it: 设置 · AI 与云端 → http://127.0.0.1:8765 (any token), or set AICUT_API_BASE.
Implements: account, reference/analyze (link → shots + voice + preview_url), cut/plan (narration only),
shots/fill + tasks/{id} (a few polls, then the --fill file). Links containing "bad" are unreadable.
"""

import argparse
import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ARGS = None
TASKS = {}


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
    ARGS = ap.parse_args()
    ThreadingHTTPServer(("127.0.0.1", ARGS.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
