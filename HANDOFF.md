# HANDOFF.md

- **方向**: 本地 Antigravity 实机验收完成
- **分支 / Commit**: `feat/rust-tauri-v2` @ `ac9fdc2`
- **构建与发布**: GitHub Actions Run `49528469643` 成功；已发布 Release `v0.5.0`（`MiyaLink-v0.5.0-win-x64-portable.exe` + `MiyaLink_0.5.0_x64-setup.exe`）
- **实机验证**: Windows 11 原生拉起便携 exe，`MainWindowTitle=MiyaLink`，`WEBVIEW2_CHILDREN=1`，内存 `35.2 MB`，原有系统代理零污染。
