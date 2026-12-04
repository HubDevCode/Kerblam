//! Dati persistenti: l'identità di kerblam! e i computer associati.

use crate::crypto::LocalIdentity;
use crate::ui::FpsMode;
use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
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
            },
        );
        self.save();
    }

    pub fn remove(&mut self, id: &str) {
        if self.devices.remove(id).is_some() {
            self.save();
        }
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

/// Le scelte fatte dal menu, ricordate alla prossima apertura.
#[derive(Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    fps: Option<FpsMode>,
}

fn load_settings(dir: &Path) -> Settings {
    std::fs::read_to_string(dir.join("settings.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Gli fps scelti l'ultima volta dal menu, se ci sono.
pub fn load_fps(dir: &Path) -> Option<FpsMode> {
    load_settings(dir).fps
}

pub fn save_fps(dir: &Path, fps: FpsMode) {
    let mut s = load_settings(dir);
    s.fps = Some(fps);
    let path = dir.join("settings.json");
    let r = serde_json::to_vec_pretty(&s)
        .map_err(anyhow::Error::from)
        .and_then(|data| write_private(&path, &data));
    if let Err(e) = r {
        tracing::warn!("impossibile salvare {}: {e:#}", path.display());
    }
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
