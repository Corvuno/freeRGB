mod resource {
    include!("../../packaging/windows/app-resource.rs");
}

/// Embeds every shared JSON catalogue as `(tag, contents)`.
fn embed_locales() {
    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"))
        .join("../freergb-gui/locales");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("read locales")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    let mut out = String::from("pub const LOCALES: &[(&str, &str)] = &[\n");
    for path in files {
        let tag = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("utf-8 name");
        out += &format!(
            "    ({tag:?}, include_str!({:?})),\n",
            path.display().to_string()
        );
    }
    out += "];\n";
    let target =
        std::path::Path::new(&std::env::var("OUT_DIR").expect("out dir")).join("locales.rs");
    std::fs::write(target, out).expect("write locales.rs");
}

fn main() {
    resource::main();
    embed_locales();
    // Theme, controls and icons are shared with the installer (crates/freergb-ui).
    let shared = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"))
        .join("../freergb-ui/ui");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_library_paths([("freergb".to_owned(), shared)].into());
    slint_build::compile_with_config("ui/app.slint", config).expect("compile ui/app.slint");
}
