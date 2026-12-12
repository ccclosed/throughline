fn main() {
    println!("cargo::rustc-check-cfg=cfg(desktop)");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if matches!(target_os.as_str(), "linux" | "macos" | "windows") {
        println!("cargo::rustc-cfg=desktop");
    }
}
