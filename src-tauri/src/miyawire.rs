use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, Mac};
use rand::RngCore;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error as TlsError, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

pub const DEFAULT_WS_PATH: &str = "/_mw_v1/sync";

#[derive(Debug, Clone)]
pub struct MiyaWireConfig {
    pub dial_host: String,
    pub port: u16,
    pub tls_sni: String,
    pub ws_path: String,
    pub psk: String,
    pub cert_sha256: String,
}

impl MiyaWireConfig {
    pub fn normalized(mut self) -> Result<Self, String> {
        self.dial_host = self.dial_host.trim().to_string();
        self.tls_sni = self.tls_sni.trim().to_ascii_lowercase();
        self.ws_path = self.ws_path.trim().to_string();
        self.psk = self.psk.trim().to_string();
        self.cert_sha256 = self.cert_sha256.trim().to_ascii_lowercase();

        if self.tls_sni.is_empty() {
            self.tls_sni = self.dial_host.clone();
        }
        if self.dial_host.is_empty() {
            self.dial_host = self.tls_sni.clone();
        }
        if self.dial_host.is_empty() {
            return Err("MiyaWire 缺少服务器地址或 TLS SNI".into());
        }
        if self.port == 0 {
            self.port = 443;
        }
        if self.ws_path.is_empty() {
            self.ws_path = DEFAULT_WS_PATH.to_string();
        }
        if !self.ws_path.starts_with('/') {
            self.ws_path.insert(0, '/');
        }
        if self.psk.len() < 4 {
            return Err("MiyaWire 缺少有效 PSK 认证密钥".into());
        }
        Ok(self)
    }
}

/// Bit-for-bit compatible with Go `CtrSha256Cipher`.
pub struct CtrSha256Cipher {
    blk_input: [u8; 36],
    pos: u64,
    cur_blk_idx: i64,
    cur_blk: [u8; 32],
}

impl CtrSha256Cipher {
    pub fn new(seed: [u8; 32]) -> Self {
        let mut blk_input = [0u8; 36];
        blk_input[..32].copy_from_slice(&seed);
        Self {
            blk_input,
            pos: 0,
            cur_blk_idx: -1,
            cur_blk: [0u8; 32],
        }
    }

    pub fn derive_seed(psk: &str, nonce_hex: &str, dir: &str) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(psk.as_bytes());
        hasher.update(b":");
        hasher.update(nonce_hex.as_bytes());
        hasher.update(b":");
        hasher.update(dir.as_bytes());
        hasher.finalize().into()
    }

    pub fn xor_in_place(&mut self, data: &mut [u8]) {
        let n = data.len();
        let mut i = 0;
        while i < n {
            let blk_idx = (self.pos >> 5) as i64;
            if blk_idx != self.cur_blk_idx {
                self.blk_input[32..36].copy_from_slice(&(blk_idx as u32).to_be_bytes());
                let digest = Sha256::digest(self.blk_input);
                self.cur_blk.copy_from_slice(&digest);
                self.cur_blk_idx = blk_idx;
            }
            let off = (self.pos & 31) as usize;
            let take = (32 - off).min(n - i);
            for j in 0..take {
                data[i + j] ^= self.cur_blk[off + j];
            }
            self.pos += take as u64;
            i += take;
        }
    }

    pub fn process(&mut self, input: &[u8]) -> Vec<u8> {
        let mut out = input.to_vec();
        self.xor_in_place(&mut out);
        out
    }
}

pub fn build_auth_signature(psk: &str, ts_sec: &str, nonce_hex: &str) -> String {
    type HmacSha256 = Hmac<Sha256>;
    let mut mac = HmacSha256::new_from_slice(psk.as_bytes()).expect("HMAC accepts any key size");
    mac.update(ts_sec.as_bytes());
    mac.update(b":");
    mac.update(nonce_hex.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub fn build_inner_header(host: &str, port: u16, pad_bytes: &[u8]) -> io::Result<Vec<u8>> {
    let host_bytes = host.as_bytes();
    if host_bytes.is_empty() || host_bytes.len() > 255 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid target host length: {}", host_bytes.len()),
        ));
    }
    if port == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid target port 0"));
    }
    let pad_len = pad_bytes.len().clamp(16, 160);
    let mut buf = Vec::with_capacity(3 + pad_len + 1 + host_bytes.len() + 2);
    buf.push(0x01);
    buf.push(0x01);
    buf.push(pad_len as u8);
    if pad_bytes.len() >= pad_len {
        buf.extend_from_slice(&pad_bytes[..pad_len]);
    } else {
        buf.extend_from_slice(pad_bytes);
        buf.resize(3 + pad_len, 0u8);
    }
    buf.push(host_bytes.len() as u8);
    buf.extend_from_slice(host_bytes);
    buf.extend_from_slice(&port.to_be_bytes());
    Ok(buf)
}

#[derive(Debug)]
struct CertPinVerifier {
    expected_sha256: String,
}

impl ServerCertVerifier for CertPinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let got = hex::encode(Sha256::digest(end_entity.as_ref()));
        if got.eq_ignore_ascii_case(&self.expected_sha256) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(TlsError::General(format!(
                "TLS certificate pin mismatch (got {}..., expected {}...)",
                &got[..got.len().min(12)],
                &self.expected_sha256[..self.expected_sha256.len().min(12)]
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::RSA_PKCS1_SHA384,
            SignatureScheme::RSA_PKCS1_SHA512,
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::ECDSA_NISTP521_SHA512,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PSS_SHA384,
            SignatureScheme::RSA_PSS_SHA512,
            SignatureScheme::ED25519,
        ]
    }
}

fn build_tls_config(cert_sha256: &str) -> io::Result<Arc<ClientConfig>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = if !cert_sha256.trim().is_empty() {
        ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(CertPinVerifier {
                expected_sha256: cert_sha256.trim().to_ascii_lowercase(),
            }))
            .with_no_client_auth()
    } else {
        let mut root_store = RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?
            .with_root_certificates(root_store)
            .with_no_client_auth()
    };
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(cfg))
}

pub struct MiyaWireStream {
    tls: TlsStream<TcpStream>,
    c2s: CtrSha256Cipher,
    s2c: CtrSha256Cipher,
    leftover: Vec<u8>,
    leftover_pos: usize,
    pending_write: Vec<u8>,
    pending_pos: usize,
}

impl AsyncRead for MiyaWireStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.leftover_pos < self.leftover.len() {
            let avail = &self.leftover[self.leftover_pos..];
            let take = avail.len().min(buf.remaining());
            let mut chunk = avail[..take].to_vec();
            self.s2c.xor_in_place(&mut chunk);
            buf.put_slice(&chunk);
            self.leftover_pos += take;
            if self.leftover_pos >= self.leftover.len() {
                self.leftover.clear();
                self.leftover_pos = 0;
            }
            return Poll::Ready(Ok(()));
        }

        let before = buf.filled().len();
        match Pin::new(&mut self.tls).poll_read(cx, buf) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            Poll::Ready(Ok(())) => {
                let after = buf.filled().len();
                if after > before {
                    let filled = buf.filled_mut();
                    self.s2c.xor_in_place(&mut filled[before..after]);
                }
                Poll::Ready(Ok(()))
            }
        }
    }
}

impl AsyncWrite for MiyaWireStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if !self.pending_write.is_empty() {
            while self.pending_pos < self.pending_write.len() {
                let slice = &self.pending_write[self.pending_pos..];
                let this = self.get_mut();
                match Pin::new(&mut this.tls).poll_write(cx, slice) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                    Poll::Ready(Ok(0)) => {
                        return Poll::Ready(Err(io::Error::new(
                            io::ErrorKind::WriteZero,
                            "miyawire tls write zero",
                        )))
                    }
                    Poll::Ready(Ok(n)) => {
                        this.pending_pos += n;
                    }
                }
            }
            self.pending_write.clear();
            self.pending_pos = 0;
        }

        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }

        let enc = self.c2s.process(buf);
        let this = self.get_mut();
        match Pin::new(&mut this.tls).poll_write(cx, &enc) {
            Poll::Pending => {
                this.pending_write = enc;
                this.pending_pos = 0;
                Poll::Ready(Ok(buf.len()))
            }
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            Poll::Ready(Ok(0)) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "miyawire tls write zero",
            ))),
            Poll::Ready(Ok(n)) => {
                if n < enc.len() {
                    this.pending_write = enc;
                    this.pending_pos = n;
                }
                Poll::Ready(Ok(buf.len()))
            }
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.pending_pos < self.pending_write.len() {
            let this = self.get_mut();
            let slice = &this.pending_write[this.pending_pos..];
            match Pin::new(&mut this.tls).poll_write(cx, slice) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Ready(Ok(0)) => {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "miyawire tls flush zero",
                    )))
                }
                Poll::Ready(Ok(n)) => this.pending_pos += n,
            }
        }
        self.pending_write.clear();
        self.pending_pos = 0;
        Pin::new(&mut self.tls).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if let Poll::Pending = self.as_mut().poll_flush(cx)? {
            return Poll::Pending;
        }
        Pin::new(&mut self.tls).poll_shutdown(cx)
    }
}

pub async fn dial_miyawire_tunnel(
    cfg: &MiyaWireConfig,
    target_host: &str,
    target_port: u16,
) -> io::Result<MiyaWireStream> {
    let tcp = timeout(
        Duration::from_secs(10),
        TcpStream::connect((cfg.dial_host.as_str(), cfg.port)),
    )
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "MiyaWire TCP connect timeout"))??;
    let _ = tcp.set_nodelay(true);

    let tls_cfg = build_tls_config(&cfg.cert_sha256)?;
    let connector = TlsConnector::from(tls_cfg);
    let server_name = ServerName::try_from(cfg.tls_sni.clone())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid MiyaWire TLS SNI"))?;

    let mut tls = timeout(Duration::from_secs(12), connector.connect(server_name, tcp))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "MiyaWire TLS handshake timeout"))??;

    let mut nonce_bytes = [0u8; 16];
    let mut ws_key_bytes = [0u8; 16];
    let mut pad_len_byte = [0u8; 1];
    {
        let mut rng = rand::thread_rng();
        rng.fill_bytes(&mut nonce_bytes);
        rng.fill_bytes(&mut ws_key_bytes);
        rng.fill_bytes(&mut pad_len_byte);
    }
    let nonce_hex = hex::encode(nonce_bytes);
    let ws_key = STANDARD.encode(ws_key_bytes);
    let ts_sec = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string();
    let auth = build_auth_signature(&cfg.psk, &ts_sec, &nonce_hex);

    let req = format!(
        "GET {} HTTP/1.1\r\n\
         Host: {}\r\n\
         Connection: Upgrade\r\n\
         Upgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: {}\r\n\
         X-MW-Ts: {}\r\n\
         X-MW-Nonce: {}\r\n\
         X-MW-Auth: {}\r\n\r\n",
        cfg.ws_path, cfg.tls_sni, ws_key, ts_sec, nonce_hex, auth
    );
    tls.write_all(req.as_bytes()).await?;
    tls.flush().await?;

    let mut resp_buf = Vec::with_capacity(512);
    let mut tmp = [0u8; 512];
    let header_end = loop {
        if let Some(pos) = resp_buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if resp_buf.len() > 8192 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "MiyaWire upgrade header too large",
            ));
        }
        let n = timeout(Duration::from_secs(10), tls.read(&mut tmp))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "MiyaWire upgrade read timeout"))??;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "MiyaWire server closed during upgrade",
            ));
        }
        resp_buf.extend_from_slice(&tmp[..n]);
    };

    let head = String::from_utf8_lossy(&resp_buf[..header_end]);
    let first_line = head.split("\r\n").next().unwrap_or("");
    if !first_line.starts_with("HTTP/1.1 101") {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("MiyaWire handshake rejected: {}", first_line),
        ));
    }

    let mut c2s = CtrSha256Cipher::new(CtrSha256Cipher::derive_seed(&cfg.psk, &nonce_hex, "c2s"));
    let mut s2c = CtrSha256Cipher::new(CtrSha256Cipher::derive_seed(&cfg.psk, &nonce_hex, "s2c"));

    let pad_len = 16 + (pad_len_byte[0] as usize % 145);
    let mut pad_bytes = vec![0u8; pad_len];
    rand::thread_rng().fill_bytes(&mut pad_bytes);

    let inner_hdr = build_inner_header(target_host, target_port, &pad_bytes)?;
    let enc_hdr = c2s.process(&inner_hdr);
    tls.write_all(&enc_hdr).await?;
    tls.flush().await?;

    let mut leftover = resp_buf[header_end..].to_vec();
    while leftover.len() < 2 {
        let mut st = [0u8; 64];
        let n = timeout(Duration::from_secs(10), tls.read(&mut st))
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "MiyaWire status read timeout"))??;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "MiyaWire server closed before status",
            ));
        }
        leftover.extend_from_slice(&st[..n]);
    }

    let mut status = [leftover[0], leftover[1]];
    s2c.xor_in_place(&mut status);
    if status != [0x01, 0x00] {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            format!(
                "MiyaWire remote connect failed ({}:{}, status=0x{:02x}{:02x})",
                target_host, target_port, status[0], status[1]
            ),
        ));
    }

    let remaining = leftover[2..].to_vec();
    Ok(MiyaWireStream {
        tls,
        c2s,
        s2c,
        leftover: remaining,
        leftover_pos: 0,
        pending_write: Vec::new(),
        pending_pos: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctr_sha256_cipher_roundtrip_across_blocks() {
        let seed = CtrSha256Cipher::derive_seed("secret_psk_1234", "0123456789abcdef", "c2s");
        let mut enc = CtrSha256Cipher::new(seed);
        let mut dec = CtrSha256Cipher::new(seed);
        let plain: Vec<u8> = (0..100).map(|i| (i * 7) as u8).collect();
        let mut ct = enc.process(&plain);
        assert_ne!(ct, plain);
        // Split decryption at unaligned boundaries to verify stream offset continuity
        dec.xor_in_place(&mut ct[..13]);
        dec.xor_in_place(&mut ct[13..47]);
        dec.xor_in_place(&mut ct[47..]);
        assert_eq!(ct, plain);
    }

    #[test]
    fn inner_header_layout_matches_go() {
        let pad = vec![0xAAu8; 20];
        let hdr = build_inner_header("example.com", 443, &pad).unwrap();
        assert_eq!(hdr[0], 0x01);
        assert_eq!(hdr[1], 0x01);
        assert_eq!(hdr[2], 20);
        assert_eq!(&hdr[3..23], &pad[..]);
        assert_eq!(hdr[23], 11);
        assert_eq!(&hdr[24..35], b"example.com");
        assert_eq!(&hdr[35..37], &443u16.to_be_bytes());
    }

    #[test]
    fn auth_signature_is_64_hex_chars() {
        let sig = build_auth_signature("my-psk-key", "1700000000", "abcdef0123456789");
        assert_eq!(sig.len(), 64);
    }
}
