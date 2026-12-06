use std::path::{Path, PathBuf};

use serde_json::Value;
use tauri::AppHandle;

use crate::core::{arg, err, ok, user_data, Registry};

fn is_locale(v: &str) -> bool {
    v == "en" || v == "ko"
}

fn locale_path(app: &AppHandle) -> PathBuf {
    user_data(app).join("locale.json")
}

fn read_locale_at(p: &Path) -> String {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("locale").and_then(Value::as_str).map(String::from))
        .filter(|l| is_locale(l))
        .unwrap_or_else(|| "en".into())
}

fn write_locale_at(p: &Path, locale: &str) -> Result<(), String> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    std::fs::write(p, serde_json::json!({ "locale": locale }).to_string()).map_err(err)
}

pub fn read_locale(app: &AppHandle) -> String {
    read_locale_at(&locale_path(app))
}

pub fn register(r: &mut Registry) {
    r.add("locale:get", |app, _args| async move { ok(read_locale(&app)) });
    r.add("locale:set", |app, args| async move {
        let value: Value = arg(&args, 0)?;
        match value.as_str().filter(|s| is_locale(s)) {
            Some(l) => {
                write_locale_at(&locale_path(&app), l)?;
                ok(l)
            }
            None => {
                let shown = value.as_str().map_or_else(|| value.to_string(), String::from);
                Err(format!("invalid locale: {shown}"))
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_fallback() {
        let d = std::env::temp_dir().join(format!("dripper-locale-{}", uuid::Uuid::new_v4()));
        let p = d.join("locale.json");
        assert_eq!(read_locale_at(&p), "en");
        write_locale_at(&p, "ko").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), r#"{"locale":"ko"}"#);
        assert_eq!(read_locale_at(&p), "ko");
        std::fs::write(&p, r#"{"locale":"fr"}"#).unwrap();
        assert_eq!(read_locale_at(&p), "en");
    }
}
