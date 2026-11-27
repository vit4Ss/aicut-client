# AICut 后端（aicut-server）

Go + PostgreSQL。给客户端提供 `/v1` 接口（约定见 `../docs/后端接口.md`），自带管理后台 `/admin`（价格、积分规则、用户、任务、成本和收入、操作日志）。设计说明见 `../docs/产品设计.md` 第 9 章。

服务商的 Key（TikHub、Pexels……）只放在服务器的 `.env` 里，不进代码仓库，也不进客户端。

## 已经做了的

| 接口 | 说明 |
|---|---|
| `GET /v1/account` | 名称、套餐、积分、冻结中的积分、今天剩下的免费次数 |
| `GET /v1/pricing` | 全部价格（在管理后台改） |
| `POST /v1/link/resolve` | 抖音分享文本 / 链接（一次最多 50 条）→ 作品信息 + 下载地址，客户端自己从抖音 CDN 下载；可选原画质 |
| `POST /v1/videos/search` | 关键词搜索：抖音（TikHub 视频搜索 V3，可筛低粉爆款等）或正版素材库（Pexels） |
| `GET /v1/tasks/{id}`、`POST /v1/tasks/{id}/cancel` | 长任务查询、取消（取消退积分） |

AI 分析、提示词搜索、配音等接口先返回 `501 not_implemented`，按 `docs/产品设计.md` 第 12 章的分期接上。

## 本地开发

```sh
export AICUT_DATABASE_URL=postgres://aicut@127.0.0.1:5432/aicut?sslmode=disable
go run ./cmd/aicut-server admin-create -username admin        # 输入密码（至少 10 位）
go run ./cmd/aicut-server user-create -name "测试店铺"         # 打印访问令牌，填进客户端「设置 · AI 与云端」
TIKHUB_API_KEY=... PEXELS_API_KEY=... go run ./cmd/aicut-server   # 默认监听 :8080
```

管理后台：<http://127.0.0.1:8080/admin>

测试（需要一个 PostgreSQL，每个测试建自己的 schema，跑完删掉）：

```sh
AICUT_TEST_DATABASE_URL=postgres://aicut@127.0.0.1:5432/aicut_test?sslmode=disable go test ./...
```

没设 `AICUT_TEST_DATABASE_URL` 时，用到数据库的测试会跳过。

## 部署（Docker）

服务器上要有 Docker（带 compose 插件），以及一个解析到这台服务器的域名（Caddy 自动申请 HTTPS 证书）。

```sh
cd server/deploy
cp .env.example .env          # 填域名、数据库密码、TikHub / Pexels 的 Key
docker compose up -d --build
docker compose run --rm server admin-create -username admin
```

升级：`git pull && docker compose up -d --build`（数据库结构自动升级）。

备份：把 `deploy/backup.sh` 加进服务器的 crontab，每天备份一次，保留 14 天。

## 计费规则

- 价格表在管理后台「价格」页改，改了立刻生效；客户端从 `/v1/pricing` 读取。
- 每个收费项都有「每天免费」数量（按北京时间算天）。超过以后：单价大于 0 就按单价扣积分；单价是 0 就拒绝（`429 daily_limit`）。
- 积分不够返回 `402 insufficient_credits`，`message` 写明还差多少。
- 长任务提交时按当时的价格冻结积分；完成后按实际用量扣，多冻结的退回；失败或取消全额退回。
- 每一笔积分变动都记在流水里（新用户赠送、扣费、冻结、退回、后台调整）。
