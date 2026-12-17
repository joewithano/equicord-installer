fn main() {
    // The icon baked into the app (window, header, tray): assets/icon.png unless EQI_ICON_PNG is set.
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let png = std::env::var("EQI_ICON_PNG").unwrap_or_else(|_| format!("{dir}/assets/icon.png"));
    println!("cargo:rerun-if-env-changed=EQI_ICON_PNG");
    println!("cargo:rerun-if-changed={png}");
    println!("cargo:rustc-env=EQI_ICON_PNG={png}");
    // equicord-inject.exe built from Equicord-2's source (GPL-3.0), shipped inside the app.
    let inj = std::env::var("EQI_INJECTOR").unwrap_or_else(|_| format!("{dir}/assets/equicord-inject.exe"));
    println!("cargo:rerun-if-env-changed=EQI_INJECTOR");
    println!("cargo:rerun-if-changed={inj}");
    println!("cargo:rustc-env=EQI_INJECTOR={inj}");

    // Embed the exe icon and version info for Windows builds.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let icon = std::env::var("EQI_ICON").unwrap_or_else(|_| "assets/icon.ico".into());
        println!("cargo:rerun-if-env-changed=EQI_ICON");
        println!("cargo:rerun-if-changed={icon}");
        let mut res = winresource::WindowsResource::new();
        res.set_icon(&icon)
            .set("ProductName", "Equicord Installer")
            .set("FileDescription", "Equicord Installer (unofficial)")
            .set("CompanyName", "")
            .set("LegalCopyright", "");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't embed the icon: {e}");
        }
    }
}
