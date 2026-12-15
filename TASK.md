# TASK.md

- [x] `T1` Rust + Tauri v2 核心代理、分流、Hysteria2 托管、Windows 系统代理、测速与节点导入后端（`d8c49bb`）
- [x] `T2` 生成应用图标并注册项目 `miyalink-win-rs`
- [x] `T3` 实现纯离线 5 页 UI + 首页测速快捷入口 + 首页红色 `Restart to Update` 自更新 + 环形连接动画（`v0.5.0` → `v0.5.2` 已发版）
- [x] `T4` 1:1 移植 **MiyaWire 私有协议客户端** 到 Rust（`src-tauri/src/miyawire.rs`），并在 `src-tauri/src/proxy.rs` 与 `src-tauri/src/lib.rs` 中打通 `NodeProtocol::MiyaWire`（`v0.5.3` @ `bad9c9d` 已发版）
- [x] `T5` 基于 Stitch Claude Editorial Style 设计稿重写纯离线 4 页前端 UI（`ui/index.html`, `ui/styles.css`, `ui/app.js`），移除无用计费页，保留完整 Rust 后端协议与自更新能力，合并 `main` 并触发 `v0.6.0` Windows Release 构建
