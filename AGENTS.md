# AGENTS.md — MiyaLink Windows (`miyalink-win-rs`)

- **build_mode**: `ci-cloud`（公开仓库，GitHub Actions `windows-latest` 负责编译打包 `.exe` 与 NSIS 安装包；本地 Windows 11 负责下载产物实机验收）。
- **技术栈**: Rust + Tauri v2 (`src-tauri/`) + 纯离线原生前端 (`ui/`，零外部 CDN / 零构建工具)。
- **核心边界**:
  - 本地混合代理 `127.0.0.1:7749`（HTTP + SOCKS5），支持智能分流 / 全局代理。
  - 支持导入与管理 `hy2://`、`hysteria2://`、`socks5://`、`http://`、`miyalink://`、Base64 订阅与 JSON。
  - 断开与退出时必须自动还原 Windows 系统代理并终止托管的 `hysteria.exe` 子进程。
