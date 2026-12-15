use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};

use crate::models::ProxyNode;
use crate::storage::app_data_dir;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
struct JobObjectGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
unsafe impl Send for JobObjectGuard {}

#[cfg(windows)]
unsafe impl Sync for JobObjectGuard {}

#[cfg(windows)]
impl Drop for JobObjectGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

pub struct HysteriaRunner {
    child: Option<Child>,
    pub socks_port: u16,
    #[cfg(windows)]
    _job: Option<JobObjectGuard>,
}

impl HysteriaRunner {
    pub fn find_binary(custom_path: &str) -> Option<PathBuf> {
        if !custom_path.trim().is_empty() {
            let p = PathBuf::from(custom_path.trim());
            if p.is_file() {
                return Some(p);
            }
        }

        let bin_name = if cfg!(windows) { "hysteria.exe" } else { "hysteria" };

        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let direct = dir.join(bin_name);
                if direct.is_file() {
                    return Some(direct);
                }
                let nested = dir.join("bin").join(bin_name);
                if nested.is_file() {
                    return Some(nested);
                }
            }
        }

        let app_bin = app_data_dir().join("bin").join(bin_name);
        if app_bin.is_file() {
            return Some(app_bin);
        }

        if let Ok(path_env) = std::env::var("PATH") {
            for entry in std::env::split_paths(&path_env) {
                let candidate = entry.join(bin_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }

        None
    }

    pub fn build_config_yaml(node: &ProxyNode, local_socks_port: u16) -> String {
        let server_str = if node.host.contains(':') && !node.host.starts_with('[') {
            format!("[{}]:{}", node.host, node.port)
        } else {
            format!("{}:{}", node.host, node.port)
        };
        let sni = if node.sni.trim().is_empty() {
            node.host.trim()
        } else {
            node.sni.trim()
        };

        let q = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string());

        let mut yaml = String::new();
        yaml.push_str(&format!("server: {}\n", q(&server_str)));
        if !node.auth.is_empty() {
            yaml.push_str(&format!("auth: {}\n", q(&node.auth)));
        }
        yaml.push_str("tls:\n");
        yaml.push_str(&format!("  sni: {}\n", q(sni)));
        yaml.push_str(&format!("  insecure: {}\n", if node.insecure { "true" } else { "false" }));
        if !node.obfs.trim().is_empty() {
            yaml.push_str("obfs:\n");
            yaml.push_str(&format!("  type: {}\n", q(node.obfs.trim())));
            if node.obfs.trim().eq_ignore_ascii_case("salamander") {
                yaml.push_str("  salamander:\n");
                yaml.push_str(&format!("    password: {}\n", q(&node.obfs_password)));
            }
        }
        yaml.push_str("bandwidth:\n");
        yaml.push_str("  up: 50 mbps\n");
        yaml.push_str("  down: 200 mbps\n");
        yaml.push_str("fastOpen: true\n");
        yaml.push_str("quic:\n");
        yaml.push_str("  maxIdleTimeout: 30s\n");
        yaml.push_str("  keepAlivePeriod: 10s\n");
        yaml.push_str("socks5:\n");
        yaml.push_str(&format!("  listen: \"127.0.0.1:{}\"\n", local_socks_port));
        yaml
    }

    pub async fn start<F>(
        node: &ProxyNode,
        custom_path: &str,
        on_log: F,
    ) -> Result<Self, String>
    where
        F: Fn(&str, String) + Send + Sync + 'static,
    {
        let bin = Self::find_binary(custom_path).ok_or_else(|| {
            "未找到 hysteria.exe 核心文件。请前往「设置与日志」一键下载 Hysteria2 核心，或将 hysteria.exe 放在程序同级目录。".to_string()
        })?;

        let socks_port = pick_free_port()?;
        let runtime_dir = app_data_dir().join("runtime");
        fs::create_dir_all(&runtime_dir).map_err(|e| format!("创建运行目录失败: {}", e))?;
        let cfg_path = runtime_dir.join("hy2_config.yaml");
        let yaml = Self::build_config_yaml(node, socks_port);
        fs::write(&cfg_path, yaml).map_err(|e| format!("写入 Hy2 配置失败: {}", e))?;

        let mut cmd = Command::new(&bin);
        cmd.arg("client")
            .arg("-c")
            .arg(&cfg_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 hysteria.exe 失败 ({}): {}", bin.display(), e))?;

        #[cfg(windows)]
        let job = attach_to_kill_on_close_job(&child);

        let log_cb = std::sync::Arc::new(on_log);
        if let Some(stdout) = child.stdout.take() {
            let cb = log_cb.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let level = if line.contains("ERROR") || line.contains("error") {
                        "WARN"
                    } else {
                        "INFO"
                    };
                    cb(level, format!("hy2: {}", line));
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let cb = log_cb.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let level = if line.contains("ERROR") || line.contains("FATAL") {
                        "WARN"
                    } else {
                        "INFO"
                    };
                    cb(level, format!("hy2: {}", line));
                }
            });
        }

        // Wait up to 6 seconds for local SOCKS5 listener to come online
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        let addr = format!("127.0.0.1:{}", socks_port);
        let mut ready = false;
        while tokio::time::Instant::now() < deadline {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!(
                    "hysteria.exe 启动后立即退出 (code: {:?})，请查看「设置与日志」排查节点参数",
                    status.code()
                ));
            }
            if TcpStream::connect(&addr).await.is_ok() {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }

        if !ready {
            let _ = child.kill().await;
            return Err("等待 Hysteria2 本地隧道端口就绪超时（请检查节点地址、端口与认证密码）".to_string());
        }

        Ok(Self {
            child: Some(child),
            socks_port,
            #[cfg(windows)]
            _job: job,
        })
    }

    pub async fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }
}

pub async fn download_official_hysteria() -> Result<PathBuf, String> {
    let url = if cfg!(windows) {
        "https://github.com/apernet/hysteria/releases/latest/download/hysteria-windows-amd64.exe"
    } else {
        "https://github.com/apernet/hysteria/releases/latest/download/hysteria-linux-amd64"
    };
    let bin_name = if cfg!(windows) { "hysteria.exe" } else { "hysteria" };
    let target_dir = app_data_dir().join("bin");
    fs::create_dir_all(&target_dir).map_err(|e| format!("创建 bin 目录失败: {}", e))?;
    let tmp_path = target_dir.join(format!("{}.downloading", bin_name));
    let final_path = target_dir.join(bin_name);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent("MiyaLink/0.5.0")
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("下载 Hysteria2 核心失败: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("下载返回 HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("读取下载流失败: {}", e))?;
    if bytes.len() < 1_000_000 {
        return Err("下载文件体积异常，已中止保存".to_string());
    }

    fs::write(&tmp_path, &bytes).map_err(|e| format!("写入文件失败: {}", e))?;
    if Path::new(&final_path).exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&tmp_path, &final_path).map_err(|e| format!("重命名核心文件失败: {}", e))?;
    Ok(final_path)
}

fn pick_free_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("分配本地端口失败: {}", e))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    Ok(port)
}

#[cfg(windows)]
fn attach_to_kill_on_close_job(child: &Child) -> Option<JobObjectGuard> {
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    let proc_handle = child.raw_handle()?;
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 {
            windows_sys::Win32::Foundation::CloseHandle(job);
            return None;
        }
        let assigned = AssignProcessToJobObject(job, proc_handle);
        if assigned == 0 {
            windows_sys::Win32::Foundation::CloseHandle(job);
            return None;
        }
        Some(JobObjectGuard(job))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NodeProtocol;

    #[test]
    fn generates_valid_hy2_yaml() {
        let node = ProxyNode {
            id: "test".into(),
            name: "Test Hy2".into(),
            protocol: NodeProtocol::Hysteria2,
            host: "example.com".into(),
            port: 443,
            auth: "pass\"word".into(),
            sni: "sni.example.com".into(),
            insecure: true,
            obfs: "salamander".into(),
            obfs_password: "secret".into(),
            alpn: String::new(),
            ws_path: String::new(),
            cert_sha256: String::new(),
            source: "test".into(),
            latency_ms: None,
            raw_uri: None,
        };
        let yaml = HysteriaRunner::build_config_yaml(&node, 17749);
        assert!(yaml.contains("server: \"example.com:443\""));
        assert!(yaml.contains("sni: \"sni.example.com\""));
        assert!(yaml.contains("insecure: true"));
        assert!(yaml.contains("listen: \"127.0.0.1:17749\""));
        assert!(yaml.contains("type: \"salamander\""));
    }
}
