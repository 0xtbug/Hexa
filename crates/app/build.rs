//! Puts the Hexa icon and version details into the Windows executable.

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/hexa.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../packaging/hexa.ico")
        .set("ProductName", "Hexa")
        .set("FileDescription", "Hexa SSH client")
        .set("CompanyName", "0xtbug")
        .set("LegalCopyright", "Copyright (c) 0xtbug. Apache-2.0.");
    if let Err(err) = res.compile() {
        // A missing resource compiler only costs the icon, not the build.
        println!("cargo:warning=could not embed the Windows icon: {err}");
    }
}
