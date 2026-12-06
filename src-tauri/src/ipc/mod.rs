pub mod app;
pub mod fs;
pub mod project;
pub mod locale;
pub mod settings;
pub mod writer;
pub mod export;
pub mod pty;
pub mod session;
pub mod claude_status;
pub mod harness;
pub mod harness_parser;
pub mod harness_paths;
pub mod history;
pub mod claude;
pub mod cursor;
pub mod claude_md;
pub mod cli;
pub mod headless;
pub mod maestro;
pub mod scaffold;
pub mod remote;
pub mod integrations;

use crate::core::Registry;

pub fn registry() -> Registry {
    let mut r = Registry::default();
    app::register(&mut r);
    fs::register(&mut r);
    project::register(&mut r);
    locale::register(&mut r);
    settings::register(&mut r);
    writer::register(&mut r);
    export::register(&mut r);
    pty::register(&mut r);
    session::register(&mut r);
    claude_status::register(&mut r);
    harness::register(&mut r);
    history::register(&mut r);
    claude::register(&mut r);
    cursor::register(&mut r);
    claude_md::register(&mut r);
    cli::register(&mut r);
    maestro::register(&mut r);
    scaffold::register(&mut r);
    remote::register(&mut r);
    integrations::register(&mut r);
    r
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    // Every channel the renderer can invoke (src/tauri/api.ts is the Electron
    // preload verbatim) must have a handler, except ones the shim serves
    // locally in the webview.
    #[test]
    fn every_renderer_channel_has_a_handler() {
        let api = include_str!("../../../src/tauri/api.ts");
        let re = regex::Regex::new(r#"ipcRenderer\s*\.invoke\(\s*["'`]([^"'`$]+)["'`]"#).unwrap();
        let wanted: BTreeSet<&str> = re.captures_iter(api).map(|c| c.get(1).unwrap().as_str()).collect();
        let local = ["export:ppt"];
        let have: BTreeSet<&str> = super::registry().channels().into_iter().collect();
        let missing: Vec<_> = wanted
            .iter()
            .filter(|c| !have.contains(*c) && !local.contains(c))
            .collect();
        assert!(wanted.len() > 90, "parsed only {} channels", wanted.len());
        assert!(missing.is_empty(), "no Rust handler for: {missing:?}");
    }
}
