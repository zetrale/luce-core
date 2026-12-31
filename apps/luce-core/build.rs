#[cfg(feature = "portable")]
#[path = "src/version_info.rs"]
mod version_info;

fn main() {
    #[cfg(feature = "portable")]
    {
        println!("cargo:rerun-if-env-changed=LUCE_EXPLORER_DIR");
        let dir = std::env::var_os("LUCE_EXPLORER_DIR")
            .expect("Use Build-Portable.ps1 -ExplorerDir <path> to build with Explorer");
        bundle(std::path::Path::new(&dir));
    }
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon.ico");
        res.set("FileDescription", "Luce Core");
        res.set("ProductName", "Luce Core");
        res.set("OriginalFilename", "luce-core.exe");
        #[cfg(feature = "portable")]
        res.set(
            "Comments",
            concat!("Luce Portable ", env!("CARGO_PKG_VERSION")),
        );
        println!("cargo:rerun-if-changed=Cargo.toml");
        println!("cargo:rerun-if-changed=../../assets/icon.ico");
        res.compile().expect("Windows icon resource");
    }
}

#[cfg(feature = "portable")]
fn bundle(dir: &std::path::Path) {
    use std::{fs, io::Write};
    let explorer = dir.join("Luce Explorer.exe");
    assert!(
        version_info::matches_field(
            &explorer,
            r"\StringFileInfo\041F04B0\ProductName",
            "Luce Explorer"
        ) && version_info::matches_field(
            &explorer,
            r"\StringFileInfo\041F04B0\ProductVersion",
            env!("CARGO_PKG_VERSION")
        ),
        "Expected Luce Explorer {}. Run Build-Portable.ps1 to build both applications.",
        env!("CARGO_PKG_VERSION")
    );
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for name in ["Luce Explorer.exe", "LICENSE", "THIRD-PARTY-NOTICES.md"] {
        let path = dir.join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        let data = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if name.ends_with(".exe") {
            assert!(data.starts_with(b"MZ"), "Invalid Explorer executable");
            let hash = ring::digest::digest(&ring::digest::SHA256, &data);
            fs::write(out.join("explorer.sha256"), hash.as_ref()).unwrap();
            let file = fs::File::create(out.join("explorer.gz")).unwrap();
            let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
            encoder.write_all(&data).unwrap();
            encoder.finish().unwrap();
        } else {
            fs::write(out.join(name), data).unwrap();
        }
    }
    println!("cargo:rustc-cfg=bundled_explorer");
}
