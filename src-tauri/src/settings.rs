use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

const KEYRING_SERVICE: &str = "com.ckd.read-lite";
const KEYRING_ACCOUNT: &str = "openai_api_key";

/// Persistent user configuration (non-secret fields saved to JSON; API key stored in OS keyring).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub api_base_url: String,
    pub model_id: String,
    pub target_language: String,
    pub auto_select_enabled: bool,
    pub trigger_delay_ms: u64,
    pub global_shortcut: String,
    /// Optional extra sensitive app process names excluded from capture.
    #[serde(default)]
    pub excluded_apps: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            api_base_url: "https://api.openai.com/v1".to_string(),
            model_id: "gpt-4o-mini".to_string(),
            target_language: "Simplified Chinese".to_string(),
            auto_select_enabled: true,
            trigger_delay_ms: 220,
            global_shortcut: "Alt+Q".to_string(),
            excluded_apps: Vec::new(),
        }
    }
}

/// DTO returned to frontend (includes API key loaded from OS keyring).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettingsWithSecret {
    #[serde(flatten)]
    pub settings: AppSettings,
    pub api_key: String,
}

fn settings_file_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("failed to resolve app config dir: {e}"))?;
    fs::create_dir_all(&dir).map_err(|e| format!("failed to create config dir: {e}"))?;
    Ok(dir.join("settings.json"))
}

pub fn load_settings(app: &AppHandle) -> AppSettings {
    let Ok(path) = settings_file_path(app) else {
        return AppSettings::default();
    };
    let Ok(raw) = fs::read_to_string(&path) else {
        return AppSettings::default();
    };
    serde_json::from_str::<AppSettings>(&raw).unwrap_or_default()
}

pub fn save_settings(app: &AppHandle, settings: &AppSettings) -> Result<(), String> {
    let path = settings_file_path(app)?;
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("failed to serialize settings: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("failed to write settings: {e}"))
}

pub fn load_api_key() -> String {
    let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT) else {
        return String::new();
    };
    entry.get_password().unwrap_or_default()
}

pub fn save_api_key(api_key: &str) -> Result<(), String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
        .map_err(|e| format!("keyring init error: {e}"))?;
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        // Ignore NoEntry when deleting an already-empty key.
        let _ = entry.delete_credential();
        Ok(())
    } else {
        entry
            .set_password(trimmed)
            .map_err(|e| format!("failed to store API key in OS keyring: {e}"))
    }
}
