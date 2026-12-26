fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        println!("cargo:rerun-if-changed=assets/icon.ico");
        res.compile().expect("Windows icon resource");
    }
}
