# diving-rs

[![Release](https://img.shields.io/github/v/release/vicanso/diving-rs)](https://github.com/vicanso/diving-rs/releases)
[![Docker Pulls](https://img.shields.io/docker/pulls/vicanso/diving)](https://hub.docker.com/r/vicanso/diving)
[![License](https://img.shields.io/github/license/vicanso/diving-rs)](./LICENSE)

[English](./README.md) · [桌面端导览](#diving-desktop-界面导览) · [快速开始](#安装与快速开始) · [CLI 与 TUI](#2-cli-与终端-tui) · [Web 与 MCP](#3-web-与-mcp-服务端) · [CI 卡口](#ci-卡口) · [配置与缓存](#配置与缓存) · [Rust 库](#作为-rust-库使用)

**深入容器镜像的每一层 —— 几秒钟定位浪费空间、泄漏密钥与运行时不兼容。**

以原生 Rust 桌面端 **Diving Desktop** 为核心（基于 [NSH](https://nsh.dev)，无 Electron 与内嵌浏览器开销），支持 macOS、Windows 与 Linux，同时提供独立 CLI/TUI、Web/MCP 服务、CI 卡口与 `diving-core` Rust 库。**无需 Docker daemon 即可直接分析。**

https://github.com/user-attachments/assets/fd78f12f-468c-4c63-9b37-f8e23ee5762d

## 为什么选择 diving

- **原生桌面应用（`Diving Desktop`）** —— 纯 Rust 工作台，提供 `#N→1` 镜像层时间线、虚拟化文件树、交互式空间图、丰富文件预览与内置 GitHub Releases 自动更新。
- **零守护进程 · 全数据源** —— 直接拉取 Docker Hub、`ghcr.io`、`quay.io` 或私有 V2 仓库（支持断点续传与内容寻址缓存），并支持本地 `docker://`、`podman://`、macOS Apple `container://` 与 `file://` `.tar`/OCI 目录。
- **体积与层级深度诊断** —— 效率评分、浪费字节溯源（第 X 层写入，第 Y 层覆盖/删除）、`blake3` 跨层重复文件、包管理器缓存、未剥离符号二进制与 Dockerfile 反模式检查。
- **安全卫生与运行时兼容** —— 扫描敏感文件路径（`.env`、SSH/云凭证）、小型文本/配置内嵌密钥（`≤ 1 MiB`）、`ENV`/标签硬编码字段、`setuid`/全局可写/root 风险，以及入口 ELF 与基础系统 `glibc`/`musl` 兼容性。
- **版本对比 · CI 卡口 · 通知推送** —— 支持跨版本与跨架构 `diving diff`、GitHub Action / GitLab CI 卡口（`CI=true`），以及 AI 优化报告和企微、飞书、钉钉、Slack、自定义 Webhook 推送。

> **能力边界：** diving 专注于体积、结构、文件权限与小型文本/配置文件（`≤ 1 MiB`）安全卫生检查，**不做** CVE 漏洞扫描；漏洞扫描请配合 Trivy 或 Grype。

## Diving Desktop 界面导览

1. **镜像层时间线（`#N→1`）、虚拟文件树与指令检视器** —— 默认按上层优先（`#N→1`，可切换 `#1→N`）展示，支持镜像层过滤（`全部` / `含文件` / `> 1 MB`）、`+`/`~`/`−` 变更标记、文件大小与关键字过滤，以及自动格式化 Dockerfile 构建指令（支持 `换行` / `原始` 切换）：

![Diving Desktop 检视工作台](./assets/desktop-inspector.png)

2. **丰富文件预览与压缩代码自动格式化** —— 直接内嵌预览光栅图片（PNG、JPEG、GIF、WebP、BMP、ICO、AVIF、TIFF）、SVG、嵌套压缩包（TAR、ZIP、JAR、APK）、结构化二进制（ELF、Wasm、SQLite、Mach-O、Java `.class`、字体、PDF）、媒体容器头信息与十六进制视图；针对压缩版 JSON、JS/TS/JSX/TSX、CSS、HTML/XML 自动美化排版，并支持 **格式化 / 原始** 一键切换：

![丰富文件预览](./assets/desktop-preview.png)

3. **交互式空间分布图（Treemap）** —— 展示最终容器文件系统的双层矩形树图与可排序表格，按写入体积前三的镜像层着色，支持逐层点击目录钻取与面包屑导航：

![交互式空间分布图](./assets/desktop-treemap.png)

4. **分析发现与反推 Dockerfile** —— 按严重度排序的优化建议与预计节省空间、跨层浪费明细、敏感文件告警、跨层重复文件、未剥离二进制清单，以及反推 `Dockerfile` 查看器（支持 `自动换行` / `原始指令` 与 `ENV`/`LABEL` 元数据面板）：

![分析发现与反推 Dockerfile](./assets/desktop-findings.png)

5. **跨版本镜像对比（Image Diff）** —— 并排对比两个版本、本地构建镜像或同一镜像的不同架构：基于 `diff_ids` 对齐共享层、目录体积变化、新增/删除/变更文件、配置与运行时一致性结论，以及新增/已解决的优化建议：

![跨版本镜像对比](./assets/desktop-diff.png)

6. **本地容器选择器与私有仓库认证** —— 按 `Mod + Shift + O` 浏览本地 **Docker**、**Podman** 与 macOS **Apple Container（`container://`）** 镜像（已安装 CLI 优先排序），支持列排序（`仓库与标签`、`镜像 ID`、`创建时间`、`大小`）、长名称悬停提示与单镜像删除；按 `Mod + ,` 在 **私有仓库认证** 弹窗中按域名配置账号密码、Bearer Token、自定义请求头、HTTP 及自定义 CA 证书（`0600` 权限保存至 `~/.diving/registries.yml`）：

![本地容器镜像选择器](./assets/desktop-local.png)

## 安装与快速开始

### 1. Diving Desktop 桌面客户端

前往 [GitHub Releases](https://github.com/vicanso/diving-rs/releases)（或 [Nightly 每日构建](https://github.com/vicanso/diving-rs/releases/tag/nightly)）下载对应平台安装包：

- **macOS（Universal）**：`Diving-macos-universal.dmg` / `Diving-macos-universal.tar.gz`
- **Windows（`x86_64` / `aarch64`）**：`Diving-windows-<arch>.zip` / `Diving-windows-<arch>-setup.exe`
- **Linux（`x86_64` / `aarch64`）**：`Diving-linux-<arch>.tar.gz`

或从源码本地运行与打包（需安装 [NSH](https://nsh.dev) `0.7.2`）：

```bash
make dev-app         # 在 macOS 上原生启动 Diving Desktop
make package-macos   # 打包 Diving.app 至 app/.nsh/out/
```

桌面端架构与完整快捷键列表见 [app/README.md](./app/README.md)。

### 2. CLI 与终端 TUI

```bash
# 安装预编译二进制或通过 Cargo 编译安装
curl -fsSL https://raw.githubusercontent.com/vicanso/diving-rs/main/install.sh | sh
cargo install diving

# 分析远程仓库、指定架构（兼容 x86_64/aarch64）/digest、本地运行时或 tar / OCI 目录
diving redis:alpine
diving redis:alpine?arch=arm/v7
diving redis@sha256:<digest>
diving docker://redis:alpine
diving podman://localhost/myapp:dev
diving container://redis:alpine            # macOS Apple Container CLI
diving file:///tmp/redis.tar?arch=arm64    # docker save tar / OCI archive / OCI layout

# 导出报告与镜像对比（基于 diff_ids 对齐内容，共享层只下载一次）
diving redis:alpine -o result.json         # 或 result.md / `-o -`（`--no-skip-base`、`--no-verify-dup`）
diving myimage:latest --summary summary.md
diving diff myapp:1.4 myapp:1.5            # 或 `diving diff --archs amd64,arm64 myapp:latest`
```

TUI 内快捷键（镜像层默认 `#N→1`）：`r` 反转层序，`1` 仅看当前层修改/删除文件，`2` 仅看 `≥ 1 MB` 文件，`/` 搜索，`Esc` / `0` 重置，`q` 退出。

<details>
<summary>AI 优化报告与多渠道消息推送（OpenAI 兼容接口 · 企微 · 飞书 · 钉钉 · Slack · Webhook）</summary>

传入 `--ai-api-key`（`$OPENAI_API_KEY`）即可跳过 TUI 输出按优先级排序的 DevSecOps 修复报告（自动附带镜像内入口脚本，并结合 `~/.diving/ai_history/` 历史快照对比版本劣化）。配置以下任意通知渠道（优先级：CLI 参数 → 环境变量 → `config.yml`），分析完成直接推送报告或摘要：

```bash
diving redis:alpine --ai-api-key sk-xxxx --ai-base-url https://your-gateway/v1 --ai-model gpt-4o --lang zh
diving redis:alpine --feishu-webhook HOOK_ID --feishu-secret SECRET --public-url https://diving.example.com
```

| 参数 | 环境变量 | `config.yml` 字段 | 说明 |
|------|----------|-------------------|------|
| `--ai-api-key` | `OPENAI_API_KEY` | — | 启用 AI 分析（仅支持 CLI/环境变量，不暴露于 HTTP 参数） |
| `--ai-base-url` | `OPENAI_BASE_URL` | — | 默认 `https://api.openai.com/v1`（支持完整 `.../chat/completions`） |
| `--ai-model` | `OPENAI_MODEL` | — | 默认 `gpt-4o` |
| `--ai-system-prompt` | `OPENAI_SYSTEM_PROMPT` | — | 替换内置 DevSecOps 系统提示词 |
| `--no-ai-history` | — | — | 本次跳过历史基线对比（仍刷新快照） |
| `--lang` | `DIVING_LANG` | — | `en` 或 `zh` |
| `--wecom-webhook` | `WECOM_WEBHOOK` | `wecom_webhook` | 企业微信群机器人 key 或完整 URL（约 4096 字节上限） |
| `--feishu-webhook` / `--feishu-secret` | `FEISHU_WEBHOOK` / `FEISHU_SECRET` | `feishu_webhook` / `feishu_secret` | 飞书 hook ID 或 URL 及可选签名 secret |
| `--dingtalk-webhook` / `--dingtalk-secret` | `DINGTALK_WEBHOOK` / `DINGTALK_SECRET` | `dingtalk_webhook` / `dingtalk_secret` | 钉钉 `access_token` 或 URL 及可选 `SEC...` 加签密钥 |
| `--slack-webhook` | `SLACK_WEBHOOK` | `slack_webhook` | Slack Incoming Webhook URL |
| `--notify-webhook` / `--notify-webhook-secret` | `NOTIFY_WEBHOOK` / `NOTIFY_WEBHOOK_SECRET` | `notify_webhook` / `notify_webhook_secret` | 通用 JSON 推送（`event: "analysis.completed"`），可选 HMAC `X-Diving-Signature` |
| `--public-url` | `DIVING_PUBLIC_URL` | `public_url` | Web UI 公网根地址，用于在消息中附带详情直达链接 |

</details>

### 3. Web 与 MCP 服务端

通过 Docker 部署带 NSH Web 前端的 HTTP 服务、REST API、Streamable HTTP MCP 端点（`/mcp`）与仓库 Webhook 接收器（或直接运行 `diving-web --listen 0.0.0.0:8080`）：

```bash
mkdir -p $PWD/diving && chown -R 1000:1000 $PWD/diving
docker run -d --restart=always -p 7001:7001 -v $PWD/diving:/home/rust/.diving --name diving vicanso/diving

# 直接接入 Claude Code 等 MCP 客户端
claude mcp add --transport http diving http://127.0.0.1:7001/mcp
```

浏览器打开 `http://127.0.0.1:7001/` 即可使用（点击右上角 **MCP** 按钮可复制带当前地址的客户端配置）。

<details>
<summary>HTTP API 接口、MCP 工具列表、访问鉴权与入站仓库 Webhook 说明</summary>

- **REST API**（通过 `--api-token` / `$DIVING_API_TOKEN` 要求携带 `Authorization: Bearer` 或 `X-API-Key`）：
  - `GET /api/analyze?image=...&format=json|markdown|summary&skipBase=true&includeTree=true&noVerifyDup=false&lang=zh`
  - `GET /api/manifest?image=...` —— 仅读取 manifest 与 config，秒级返回层指令与平台列表
  - `GET /api/diff?base=...&target=...&format=json|markdown&baseLayerMode=auto|force|off|skip:N`
  - `GET /api/file?digest=<layer_digest>&file=<path>` 与 `GET /api/file-preview?digest=<layer_digest>&file=<path>`
  - `GET /ping` —— 返回 `pong`（容器以 UID `1000:1000` 运行于 `debian:trixie-slim`，时区为 UTC，镜像内不含 `curl`/`wget`）
- **MCP（`/mcp`）** —— 提供 `analyze_image`、`get_findings`、`list_files`、`read_file`（`≤ 256 KiB`，仅限 registry 镜像）、`diff_images`、`latest_images`（层号从 1 开始；支持每 10 秒发送进度通知）。默认仅放行本机回环 `Host`；远程访问请配置 `--mcp-token` / `$DIVING_MCP_TOKEN` 或 `mcp_allowed_hosts: [diving.example.com]`（`"*"` 关闭校验；`--no-mcp` 禁用端点）。
- **入站 Webhook（`POST /api/webhook`）** —— 立即返回 `202 Accepted` 并在后台清理缓存、拉取分析后推送通知：
  - 自动识别通用 JSON（`{"image":"org/app:v1"}` 或 `{"images":[...],"archs":["amd64","arm64"],"lang":"zh"}`）、Harbor（`PUSH_ARTIFACT`/`pushImage`）、Docker Hub / 阿里云 ACR / 腾讯云 TCR（`push_data` + `repository`）与 Registry v2（`events[]`）。
  - 支持查询参数 `?token=`、`?registry=`、`?arch=`、`?lang=`。
  - 可用 `--webhook-token` / `$DIVING_WEBHOOK_TOKEN` 校验（支持 `Authorization`、`X-Webhook-Token`、`X-Gitlab-Token`、`X-Hub-Signature-256`、`?token=`）；未配置 token 时默认仅放行回环/内网地址，除非设置 `webhook_allow_public: true`（`--no-webhook` 关闭）。

</details>

## CI 卡口

设置 `CI=true` 即可启用卡口检查（`0` 通过、`1` 未达标、`2` 配置/拉取/执行错误），配合 `--summary <文件>` 生成适合 PR 评论或 Job Summary 的简短报告：

```yaml
# GitHub Action（自动安装 CLI、执行分析或对比并写入 Job Summary）
- uses: vicanso/diving-rs@main
  with:
    image: ghcr.io/org/app:${{ github.sha }}
    config: .diving.yml
    summary-file: diving-summary.md
- if: always() && github.event_name == 'pull_request'
  run: gh pr comment ${{ github.event.number }} --body-file diving-summary.md
  env:
    GH_TOKEN: ${{ github.token }}
```

| 配置项 | 默认值 | 含义 |
|--------|--------|------|
| `lowest_efficiency` | `0.95` | 最低可接受效率评分（`0–1`） |
| `highest_wasted_bytes` | `20971520`（20 MB） | 最大允许浪费字节数 |
| `highest_user_wasted_percent` | `0.1` | 最大允许浪费比例（`0–1`） |
| `highest_image_size` | —（关闭） | 解压后镜像总大小上限（如 `500MB`） |
| `highest_size_increase` | —（关闭） | 仅 `diving diff`：目标相对基准的最大增长（如 `50MB`） |
| `fail_on_severity` | —（关闭） | 存在该严重度及以上建议时失败：`high`、`medium`、`low`、`info` |
| `ignore_recommendations` | `[]` | 不计入 `fail_on_severity` 判定的建议 ID |

<details>
<summary>GitHub Action 全部输入、GitLab CI 示例与全部建议 ID 列表</summary>

**GitHub Action 输入参数：** `image`（必填）、`base`（设置后改为执行 `diving diff`）、`config`、`output`（`.json`/`.md`）、`summary-file`（显式指定路径以便步骤失败时仍可读取）、`job-summary`（默认 `true`）、`version`（默认 `latest`，如 `v0.12.3`）、`args`（如 `--lang zh`）。

**GitLab CI：**

```yaml
image-check:
  image: debian:bookworm-slim
  variables: { REGISTRY_USERNAME: $CI_REGISTRY_USER, REGISTRY_PASSWORD: $CI_REGISTRY_PASSWORD }
  before_script:
    - apt-get update && apt-get install -y --no-install-recommends curl ca-certificates
    - curl -fsSL https://raw.githubusercontent.com/vicanso/diving-rs/main/install.sh | sh
  script: [ 'diving "$CI_REGISTRY_IMAGE:$CI_COMMIT_SHORT_SHA" --summary diving-summary.md' ]
  artifacts: { when: always, paths: [diving-summary.md] }
```

**建议 ID（用于 `ignore_recommendations`）：**
- **高危：** `secfiles`（敏感文件）、`secmeta`（ENV/标签/Dockerfile 密钥字段）、`worldread`（全局可读密钥）、`runtimecompat`（入口与 libc 不兼容；musl 运行在 glibc 上为中）
- **中危：** `pkgcache`（包管理器缓存）、`devart`（开发产物）、`runasroot`（root 运行）、`setuid`（setuid/setgid）、`worldwrite`（全局可写）、`wasted`（浪费 >10% 为高，否则中）
- **低危 / 分级：** `crossdup`（低；≥5 MB 中；≥50 MB 高）、`unstripped`（低；≥10 MB 中）、`oversized` / `dflint`（低或中）、`layercount`、`junk`、`slimbase`、`buildonly`、`doclocale`、`logtemp`、`toolchain`、`nohealthcheck`、`cacheorder`
- **提示：** `bigfiles`、`netreclaim`

</details>

## 配置与缓存

默认读取 `~/.diving/config.yml`（可通过 `-c`/`--config` 或 `$DIVING_CONFIG` 指定且文件必须存在，一律按 YAML 解析）。桌面端 **私有仓库认证** 写入 `~/.diving/registries.yml`（权限 `0600`）并与 `config.yml` 中的 `registries` 合并（精确域名优先于最长 `*.domain` 通配符，支持 `${ENV_VAR}`）。自定义敏感规则存放于 `~/.diving/sensitive-files`。磁盘缓存位于 `~/.diving/layers/` 与 `~/.diving/analysis/`，按内容摘要（`Docker-Content-Digest` + 架构）索引，支持断点续传；当远程仓库不可达或返回 5xx/429 时非 CI 模式自动回退历史快照并标注 `staleAsOf`（401/403/404 与 `CI=true` 除外）。

<details>
<summary>完整 config.yml 配置项、registries.yml 与 sensitive-files 规则语法</summary>

```yaml
layer_path: ~/.diving/layers
analysis_path: ~/.diving/analysis
layer_ttl: 90d
cleanup_interval_hours: 1
layer_concurrency: 8          # 默认 min(层数, 2 * CPU 核数)；worker_threads 默认 CPU 核数（threads 兼容旧配置）
max_layer_cache_size: 10GB    # layer 缓存容量上限（按 LRU 淘汰，不设则仅按 TTL 清理）
max_download_file_size: 100MB # /api/file 单文件下载上限
analysis_memory_ttl: 1m       # Web/桌面端内存缓存时长（0s 关闭）
max_concurrent_analyses: 8    # Web 模式最大并发分析镜像数
registry_allowlist:           # 非空时限制 Web/MCP 仓库域名及 local-file/local-docker/local-podman/local-container
  - index.docker.io
  - ghcr.io
mcp_allowed_hosts: [diving.example.com] # /mcp 额外允许的 Host（"*" 关闭；设置 --mcp-token 时忽略）
webhook_token: topsecret      # 或 --webhook-token / $DIVING_WEBHOOK_TOKEN
webhook_allow_public: false
registries:
  - host: "*.corp.internal"
    username: "${REGISTRY_USER}"
    password: "${REGISTRY_PASSWORD}"
    headers: { X-Gateway-Token: "${GATEWAY_TOKEN}" }
    insecure_http: false
    insecure_skip_tls_verify: false
    ca_cert: ~/.diving/certs/corp-root-ca.pem
```

**`~/.diving/sensitive-files`：** 每行一条规则（`<glob>`、`<glob> | <自定义原因>` 或 `!<glob>` 同时屏蔽路径与 `≤ 1 MiB` 内容密钥检测；大小写不敏感，`*` 可跨目录分隔符，且同步匹配纯文件名）：

```text
**/*.vault-token | Vault token
!**/.env.example
!**/testdata/**
```

</details>

## 作为 Rust 库使用

纯异步分析引擎无 CLI、TUI、Axum 或隐式 `~/.diving` 读写副作用（默认启用临时缓存与请求去重，禁用本地源与 `~/.docker/config.json`）：

```rust
use diving_core::{to_markdown, AnalyzeOptions, Analyzer, CacheConfig, Lang};

#[tokio::main]
async fn main() -> diving_core::Result<()> {
    let analyzer = Analyzer::builder().cache(CacheConfig::ephemeral()).build()?;
    let result = analyzer.analyze("redis:alpine", AnalyzeOptions::default().lang(Lang::Zh)).await?;
    println!("{}", to_markdown(&result, true, Lang::Zh));
    Ok(())
}
```

完整文档见 [crates/diving-core/README.md](./crates/diving-core/README.md)（`diving-core = "0.12.3"`）。

## 许可证

基于 [Apache License 2.0](./LICENSE) 开源。
