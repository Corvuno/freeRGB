mod resource {
    include!("../../packaging/windows/app-resource.rs");
}

fn main() {
    resource::main();
    // `@freergb/…` is the app's own design kit; the setup never copies it.
    let kit = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"))
        .join("../freergb-ui/ui");
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_library_paths([("freergb".to_string(), kit)].into());
    slint_build::compile_with_config("ui/setup.slint", config).expect("compile ui/setup.slint");
}
