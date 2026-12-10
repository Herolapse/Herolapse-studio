use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilterPreset {
    pub name: String,
    pub start_time: String,
    pub end_time: String,
    pub allowed_days: Vec<u8>,
    pub min_ev: f64,
    pub max_ev: f64,
    pub exclude_blur: bool,
    pub sharpness_threshold: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    pub language: String,
    pub last_source_dir: Option<String>,
    pub last_dest_dir: Option<String>,
    pub fast_nas_mode: bool,
    pub presets: Vec<FilterPreset>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: "en".to_string(),
            last_source_dir: None,
            last_dest_dir: None,
            fast_nas_mode: false,
            presets: Vec::new(),
        }
    }
}

impl AppSettings {
    pub fn load_from_path(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        serde_json::from_str(&raw)
            .map_err(|e| AppError::InvalidInput(format!("invalid settings JSON: {e}")))
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| AppError::InvalidInput(format!("failed to serialize settings: {e}")))?;
        fs::write(path, json)?;
        Ok(())
    }

    pub fn upsert_preset(&mut self, mut preset: FilterPreset) -> Result<()> {
        let trimmed = preset.name.trim().to_string();
        if trimmed.is_empty() {
            return Err(AppError::InvalidInput(
                "preset name must not be empty".into(),
            ));
        }
        preset.name = trimmed;
        if let Some(existing) = self.presets.iter_mut().find(|p| p.name == preset.name) {
            *existing = preset;
        } else {
            self.presets.push(preset);
        }
        Ok(())
    }

    pub fn delete_preset(&mut self, name: &str) -> bool {
        let before = self.presets.len();
        self.presets.retain(|p| p.name != name);
        self.presets.len() < before
    }
}

pub fn default_settings_path() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata)
                .join("herolapse-studio")
                .join("settings.json");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg)
                .join("herolapse-studio")
                .join("settings.json");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".config")
            .join("herolapse-studio")
            .join("settings.json");
    }
    PathBuf::from("herolapse_settings.json")
}
