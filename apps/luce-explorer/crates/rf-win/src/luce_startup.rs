//! Effective HKCU Run state, shared by Luce Core and Explorer.
use rf_startup::{approved, model::Approval};
use windows_registry::CURRENT_USER;

pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    On,
    Blocked,
    Unknown,
}

impl State {
    pub fn warning(self) -> Option<&'static str> {
        match self {
            Self::Blocked => Some("Автозапуск отключён в Windows. Включите его в Диспетчере задач → Автозагрузка приложений."),
            Self::Unknown => Some("Не удалось проверить автозапуск. Проверьте его в Диспетчере задач."),
            _ => None,
        }
    }
}

fn effective(command: &str, approval: Approval) -> State {
    if command.trim().is_empty() {
        return State::Off;
    }
    match approval {
        Approval::Enabled { .. } | Approval::NoRecord => State::On,
        Approval::Disabled { .. } => State::Blocked,
        _ => State::Unknown,
    }
}

pub fn state(name: &str) -> State {
    const NOT_FOUND: u32 = 0x80070002;
    let command = match CURRENT_USER.open(RUN).and_then(|key| key.get_string(name)) {
        Ok(command) => command,
        Err(e) if e.code().0 as u32 == NOT_FOUND => return State::Off,
        Err(_) => return State::Unknown,
    };
    let approval = match CURRENT_USER.open(APPROVED).and_then(|key| key.get_value(name)) {
        Ok(value) if value.ty() == windows_registry::Type::Bytes => approved::decode(value.as_ref()),
        Ok(_) => Approval::Unknown,
        Err(e) if e.code().0 as u32 == NOT_FOUND => Approval::NoRecord,
        Err(_) => Approval::Unknown,
    };
    effective(&command, approval)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_command_does_not_override_task_manager() {
        let cmd = r#""E:\Apps (portable)\Luce.exe" --background"#;
        for flag in [1, 3, 7, 2, 6, 5] {
            let mut bytes = [0; 12];
            bytes[0] = flag;
            let expected = match flag {
                2 | 6 => State::On,
                5 => State::Unknown,
                _ => State::Blocked,
            };
            assert_eq!(effective(cmd, approved::decode(&bytes)), expected);
        }
        assert_eq!(effective(cmd, Approval::NoRecord), State::On);
        assert_eq!(effective("", Approval::NoRecord), State::Off);
        assert_eq!(effective(cmd, approved::decode(&[3])), State::Unknown);
    }
}
