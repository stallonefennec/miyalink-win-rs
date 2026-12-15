# TASK.md

- [x] `T1` Rust + Tauri v2 核心代理、分流、Hysteria2 托管、Windows 系统代理、测速与节点导入后端（`d8c49bb`）
- [x] `T2` 生成应用图标并注册 AgentBridge 项目 `miyalink-win-rs`
- [x] `T3` 实现纯离线 5 页 Stitch UI + 首页测速快捷入口 + 首页红色 `Restart to Update` 自更新 + 还原老版 `.ringwrap` 连接动画（`v0.5.0` → `v0.5.2` 已发版）
- [ ] `T4` **[READY | 负责环境：云端 / 网页端 Gemini]** 参照本地 `.miyawire_go_ref/` 1:1 移植 **MiyaWire 私有协议客户端** 到 Rust（`src-tauri/src/miyawire.rs`），并在 `src-tauri/src/proxy.rs` 与 `src-tauri/src/lib.rs` 中打通 `NodeProtocol::MiyaWire`（支持直连节点与 Cloudflare WS 中转节点、PSK 认证、TLS SNI / certSha256 校验、多路复用 Mux），补充 Rust 单元测试并升级版本至 `v0.5.3`。
  - **禁止修改范围**：不得改动用户本机 `nodes.json`，不得将 `.miyawire_go_ref/` 提交到 Git，不得执行 `git push`。
  - **防断链拆批**：
    - `Batch 1`：用 `repo_read_batch` 读取 `.miyawire_go_ref/cipher.go`、`profile.go`、`client.go`、`mux.go` 与 `src-tauri/Cargo.toml`、`src-tauri/src/models.rs`、`src-tauri/src/proxy.rs`，设计并在 `src-tauri/Cargo.toml` 补齐所需 crate（如 `tokio-tungstenite` / `rustls` / `chacha20poly1305` / `sha2` / `hkdf` 等，严格按 `cipher.go` 与 `mux.go` 算法对齐）。
    - `Batch 2`：编写 `src-tauri/src/miyawire.rs`（含单测），接入 `src-tauri/src/proxy.rs` 与 `src-tauri/src/lib.rs`（替换 `lib.rs:514-523` 的未绑定报错），将版本号升至 `0.5.3` 并通过 `bridge_handoff` 写回 `HANDOFF.md`。
- [ ] `T5` **[BLOCKED | 负责环境：本地 Antigravity]** 接收 Web Gemini 的 `T4` 成果，推送触发 GitHub Actions `windows-latest` 编译测试，发布 `v0.5.3` Release，由用户点首页红色 `Restart to Update` 按钮更新并实测 MiyaWire 直连 + CF 节点。
