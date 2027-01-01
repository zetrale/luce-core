//! Only the combined Windows package from the Core release can update this copy.
use super::CURRENT_VERSION;
use ring::digest::{Context, SHA256};
use serde::Deserialize;
use std::fs;
use std::io::{self, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use tempfile::{NamedTempFile, TempPath};
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

#[derive(Debug, Deserialize)]
pub(super) struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Package {
    url: String,
    version: String,
    size: u64,
    sha256: String,
}

pub(super) fn select(tag: &str, version: &str, assets: &[Asset]) -> Option<Package> {
    if !cfg!(target_arch = "x86_64")
        || ![
            version.to_owned(),
            format!("v{version}"),
            format!("V{version}"),
        ]
        .iter()
        .any(|s| s == tag)
    {
        return None;
    }
    let name = format!("Luce-Core-{version}-windows-x64.exe");
    let mut matching = assets.iter().filter(|asset| {
        asset.name == name || matches!(asset.name.as_str(), "Luce.Core.exe" | "luce-core.exe")
    });
    let asset = matching.next()?;
    if matching.next().is_some() || !(1..=512 * 1024 * 1024).contains(&asset.size) {
        return None;
    }
    let hash = asset.digest.as_deref()?.strip_prefix("sha256:")?;
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let name = &asset.name;
    Some(Package {
        url: format!("https://github.com/zetrale/luce-core/releases/download/{tag}/{name}"),
        version: version.into(),
        size: asset.size,
        sha256: hash.to_ascii_lowercase(),
    })
}

use crate::version_info::{matches_field, wide};

fn is_bundle(path: &Path, version: &str) -> bool {
    matches_field(
        path,
        r"\StringFileInfo\000004b0\Comments",
        &format!("Luce Portable {version}"),
    ) && matches_field(path, r"\StringFileInfo\000004b0\ProductVersion", version)
}

impl Package {
    pub fn download(&self) -> Result<TempPath, String> {
        let response = ureq::get(&self.url)
            .set("User-Agent", "Luce-Core-Updater")
            .timeout(std::time::Duration::from_secs(180))
            .call()
            .map_err(|_| "Не удалось скачать пакет с GitHub.".to_owned())?;
        self.stage(&crate::config::get_app_dir(), response.into_reader())
            .map_err(|e| e.to_string())
    }

    fn stage(&self, dir: &Path, mut input: impl Read) -> io::Result<TempPath> {
        let mut file = NamedTempFile::new_in(dir)?;
        let mut hash = Context::new(&SHA256);
        let mut total = 0;
        let mut buf = [0; 65536];
        loop {
            let count = input.read(&mut buf)?;
            if count == 0 {
                break;
            }
            total += count as u64;
            if total > self.size {
                return Err(io::Error::other("Превышен размер пакета."));
            }
            hash.update(&buf[..count]);
            file.write_all(&buf[..count])?;
        }
        file.as_file().sync_all()?;
        let actual: String = hash
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if total != self.size || actual != self.sha256 {
            return Err(io::Error::other("Размер или SHA-256 пакета не совпадают."));
        }
        // Windows may refuse to map version resources while a writer is open.
        let path = file.into_temp_path();
        if !is_bundle(&path, &self.version) {
            return Err(io::Error::other("Версия или тип пакета не совпадают."));
        }
        Ok(path)
    }
}

// MoveFileW never overwrites an existing backup or a newly created file.
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    if unsafe { MoveFileW(wide(from).as_ptr(), wide(to).as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn install(file: TempPath, package: &Package) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    if !is_bundle(&exe, CURRENT_VERSION)
        || fs::symlink_metadata(&exe)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(io::Error::other(
            "Файл Core изменился. Перезапустите приложение.",
        ));
    }
    let tray = super::restart::sender(&exe).map_err(|_| {
        io::Error::other("Откройте Core из трея этой копии и повторите обновление.")
    })?;
    let backup = swap(&exe, file, package)?;
    launch_or_restore(&exe, &backup, || super::restart::launch(&exe, &tray))
}

fn launch_or_restore(
    exe: &Path,
    backup: &Path,
    launch: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let Err(error) = launch() else { return Ok(()) };
    let failed = exe.with_extension(format!("exe.{}.failed", std::process::id()));
    move_new(exe, &failed).map_err(|_| {
        io::Error::other(format!(
            "Ошибка запуска: {error}. Резервная копия: {}",
            backup.display()
        ))
    })?;
    if let Err(e) = move_new(backup, exe) {
        let _ = move_new(&failed, exe);
        return Err(io::Error::other(format!(
            "Ошибка отката: {e}. Восстановите {}",
            backup.display()
        )));
    }
    let _ = fs::remove_file(failed);
    Err(io::Error::other(format!(
        "Запуск не удался: {error}. Прежняя версия восстановлена."
    )))
}

fn swap(exe: &Path, file: TempPath, package: &Package) -> io::Result<PathBuf> {
    // Recheck the bytes on disk before the swap. Deny writers
    // while allowing the verified file to be renamed on the same volume.
    if fs::symlink_metadata(&file)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut input = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(&file)?;
    let mut hash = Context::new(&SHA256);
    let mut buf = [0; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    let actual: String = hash
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual != package.sha256 {
        return Err(io::Error::other("Пакет изменился после загрузки."));
    }
    let backup = exe.with_extension(format!("exe.v{CURRENT_VERSION}.bak"));
    move_new(exe, &backup)?;
    if let Err(e) = file.persist_noclobber(exe) {
        move_new(&backup, exe).map_err(|_| {
            io::Error::other(format!("Восстановите прежний EXE из {}", backup.display()))
        })?;
        return Err(e.error);
    }
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::digest::digest;

    fn asset(data: &[u8]) -> Asset {
        let hash: String = digest(&SHA256, data)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Asset {
            name: format!("Luce-Core-{CURRENT_VERSION}-windows-x64.exe"),
            size: data.len() as u64,
            digest: Some(format!("sha256:{hash}")),
        }
    }

    #[test]
    fn failed_restart_restores_only_the_executable() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Luce Core.exe");
        let backup = dir.path().join("Core.bak");
        let config = dir.path().join("config.json");
        fs::write(&exe, b"new").unwrap();
        fs::write(&backup, b"old").unwrap();
        fs::write(&config, b"settings").unwrap();
        assert!(launch_or_restore(&exe, &backup, || Err(io::Error::other("test"))).is_err());
        assert_eq!(fs::read(exe).unwrap(), b"old");
        assert_eq!(fs::read(config).unwrap(), b"settings");
    }

    #[test]
    fn refuses_ambiguous_or_unverifiable_assets() {
        let mut a = asset(b"example");
        assert!(select(
            CURRENT_VERSION,
            CURRENT_VERSION,
            &[asset(b"x"), asset(b"y")]
        )
        .is_none());
        a.digest = None;
        assert!(select(CURRENT_VERSION, CURRENT_VERSION, &[a]).is_none());
        let mut a = asset(b"example");
        a.name = "Luce Explorer.exe".into();
        assert!(select(CURRENT_VERSION, CURRENT_VERSION, &[a]).is_none());
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn checks_before_swap_and_never_overwrites_backup() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Luce Core.exe");
        fs::write(&exe, b"old").unwrap();
        let tag = format!("v{CURRENT_VERSION}");
        let package = select(&tag, CURRENT_VERSION, &[asset(b"new")]).unwrap();
        for bad in [b"new".as_slice(), b"bad", b"x", b"longer"] {
            assert!(package.stage(dir.path(), bad).is_err());
        }
        let temp = |bytes: &[u8]| {
            let mut tmp = NamedTempFile::new_in(dir.path()).unwrap();
            tmp.write_all(bytes).unwrap();
            tmp.into_temp_path()
        };
        assert!(swap(&exe, temp(b"modified"), &package).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        let backup = swap(&exe, temp(b"new"), &package).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert!(swap(&exe, temp(b"new"), &package).is_err());
        assert_eq!(fs::read(&backup).unwrap(), b"old");
    }

    #[test]
    #[ignore = "Requires the freshly built release binary in LUCE_TEST_CORE"]
    fn verify_release_package() {
        // The child holds an actual mapped PE open. It never starts the
        // daemon, reads a user profile or touches the desktop installation.
        if std::env::var_os("LUCE_TEST_HOLD_IMAGE").is_some() {
            let _ = io::stdin().read(&mut [0u8]);
            return;
        }
        use std::process::{Command, Stdio};
        let path = std::env::var_os("LUCE_TEST_CORE").unwrap();
        assert!(is_bundle(Path::new(&path), CURRENT_VERSION));
        let bytes = fs::read(path).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let package = select(CURRENT_VERSION, CURRENT_VERSION, &[asset(&bytes)]).unwrap();
        let staged = package.stage(dir.path(), bytes.as_slice()).unwrap();
        let exe = dir.path().join("Luce Core.exe");
        let original = fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let mut child = Command::new(&exe)
            .args([
                "--exact",
                "updater::package::tests::verify_release_package",
                "--ignored",
            ])
            .env("LUCE_TEST_HOLD_IMAGE", "1")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        assert!(child.try_wait().unwrap().is_none());
        let result = swap(&exe, staged, &package);
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
        let backup = result.unwrap();
        assert!(is_bundle(&exe, CURRENT_VERSION));
        assert!(!is_bundle(&exe, "0.0.1"));
        assert_eq!(fs::metadata(&backup).unwrap().len(), original);
        assert_eq!(fs::read(&exe).unwrap(), bytes);
        fs::remove_file(&exe).unwrap();
        move_new(&backup, &exe).unwrap();
        assert_eq!(fs::metadata(&exe).unwrap().len(), original);
    }
}
