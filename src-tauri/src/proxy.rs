use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, RwLock};
use tokio::time::timeout;

use crate::miyawire::{dial_miyawire_tunnel, MiyaWireConfig};
use crate::models::RoutingMode;
use crate::routing::should_direct;

trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}
type BoxStream = Box<dyn AsyncStream>;

#[derive(Debug, Clone)]
pub enum UpstreamTarget {
    Socks5 {
        host: String,
        port: u16,
        auth: Option<(String, String)>,
    },
    Http {
        host: String,
        port: u16,
        auth: Option<String>,
    },
    MiyaWire(MiyaWireConfig),
}

#[derive(Default)]
pub struct TrafficCounters {
    pub tx_bytes: AtomicU64,
    pub rx_bytes: AtomicU64,
}

pub struct MixedProxyServer {
    shutdown_tx: watch::Sender<bool>,
    pub routing_mode: Arc<RwLock<RoutingMode>>,
    pub counters: Arc<TrafficCounters>,
}

impl MixedProxyServer {
    pub async fn start(
        bind_addr: String,
        upstream: UpstreamTarget,
        initial_mode: RoutingMode,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(&bind_addr)
            .await
            .map_err(|e| format!("监听本地代理端口 {} 失败: {}", bind_addr, e))?;

        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let routing_mode = Arc::new(RwLock::new(initial_mode));
        let counters = Arc::new(TrafficCounters::default());

        let mode_ref = routing_mode.clone();
        let counters_ref = counters.clone();
        let upstream_arc = Arc::new(upstream);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, _peer)) => {
                                let _ = stream.set_nodelay(true);
                                let up = upstream_arc.clone();
                                let mode = mode_ref.clone();
                                let cnt = counters_ref.clone();
                                tokio::spawn(async move {
                                    let _ = handle_client(stream, up, mode, cnt).await;
                                });
                            }
                            Err(_) => {
                                tokio::time::sleep(Duration::from_millis(20)).await;
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            shutdown_tx,
            routing_mode,
            counters,
        })
    }

    pub fn stop(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

async fn handle_client(
    mut client: TcpStream,
    upstream: Arc<UpstreamTarget>,
    routing_mode: Arc<RwLock<RoutingMode>>,
    counters: Arc<TrafficCounters>,
) -> std::io::Result<()> {
    let mut first = [0u8; 1];
    timeout(Duration::from_secs(15), client.read_exact(&mut first))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "client header timeout"))??;

    if first[0] == 0x05 {
        handle_socks5(client, upstream, routing_mode, counters).await
    } else {
        handle_http(client, first[0], upstream, routing_mode, counters).await
    }
}

async fn handle_socks5(
    mut client: TcpStream,
    upstream: Arc<UpstreamTarget>,
    routing_mode: Arc<RwLock<RoutingMode>>,
    counters: Arc<TrafficCounters>,
) -> std::io::Result<()> {
    let mut nmethods_buf = [0u8; 1];
    client.read_exact(&mut nmethods_buf).await?;
    let mut methods = vec![0u8; nmethods_buf[0] as usize];
    client.read_exact(&mut methods).await?;
    client.write_all(&[0x05, 0x00]).await?;

    let mut hdr = [0u8; 4];
    client.read_exact(&mut hdr).await?;
    if hdr[0] != 0x05 || hdr[1] != 0x01 {
        let _ = client.write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
        return Ok(());
    }

    let target_host = match hdr[3] {
        0x01 => {
            let mut ip = [0u8; 4];
            client.read_exact(&mut ip).await?;
            Ipv4Addr::from(ip).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            client.read_exact(&mut len).await?;
            let mut domain = vec![0u8; len[0] as usize];
            client.read_exact(&mut domain).await?;
            String::from_utf8_lossy(&domain).to_string()
        }
        0x04 => {
            let mut ip = [0u8; 16];
            client.read_exact(&mut ip).await?;
            Ipv6Addr::from(ip).to_string()
        }
        _ => {
            let _ = client.write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
            return Ok(());
        }
    };

    let mut port_buf = [0u8; 2];
    client.read_exact(&mut port_buf).await?;
    let target_port = u16::from_be_bytes(port_buf);

    let mode = *routing_mode.read().await;
    let remote = match dial_target(&target_host, target_port, mode, &upstream).await {
        Ok(s) => s,
        Err(_) => {
            let _ = client.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
            return Ok(());
        }
    };

    client.write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await?;
    copy_bidirectional_counted(client, remote, counters).await
}

async fn handle_http(
    mut client: TcpStream,
    first_byte: u8,
    upstream: Arc<UpstreamTarget>,
    routing_mode: Arc<RwLock<RoutingMode>>,
    counters: Arc<TrafficCounters>,
) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(2048);
    buf.push(first_byte);
    let mut tmp = [0u8; 1024];
    let header_end;
    loop {
        if let Some(pos) = find_header_end(&buf) {
            header_end = pos;
            break;
        }
        if buf.len() > 32 * 1024 {
            return Ok(());
        }
        let n = timeout(Duration::from_secs(10), client.read(&mut tmp))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "http header timeout"))??;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
    }

    let head_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head_str.split("\r\n");
    let first_line = match lines.next() {
        Some(l) => l,
        None => return Ok(()),
    };
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let version = parts.next().unwrap_or("HTTP/1.1");

    let mode = *routing_mode.read().await;

    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = parse_host_port(target, 443);
        let remote = match dial_target(&host, port, mode, &upstream).await {
            Ok(s) => s,
            Err(_) => {
                let _ = client
                    .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                    .await;
                return Ok(());
            }
        };
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
        let extra = &buf[header_end..];
        let mut remote = remote;
        if !extra.is_empty() {
            remote.write_all(extra).await?;
            counters.tx_bytes.fetch_add(extra.len() as u64, Ordering::Relaxed);
        }
        return copy_bidirectional_counted(client, remote, counters).await;
    }

    // Standard HTTP proxy request (e.g. GET http://example.com/path HTTP/1.1)
    let parsed_url = match url::Url::parse(target) {
        Ok(u) => u,
        Err(_) => {
            let _ = client
                .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                .await;
            return Ok(());
        }
    };
    let host = match parsed_url.host_str() {
        Some(h) => h.trim_matches(['[', ']']).to_string(),
        None => return Ok(()),
    };
    let port = parsed_url.port_or_known_default().unwrap_or(80);
    let mut rel_path = parsed_url.path().to_string();
    if let Some(q) = parsed_url.query() {
        rel_path.push('?');
        rel_path.push_str(q);
    }
    if rel_path.is_empty() {
        rel_path.push('/');
    }

    let mut rebuilt = format!("{} {} {}\r\n", method, rel_path, version);
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("proxy-connection:") || lower.starts_with("proxy-authorization:") {
            continue;
        }
        rebuilt.push_str(line);
        rebuilt.push_str("\r\n");
    }
    rebuilt.push_str("\r\n");

    let mut remote = match dial_target(&host, port, mode, &upstream).await {
        Ok(s) => s,
        Err(_) => {
            let _ = client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                .await;
            return Ok(());
        }
    };

    remote.write_all(rebuilt.as_bytes()).await?;
    counters
        .tx_bytes
        .fetch_add(rebuilt.len() as u64, Ordering::Relaxed);

    let extra = &buf[header_end..];
    if !extra.is_empty() {
        remote.write_all(extra).await?;
        counters
            .tx_bytes
            .fetch_add(extra.len() as u64, Ordering::Relaxed);
    }

    copy_bidirectional_counted(client, remote, counters).await
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 4)
}

fn parse_host_port(raw: &str, default_port: u16) -> (String, u16) {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let host = rest[..end].to_string();
            let after = &rest[end + 1..];
            let port = after
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(default_port);
            return (host, port);
        }
    }
    if let Some((h, p)) = trimmed.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return (h.to_string(), port);
        }
    }
    (trimmed.to_string(), default_port)
}

async fn dial_target(
    host: &str,
    port: u16,
    mode: RoutingMode,
    upstream: &UpstreamTarget,
) -> std::io::Result<BoxStream> {
    if should_direct(host, mode) {
        let s = timeout(Duration::from_secs(10), TcpStream::connect((host, port)))
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "direct connect timeout"))??;
        let _ = s.set_nodelay(true);
        return Ok(Box::new(s));
    }

    match upstream {
        UpstreamTarget::Socks5 {
            host: up_host,
            port: up_port,
            auth,
        } => Ok(Box::new(
            dial_via_socks5(up_host, *up_port, auth.as_ref(), host, port).await?,
        )),
        UpstreamTarget::Http {
            host: up_host,
            port: up_port,
            auth,
        } => Ok(Box::new(
            dial_via_http(up_host, *up_port, auth.as_deref(), host, port).await?,
        )),
        UpstreamTarget::MiyaWire(cfg) => Ok(Box::new(
            dial_miyawire_tunnel(cfg, host, port).await?,
        )),
    }
}

async fn dial_via_socks5(
    up_host: &str,
    up_port: u16,
    auth: Option<&(String, String)>,
    target_host: &str,
    target_port: u16,
) -> std::io::Result<TcpStream> {
    let mut stream = timeout(Duration::from_secs(10), TcpStream::connect((up_host, up_port)))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "upstream socks5 timeout"))??;
    let _ = stream.set_nodelay(true);

    if auth.is_some() {
        stream.write_all(&[0x05, 0x02, 0x00, 0x02]).await?;
    } else {
        stream.write_all(&[0x05, 0x01, 0x00]).await?;
    }

    let mut greeting_reply = [0u8; 2];
    stream.read_exact(&mut greeting_reply).await?;
    if greeting_reply[0] != 0x05 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid socks5 greeting"));
    }

    if greeting_reply[1] == 0x02 {
        let (user, pass) = auth.ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "socks5 auth required")
        })?;
        let u_bytes = user.as_bytes();
        let p_bytes = pass.as_bytes();
        let mut req = Vec::with_capacity(3 + u_bytes.len() + p_bytes.len());
        req.push(0x01);
        req.push(u_bytes.len().min(255) as u8);
        req.extend_from_slice(&u_bytes[..u_bytes.len().min(255)]);
        req.push(p_bytes.len().min(255) as u8);
        req.extend_from_slice(&p_bytes[..p_bytes.len().min(255)]);
        stream.write_all(&req).await?;

        let mut auth_resp = [0u8; 2];
        stream.read_exact(&mut auth_resp).await?;
        if auth_resp[1] != 0x00 {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "socks5 auth rejected"));
        }
    } else if greeting_reply[1] != 0x00 {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "socks5 method rejected"));
    }

    let mut connect_req = Vec::with_capacity(7 + target_host.len());
    connect_req.extend_from_slice(&[0x05, 0x01, 0x00]);
    if let Ok(ip) = target_host.parse::<Ipv4Addr>() {
        connect_req.push(0x01);
        connect_req.extend_from_slice(&ip.octets());
    } else if let Ok(ip) = target_host.parse::<Ipv6Addr>() {
        connect_req.push(0x04);
        connect_req.extend_from_slice(&ip.octets());
    } else {
        let hb = target_host.as_bytes();
        if hb.len() > 255 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "domain too long"));
        }
        connect_req.push(0x03);
        connect_req.push(hb.len() as u8);
        connect_req.extend_from_slice(hb);
    }
    connect_req.extend_from_slice(&target_port.to_be_bytes());
    stream.write_all(&connect_req).await?;

    let mut rep = [0u8; 4];
    stream.read_exact(&mut rep).await?;
    if rep[0] != 0x05 || rep[1] != 0x00 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            format!("socks5 upstream error code {}", rep[1]),
        ));
    }

    match rep[3] {
        0x01 => {
            let mut skip = [0u8; 6];
            stream.read_exact(&mut skip).await?;
        }
        0x03 => {
            let mut l = [0u8; 1];
            stream.read_exact(&mut l).await?;
            let mut skip = vec![0u8; l[0] as usize + 2];
            stream.read_exact(&mut skip).await?;
        }
        0x04 => {
            let mut skip = [0u8; 18];
            stream.read_exact(&mut skip).await?;
        }
        _ => {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid socks5 atyp"));
        }
    }

    Ok(stream)
}

async fn dial_via_http(
    up_host: &str,
    up_port: u16,
    auth: Option<&str>,
    target_host: &str,
    target_port: u16,
) -> std::io::Result<TcpStream> {
    let mut stream = timeout(Duration::from_secs(10), TcpStream::connect((up_host, up_port)))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "upstream http timeout"))??;
    let _ = stream.set_nodelay(true);

    let dest = if target_host.contains(':') {
        format!("[{}]:{}", target_host, target_port)
    } else {
        format!("{}:{}", target_host, target_port)
    };
    let mut req = format!("CONNECT {} HTTP/1.1\r\nHost: {}\r\n", dest, dest);
    if let Some(a) = auth {
        if !a.is_empty() {
            req.push_str(&format!("Proxy-Authorization: Basic {}\r\n", STANDARD.encode(a)));
        }
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await?;

    let mut resp = Vec::with_capacity(512);
    let mut tmp = [0u8; 256];
    loop {
        if find_header_end(&resp).is_some() {
            break;
        }
        if resp.len() > 8192 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "http proxy resp too large"));
        }
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "http proxy closed"));
        }
        resp.extend_from_slice(&tmp[..n]);
    }
    let first_line = String::from_utf8_lossy(&resp).lines().next().unwrap_or("").to_string();
    if !first_line.contains(" 200") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            format!("upstream HTTP CONNECT failed: {}", first_line),
        ));
    }
    Ok(stream)
}

async fn copy_bidirectional_counted(
    client: TcpStream,
    remote: BoxStream,
    counters: Arc<TrafficCounters>,
) -> std::io::Result<()> {
    let (mut cr, mut cw) = tokio::io::split(client);
    let (mut rr, mut rw) = tokio::io::split(remote);

    let tx_cnt = counters.clone();
    let c2r = async move {
        let mut buf = [0u8; 16384];
        loop {
            let n = cr.read(&mut buf).await?;
            if n == 0 {
                let _ = rw.shutdown().await;
                break;
            }
            rw.write_all(&buf[..n]).await?;
            tx_cnt.tx_bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok::<(), std::io::Error>(())
    };

    let rx_cnt = counters;
    let r2c = async move {
        let mut buf = [0u8; 16384];
        loop {
            let n = rr.read(&mut buf).await?;
            if n == 0 {
                let _ = cw.shutdown().await;
                break;
            }
            cw.write_all(&buf[..n]).await?;
            rx_cnt.rx_bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok::<(), std::io::Error>(())
    };

    let _ = tokio::join!(c2r, r2c);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mixed_proxy_forwards_direct_localhost_connect() {
        // Start a tiny local echo server
        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_port = echo_listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = echo_listener.accept().await {
                let mut buf = [0u8; 64];
                if let Ok(n) = s.read(&mut buf).await {
                    let _ = s.write_all(&buf[..n]).await;
                }
            }
        });

        // Pick a free port for mixed proxy
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_port = probe.local_addr().unwrap().port();
        drop(probe);

        let server = MixedProxyServer::start(
            format!("127.0.0.1:{}", proxy_port),
            UpstreamTarget::Socks5 {
                host: "127.0.0.1".into(),
                port: 1,
                auth: None,
            },
            RoutingMode::Smart,
        )
        .await
        .unwrap();

        // Connect via HTTP CONNECT to 127.0.0.1:<echo_port> (bypasses upstream as loopback)
        let mut client = TcpStream::connect(("127.0.0.1", proxy_port)).await.unwrap();
        let req = format!("CONNECT 127.0.0.1:{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", echo_port, echo_port);
        client.write_all(req.as_bytes()).await.unwrap();

        let mut resp = [0u8; 128];
        let n = client.read(&mut resp).await.unwrap();
        let text = String::from_utf8_lossy(&resp[..n]);
        assert!(text.contains("200 Connection Established"), "got: {}", text);

        client.write_all(b"miyalink-ok").await.unwrap();
        let mut echo = [0u8; 11];
        client.read_exact(&mut echo).await.unwrap();
        assert_eq!(&echo, b"miyalink-ok");

        assert!(server.counters.tx_bytes.load(Ordering::Relaxed) >= 11);
        assert!(server.counters.rx_bytes.load(Ordering::Relaxed) >= 11);
        server.stop();
    }
}
