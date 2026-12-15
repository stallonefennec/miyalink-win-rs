# MiyaLink (Windows · Rust + Tauri v2)

Precision Windows desktop network proxy utility built with **Rust**, **Tauri v2**, **Tokio**, and a 100% offline Claude Editorial Style desktop UI.

## Features

- **Mixed Local Proxy (`127.0.0.1:7749`)**: Native async Rust listener supporting both **SOCKS5** and **HTTP/HTTPS CONNECT** on a single port, with optional LAN sharing.
- **Smart Split-Routing (智能分流) & Global Proxy (全局代理)**: Built-in China domain & private CIDR bypass so domestic traffic stays direct while overseas traffic routes through your active node.
- **Multi-Protocol Upstream Support**:
  - **MiyaWire**: Native Rust WebSocket/TLS client (`CtrSha256Cipher`, HMAC-SHA256 handshake, TLS SNI & `cert_sha256` pinning).
  - **Hysteria2** (`hy2://` / `hysteria2://`): Managed `hysteria.exe` child process attached to a Windows Job Object (zero zombie processes, hidden console window, one-click core download if not bundled).
  - **SOCKS5** (`socks5://`) & **HTTP** (`http://`) upstreams natively in Rust.
  - **MiyaLink URI** (`miyalink://`) & batch / Base64 subscription import.
- **Windows System Proxy Management**: Snapshots and restores original registry settings (`ProxyEnable`, `ProxyServer`, `ProxyOverride`) with immediate `WinInet` broadcast on connect, disconnect, and app exit.
- **Live Telemetry & Speedtest**: Real-time upload/download throughput sparklines, cumulative traffic counters, tunnel Ping/Jitter/Download/Upload test, and Baidu (direct) vs. Google (proxy) split-routing verification.
- **100% Offline Claude Editorial UI**: Zero external CDNs, zero Google Fonts requests, zero Node.js runtime dependencies, plus one-click GitHub Release self-update.

## Quick Start (Windows)

1. Download **`MiyaLink-v0.6.0-win-x64-portable.exe`** from [Releases](https://github.com/stallonefennec/miyalink-win-rs/releases).
2. Double-click `MiyaLink-v0.6.0-win-x64-portable.exe` to run directly (no installation required).
3. Open **节点与云主机** → **+ 导入节点** (paste `miyalink://...`, `hy2://...`, `socks5://...`, or `http://...`) or **手动添加**.
4. Return to **连接总览** and click the circular power ring.

## Local Development

```powershell
python scripts/gen_icons.py
cargo test --manifest-path src-tauri/Cargo.toml
npx --yes @tauri-apps/cli@2 dev
```
