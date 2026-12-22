fn main() {
    println!("cargo:rerun-if-env-changed=APP_VERSION");
    // element information lets the tests find controls; the release build does without
    let debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    let cfg = slint_build::CompilerConfiguration::new()
        .with_style("material".into())
        .with_debug_info(debug);
    slint_build::compile_with_config("ui/main.slint", cfg).expect("ui/main.slint");
}
