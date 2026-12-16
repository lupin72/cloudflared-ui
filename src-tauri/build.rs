fn main() {
    println!("cargo:rerun-if-changed=src/recovery.m");
    cc::Build::new()
        .file("src/recovery.m")
        .flag("-fobjc-arc")
        .compile("recovery");
    println!("cargo:rustc-link-lib=framework=Network");
    println!("cargo:rustc-link-lib=framework=UserNotifications");
    tauri_build::build()
}
