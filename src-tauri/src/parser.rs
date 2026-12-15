use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use url::Url;
use uuid::Uuid;

use crate::models::{NodeProtocol, ProxyNode};

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn try_decode_base64(raw: &str) -> Option<String> {
    let clean: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.len() < 8 {
        return None;
    }
    for engine in [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD] {
        if let Ok(bytes) = engine.decode(&clean) {
            if let Ok(text) = String::from_utf8(bytes) {
                if !text.trim().is_empty() {
                    return Some(text);
                }
            }
        }
    }
    None
}

/// Parse one or multiple URIs, a JSON array/object, or a base64-encoded subscription block.
pub fn parse_nodes_batch(raw_text: &str) -> (Vec<ProxyNode>, Vec<String>) {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return (vec![], vec!["输入内容为空".to_string()]);
    }

    // 1. Direct JSON array or single JSON node object
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        if let Ok(nodes) = serde_json::from_str::<Vec<ProxyNode>>(trimmed) {
            return (nodes, vec![]);
        }
        if let Ok(node) = serde_json::from_str::<ProxyNode>(trimmed) {
            return (vec![node], vec![]);
        }
    }

    // 2. If text does not contain "://", try decoding base64 subscription bundle
    let expanded = if !trimmed.contains("://") {
        try_decode_base64(trimmed).unwrap_or_else(|| trimmed.to_string())
    } else {
        trimmed.to_string()
    };

    let mut parsed = Vec::new();
    let mut errors = Vec::new();

    for (idx, line) in expanded.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match parse_single_uri(line) {
            Ok(mut list) => parsed.append(&mut list),
            Err(err) => errors.push(format!("第 {} 行解析失败: {}", idx + 1, err)),
        }
    }

    (parsed, errors)
}

pub fn parse_single_uri(uri: &str) -> Result<Vec<ProxyNode>, String> {
    let uri = uri.trim();
    let lower = uri.to_ascii_lowercase();

    if lower.starts_with("miyalink://") {
        let rest = &uri["miyalink://".len()..];
        if !rest.contains('@') && !rest.contains(':') {
            if let Some(decoded) = try_decode_base64(rest) {
                let d = decoded.trim();
                if d.starts_with('[') {
                    let list: Vec<ProxyNode> =
                        serde_json::from_str(d).map_err(|e| format!("miyalink JSON 数组无效: {}", e))?;
                    return Ok(list);
                }
                if d.starts_with('{') {
                    let node: ProxyNode =
                        serde_json::from_str(d).map_err(|e| format!("miyalink JSON 对象无效: {}", e))?;
                    return Ok(vec![node]);
                }
                if d.contains("://") {
                    let (nodes, errs) = parse_nodes_batch(d);
                    if !nodes.is_empty() {
                        return Ok(nodes);
                    }
                    return Err(errs.join("; "));
                }
            }
        }
        return parse_url_like(uri, NodeProtocol::MiyaWire).map(|n| vec![n]);
    }

    if lower.starts_with("hy2://") || lower.starts_with("hysteria2://") {
        return parse_url_like(uri, NodeProtocol::Hysteria2).map(|n| vec![n]);
    }
    if lower.starts_with("socks5://") || lower.starts_with("socks://") {
        return parse_url_like(uri, NodeProtocol::Socks5).map(|n| vec![n]);
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return parse_url_like(uri, NodeProtocol::Http).map(|n| vec![n]);
    }

    Err(format!(
        "不支持的协议头（支持 hy2://, hysteria2://, socks5://, http://, miyalink://）"
    ))
}

fn parse_url_like(uri: &str, default_proto: NodeProtocol) -> Result<ProxyNode, String> {
    let parsed = Url::parse(uri).map_err(|e| format!("URL 格式错误: {}", e))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| "缺少主机地址".to_string())?
        .trim_matches(['[', ']'])
        .to_string();
    if host.is_empty() {
        return Err("主机地址为空".to_string());
    }

    let default_port = match default_proto {
        NodeProtocol::Hysteria2 | NodeProtocol::MiyaWire => 443,
        NodeProtocol::Socks5 => 1080,
        NodeProtocol::Http => {
            if parsed.scheme().eq_ignore_ascii_case("https") {
                443
            } else {
                8080
            }
        }
    };
    let port = parsed.port().unwrap_or(default_port);

    let user = percent_decode(parsed.username());
    let pass = parsed.password().map(percent_decode);
    let auth = match (user.is_empty(), pass) {
        (false, Some(p)) if !p.is_empty() => format!("{}:{}", user, p),
        (false, _) => user,
        (true, Some(p)) => p,
        (true, None) => String::new(),
    };

    let mut sni = String::new();
    let mut insecure = false;
    let mut obfs = String::new();
    let mut obfs_password = String::new();
    let mut alpn = String::new();
    let mut ws_path = String::new();
    let mut cert_sha256 = String::new();
    let mut proto = default_proto;
    let mut query_name = String::new();

    for (k, v) in parsed.query_pairs() {
        match k.to_ascii_lowercase().as_str() {
            "sni" | "peer" | "servername" => sni = v.to_string(),
            "insecure" | "allowinsecure" | "skip-cert-verify" => {
                insecure = matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes");
            }
            "obfs" => obfs = v.to_string(),
            "obfs-password" | "obfspassword" => obfs_password = v.to_string(),
            "alpn" => alpn = v.to_string(),
            "ws_path" | "wspath" | "path" => ws_path = v.to_string(),
            "cert_sha256" | "certsha256" | "pin" => cert_sha256 = v.to_string(),
            "proto" | "protocol" | "type" => match v.to_ascii_lowercase().as_str() {
                "hy2" | "hysteria2" => proto = NodeProtocol::Hysteria2,
                "socks5" | "socks" => proto = NodeProtocol::Socks5,
                "http" | "https" => proto = NodeProtocol::Http,
                "miyawire" => proto = NodeProtocol::MiyaWire,
                _ => {}
            },
            "name" | "remarks" => query_name = v.to_string(),
            _ => {}
        }
    }

    let fragment_name = parsed
        .fragment()
        .map(percent_decode)
        .filter(|s| !s.trim().is_empty());

    let name = fragment_name
        .or_else(|| if !query_name.is_empty() { Some(query_name) } else { None })
        .unwrap_or_else(|| format!("{} · {}", proto.display_label(), host));

    Ok(ProxyNode {
        id: format!("node_{}", &Uuid::new_v4().simple().to_string()[..10]),
        name,
        protocol: proto,
        host,
        port,
        auth,
        sni,
        insecure,
        obfs,
        obfs_password,
        alpn,
        ws_path,
        cert_sha256,
        source: "导入节点".to_string(),
        latency_ms: None,
        raw_uri: Some(uri.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hysteria2_uri_with_params() {
        let uri = "hy2://mySecretPass@example.com:8443/?sni=cdn.example.com&insecure=1&obfs=salamander&obfs-password=obfsKey#Singapore%20Hy2";
        let (nodes, errs) = parse_nodes_batch(uri);
        assert!(errs.is_empty(), "unexpected errs: {:?}", errs);
        assert_eq!(nodes.len(), 1);
        let n = &nodes[0];
        assert_eq!(n.protocol, NodeProtocol::Hysteria2);
        assert_eq!(n.host, "example.com");
        assert_eq!(n.port, 8443);
        assert_eq!(n.auth, "mySecretPass");
        assert_eq!(n.sni, "cdn.example.com");
        assert!(n.insecure);
        assert_eq!(n.obfs, "salamander");
        assert_eq!(n.obfs_password, "obfsKey");
        assert_eq!(n.name, "Singapore Hy2");
    }

    #[test]
    fn parses_socks5_and_http_batch() {
        let text = "socks5://alice:bob@198.51.100.10:1080#TokyoSocks\nhttp://198.51.100.11:8080#DirectHttp";
        let (nodes, errs) = parse_nodes_batch(text);
        assert!(errs.is_empty());
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].protocol, NodeProtocol::Socks5);
        assert_eq!(nodes[0].auth, "alice:bob");
        assert_eq!(nodes[0].name, "TokyoSocks");
        assert_eq!(nodes[1].protocol, NodeProtocol::Http);
        assert_eq!(nodes[1].port, 8080);
    }

    #[test]
    fn parses_base64_subscription() {
        let raw = "hy2://pass1@203.0.113.5:443?sni=example.org#NodeA\nsocks5://203.0.113.6:1080#NodeB";
        let encoded = STANDARD.encode(raw);
        let (nodes, errs) = parse_nodes_batch(&encoded);
        assert!(errs.is_empty());
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].name, "NodeA");
        assert_eq!(nodes[1].name, "NodeB");
    }

    #[test]
    fn parses_miyalink_base64_uri() {
        let raw = "hy2://secret@example.net:443?sni=example.net#MiyaNode";
        let uri = format!("miyalink://{}", URL_SAFE_NO_PAD.encode(raw));
        let (nodes, errs) = parse_nodes_batch(&uri);
        assert!(errs.is_empty());
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].protocol, NodeProtocol::Hysteria2);
        assert_eq!(nodes[0].name, "MiyaNode");
    }
}
