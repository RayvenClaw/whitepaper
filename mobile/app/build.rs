fn main() {
    println!("cargo:rerun-if-env-changed=APP_VERSION");
    println!("cargo:rerun-if-env-changed=SOURCE_URL");
    // element information lets the tests find controls; the release build does without
    let debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    let cfg = slint_build::CompilerConfiguration::new()
        .with_style("material".into())
        .with_debug_info(debug);
    slint_build::compile_with_config("ui/main.slint", cfg).expect("ui/main.slint");

    // the licences of what is in the app: ../build-apk.sh collects them, and nobody needs them in a test
    println!("cargo:rerun-if-env-changed=NOTICES");
    let notices = match std::env::var("NOTICES") {
        Ok(f) => {
            println!("cargo:rerun-if-changed={f}");
            std::fs::read_to_string(&f).expect("the file NOTICES names")
        }
        Err(_) => {
            "This build was made without the notices of the works in it (see notices.py).".into()
        }
    };
    let out = std::env::var("OUT_DIR").unwrap();
    std::fs::write(std::path::Path::new(&out).join("notices.txt"), notices).unwrap();
}
