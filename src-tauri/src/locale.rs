use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
struct LocaleFile {
    locale: String,
}

fn locale_path() -> Result<PathBuf, String> {
    let mut dir = dirs::config_dir().ok_or_else(|| "config directory not found".to_string())?;
    dir.push("Dripper");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("locale.json"))
}

fn normalize_locale(value: &str) -> String {
    match value {
        "ko" => "ko".into(),
        _ => "en".into(),
    }
}

#[tauri::command]
pub fn locale_get() -> Result<String, String> {
    let path = locale_path()?;
    let body = match fs::read_to_string(path) {
        Ok(body) => body,
        Err(_) => return Ok("en".into()),
    };
    let parsed: LocaleFile = serde_json::from_str(&body).unwrap_or(LocaleFile {
        locale: "en".into(),
    });
    Ok(normalize_locale(&parsed.locale))
}

#[tauri::command]
pub fn locale_set(locale: String) -> Result<String, String> {
    let locale = normalize_locale(&locale);
    let body = serde_json::to_string_pretty(&LocaleFile {
        locale: locale.clone(),
    })
    .map_err(|e| e.to_string())?;
    fs::write(locale_path()?, body).map_err(|e| e.to_string())?;
    Ok(locale)
}
