mod hysteria;
mod miyawire;
mod models;
mod parser;
mod proxy;
mod routing;
mod speedtest;
mod storage;
mod sysproxy;

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Local;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::hysteria::{download_official_hysteria, HysteriaRunner};
use crate::miyawire::MiyaWireConfig;
use crate::models::{
    AppSettings, AppSnapshot, BridgeStatus, ImportResult, LogEntry, NodeInput, NodeProtocol,
    ProxyNode, RoutingMode, RuntimeStatus, SpeedtestResult, SplitTestResult, UpdateCheckResult,
};
use crate::parser::parse_nodes_batch;
use crate::proxy::{MixedProxyServer, UpstreamTarget};
use crate::speedtest::{probe_node_tcp, probe_via_local_proxy, run_split_test, run_tunnel_speedtest};
use crate::storage::{load_nodes, load_settings, save_nodes, save_settings};
use crate::sysproxy::SysProxyManager;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_LOGS: usize = 300;

struct ActiveSession {
    node_id: String,
    node_name: String,
    node_host: String,
    node_protocol: String,
    listen_port: u16,
    started_at: Instant,
    proxy_server: MixedProxyServer,
    hysteria: Option<HysteriaRunner>,
    prev_tx: u64,
    prev_rx: u64,
    tx_bps: u64,
    rx_bps: u64,
    last_latency_ms: Option<u64>,
}

struct CoreState {
    settings: AppSettings,
    nodes: Vec<ProxyNode>,
    logs: VecDeque<LogEntry>,
    session: Option<ActiveSession>,
    connecting: bool,
    sysproxy: SysProxyManager,
}

#[derive(Clone)]
pub struct AppState {
    inner: Arc<Mutex<CoreState>>,
}

impl AppState {
    fn new() -> Self {
        let mut settings = load_settings();
        let nodes = load_nodes();
        if settings.active_node_id.is_none() && !nodes.is_empty() {
            settings.active_node_id = Some(nodes[0].id.clone());
        }
        let mut logs = VecDeque::with_capacity(MAX_LOGS);
        logs.push_back(LogEntry {
            timestamp: now_hms(),
            level: "INFO".into(),
            message: format!("MiyaLink v{} (Rust + Tauri v2) 已就绪", APP_VERSION),
        });
        Self {
            inner: Arc::new(Mutex::new(CoreState {
                settings,
                nodes,
                logs,
                session: None,
                connecting: false,
                sysproxy: SysProxyManager::new(),
            })),
        }
    }

    async fn push_log(&self, app: Option<&AppHandle>, level: &str, message: impl Into<String>) {
        let entry = LogEntry {
            timestamp: now_hms(),
            level: level.to_string(),
            message: message.into(),
        };
        {
            let mut guard = self.inner.lock().await;
            if guard.logs.len() >= MAX_LOGS {
                guard.logs.pop_front();
            }
            guard.logs.push_back(entry.clone());
        }
        if let Some(handle) = app {
            let _ = handle.emit("miyalink:log", entry);
        }
    }

    async fn build_status(&self) -> RuntimeStatus {
        let guard = self.inner.lock().await;
        let hy2_path = HysteriaRunner::find_binary(&guard.settings.hysteria_path);
        let bind_host = if guard.settings.allow_lan {
            "0.0.0.0"
        } else {
            "127.0.0.1"
        };

        if let Some(sess) = &guard.session {
            RuntimeStatus {
                connected: true,
                connecting: false,
                active_node_id: Some(sess.node_id.clone()),
                active_node_name: Some(sess.node_name.clone()),
                active_node_host: Some(sess.node_host.clone()),
                active_node_protocol: Some(sess.node_protocol.clone()),
                listen_addr: format!("{}:{}", bind_host, sess.listen_port),
                sysproxy_active: guard.sysproxy.is_active(),
                routing_mode: guard.settings.routing_mode,
                uptime_secs: sess.started_at.elapsed().as_secs(),
                tx_bps: sess.tx_bps,
                rx_bps: sess.rx_bps,
                tx_total: sess.proxy_server.counters.tx_bytes.load(Ordering::Relaxed),
                rx_total: sess.proxy_server.counters.rx_bytes.load(Ordering::Relaxed),
                last_latency_ms: sess.last_latency_ms,
                hysteria_ready: hy2_path.is_some(),
                hysteria_path: hy2_path.map(|p| p.display().to_string()),
                version: APP_VERSION.to_string(),
            }
        } else {
            let selected = guard
                .settings
                .active_node_id
                .as_ref()
                .and_then(|id| guard.nodes.iter().find(|n| &n.id == id));
            RuntimeStatus {
                connected: false,
                connecting: guard.connecting,
                active_node_id: selected.map(|n| n.id.clone()),
                active_node_name: selected.map(|n| n.name.clone()),
                active_node_host: selected.map(|n| n.host.clone()),
                active_node_protocol: selected.map(|n| n.protocol.display_label().to_string()),
                listen_addr: format!("{}:{}", bind_host, guard.settings.listen_port),
                sysproxy_active: guard.sysproxy.is_active(),
                routing_mode: guard.settings.routing_mode,
                uptime_secs: 0,
                tx_bps: 0,
                rx_bps: 0,
                tx_total: 0,
                rx_total: 0,
                last_latency_ms: selected.and_then(|n| n.latency_ms),
                hysteria_ready: hy2_path.is_some(),
                hysteria_path: hy2_path.map(|p| p.display().to_string()),
                version: APP_VERSION.to_string(),
            }
        }
    }

    async fn disconnect_internal(&self, app: Option<&AppHandle>) -> Result<(), String> {
        let old_session = {
            let mut guard = self.inner.lock().await;
            let taken = guard.session.take();
            guard.connecting = false;
            if let Err(e) = guard.sysproxy.restore() {
                if let Some(a) = app {
                    let _ = a.emit(
                        "miyalink:log",
                        LogEntry {
                            timestamp: now_hms(),
                            level: "WARN".into(),
                            message: format!("还原系统代理警告: {}", e),
                        },
                    );
                }
            }
            taken
        };
        if let Some(mut sess) = old_session {
            sess.proxy_server.stop();
            if let Some(mut hy2) = sess.hysteria.take() {
                hy2.stop().await;
            }
            self.push_log(
                app,
                "INFO",
                format!("已断开节点 {} 并还原 Windows 系统代理", sess.node_name),
            )
            .await;
        }
        if let Some(handle) = app {
            let status = self.build_status().await;
            let _ = handle.emit("miyalink:status", status);
        }
        Ok(())
    }
}

fn now_hms() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

#[tauri::command]
async fn get_snapshot(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let status = state.build_status().await;
    let guard = state.inner.lock().await;
    Ok(AppSnapshot {
        status,
        settings: guard.settings.clone(),
        nodes: guard.nodes.clone(),
        logs: guard.logs.iter().cloned().collect(),
    })
}

#[tauri::command]
async fn import_nodes(
    raw_text: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ImportResult, String> {
    let (parsed, errors) = parse_nodes_batch(&raw_text);
    let mut imported = 0usize;
    let mut skipped = 0usize;

    let nodes_after = {
        let mut guard = state.inner.lock().await;
        for node in parsed {
            let dup = guard.nodes.iter().any(|existing| {
                existing.protocol == node.protocol
                    && existing.host == node.host
                    && existing.port == node.port
                    && existing.auth == node.auth
            });
            if dup {
                skipped += 1;
            } else {
                if guard.settings.active_node_id.is_none() {
                    guard.settings.active_node_id = Some(node.id.clone());
                    let _ = save_settings(&guard.settings);
                }
                guard.nodes.push(node);
                imported += 1;
            }
        }
        save_nodes(&guard.nodes)?;
        guard.nodes.clone()
    };

    state
        .push_log(
            Some(&app),
            "INFO",
            format!("导入完成：新增 {} 个节点，跳过重复 {} 个", imported, skipped),
        )
        .await;

    let status = state.build_status().await;
    let _ = app.emit("miyalink:status", status);

    Ok(ImportResult {
        imported,
        skipped,
        errors,
        nodes: nodes_after,
    })
}

#[tauri::command]
async fn upsert_node(
    input: NodeInput,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<ProxyNode>, String> {
    if input.host.trim().is_empty() {
        return Err("主机地址不能为空".into());
    }
    if input.port == 0 {
        return Err("端口必须大于 0".into());
    }
    let name = if input.name.trim().is_empty() {
        format!("{} · {}", input.protocol.display_label(), input.host.trim())
    } else {
        input.name.trim().to_string()
    };

    let nodes_after = {
        let mut guard = state.inner.lock().await;
        if let Some(existing_id) = input.id.as_ref().filter(|s| !s.is_empty()) {
            if let Some(target) = guard.nodes.iter_mut().find(|n| &n.id == existing_id) {
                target.name = name.clone();
                target.protocol = input.protocol;
                target.host = input.host.trim().to_string();
                target.port = input.port;
                target.auth = input.auth;
                target.sni = input.sni.trim().to_string();
                target.insecure = input.insecure;
                target.obfs = input.obfs.trim().to_string();
                target.obfs_password = input.obfs_password;
                target.alpn = input.alpn.trim().to_string();
                target.ws_path = input.ws_path.trim().to_string();
                target.cert_sha256 = input.cert_sha256.trim().to_string();
                if let Some(src) = input.source {
                    target.source = src;
                }
            }
        } else {
            let id = format!("node_{}", &Uuid::new_v4().simple().to_string()[..10]);
            let node = ProxyNode {
                id: id.clone(),
                name: name.clone(),
                protocol: input.protocol,
                host: input.host.trim().to_string(),
                port: input.port,
                auth: input.auth,
                sni: input.sni.trim().to_string(),
                insecure: input.insecure,
                obfs: input.obfs.trim().to_string(),
                obfs_password: input.obfs_password,
                alpn: input.alpn.trim().to_string(),
                ws_path: input.ws_path.trim().to_string(),
                cert_sha256: input.cert_sha256.trim().to_string(),
                source: input.source.unwrap_or_else(|| "自建节点".into()),
                latency_ms: None,
                raw_uri: None,
            };
            if guard.settings.active_node_id.is_none() {
                guard.settings.active_node_id = Some(id);
                let _ = save_settings(&guard.settings);
            }
            guard.nodes.push(node);
        }
        save_nodes(&guard.nodes)?;
        guard.nodes.clone()
    };

    state
        .push_log(Some(&app), "INFO", format!("已保存节点: {}", name))
        .await;
    let status = state.build_status().await;
    let _ = app.emit("miyalink:status", status);
    Ok(nodes_after)
}

#[tauri::command]
async fn delete_node(
    node_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<ProxyNode>, String> {
    let was_connected_to_this = {
        let guard = state.inner.lock().await;
        guard
            .session
            .as_ref()
            .map(|s| s.node_id == node_id)
            .unwrap_or(false)
    };
    if was_connected_to_this {
        state.disconnect_internal(Some(&app)).await?;
    }

    let nodes_after = {
        let mut guard = state.inner.lock().await;
        guard.nodes.retain(|n| n.id != node_id);
        if guard.settings.active_node_id.as_deref() == Some(&node_id) {
            guard.settings.active_node_id = guard.nodes.first().map(|n| n.id.clone());
            let _ = save_settings(&guard.settings);
        }
        save_nodes(&guard.nodes)?;
        guard.nodes.clone()
    };

    state
        .push_log(Some(&app), "INFO", format!("已删除节点 {}", node_id))
        .await;
    let status = state.build_status().await;
    let _ = app.emit("miyalink:status", status);
    Ok(nodes_after)
}

#[tauri::command]
async fn select_node(
    node_id: String,
    reconnect_if_connected: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RuntimeStatus, String> {
    let was_connected = {
        let mut guard = state.inner.lock().await;
        if !guard.nodes.iter().any(|n| n.id == node_id) {
            return Err("目标节点不存在".into());
        }
        guard.settings.active_node_id = Some(node_id.clone());
        save_settings(&guard.settings)?;
        guard.session.is_some()
    };

    if was_connected && reconnect_if_connected {
        return connect_node(Some(node_id), app, state).await;
    }

    let status = state.build_status().await;
    let _ = app.emit("miyalink:status", status.clone());
    Ok(status)
}

#[tauri::command]
async fn connect_node(
    node_id: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RuntimeStatus, String> {
    // Disconnect any previous session cleanly
    state.disconnect_internal(Some(&app)).await?;

    let (node, settings) = {
        let mut guard = state.inner.lock().await;
        let target_id = node_id
            .or_else(|| guard.settings.active_node_id.clone())
            .or_else(|| guard.nodes.first().map(|n| n.id.clone()))
            .ok_or_else(|| "当前没有可用节点，请先在「节点与云主机」中导入或手动添加节点".to_string())?;

        let node = guard
            .nodes
            .iter()
            .find(|n| n.id == target_id)
            .cloned()
            .ok_or_else(|| "找不到指定的节点".to_string())?;

        guard.settings.active_node_id = Some(node.id.clone());
        let _ = save_settings(&guard.settings);
        guard.connecting = true;
        (node, guard.settings.clone())
    };

    let _ = app.emit("miyalink:status", state.build_status().await);
    state
        .push_log(
            Some(&app),
            "INFO",
            format!(
                "正在连接 {} ({}:{} · {})...",
                node.name,
                node.host,
                node.port,
                node.protocol.display_label()
            ),
        )
        .await;

    let mut hy2_runner = None;
    let upstream = match node.protocol {
        NodeProtocol::Hysteria2 => {
            let state_for_log = state.inner().clone();
            let app_for_log = app.clone();
            let runner = HysteriaRunner::start(&node, &settings.hysteria_path, move |lvl, msg| {
                let st = state_for_log.clone();
                let handle = app_for_log.clone();
                let level = lvl.to_string();
                tauri::async_runtime::spawn(async move {
                    st.push_log(Some(&handle), &level, msg).await;
                });
            })
            .await
            .map_err(|e| {
                let st = state.inner().clone();
                let handle = app.clone();
                let err_msg = e.clone();
                tauri::async_runtime::spawn(async move {
                    {
                        let mut g = st.inner.lock().await;
                        g.connecting = false;
                    }
                    st.push_log(Some(&handle), "WARN", err_msg).await;
                    let _ = handle.emit("miyalink:status", st.build_status().await);
                });
                e
            })?;
            let local_port = runner.socks_port;
            hy2_runner = Some(runner);
            UpstreamTarget::Socks5 {
                host: "127.0.0.1".into(),
                port: local_port,
                auth: None,
            }
        }
        NodeProtocol::Socks5 => {
            let auth = if node.auth.is_empty() {
                None
            } else if let Some((u, p)) = node.auth.split_once(':') {
                Some((u.to_string(), p.to_string()))
            } else {
                Some((node.auth.clone(), String::new()))
            };
            UpstreamTarget::Socks5 {
                host: node.host.clone(),
                port: node.port,
                auth,
            }
        }
        NodeProtocol::Http => UpstreamTarget::Http {
            host: node.host.clone(),
            port: node.port,
            auth: if node.auth.is_empty() {
                None
            } else {
                Some(node.auth.clone())
            },
        },
        NodeProtocol::MiyaWire => {
            let cfg = MiyaWireConfig {
                dial_host: node.host.clone(),
                port: node.port,
                tls_sni: node.sni.clone(),
                ws_path: node.ws_path.clone(),
                psk: node.auth.clone(),
                cert_sha256: node.cert_sha256.clone(),
            }
            .normalized()
            .map_err(|e| {
                let st = state.inner().clone();
                let handle = app.clone();
                let err_msg = e.clone();
                tauri::async_runtime::spawn(async move {
                    {
                        let mut g = st.inner.lock().await;
                        g.connecting = false;
                    }
                    st.push_log(Some(&handle), "WARN", err_msg).await;
                    let _ = handle.emit("miyalink:status", st.build_status().await);
                });
                e
            })?;
            UpstreamTarget::MiyaWire(cfg)
        }
    };

    let bind_host = if settings.allow_lan {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    };
    let bind_addr = format!("{}:{}", bind_host, settings.listen_port);

    let proxy_server = match MixedProxyServer::start(bind_addr.clone(), upstream, settings.routing_mode).await {
        Ok(srv) => srv,
        Err(e) => {
            if let Some(mut r) = hy2_runner {
                r.stop().await;
            }
            {
                let mut g = state.inner.lock().await;
                g.connecting = false;
            }
            state.push_log(Some(&app), "WARN", e.clone()).await;
            let _ = app.emit("miyalink:status", state.build_status().await);
            return Err(e);
        }
    };

    {
        let mut guard = state.inner.lock().await;
        guard.connecting = false;
        if guard.settings.auto_sysproxy {
            if let Err(e) = guard.sysproxy.enable("127.0.0.1", settings.listen_port) {
                drop(guard);
                state
                    .push_log(Some(&app), "WARN", format!("系统代理写入失败: {}", e))
                    .await;
                let mut g2 = state.inner.lock().await;
                g2.session = Some(ActiveSession {
                    node_id: node.id.clone(),
                    node_name: node.name.clone(),
                    node_host: node.host.clone(),
                    node_protocol: node.protocol.display_label().to_string(),
                    listen_port: settings.listen_port,
                    started_at: Instant::now(),
                    proxy_server,
                    hysteria: hy2_runner,
                    prev_tx: 0,
                    prev_rx: 0,
                    tx_bps: 0,
                    rx_bps: 0,
                    last_latency_ms: node.latency_ms,
                });
            } else {
                guard.session = Some(ActiveSession {
                    node_id: node.id.clone(),
                    node_name: node.name.clone(),
                    node_host: node.host.clone(),
                    node_protocol: node.protocol.display_label().to_string(),
                    listen_port: settings.listen_port,
                    started_at: Instant::now(),
                    proxy_server,
                    hysteria: hy2_runner,
                    prev_tx: 0,
                    prev_rx: 0,
                    tx_bps: 0,
                    rx_bps: 0,
                    last_latency_ms: node.latency_ms,
                });
            }
        } else {
            guard.session = Some(ActiveSession {
                node_id: node.id.clone(),
                node_name: node.name.clone(),
                node_host: node.host.clone(),
                node_protocol: node.protocol.display_label().to_string(),
                listen_port: settings.listen_port,
                started_at: Instant::now(),
                proxy_server,
                hysteria: hy2_runner,
                prev_tx: 0,
                prev_rx: 0,
                tx_bps: 0,
                rx_bps: 0,
                last_latency_ms: node.latency_ms,
            });
        }
    }

    state
        .push_log(
            Some(&app),
            "INFO",
            format!(
                "已连接 {}，本地混合代理监听 {}（模式: {}）",
                node.name,
                bind_addr,
                if settings.routing_mode == RoutingMode::Smart {
                    "智能分流"
                } else {
                    "全局代理"
                }
            ),
        )
        .await;

    // Kick off non-blocking initial latency probe
    let st_probe = state.inner().clone();
    let app_probe = app.clone();
    let port_probe = settings.listen_port;
    let node_id_probe = node.id.clone();
    tauri::async_runtime::spawn(async move {
        if let Ok(ms) = probe_via_local_proxy(port_probe, "https://www.gstatic.com/generate_204").await {
            let mut g = st_probe.inner.lock().await;
            if let Some(sess) = &mut g.session {
                if sess.node_id == node_id_probe {
                    sess.last_latency_ms = Some(ms);
                }
            }
            if let Some(n) = g.nodes.iter_mut().find(|n| n.id == node_id_probe) {
                n.latency_ms = Some(ms);
            }
            drop(g);
            let _ = app_probe.emit("miyalink:status", st_probe.build_status().await);
        }
    });

    let status = state.build_status().await;
    let _ = app.emit("miyalink:status", status.clone());
    Ok(status)
}

#[tauri::command]
async fn disconnect_node(app: AppHandle, state: State<'_, AppState>) -> Result<RuntimeStatus, String> {
    state.disconnect_internal(Some(&app)).await?;
    Ok(state.build_status().await)
}

#[tauri::command]
async fn set_routing_mode(
    mode: RoutingMode,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RuntimeStatus, String> {
    let mode_arc = {
        let mut guard = state.inner.lock().await;
        guard.settings.routing_mode = mode;
        save_settings(&guard.settings)?;
        guard.session.as_ref().map(|s| s.proxy_server.routing_mode.clone())
    };
    if let Some(arc) = mode_arc {
        *arc.write().await = mode;
    }
    state
        .push_log(
            Some(&app),
            "INFO",
            format!(
                "路由模式已切换为: {}",
                if mode == RoutingMode::Smart {
                    "智能分流（国内直连 / 海外代理）"
                } else {
                    "全局代理"
                }
            ),
        )
        .await;
    let status = state.build_status().await;
    let _ = app.emit("miyalink:status", status.clone());
    Ok(status)
}

#[tauri::command]
async fn update_settings(
    settings: AppSettings,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppSettings, String> {
    if settings.listen_port < 1024 {
        return Err("本地代理端口建议设置在 1024 - 65535 之间".into());
    }
    let saved = {
        let mut guard = state.inner.lock().await;
        let old_sysproxy = guard.settings.auto_sysproxy;
        guard.settings.listen_port = settings.listen_port;
        guard.settings.auto_sysproxy = settings.auto_sysproxy;
        guard.settings.allow_lan = settings.allow_lan;
        guard.settings.hysteria_path = settings.hysteria_path.trim().to_string();
        if !settings.bridge_endpoint.trim().is_empty() {
            guard.settings.bridge_endpoint = settings.bridge_endpoint.trim().to_string();
        }
        save_settings(&guard.settings)?;

        // Live toggle system proxy if currently connected
        if guard.session.is_some() && old_sysproxy != guard.settings.auto_sysproxy {
            let port = guard.session.as_ref().map(|s| s.listen_port).unwrap_or(guard.settings.listen_port);
            if guard.settings.auto_sysproxy {
                let _ = guard.sysproxy.enable("127.0.0.1", port);
            } else {
                let _ = guard.sysproxy.restore();
            }
        }
        guard.settings.clone()
    };

    state
        .push_log(
            Some(&app),
            "INFO",
            format!(
                "设置已保存（端口 {}, 自动系统代理: {}, 局域网共享: {}）",
                saved.listen_port, saved.auto_sysproxy, saved.allow_lan
            ),
        )
        .await;
    let _ = app.emit("miyalink:status", state.build_status().await);
    Ok(saved)
}

#[tauri::command]
async fn probe_all_nodes(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<ProxyNode>, String> {
    let (nodes, active_info) = {
        let guard = state.inner.lock().await;
        let active = guard
            .session
            .as_ref()
            .map(|s| (s.node_id.clone(), s.listen_port, s.last_latency_ms));
        (guard.nodes.clone(), active)
    };

    let mut handles = Vec::new();
    for node in nodes {
        let active_clone = active_info.clone();
        handles.push(tokio::spawn(async move {
            let ms = match active_clone {
                Some((ref active_id, port, last_ms)) if active_id == &node.id => {
                    match probe_via_local_proxy(port, "https://www.gstatic.com/generate_204").await {
                        Ok(proxy_ms) => Some(proxy_ms),
                        Err(_) => probe_node_tcp(&node).await.or(last_ms),
                    }
                }
                _ => probe_node_tcp(&node).await,
            };
            (node.id, ms)
        }));
    }

    let mut results = Vec::new();
    for h in handles {
        if let Ok(pair) = h.await {
            results.push(pair);
        }
    }

    let (updated, ok_count) = {
        let mut guard = state.inner.lock().await;
        for (id, ms) in results {
            if let Some(n) = guard.nodes.iter_mut().find(|n| n.id == id) {
                n.latency_ms = ms;
            }
            if let Some(sess) = &mut guard.session {
                if sess.node_id == id && ms.is_some() {
                    sess.last_latency_ms = ms;
                }
            }
        }
        let _ = save_nodes(&guard.nodes);
        let ok = guard.nodes.iter().filter(|n| n.latency_ms.is_some()).count();
        (guard.nodes.clone(), ok)
    };

    state
        .push_log(
            Some(&app),
            "INFO",
            format!("已完成 {} 个节点延迟探测（{} 个可达）", updated.len(), ok_count),
        )
        .await;
    let _ = app.emit("miyalink:status", state.build_status().await);
    Ok(updated)
}

#[tauri::command]
async fn test_split_routing(state: State<'_, AppState>) -> Result<SplitTestResult, String> {
    let (connected, port, host) = {
        let guard = state.inner.lock().await;
        if let Some(s) = &guard.session {
            (true, s.listen_port, Some(s.node_host.clone()))
        } else {
            (false, guard.settings.listen_port, None)
        }
    };
    Ok(run_split_test(connected, port, host).await)
}

#[tauri::command]
async fn start_speedtest(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SpeedtestResult, String> {
    let (connected, port) = {
        let guard = state.inner.lock().await;
        if let Some(s) = &guard.session {
            (true, s.listen_port)
        } else {
            (false, guard.settings.listen_port)
        }
    };

    state
        .push_log(Some(&app), "INFO", "开始执行隧道测速...")
        .await;

    let app_clone = app.clone();
    let res = run_tunnel_speedtest(connected, port, move |progress| {
        let _ = app_clone.emit("miyalink:speedtest-progress", progress);
    })
    .await?;

    if let Some(ping) = res.ping_ms {
        let mut guard = state.inner.lock().await;
        let active_id = guard.session.as_mut().map(|sess| {
            sess.last_latency_ms = Some(ping);
            sess.node_id.clone()
        });
        if let Some(id) = active_id {
            if let Some(n) = guard.nodes.iter_mut().find(|n| n.id == id) {
                n.latency_ms = Some(ping);
            }
            let _ = save_nodes(&guard.nodes);
        }
    }

    state
        .push_log(
            Some(&app),
            "INFO",
            format!(
                "测速完成: Ping {:?} ms | 下载 {:?} Mbps | 上传 {:?} Mbps",
                res.ping_ms, res.download_mbps, res.upload_mbps
            ),
        )
        .await;
    let _ = app.emit("miyalink:status", state.build_status().await);
    Ok(res)
}

#[tauri::command]
async fn download_hysteria_core(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    state
        .push_log(Some(&app), "INFO", "正在从 GitHub 官方源下载 Hysteria2 核心...")
        .await;
    let path = download_official_hysteria().await?;
    let path_str = path.display().to_string();
    state
        .push_log(Some(&app), "INFO", format!("Hysteria2 核心已就绪: {}", path_str))
        .await;
    let _ = app.emit("miyalink:status", state.build_status().await);
    Ok(path_str)
}

#[tauri::command]
async fn clear_logs(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.inner.lock().await;
    guard.logs.clear();
    Ok(())
}

#[tauri::command]
async fn check_bridge_status(state: State<'_, AppState>) -> Result<BridgeStatus, String> {
    let endpoint = {
        let guard = state.inner.lock().await;
        guard.settings.bridge_endpoint.clone()
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(800))
        .build()
        .map_err(|e| e.to_string())?;
    let health_url = format!("{}/health", endpoint.trim_end_matches('/'));
    match client.get(&health_url).send().await {
        Ok(resp) if resp.status().is_success() => Ok(BridgeStatus {
            connected: true,
            endpoint,
            detail: "已连接到本机伴侣服务".into(),
        }),
        _ => Ok(BridgeStatus {
            connected: false,
            endpoint,
            detail: "未检测到本机伴侣服务，自建/导入节点不受影响".into(),
        }),
    }
}

async fn build_http_client(
    state: &AppState,
    timeout_secs: u64,
    prefer_proxy: bool,
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(format!("MiyaLink/{}", APP_VERSION));
    if prefer_proxy {
        let proxy_port = {
            let guard = state.inner.lock().await;
            guard.session.as_ref().map(|s| s.listen_port)
        };
        if let Some(port) = proxy_port {
            if let Ok(p) = reqwest::Proxy::all(format!("http://127.0.0.1:{}", port)) {
                builder = builder.proxy(p);
            }
        }
    } else {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|e| e.to_string())
}

fn is_newer_version(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.trim_start_matches('v')
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let a = parse(latest);
    let b = parse(current);
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let av = *a.get(i).unwrap_or(&0);
        let bv = *b.get(i).unwrap_or(&0);
        if av != bv {
            return av > bv;
        }
    }
    false
}

#[tauri::command]
async fn check_updates(state: State<'_, AppState>) -> Result<UpdateCheckResult, String> {
    let url = "https://api.github.com/repos/stallonefennec/miyalink-win-rs/releases/latest";
    let mut resp_opt = None;

    for prefer_proxy in [true, false] {
        if let Ok(client) = build_http_client(state.inner(), 8, prefer_proxy).await {
            if let Ok(resp) = client.get(url).send().await {
                if resp.status().is_success() {
                    resp_opt = Some(resp);
                    break;
                }
            }
        }
    }

    match resp_opt {
        Some(resp) => {
            let val: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
            let tag = val
                .get("tag_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim_start_matches('v')
                .to_string();
            let html_url = val
                .get("html_url")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let download_url = val
                .get("assets")
                .and_then(|a| a.as_array())
                .and_then(|arr| {
                    arr.iter().find_map(|item| {
                        let name = item.get("name").and_then(|n| n.as_str())?;
                        if name.to_ascii_lowercase().contains("portable")
                            && name.to_ascii_lowercase().ends_with(".exe")
                        {
                            item.get("browser_download_url")
                                .and_then(|u| u.as_str())
                                .map(|s| s.to_string())
                        } else {
                            None
                        }
                    })
                });
            let has_update = !tag.is_empty() && is_newer_version(&tag, APP_VERSION);
            Ok(UpdateCheckResult {
                current_version: APP_VERSION.to_string(),
                latest_version: if tag.is_empty() { None } else { Some(tag.clone()) },
                has_update,
                release_url: html_url,
                download_url,
                message: if has_update {
                    format!("发现新版本 v{}", tag)
                } else {
                    format!("当前 v{} 已是最新版本", APP_VERSION)
                },
            })
        }
        None => Ok(UpdateCheckResult {
            current_version: APP_VERSION.to_string(),
            latest_version: None,
            has_update: false,
            release_url: Some("https://github.com/stallonefennec/miyalink-win-rs/releases".into()),
            download_url: None,
            message: format!("当前版本 v{}（暂未获取到远端发布信息）", APP_VERSION),
        }),
    }
}

#[tauri::command]
async fn download_and_restart_update(
    download_url: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if download_url.trim().is_empty() {
        return Err("缺少新版下载地址".into());
    }
    state
        .push_log(Some(&app), "INFO", format!("正在下载新版本: {}", download_url))
        .await;

    let mut bytes_opt = None;
    let mut last_err = String::new();
    for prefer_proxy in [true, false] {
        match build_http_client(state.inner(), 180, prefer_proxy).await {
            Ok(client) => match client.get(&download_url).send().await {
                Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                    Ok(b) if b.len() > 2_000_000 => {
                        bytes_opt = Some(b);
                        break;
                    }
                    Ok(b) => last_err = format!("下载文件体积异常 ({} bytes)", b.len()),
                    Err(e) => last_err = e.to_string(),
                },
                Ok(resp) => last_err = format!("HTTP {}", resp.status()),
                Err(e) => last_err = e.to_string(),
            },
            Err(e) => last_err = e,
        }
    }

    let bytes = bytes_opt.ok_or_else(|| format!("下载更新包失败: {}", last_err))?;
    let current_exe = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败: {}", e))?;
    let parent_dir = current_exe
        .parent()
        .ok_or_else(|| "无法确定程序所在目录".to_string())?;
    let staged_exe = parent_dir.join("MiyaLink.update.new.exe");

    std::fs::write(&staged_exe, &bytes).map_err(|e| format!("写入更新文件失败: {}", e))?;
    state
        .push_log(
            Some(&app),
            "INFO",
            format!("更新包下载完成 ({:.1} MB)，正在断开代理并重启更新...", bytes.len() as f64 / 1048576.0),
        )
        .await;

    // Cleanly disconnect and restore system proxy before exiting
    let _ = state.disconnect_internal(Some(&app)).await;

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pid = std::process::id();
        let script_path = std::env::temp_dir().join(format!("miyalink_update_{}.cmd", pid));
        let cur_str = current_exe.display().to_string();
        let new_str = staged_exe.display().to_string();
        let script = format!(
            "@echo off\r\n\
             setlocal\r\n\
             :waitloop\r\n\
             tasklist /FI \"PID eq {pid}\" 2>NUL | find /I \"{pid}\" >NUL\r\n\
             if not errorlevel 1 (\r\n\
               timeout /t 1 /nobreak >NUL\r\n\
               goto waitloop\r\n\
             )\r\n\
             move /Y \"{new_str}\" \"{cur_str}\" >NUL 2>&1\r\n\
             if errorlevel 1 (\r\n\
               timeout /t 1 /nobreak >NUL\r\n\
               move /Y \"{new_str}\" \"{cur_str}\" >NUL 2>&1\r\n\
             )\r\n\
             start \"\" \"{cur_str}\"\r\n\
             del \"%~f0\" >NUL 2>&1\r\n",
            pid = pid,
            new_str = new_str,
            cur_str = cur_str
        );
        std::fs::write(&script_path, script).map_err(|e| format!("写入更新脚本失败: {}", e))?;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("cmd")
            .args(["/C", &script_path.display().to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("启动更新脚本失败: {}", e))?;
    }

    app.exit(0);
    Ok(())
}

fn spawn_telemetry_ticker(app: AppHandle, state: AppState) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        loop {
            interval.tick().await;
            let should_emit = {
                let mut guard = state.inner.lock().await;
                if let Some(sess) = &mut guard.session {
                    let cur_tx = sess.proxy_server.counters.tx_bytes.load(Ordering::Relaxed);
                    let cur_rx = sess.proxy_server.counters.rx_bytes.load(Ordering::Relaxed);
                    sess.tx_bps = cur_tx.saturating_sub(sess.prev_tx);
                    sess.rx_bps = cur_rx.saturating_sub(sess.prev_rx);
                    sess.prev_tx = cur_tx;
                    sess.prev_rx = cur_rx;
                    true
                } else {
                    false
                }
            };
            if should_emit {
                let status = state.build_status().await;
                let _ = app.emit("miyalink:status", status);
            }
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app_state = AppState::new();
    let state_for_setup = app_state.clone();
    let state_for_exit = app_state.clone();

    let app = tauri::Builder::default()
        .manage(app_state)
        .setup(move |app| {
            let show_i = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "退出 MiyaLink（断开并还原代理）", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &quit_i])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("MiyaLink")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _ = tray_builder.build(app);

            spawn_telemetry_ticker(app.handle().clone(), state_for_setup);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let _ = window.hide();
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            import_nodes,
            upsert_node,
            delete_node,
            select_node,
            connect_node,
            disconnect_node,
            set_routing_mode,
            update_settings,
            probe_all_nodes,
            test_split_routing,
            start_speedtest,
            download_hysteria_core,
            clear_logs,
            check_bridge_status,
            check_updates,
            download_and_restart_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building MiyaLink Tauri application");

    app.run(move |_app_handle, event| {
        if let RunEvent::Exit = event {
            tauri::async_runtime::block_on(async {
                let _ = state_for_exit.disconnect_internal(None).await;
            });
        }
    });
}
