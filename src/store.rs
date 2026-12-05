//! Dati persistenti: l'identità di kerblam!, i computer associati e le scelte
//! fatte dal menu (nome, fps, per quanto ricordare un computer).

use crate::crypto::LocalIdentity;
use crate::ui::FpsMode;
use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct IdentityFile {
    device_id: String,
    certificate: String,
    key: String,
}

pub fn load_or_create_identity(dir: &Path) -> Result<LocalIdentity> {
    let path = dir.join("identity.json");
    if let Ok(s) = std::fs::read_to_string(&path) {
        let f: IdentityFile = serde_json::from_str(&s).context("identity.json non valido")?;
        let id = LocalIdentity {
            device_id: f.device_id,
            cert_der: B64.decode(f.certificate)?,
            key_der: B64.decode(f.key)?,
        };
        id.check()?;
        return Ok(id);
    }
    let id = LocalIdentity::generate()?;
    let f = IdentityFile {
        device_id: id.device_id.clone(),
        certificate: B64.encode(&id.cert_der),
        key: B64.encode(&id.key_der),
    };
    write_private(&path, &serde_json::to_vec_pretty(&f)?)?;
    tracing::info!(device = %id.device_id, "nuova identità creata");
    Ok(id)
}

/// Un computer associato.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trusted {
    pub name: String,
    /// Certificato fissato (DER in base64).
    pub certificate: String,
    #[serde(default)]
    pub last_address: Option<IpAddr>,
    #[serde(default)]
    pub last_port: Option<u16>,
    /// Permessi della coppia, sincronizzati con Konnekta.
    #[serde(default)]
    pub permissions: BTreeSet<String>,
    #[serde(default)]
    pub permissions_changed_at: i64,
    /// Quando si è scollegato (ms dal 1970); `None` mentre è collegato.
    /// Passato il tempo scelto con "Ricorda" viene dimenticato.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disconnected_at: Option<i64>,
}

impl Trusted {
    pub fn cert_der(&self) -> Vec<u8> {
        B64.decode(&self.certificate).unwrap_or_default()
    }
}

pub struct Store {
    path: PathBuf,
    pub devices: BTreeMap<String, Trusted>,
}

impl Store {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("trusted.json");
        let devices = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self { path, devices }
    }

    pub fn get(&self, id: &str) -> Option<&Trusted> {
        self.devices.get(id)
    }

    pub fn pin(&mut self, id: &str, name: &str, cert: &[u8], addr: IpAddr, port: Option<u16>) {
        self.devices.insert(
            id.to_owned(),
            Trusted {
                name: name.to_owned(),
                certificate: B64.encode(cert),
                last_address: Some(addr),
                last_port: port,
                permissions: BTreeSet::new(),
                permissions_changed_at: 0,
                disconnected_at: None,
            },
        );
        self.save();
    }

    pub fn remove(&mut self, id: &str) {
        if self.devices.remove(id).is_some() {
            self.save();
        }
    }

    /// Dimentica tutti i computer; restituisce i nomi.
    pub fn remove_all(&mut self) -> Vec<String> {
        let names = self.devices.values().map(|d| d.name.clone()).collect();
        if !self.devices.is_empty() {
            self.devices.clear();
            self.save();
        }
        names
    }

    /// Chi non ha ancora un'ora di scollegamento (per esempio dopo una
    /// chiusura improvvisa) la prende adesso.
    pub fn mark_all_disconnected(&mut self, now: i64) {
        let mut changed = false;
        for d in self.devices.values_mut() {
            if d.disconnected_at.is_none() {
                d.disconnected_at = Some(now);
                changed = true;
            }
        }
        if changed {
            self.save();
        }
    }

    /// Dimentica i computer scollegati da più di `max_ms`; restituisce i nomi.
    pub fn forget_expired(&mut self, max_ms: i64, now: i64) -> Vec<String> {
        let expired: Vec<String> = self
            .devices
            .iter()
            .filter(|(_, d)| d.disconnected_at.is_some_and(|t| now - t >= max_ms))
            .map(|(id, _)| id.clone())
            .collect();
        let names = expired
            .iter()
            .filter_map(|id| self.devices.remove(id).map(|d| d.name))
            .collect();
        if !expired.is_empty() {
            self.save();
        }
        names
    }

    pub fn update(&mut self, id: &str, f: impl FnOnce(&mut Trusted)) {
        if let Some(d) = self.devices.get_mut(id) {
            f(d);
            self.save();
        }
    }

    fn save(&self) {
        match serde_json::to_vec_pretty(&self.devices) {
            Ok(data) => {
                if let Err(e) = write_private(&self.path, &data) {
                    tracing::warn!("impossibile salvare {}: {e:#}", self.path.display());
                }
            }
            Err(e) => tracing::warn!("impossibile serializzare i dispositivi: {e}"),
        }
    }
}

/// Per quanto ricordare un computer dopo che si è scollegato: passato questo
/// tempo serve di nuovo il codice di associazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Remember {
    #[serde(rename = "5")]
    M5,
    #[default]
    #[serde(rename = "10")]
    M10,
    #[serde(rename = "30")]
    M30,
    #[serde(rename = "60")]
    M60,
    #[serde(rename = "sempre")]
    Always,
}

impl Remember {
    /// Per `--remember`: minuti (5, 10, 30, 60) oppure `sempre`.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_lowercase().as_str() {
            "sempre" | "always" | "mai" | "never" | "0" => Ok(Self::Always),
            "5" => Ok(Self::M5),
            "10" => Ok(Self::M10),
            "30" => Ok(Self::M30),
            "60" | "1h" => Ok(Self::M60),
            _ => Err("valori ammessi: 5, 10, 30, 60, sempre".into()),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::M5 => Self::M10,
            Self::M10 => Self::M30,
            Self::M30 => Self::M60,
            Self::M60 => Self::Always,
            Self::Always => Self::M5,
        }
    }

    /// `None`: non dimenticare mai.
    pub fn millis(self) -> Option<i64> {
        let min = match self {
            Self::M5 => 5,
            Self::M10 => 10,
            Self::M30 => 30,
            Self::M60 => 60,
            Self::Always => return None,
        };
        Some(min * 60 * 1000)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::M5 => "Ricorda 5 min",
            Self::M10 => "Ricorda 10 min",
            Self::M30 => "Ricorda 30 min",
            Self::M60 => "Ricorda 1 ora",
            Self::Always => "Ricorda sempre",
        }
    }
}

/// Le scelte fatte dal menu, ricordate alla prossima apertura.
#[derive(Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<FpsMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remember: Option<Remember>,
}

pub fn load_settings(dir: &Path) -> Settings {
    std::fs::read_to_string(dir.join("settings.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Cambia una scelta e la salva.
pub fn update_settings(dir: &Path, f: impl FnOnce(&mut Settings)) {
    let mut s = load_settings(dir);
    f(&mut s);
    let path = dir.join("settings.json");
    let r = serde_json::to_vec_pretty(&s)
        .map_err(anyhow::Error::from)
        .and_then(|data| write_private(&path, &data));
    if let Err(e) = r {
        tracing::warn!("impossibile salvare {}: {e:#}", path.display());
    }
}

/// Nome di partenza: `kerblam-` e quattro cifre a caso, per distinguere più
/// schermi sulla stessa rete.
pub fn random_name() -> String {
    format!("kerblam-{:04}", rand::thread_rng().gen_range(0..10_000))
}

/// Da 1 a 64 caratteri, senza caratteri di controllo (regole di Konnekta).
pub fn valid_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && n.chars().count() <= 64 && !n.chars().any(char::is_control)
}

fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_names() {
        let n = random_name();
        assert!(valid_name(&n));
        assert_eq!(n.len(), "kerblam-0000".len());
        assert!(n["kerblam-".len()..].chars().all(|c| c.is_ascii_digit()));
        assert!(!valid_name("   "));
        assert!(!valid_name(&"x".repeat(65)));
    }

    #[test]
    fn forget_after_disconnect() {
        let dir = std::env::temp_dir().join(format!("kerblam-test-{}", random_name()));
        let mut s = Store::load(&dir);
        let ip: IpAddr = "10.0.0.2".parse().unwrap();
        s.pin("a", "PC", b"cert", ip, Some(17160));
        s.pin("b", "Portatile", b"cert", ip, None);
        // Collegati: mai dimenticati.
        assert!(s.forget_expired(0, 1_000_000).is_empty());
        s.update("a", |d| d.disconnected_at = Some(1_000));
        s.mark_all_disconnected(500_000);
        assert_eq!(s.get("a").unwrap().disconnected_at, Some(1_000));
        assert_eq!(s.forget_expired(600_000, 601_000), vec!["PC".to_string()]);
        assert!(s.get("b").is_some());
        // Ricaricato dal disco.
        let s = Store::load(&dir);
        assert!(s.get("a").is_none() && s.get("b").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remember_options() {
        assert_eq!(Remember::parse("sempre"), Ok(Remember::Always));
        assert_eq!(Remember::parse("5"), Ok(Remember::M5));
        assert!(Remember::parse("7").is_err());
        assert_eq!(Remember::default().millis(), Some(600_000));
        let mut r = Remember::M5;
        for _ in 0..5 {
            r = r.next();
        }
        assert_eq!(r, Remember::M5);
        assert_eq!(
            serde_json::to_string(&Remember::Always).unwrap(),
            "\"sempre\""
        );
    }
}
