//! Enable Explorer handoff only after the current user's background startup entry is written.
pub const BACKGROUND_ARG: &str = "--background";

pub fn transition<E>(
    was_enabled: bool,
    requested: bool,
    background: bool,
    register: impl FnOnce(&[&str]) -> Result<(), E>,
) -> Result<(bool, bool), E> {
    if requested && !was_enabled {
        register(&[BACKGROUND_ARG])?;
        return Ok((true, true));
    }
    // Turning off background mode also stops the watcher. Turning off the
    // watcher alone leaves independent tray and Windows startup choices alone.
    Ok((requested && background, background))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_requires_silent_startup_even_if_the_tray_is_already_on() {
        for tray in [false, true] {
            let mut calls = 0;
            let result = transition(false, true, tray, |args| {
                calls += 1;
                assert_eq!(args, ["--background"]);
                Ok::<_, ()>(())
            });
            assert_eq!(result, Ok((true, true)));
            assert_eq!(calls, 1);
        }
    }

    #[test]
    fn failed_registration_aborts_activation() {
        assert_eq!(transition(false, true, false, |_| Err("denied")), Err("denied"));
    }

    #[test]
    fn no_startup_write_on_idle_disable_or_tray_exit() {
        let no_write = |_: &[&str]| -> Result<(), ()> { panic!("unexpected startup write") };
        assert_eq!(transition(false, false, false, no_write), Ok((false, false)));
        assert_eq!(transition(true, true, true, no_write), Ok((true, true)));
        assert_eq!(transition(true, false, true, no_write), Ok((false, true)));
        assert_eq!(transition(true, true, false, no_write), Ok((false, false)));
    }
}
