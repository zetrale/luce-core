use crate::config::{append_log, Config, DiskInfo, RuntimeStatus};
use crate::network::send_notify;
use crate::sentinel::escape_html;
use chrono::Local;
use serde::Deserialize;
use std::path::Path;
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Deserialize, Debug, Clone)]
struct PhysicalDiskRaw {
    #[serde(rename = "FriendlyName", default)]
    friendly_name: String,
    #[serde(rename = "MediaType", default)]
    media_type: String,
    #[serde(rename = "BusType", default)]
    bus_type: String,
    #[serde(rename = "Size", default)]
    size_bytes: u64,
    #[serde(rename = "HealthStatus", default)]
    health_status: String,
    #[serde(rename = "OperationalStatus", default)]
    operational_status: String,
    #[serde(rename = "Wear", default)]
    wear: Option<u32>,
}

fn format_disk_size(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    let tb = bytes as f64 / (1024.0 * 1024.0 * 1024.0 * 1024.0);
    if tb >= 0.9 {
        format!("{:.1} ТБ", tb)
    } else {
        let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        format!("{:.0} ГБ", gb)
    }
}

fn normalize_media(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "ssd" | "4" => "SSD".to_string(),
        "hdd" | "3" => "HDD".to_string(),
        "scm" | "5" => "SCM".to_string(),
        _ => String::new(),
    }
}

fn normalize_bus(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "nvme" | "17" => "NVMe".to_string(),
        "sata" | "11" => "SATA".to_string(),
        "usb" | "7" => "USB".to_string(),
        "raid" | "8" => "RAID".to_string(),
        "sas" | "10" => "SAS".to_string(),
        _ => String::new(),
    }
}

pub fn check_smart_disks(cfg: &Config, status: &mut RuntimeStatus, log_path: &Path) {
    status.volumes = local_volumes();
    status.disks_checked = Local::now().format("%d.%m в %H:%M").to_string();
    status.disks.clear();
    status.disk_health_ok = false;
    status.disk_health_summary = "Не удалось проверить состояние дисков".into();
    let ps_script = r#"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ErrorActionPreference = 'SilentlyContinue'
$disks = @(Get-PhysicalDisk | ForEach-Object {
    $rc = $_ | Get-StorageReliabilityCounter
    [PSCustomObject]@{
        FriendlyName = $_.FriendlyName
        MediaType = "$($_.MediaType)"
        BusType = "$($_.BusType)"
        Size = if ($null -ne $_.Size) { [uint64]$_.Size } else { [uint64]0 }
        HealthStatus = "$($_.HealthStatus)"
        OperationalStatus = "$($_.OperationalStatus)"
        Wear = if ($rc -and $null -ne $rc.Wear -and $rc.Wear -le 100) { [uint32]$rc.Wear } else { $null }
    }
})
if ($disks.Count -eq 0) {
    $disks = @(Get-CimInstance Win32_DiskDrive | ForEach-Object {
        [PSCustomObject]@{
            FriendlyName = $_.Model
            MediaType = ""
            BusType = "$($_.InterfaceType)"
            Size = if ($null -ne $_.Size) { [uint64]$_.Size } else { [uint64]0 }
            HealthStatus = if ($_.Status -eq 'OK') { 'Healthy' } else { 'Unhealthy' }
            OperationalStatus = "$($_.Status)"
            Wear = $null
        }
    })
}
$disks | ConvertTo-Json -Compress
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

    let output = match cmd.output() {
        Ok(out) if out.status.success() => out,
        _ => return,
    };

    let raw_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let raw_disks: Vec<PhysicalDiskRaw> = if raw_str.starts_with('[') {
        serde_json::from_str(&raw_str).unwrap_or_default()
    } else if raw_str.starts_with('{') {
        serde_json::from_str::<PhysicalDiskRaw>(&raw_str)
            .map(|d| vec![d])
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    if raw_disks.is_empty() {
        return;
    }

    let today_key = Local::now().format("%Y-%m-%d").to_string();
    let now_str = Local::now().format("%d.%m.%Y %H:%M").to_string();
    let mut all_ok = true;
    let mut labels = Vec::new();
    let mut parsed_disks = Vec::new();

    for (index, disk) in raw_disks.iter().enumerate() {
        let name = if disk.friendly_name.trim().is_empty() {
            "Неизвестный диск".to_string()
        } else {
            disk.friendly_name.trim().to_string()
        };

        let hs = disk.health_status.trim().to_lowercase();
        let os = disk.operational_status.trim().to_lowercase();

        let is_healthy = (hs == "healthy" || hs == "0")
            && (os == "ok" || os.is_empty() || os == "2")
            && disk.wear != Some(100);

        let status_label = if is_healthy {
            labels.push(format!("{} (ОК)", name));
            "Состояние в норме".to_string()
        } else {
            all_ok = false;
            let problem = if disk.wear == Some(100) {
                "Износ 100%".to_string()
            } else if !disk.operational_status.trim().is_empty()
                && !disk.operational_status.trim().eq_ignore_ascii_case("OK")
            {
                disk.operational_status.trim().to_string()
            } else {
                disk.health_status.trim().to_string()
            };
            labels.push(format!("{} ({})", name, problem));

            // Безусловная отправка критического уведомления в Telegram (раз в сутки на диск)
            let dedup_id = format!("{index}:{name}:{today_key}");
            if !status.alerted_smart_disks.contains(&dedup_id) {
                append_log(
                    log_path,
                    &format!("S.M.A.R.T. ТРЕВОГА: диск {} в состоянии {}!", name, problem),
                );

                if !cfg.device_token.trim().is_empty() {
                    let tg_msg = format!(
                        "🔴 <b>ЗДОРОВЬЕ ДИСКА (S.M.A.R.T.)</b>  ·  <b>{}</b>  ·  <code>{}</code>\n\nДиск <b>{}</b> предупреждает об износе или скорой поломке (статус: <code>{}</code>)!\n\n<b>Что делать:</b>\n— Срочно скопируй важные файлы на другой накопитель или в облако\n— Проверь подробные показатели в CrystalDiskInfo",
                        escape_html(&cfg.device_name), now_str, escape_html(&name), escape_html(&problem)
                    );
                    if send_notify(cfg, log_path, &tg_msg) {
                        status.alerted_smart_disks.push(dedup_id);
                        if status.alerted_smart_disks.len() > 20 {
                            let overflow = status.alerted_smart_disks.len() - 20;
                            status.alerted_smart_disks.drain(0..overflow);
                        }
                    }
                }
            }

            format!("ТРЕВОГА: {}", problem)
        };

        parsed_disks.push(DiskInfo {
            name,
            media_type: normalize_media(&disk.media_type),
            bus_type: normalize_bus(&disk.bus_type),
            size_label: format_disk_size(disk.size_bytes),
            healthy: is_healthy,
            status_label,
        });
    }

    status.disks = parsed_disks;
    status.disk_health_ok = all_ok;
    status.disk_health_summary = labels.join(" · ");
}

// Буквы томов не соответствуют номерам физических накопителей один к одному.
pub fn local_volumes() -> Vec<crate::config::Volume> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
    };
    let mask = unsafe { GetLogicalDrives() };
    let mut volumes = Vec::new();
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let drive = format!("{}:", (b'A' + i) as char);
        let root: Vec<u16> = format!("{drive}\\\0").encode_utf16().collect();
        let mut total = 0;
        let mut free = 0;
        // DRIVE_FIXED. Не обращаемся к сетевым дискам и сменным носителям.
        if unsafe {
            GetDriveTypeW(root.as_ptr()) == 3
                && GetDiskFreeSpaceExW(root.as_ptr(), std::ptr::null_mut(), &mut total, &mut free)
                    != 0
        } && total > 0
            && free <= total
        {
            volumes.push(crate::config::Volume { drive, total, free });
        }
    }
    volumes
}
