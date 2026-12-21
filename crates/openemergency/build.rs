// Embed the icon and version info into OpenEmergency.exe on Windows.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "OpenEmergency");
        res.set("FileDescription", "OpenEmergency launcher and model viewer");
        if let Err(e) = res.compile() {
            // Don't fail the build over an icon.
            println!("cargo:warning=could not embed Windows icon: {e}");
        }
    }
}
