use base64::Engine;

use crate::core::{arg, err, ok, Registry};
use crate::ipc::app::dialog;

// The deck is built by pptxgenjs in the webview (src/tauri/exportPpt.ts, the
// Electron export-ppt.ts verbatim) — there is no Rust equivalent. The shim
// routes "export:ppt" there and sends the finished bytes here to save.
pub fn register(r: &mut Registry) {
    r.add("export:ppt_save", |app, args| async move {
        let default_name: String = arg(&args, 0)?;
        let b64: String = arg(&args, 1)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(err)?;
        let Some(file) = dialog(&app)
            .set_file_name(&default_name)
            .add_filter("PowerPoint", &["pptx"])
            .save_file()
            .await
        else {
            return ok(serde_json::Value::Null);
        };
        tokio::fs::write(file.path(), bytes).await.map_err(err)?;
        ok(file.path().to_string_lossy())
    });
}
