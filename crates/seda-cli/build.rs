//! Embeds the Windows icon, version resource and application manifest into the sEDA
//! binaries (Windows hosts only; other platforms build without resources).

fn main() {
    println!("cargo:rerun-if-changed=assets/seda.ico");
    println!("cargo:rerun-if-changed=assets/seda.manifest");
    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/seda.ico");
            res.set_manifest_file("assets/seda.manifest");
            res.set("ProductName", "sEDA");
            res.set("FileDescription", "sEDA - AI-first schematic, BOM and PCB CAD editor");
            res.set("CompanyName", "sEDA");
            res.set("LegalCopyright", "MIT License");
            res.set("FileVersion", env!("CARGO_PKG_VERSION"));
            res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
            if let Err(e) = res.compile() {
                println!("cargo:warning=Windows resource compilation failed: {e}");
            }
        }
    }
}
