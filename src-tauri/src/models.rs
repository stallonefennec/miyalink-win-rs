use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NodeProtocol {
    Hysteria2,
    Socks5,
    Http,
    MiyaWire,
}

impl NodeProtocol {
    pub fn display_label(&self) -> &'static str {
        match self {
            NodeProtocol::Hysteria2 => "Hysteria2",
            NodeProtocol::Socks5 => "SOCKS5",
            NodeProtocol::Http => "HTTP",
            NodeProtocol::MiyaWire => "MiyaWire",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RoutingMode {
    Smart,
    Global,
}

impl Default for RoutingMode {
    fn default() -> Self {
        RoutingMode::Smart
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyNode {
    pub id: String,
    pub name: String,
    pub protocol: NodeProtocol,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub auth: String,
    #[serde(default)]
    pub sni: String,
    #[serde(default)]
    pub insecure: bool,
    #[serde(default)]
    pub obfs: String,
    #[serde(default)]
    pub obfs_password: String,
    #[serde(default)]
    pub alpn: String,
    #[serde(default)]
    pub ws_path: String,
    #[serde(default)]
    pub cert_sha256: String,
    #[serde(default = "default_source")]
    pub source: String,
    #[serde(default)]
    pub latency_ms: Option<u64>,
    #[serde(default)]
    pub raw_uri: Option<String>,
}

fn default_source() -> String {
    "自建节点".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub protocol: NodeProtocol,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub auth: String,
    #[serde(default)]
    pub sni: String,
    #[serde(default)]
    pub insecure: bool,
    #[serde(default)]
    pub obfs: String,
    #[serde(default)]
    pub obfs_password: String,
    #[serde(default)]
    pub alpn: String,
    #[serde(default)]
    pub ws_path: String,
    #[serde(default)]
    pub cert_sha256: String,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_port")]
    pub listen_port: u16,
    #[serde(default = "default_true")]
    pub auto_sysproxy: bool,
    #[serde(default)]
    pub allow_lan: bool,
    #[serde(default)]
    pub routing_mode: RoutingMode,
    #[serde(default)]
    pub active_node_id: Option<String>,
    #[serde(default)]
    pub hysteria_path: String,
    #[serde(default = "default_bridge")]
    pub bridge_endpoint: String,
}

fn default_port() -> u16 {
    7749
}

fn default_true() -> bool {
    true
}

fn default_bridge() -> String {
    "http://127.0.0.1:18920".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            listen_port: default_port(),
            auto_sysproxy: true,
            allow_lan: false,
            routing_mode: RoutingMode::Smart,
            active_node_id: None,
            hysteria_path: String::new(),
            bridge_endpoint: default_bridge(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeStatus {
    pub connected: bool,
    pub connecting: bool,
    pub active_node_id: Option<String>,
    pub active_node_name: Option<String>,
    pub active_node_host: Option<String>,
    pub active_node_protocol: Option<String>,
    pub listen_addr: String,
    pub sysproxy_active: bool,
    pub routing_mode: RoutingMode,
    pub uptime_secs: u64,
    pub tx_bps: u64,
    pub rx_bps: u64,
    pub tx_total: u64,
    pub rx_total: u64,
    pub last_latency_ms: Option<u64>,
    pub hysteria_ready: bool,
    pub hysteria_path: Option<String>,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSnapshot {
    pub status: RuntimeStatus,
    pub settings: AppSettings,
    pub nodes: Vec<ProxyNode>,
    pub logs: Vec<LogEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportResult {
    pub imported: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub nodes: Vec<ProxyNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitProbeItem {
    pub target: String,
    pub ok: bool,
    pub latency_ms: Option<u64>,
    pub via: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitTestResult {
    pub domestic: SplitProbeItem,
    pub global: SplitProbeItem,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedtestProgress {
    pub stage: String,
    pub current_mbps: f64,
    pub ping_ms: Option<u64>,
    pub jitter_ms: Option<u64>,
    pub download_mbps: Option<f64>,
    pub upload_mbps: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedtestResult {
    pub ping_ms: Option<u64>,
    pub jitter_ms: Option<u64>,
    pub download_mbps: Option<f64>,
    pub upload_mbps: Option<f64>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeStatus {
    pub connected: bool,
    pub endpoint: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub release_url: Option<String>,
    pub download_url: Option<String>,
    pub message: String,
}
