#![windows_subsystem = "windows"]

fn main() {
    // Isolate the profile and single-instance endpoint before starting any threads.
    let Some(home) = std::env::current_exe().ok().and_then(|file| file.parent().map(|p| p.join("Luce Profile"))) else {return};
    if std::fs::create_dir_all(&home).is_err() {return;}
    unsafe {
        std::env::set_var("RUSTYFILES_CONFIG_DIR", home);
        std::env::set_var("RUSTYFILES_NO_DOCK", "1");
    }
    rf_app::main();
    rf_app::end_after_pdf(0);
}
