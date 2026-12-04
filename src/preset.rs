//! JSON preset save/load for LobotomyOS configurations.
//!
//! By default, saving a preset strips the local account password so presets can
//! be safely shared, backed up, or committed without leaking credentials.

use crate::config::LobotomyConfig;
use crate::APP_VERSION;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use thiserror::Error;

pub const PRESET_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetFile {
    pub schema_version: u32,
    #[serde(default)]
    pub app_version: String,
    pub config: LobotomyConfig,
}

#[derive(Debug, Error)]
pub enum PresetError {
    #[error("Unsupported preset schema version {0} (expected {PRESET_SCHEMA_VERSION}).")]
    UnsupportedSchemaVersion(u32),

    #[error("Failed to read/write preset file: {0}")]
    Io(#[from] std::io::Error),

    #[error("Invalid preset JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Serialize a `LobotomyConfig` into pretty-printed JSON.
///
/// Unless `include_password` is `true`, the password field is cleared before serialization.
pub fn serialize_preset(
    config: &LobotomyConfig,
    include_password: bool,
) -> Result<String, PresetError> {
    let mut cfg = config.clone();
    if !include_password {
        cfg.password.clear();
    }

    let preset = PresetFile {
        schema_version: PRESET_SCHEMA_VERSION,
        app_version: APP_VERSION.to_string(),
        config: cfg,
    };

    let mut json = serde_json::to_string_pretty(&preset)?;
    json.push('\n');
    Ok(json)
}

/// Parse a `LobotomyConfig` from a JSON preset string.
pub fn deserialize_preset(json: &str) -> Result<LobotomyConfig, PresetError> {
    let preset: PresetFile = serde_json::from_str(json)?;
    if preset.schema_version != PRESET_SCHEMA_VERSION {
        return Err(PresetError::UnsupportedSchemaVersion(preset.schema_version));
    }
    Ok(preset.config)
}

/// Write a `LobotomyConfig` preset to disk. Passwords are excluded unless `include_password` is `true`.
pub fn save_preset(
    path: &Path,
    config: &LobotomyConfig,
    include_password: bool,
) -> Result<(), PresetError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let json = serialize_preset(config, include_password)?;
    fs::write(path, json)?;
    Ok(())
}

/// Load a `LobotomyConfig` preset from a JSON file on disk.
pub fn load_preset(path: &Path) -> Result<LobotomyConfig, PresetError> {
    let content = fs::read_to_string(path)?;
    deserialize_preset(&content)
}

/// Apply a loaded preset on top of the current configuration.
///
/// Presets are saved without the password by default, so a preset with an empty password
/// keeps the password already entered instead of silently clearing it. Returns the merged
/// configuration and whether the current password was kept.
pub fn apply_loaded_preset(
    current: &LobotomyConfig,
    mut loaded: LobotomyConfig,
) -> (LobotomyConfig, bool) {
    let kept_password = loaded.password.is_empty() && !current.password.is_empty();
    if kept_password {
        loaded.password = current.password.clone();
    }
    (loaded, kept_password)
}
