//! Gives the Windows program its icon, its description and its manifest.
fn main() {
    println!("cargo:rerun-if-changed=assets");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resources = winresource::WindowsResource::new();
        resources.set_icon("assets/Pspsps.ico").set_manifest_file("assets/app.manifest").set("ProductName", "Pspsps").set("FileDescription", "Pspsps");
        if let Err(e) = resources.compile() {
            println!("cargo:warning=The icon couldn't be added: {e}");
        }
    }
}
