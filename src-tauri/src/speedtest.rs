use std::time::{Duration, Instant};

use futures_util::StreamExt;

use crate::models::{ProxyNode, SpeedtestProgress, SpeedtestResult, SplitProbeItem, SplitTestResult};

pub async fn probe_node_tcp(node: &ProxyNode) -> Option<u64> {
    let start = Instant::now();
    let res = tokio::time::timeout(
        Duration::from_secs(3),
        tokio::net::TcpStream::connect((node.host.as_str(), node.port)),
    )
    .await;
    match res {
        Ok(Ok(_)) => Some(start.elapsed().as_millis().max(1) as u64),
        _ => None,
    }
}

pub async fn probe_via_local_proxy(listen_port: u16, url: &str) -> Result<u64, String> {
    let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{}", listen_port))
        .map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .timeout(Duration::from_secs(6))
        .user_agent("MiyaLink/0.5.0")
        .build()
        .map_err(|e| e.to_string())?;

    let start = Instant::now();
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() && resp.status().as_u16() != 204 {
        return Err(format!("HTTP {}", resp.status()));
    }
    Ok(start.elapsed().as_millis().max(1) as u64)
}

pub async fn run_split_test(
    connected: bool,
    listen_port: u16,
    active_host: Option<String>,
) -> SplitTestResult {
    // 1. Domestic direct probe (strictly bypasses system/local proxy)
    let domestic_client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .user_agent("MiyaLink/0.5.0")
        .build();

    let domestic = match domestic_client {
        Ok(client) => {
            let start = Instant::now();
            match client.get("https://www.baidu.com").send().await {
                Ok(_) => SplitProbeItem {
                    target: "www.baidu.com".into(),
                    ok: true,
                    latency_ms: Some(start.elapsed().as_millis().max(1) as u64),
                    via: "direct".into(),
                    detail: "• 直连 · 不耗 VPS 流量".into(),
                },
                Err(e) => SplitProbeItem {
                    target: "www.baidu.com".into(),
                    ok: false,
                    latency_ms: None,
                    via: "direct".into(),
                    detail: format!("• 直连失败 ({})", short_err(&e.to_string())),
                },
            }
        }
        Err(e) => SplitProbeItem {
            target: "www.baidu.com".into(),
            ok: false,
            latency_ms: None,
            via: "direct".into(),
            detail: e.to_string(),
        },
    };

    // 2. Global probe through local proxy (if connected)
    let global = if connected {
        match probe_via_local_proxy(listen_port, "https://www.google.com/generate_204").await {
            Ok(ms) => SplitProbeItem {
                target: "www.google.com".into(),
                ok: true,
                latency_ms: Some(ms),
                via: "proxy".into(),
                detail: format!("• 走代理 · {}", active_host.unwrap_or_else(|| "当前节点".into())),
            },
            Err(e) => SplitProbeItem {
                target: "www.google.com".into(),
                ok: false,
                latency_ms: None,
                via: "proxy".into(),
                detail: format!("• 代理探测失败 ({})", short_err(&e)),
            },
        }
    } else {
        SplitProbeItem {
            target: "www.google.com".into(),
            ok: false,
            latency_ms: None,
            via: "disconnected".into(),
            detail: "• 未连接代理 · 请先连接节点".into(),
        }
    };

    SplitTestResult { domestic, global }
}

pub async fn run_tunnel_speedtest<F>(
    connected: bool,
    listen_port: u16,
    on_progress: F,
) -> Result<SpeedtestResult, String>
where
    F: Fn(SpeedtestProgress) + Send + Sync,
{
    let builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("MiyaLink/0.5.0");

    let client = if connected {
        let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{}", listen_port))
            .map_err(|e| e.to_string())?;
        builder.proxy(proxy).build().map_err(|e| e.to_string())?
    } else {
        builder.no_proxy().build().map_err(|e| e.to_string())?
    };

    // Step 1: Ping & Jitter (4 samples)
    let mut rtts = Vec::new();
    for _ in 0..4 {
        let start = Instant::now();
        if let Ok(resp) = client
            .get("https://www.gstatic.com/generate_204")
            .timeout(Duration::from_secs(4))
            .send()
            .await
        {
            if resp.status().is_success() || resp.status().as_u16() == 204 {
                rtts.push(start.elapsed().as_millis().max(1) as u64);
            }
        }
    }

    let ping_ms = if rtts.is_empty() {
        None
    } else {
        Some(rtts.iter().sum::<u64>() / rtts.len() as u64)
    };
    let jitter_ms = if rtts.len() >= 2 {
        let diffs: Vec<u64> = rtts.windows(2).map(|w| w[0].abs_diff(w[1])).collect();
        Some(diffs.iter().sum::<u64>() / diffs.len() as u64)
    } else {
        Some(0)
    };

    on_progress(SpeedtestProgress {
        stage: "正在测量下载速率...".into(),
        current_mbps: 0.0,
        ping_ms,
        jitter_ms,
        download_mbps: None,
        upload_mbps: None,
    });

    // Step 2: Download throughput (8 MB stream from Cloudflare edge)
    let mut download_mbps = None;
    if let Ok(resp) = client
        .get("https://speed.cloudflare.com/__down?bytes=8000000")
        .send()
        .await
    {
        if resp.status().is_success() {
            let start = Instant::now();
            let mut total_bytes: u64 = 0;
            let mut last_emit = Instant::now();
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                match chunk {
                    Ok(bytes) => {
                        total_bytes += bytes.len() as u64;
                        let elapsed = start.elapsed().as_secs_f64();
                        if elapsed > 0.08 && last_emit.elapsed() >= Duration::from_millis(120) {
                            let mbps = (total_bytes as f64 * 8.0) / (elapsed * 1_000_000.0);
                            on_progress(SpeedtestProgress {
                                stage: "正在测量下载速率...".into(),
                                current_mbps: (mbps * 10.0).round() / 10.0,
                                ping_ms,
                                jitter_ms,
                                download_mbps: Some((mbps * 10.0).round() / 10.0),
                                upload_mbps: None,
                            });
                            last_emit = Instant::now();
                        }
                        if elapsed > 8.0 {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            let elapsed = start.elapsed().as_secs_f64().max(0.05);
            if total_bytes > 0 {
                let mbps = (total_bytes as f64 * 8.0) / (elapsed * 1_000_000.0);
                download_mbps = Some((mbps * 10.0).round() / 10.0);
            }
        }
    }

    on_progress(SpeedtestProgress {
        stage: "正在测量上传速率...".into(),
        current_mbps: download_mbps.unwrap_or(0.0),
        ping_ms,
        jitter_ms,
        download_mbps,
        upload_mbps: None,
    });

    // Step 3: Upload throughput (1.5 MB payload)
    let payload = vec![0x61u8; 1_500_000];
    let up_start = Instant::now();
    let upload_mbps = match client
        .post("https://speed.cloudflare.com/__up")
        .body(payload)
        .timeout(Duration::from_secs(10))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            let elapsed = up_start.elapsed().as_secs_f64().max(0.05);
            let mbps = (1_500_000.0 * 8.0) / (elapsed * 1_000_000.0);
            Some((mbps * 10.0).round() / 10.0)
        }
        _ => None,
    };

    on_progress(SpeedtestProgress {
        stage: if connected {
            "代理隧道测速完成".into()
        } else {
            "本地直连测速完成（未连接代理）".into()
        },
        current_mbps: download_mbps.unwrap_or(0.0),
        ping_ms,
        jitter_ms,
        download_mbps,
        upload_mbps,
    });

    Ok(SpeedtestResult {
        ping_ms,
        jitter_ms,
        download_mbps,
        upload_mbps,
        note: if connected {
            "通过本地混合代理隧道实测完成".into()
        } else {
            "当前未连接节点，结果反映本地直连网络".into()
        },
    })
}

fn short_err(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() > 36 {
        format!("{}...", trimmed.chars().take(36).collect::<String>())
    } else {
        trimmed.to_string()
    }
}
