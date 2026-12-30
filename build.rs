fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("FileDescription", "Luce Core");
        res.set("ProductName", "Luce Core");
        res.set("OriginalFilename", "luce-core.exe");
        println!("cargo:rerun-if-changed=Cargo.toml");
        println!("cargo:rerun-if-changed=assets/icon.ico");
        res.compile().expect("Windows icon resource");
    }
}
