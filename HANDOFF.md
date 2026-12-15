# HANDOFF.md

- **交接方向**: 本地 Antigravity → 网页端 Gemini（通过 AgentBridge MCP `miyalink-win-rs`）
- **分支 / 基线 Commit**: `feat/rust-tauri-v2` @ `53177ff`（已发布 `v0.5.2`）
- **当前问题**: 用户本地已有 2 个 `MiyaWire` 节点（直连 `8443` 与 Cloudflare WS `443`），当前 `src-tauri/src/lib.rs` 中 `NodeProtocol::MiyaWire` 仍是占位报错（`MiyaWire 私有协议适配器尚未绑定核心实现`）。
- **参考源码位置（已加入 `.gitignore`，仅本地可读、严禁提交）**:
  - `.miyawire_go_ref/cipher.go`（加解密原语）
  - `.miyawire_go_ref/client.go`（TLS/WebSocket 拨号与握手）
  - `.miyawire_go_ref/mux.go`（多路复用帧格式与流管理）
  - `.miyawire_go_ref/profile.go`（节点字段：`wsPath`、`certSha256`、`tlsSni`、`psk` 等）
  - `.miyawire_go_ref/interop_test.go`（协议互操作测试向量）
- **Rust 侧待改目标文件**:
  - `src-tauri/Cargo.toml`（添加 MiyaWire 所需依赖，版本号升为 `0.5.3`）
  - `src-tauri/tauri.conf.json`、`ui/index.html`、`ui/app.js`（版本号升为 `0.5.3`）
  - `src-tauri/src/models.rs`（按需为 `ProxyNode` / `NodeInput` 增加 `#[serde(default)] pub ws_path: String` 与 `pub cert_sha256: String`，保持向后兼容）
  - `src-tauri/src/miyawire.rs`（新建：1:1 实现 MiyaWire 加密、握手、WS/TLS 传输与 Mux 流代理，附单元测试）
  - `src-tauri/src/proxy.rs`（增加 `UpstreamTarget::MiyaWire` 分支，转发 TCP 流到 MiyaWire Mux）
  - `src-tauri/src/lib.rs`（接入 `NodeProtocol::MiyaWire`，移除原来的未实现报错）
- **注意事项**:
  1. 阅读代码一律使用 `repo_read_batch`（每批 1~5 个文件，32KB 内），避免零散调用耗尽配额。
  2. 不要在网页端跑耗时 > 20s 的 `cargo` 命令（会撞 30s 超时）；写完代码后直接通过 `bridge_handoff` 交回本地，由本地推 `windows-latest` CI 编译跑单测并发布 `v0.5.3`。
