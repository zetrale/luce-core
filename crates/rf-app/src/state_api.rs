//! Console output for copy and conversion commands.
#[cfg(windows)]
pub(crate) fn write_out(text: &str) -> bool {
    use std::io::Write;
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> isize;
        fn AttachConsole(pid: u32) -> i32;
    }
    const STD_OUTPUT: u32 = -11i32 as u32;
    const PARENT: u32 = u32::MAX;
    let redirected = unsafe { GetStdHandle(STD_OUTPUT) };
    if redirected != 0 && redirected != -1 {
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{text}");
        let _ = out.flush();
        return true;
    }
    if unsafe { AttachConsole(PARENT) } != 0
        && let Ok(mut con) = std::fs::OpenOptions::new().write(true).open("CONOUT$")
    {
        return writeln!(con, "{text}").is_ok();
    }
    false
}

#[cfg(not(windows))]
pub(crate) fn write_out(text: &str) -> bool {
    use std::io::Write;
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
    true
}
