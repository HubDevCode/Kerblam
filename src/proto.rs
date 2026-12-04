//! Formato dei pacchetti di Konnekta (protocollo nativo, versione 1) e dei
//! frame dei flussi.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt};

pub const PROTOCOL_VERSION: u32 = 1;
pub const UDP_PORT: u16 = 17160;
pub const TCP_PORTS: std::ops::RangeInclusive<u16> = 17160..=17168;
pub const MDNS_SERVICE: &str = "_konnekta._tcp.local.";

pub const IDENTITY: &str = "konnekta.identity";
pub const PAIR: &str = "konnekta.pair";
pub const PERMISSIONS: &str = "konnekta.permissions";
pub const PING: &str = "konnekta.ping";
pub const DESKTOP: &str = "konnekta.desktop";
pub const EXTEND: &str = "konnekta.extend";
pub const SYSTEM_AUDIO: &str = "konnekta.systemaudio";

/// Righe fino a 64 KiB finché il computer non è associato, poi 1 MiB.
pub const MAX_UNPAIRED_LINE: usize = 64 * 1024;
pub const MAX_PAIRED_LINE: usize = 1024 * 1024;
pub const MAX_IDENTITY_LEN: usize = 16 * 1024;

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Packet {
    pub id: i64,
    #[serde(rename = "type")]
    pub packet_type: String,
    #[serde(default)]
    pub body: Map<String, Value>,
}

impl Packet {
    pub fn new(packet_type: &str, body: impl Serialize) -> Self {
        let body = match serde_json::to_value(body) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        };
        Self {
            id: now_millis(),
            packet_type: packet_type.to_owned(),
            body,
        }
    }

    pub fn to_line(&self) -> Vec<u8> {
        let mut v = serde_json::to_vec(self).expect("serializzazione del pacchetto");
        v.push(b'\n');
        v
    }

    pub fn from_line(line: &[u8]) -> Result<Self> {
        let t = line.strip_suffix(b"\n").unwrap_or(line);
        let t = t.strip_suffix(b"\r").unwrap_or(t);
        Ok(serde_json::from_slice(t)?)
    }

    pub fn body_as<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        Ok(serde_json::from_value(Value::Object(self.body.clone()))?)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    #[serde(rename = "deviceId")]
    pub device_id: String,
    #[serde(rename = "deviceName")]
    pub device_name: String,
    #[serde(rename = "deviceType", default)]
    pub device_type: String,
    #[serde(rename = "protocolVersion")]
    pub protocol_version: u32,
    #[serde(rename = "incomingCapabilities", default)]
    pub incoming_capabilities: Vec<String>,
    #[serde(rename = "outgoingCapabilities", default)]
    pub outgoing_capabilities: Vec<String>,
    #[serde(rename = "tcpPort", default, skip_serializing_if = "Option::is_none")]
    pub tcp_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(
        rename = "appVersion",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub app_version: Option<String>,
}

pub fn is_valid_device_id(id: &str) -> bool {
    (32..=38).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl Identity {
    pub fn validate(&self) -> Result<()> {
        if !is_valid_device_id(&self.device_id) {
            bail!("deviceId non valido");
        }
        let n = self.device_name.chars().count();
        if self.device_name.trim().is_empty()
            || n > 64
            || self.device_name.chars().any(char::is_control)
        {
            bail!("deviceName non valido");
        }
        if self.protocol_version != PROTOCOL_VERSION {
            bail!(
                "protocollo Konnekta {} non supportato",
                self.protocol_version
            );
        }
        Ok(())
    }
}

/// Le capacità che kerblam! annuncia: solo ciò che serve a fare da schermo.
pub fn capabilities() -> Vec<String> {
    [PING, DESKTOP, EXTEND, SYSTEM_AUDIO]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

pub fn identity_packet(id: &str, name: &str, tcp_port: u16, full: bool) -> Packet {
    let caps = if full { capabilities() } else { vec![] };
    Packet::new(
        IDENTITY,
        Identity {
            device_id: id.into(),
            device_name: name.into(),
            device_type: "tv".into(),
            protocol_version: PROTOCOL_VERSION,
            incoming_capabilities: caps.clone(),
            outgoing_capabilities: caps,
            tcp_port: Some(tcp_port),
            app: Some("kerblam!".into()),
            app_version: Some(env!("CARGO_PKG_VERSION").into()),
        },
    )
}

/// Legge una riga terminata da `\n`, rifiutando quelle più lunghe di `max`.
pub async fn read_line_limited<R: AsyncBufRead + Unpin>(
    r: &mut R,
    max: usize,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    loop {
        let buf = r.fill_buf().await?;
        if buf.is_empty() {
            return if out.is_empty() {
                Ok(None)
            } else {
                Err(std::io::ErrorKind::UnexpectedEof.into())
            };
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            out.extend_from_slice(&buf[..pos]);
            r.consume(pos + 1);
            if out.len() > max {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "riga troppo lunga",
                ));
            }
            return Ok(Some(out));
        }
        let n = buf.len();
        out.extend_from_slice(buf);
        r.consume(n);
        if out.len() > max {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "riga troppo lunga",
            ));
        }
    }
}

// --- Flussi ---------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StreamParams {
    #[serde(default)]
    pub codec: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: u32,
    #[serde(rename = "bitrateKbps", default)]
    pub bitrate_kbps: u32,
    #[serde(rename = "sampleRate", default)]
    pub sample_rate: u32,
    #[serde(default)]
    pub channels: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StreamMessage {
    /// request, offer, stop, keyframe, configure
    pub action: String,
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default)]
    pub params: StreamParams,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fix: Vec<String>,
}

pub const FRAME_AUDIO: u8 = 1;
pub const FRAME_VIDEO: u8 = 2;
pub const FRAME_CONTROL: u8 = 3;
const MAX_FRAME: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub kind: u8,
    pub flags: u8,
    pub seq: u32,
    pub pts_us: u64,
    pub data: Vec<u8>,
}

/// `u8 kind | u8 flags | u32 seq | u64 pts_us | u32 len | payload` (big endian).
/// `None` a fine flusso.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<Option<Frame>> {
    let mut hdr = [0u8; 18];
    match r.read_exact(&mut hdr).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    if !(1..=3).contains(&hdr[0]) {
        bail!("tipo di frame sconosciuto {}", hdr[0]);
    }
    let len = u32::from_be_bytes(hdr[14..18].try_into().unwrap()) as usize;
    if len > MAX_FRAME {
        bail!("frame troppo grande ({len} byte)");
    }
    let mut data = vec![0u8; len];
    r.read_exact(&mut data).await?;
    Ok(Some(Frame {
        kind: hdr[0],
        flags: hdr[1],
        seq: u32::from_be_bytes(hdr[2..6].try_into().unwrap()),
        pts_us: u64::from_be_bytes(hdr[6..14].try_into().unwrap()),
        data,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn frame_roundtrip() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let mut hdr = vec![2u8, 1];
        hdr.extend_from_slice(&7u32.to_be_bytes());
        hdr.extend_from_slice(&99u64.to_be_bytes());
        hdr.extend_from_slice(&3u32.to_be_bytes());
        hdr.extend_from_slice(b"nal");
        a.write_all(&hdr).await.unwrap();
        drop(a);
        let f = read_frame(&mut b).await.unwrap().unwrap();
        assert_eq!((f.kind, f.flags, f.seq, f.pts_us), (2, 1, 7, 99));
        assert_eq!(f.data, b"nal");
        assert!(read_frame(&mut b).await.unwrap().is_none());
    }

    #[test]
    fn identity_is_valid() {
        let p = identity_packet("0123456789abcdef0123456789abcdef", "kerblam!", 17160, true);
        let back = Packet::from_line(&p.to_line()).unwrap();
        let id: Identity = back.body_as().unwrap();
        id.validate().unwrap();
        assert_eq!(id.device_type, "tv");
        assert!(id.incoming_capabilities.iter().any(|c| c == DESKTOP));
    }

    #[test]
    fn stream_message_wire_format() {
        let m = StreamMessage {
            action: "request".into(),
            session: "abc".into(),
            port: None,
            params: StreamParams {
                codec: "h264".into(),
                height: 1080,
                ..Default::default()
            },
            reason: None,
            missing: vec![],
            fix: vec![],
        };
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["action"], "request");
        assert_eq!(v["params"]["height"], 1080);
        assert!(v.get("port").is_none());
    }
}
