# AICut 后端（aicut-server）

Go + PostgreSQL。给客户端提供 `/v1` 接口（约定见 `../docs/后端接口.md`），自带管理后台 `/admin`（概览、用户、任务、价格和积分、成本和收入、服务商、操作日志）。设计说明见 `../docs/产品设计.md` 第 9 章。

服务商的 Key（TikHub、Pexels、AI 模型、配音……）在管理后台「服务商」页填，加密后存在数据库里，不进代码仓库、不进客户端，也不写在 `.env` 里。
`.env` 只放三项：域名、数据库密码、主密钥 `AICUT_SECRET_KEY`（加密服务商 Key 用）。数据库或备份泄露，没有主密钥也解不开 Key。

## 已经做了的

| 接口 | 说明 |
|---|---|
| `GET /v1/account` | 名称、套餐、积分、冻结中的积分、今天剩下的免费次数 |
| `GET /v1/pricing` | 全部价格（在管理后台改） |
| `POST /v1/link/resolve` | 抖音分享文本 / 链接（一次最多 50 条）→ 作品信息 + 下载地址，客户端自己从抖音 CDN 下载；可选原画质 |
| `POST /v1/videos/search` | 关键词搜索：抖音（TikHub 视频搜索 V3，可筛低粉爆款等）或正版素材库（Pexels） |
| `POST /v1/analyze/segments` | AI 分析素材：关键帧分批交给后台「服务商 · AI 模型」里配置的模型（任何 OpenAI 兼容接口），可选口播识别；按素材分钟数计费，失败不扣 |
| `POST /v1/cut/plan` | 生成初剪：同一个 AI 模型挑镜头、排顺序、写旁白，再检查修正（必用镜头、入出点、时长、旁白不重叠）；默认免费，每人每天 100 次 |
| `POST /v1/voice/synthesize` | 配音：后台「服务商 · 配音」（支持 OpenAI `/audio/speech` 的服务）合成 WAV，按「配音」收费项每句扣积分 |
| `POST /v1/voice/shorten` | 旁白改短：同一个 AI 模型把一句旁白改到镜头时长以内（每秒约 6 字）；默认免费，每人每天 200 句 |
| `GET /v1/tasks/{id}`、`POST /v1/tasks/{id}/cancel` | 长任务查询、取消（取消退积分） |

提示词搜索、配乐、AI 补镜等接口先返回 `501 not_implemented`，按 `docs/产品设计.md` 第 12 章的分期接上。

## 本地开发

```sh
export AICUT_DATABASE_URL=postgres://aicut@127.0.0.1:5432/aicut?sslmode=disable
go run ./cmd/aicut-server admin-create -username admin        # 输入密码（至少 10 位）
go run ./cmd/aicut-server user-create -name "测试店铺"         # 打印访问令牌，填进客户端「设置 · AI 与云端」
export AICUT_SECRET_KEY=$(openssl rand -base64 32)            # 本地开发随便生成一个
go run ./cmd/aicut-server                                     # 默认监听 :8080，然后在后台「服务商」页填 Key
```

管理后台：<http://127.0.0.1:8080/admin>

### 管理后台前端（`admin-web/`）

Vue 3 + TypeScript + Vite + Element Plus（图表用 ECharts），界面参照 [Art Design Pro](https://github.com/Daymychen/art-design-pro)：左侧菜单、多标签页、卡片、浅色 / 深色。图标用 [Remix Icon](https://remixicon.com)（Apache-2.0）。
前端只调 `/admin/api/*`（JSON，登录用 HttpOnly Cookie，改东西的请求带 `X-CSRF-Token`），构建结果放进 `internal/admin/dist/app`，编译时打进服务端程序，部署不需要单独的前端服务。

```sh
cd admin-web
npm ci
npm run dev      # 开发：http://127.0.0.1:5173/admin/ ，接口转到本机 :8080 上的 aicut-server
npm run build    # 类型检查 + 构建到 ../internal/admin/dist/app，然后重新 go build
```

没构建过前端时，`/admin` 会提示先运行 `npm run build`。Docker 镜像构建时会自动构建前端。

测试（需要一个 PostgreSQL，每个测试建自己的 schema，跑完删掉）：

```sh
AICUT_TEST_DATABASE_URL=postgres://aicut@127.0.0.1:5432/aicut_test?sslmode=disable go test ./...
```

没设 `AICUT_TEST_DATABASE_URL` 时，用到数据库的测试会跳过。

## 客户端安装包和更新

- Windows CI 每次构建出 `AICut-Setup-<版本>.exe`，带上传密钥（GitHub secret `AICUT_RELEASE_TOKEN`）传到 `POST /v1/app/releases`，先进内测版。
- 后台「版本发布」：看所有版本、发正式版、撤回、改更新说明、手动上传、生成上传密钥。
- 文件放在 `AICUT_DATA_DIR/releases`（Docker 里是数据卷 `files` → `/data`）。数据库备份不包含安装包，丢了重新构建即可。
- 上传密钥也可以在服务器上生成，直接写进 GitHub，不在屏幕上显示：
  `docker compose exec -T server /aicut-server release-token | gh secret set AICUT_RELEASE_TOKEN -R vit4Ss/aicut-client`

## 部署（Docker）

服务器上要有 Docker（带 compose 插件），以及一个解析到这台服务器的域名（Caddy 自动申请 HTTPS 证书）。

```sh
cd server/deploy
cp .env.example .env          # 填域名、数据库密码、主密钥（三项都用 openssl 生成）
chmod 600 .env
docker compose up -d --build
docker compose run --rm server admin-create -username admin
```

然后登录 `https://域名/admin` →「服务商」，填 TikHub、Pexels 的 Key；「AI 模型」先选一家服务商（自动填地址和模型名），再填 Key。都点「测试」确认能用。改 Key 马上生效，不用重启。

主密钥 `AICUT_SECRET_KEY` 另外存一份。丢了或者换了：数据库不受影响，只是「服务商」页会显示「主密钥对不上」，把 Key 重新填一遍即可。

升级：`git pull && docker compose up -d --build`（数据库结构自动升级）。

备份：把 `deploy/backup.sh` 加进服务器的 crontab，每天备份一次，保留 14 天。

## 计费规则

- 价格表在管理后台「价格」页改，改了立刻生效；客户端从 `/v1/pricing` 读取。
- 每个收费项都有「每天免费」数量（按北京时间算天）。超过以后：单价大于 0 就按单价扣积分；单价是 0 就拒绝（`429 daily_limit`）。
- 积分不够返回 `402 insufficient_credits`，`message` 写明还差多少。
- 长任务提交时按当时的价格冻结积分；完成后按实际用量扣，多冻结的退回；失败或取消全额退回。
- 每一笔积分变动都记在流水里（新用户赠送、扣费、冻结、退回、后台调整）。
