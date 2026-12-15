use std::fs;
use std::path::PathBuf;

use directories::ProjectDirs;

use crate::models::{AppSettings, ProxyNode};

pub fn app_data_dir() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("com", "MiyaLink", "MiyaLink") {
        let dir = proj.data_local_dir().to_path_buf();
        let _ = fs::create_dir_all(&dir);
        return dir;
    }
    let fallback = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".miyalink-data");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

fn nodes_path() -> PathBuf {
    app_data_dir().join("nodes.json")
}

fn settings_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

pub fn load_nodes() -> Vec<ProxyNode> {
    let path = nodes_path();
    match fs::read_to_string(&path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

pub fn save_nodes(nodes: &[ProxyNode]) -> Result<(), String> {
    let path = nodes_path();
    let json = serde_json::to_string_pretty(nodes).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| format!("保存节点失败: {}", e))
}

pub fn load_settings() -> AppSettings {
    let path = settings_path();
    match fs::read_to_string(&path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
        Err(_) => AppSettings::default(),
    }
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let path = settings_path();
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| format!("保存设置失败: {}", e))
}
