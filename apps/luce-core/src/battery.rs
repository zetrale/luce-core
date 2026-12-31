use std::process::Command;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub fn query_battery_health_percent() -> Option<u32> {
    let mut sps: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetSystemPowerStatus(&mut sps) };
    if ok == 0 {
        return None;
    }
    // 128 = No system battery, 255 = Unknown status
    if (sps.BatteryFlag & 128) != 0 || sps.BatteryFlag == 255 {
        return None;
    }

    let ps_script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$s = Get-CimInstance -Namespace root\wmi -ClassName BatteryStaticData | Select-Object -First 1
$f = Get-CimInstance -Namespace root\wmi -ClassName BatteryFullChargedCapacity | Select-Object -First 1
if ($s -and $f -and $s.DesignedCapacity -gt 0 -and $f.FullChargedCapacity -gt 0) {
    [math]::Round(($f.FullChargedCapacity / $s.DesignedCapacity) * 100)
}
"#;

    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        ps_script,
    ]);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().ok()?;
    let txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let pct = txt.parse::<u32>().ok()?;
    if (1..=100).contains(&pct) {
        Some(pct)
    } else {
        None
    }
}

pub fn get_battery_display_line(cached_health_pct: Option<u32>) -> Option<String> {
    let mut sps: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetSystemPowerStatus(&mut sps) };
    if ok == 0 {
        return None;
    }
    if (sps.BatteryFlag & 128) != 0 || sps.BatteryFlag == 255 {
        return None;
    }

    let source = if sps.ACLineStatus == 1 {
        "от сети"
    } else {
        "от батареи"
    };

    let charge_part = if sps.BatteryLifePercent <= 100 {
        format!("заряд {}% · {}", sps.BatteryLifePercent, source)
    } else {
        source.to_string()
    };

    if let Some(health) = cached_health_pct {
        Some(format!("{}% здоровья ({})", health, charge_part))
    } else {
        Some(format!("Активна ({})", charge_part))
    }
}
