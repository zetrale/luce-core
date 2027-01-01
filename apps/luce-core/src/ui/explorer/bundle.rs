pub(super) mod migration;
mod profile;
use crate::exit_signal::ExitSignal;
use flate2::read::GzDecoder;
pub(super) use profile::offer_import;
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/explorer.gz"));
type Hash = [u8; 32];
const HASH: Hash = *include_bytes!(concat!(env!("OUT_DIR"), "/explorer.sha256"));
const LICENSE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/LICENSE"));
const NOTICES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/THIRD-PARTY-NOTICES.md"));

fn digest(path: &Path) -> io::Result<Hash> {
    let mut file = File::open(path)?;
    let mut hash = Context::new(&SHA256);
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finish().as_ref().try_into().unwrap())
}

fn verify(path: &Path, expected: Hash) -> io::Result<()> {
    if digest(path)? != expected {
        return Err(io::Error::other("Контрольная сумма Explorer не совпадает."));
    }
    Ok(())
}

fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => Err(io::Error::other(
            "Путь модуля содержит ссылку или точку подключения.",
        )),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

// The first portable build had no receipt. Only adopt its exact embedded EXE.
const LEGACY: &str = "0e632ca2b0c5f3375a1e326e4194e63b47420eea724970e3d0cea2389c6fdefe";
const STATE: &str = "luce-module.json";
const BUNDLE: Package<'static> = Package {
    hash: HASH,
    gzip: PAYLOAD,
};

struct Package<'a> {
    hash: Hash,
    gzip: &'a [u8],
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Receipt {
    bundle: Hash,
    previous: Option<Hash>,
    pinned: bool,
}

fn hex(hash: Hash) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn backup(dir: &Path, hash: Hash) -> PathBuf {
    dir.join(format!("Luce Explorer.{}.bak", hex(hash)))
}

fn receipt(dir: &Path) -> io::Result<Option<Receipt>> {
    let path = dir.join(STATE);
    if !exists(&path)? {
        return Ok(None);
    }
    Ok(Some(serde_json::from_reader(File::open(path)?.take(4096))?))
}

fn save(dir: &Path, state: Receipt) -> io::Result<()> {
    let mut tmp = NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, &state)?;
    tmp.as_file().sync_all()?;
    tmp.persist(dir.join(STATE))?;
    Ok(())
}

fn lock(dir: &Path) -> io::Result<File> {
    let path = dir.join("luce-module.lock");
    exists(&path)?;
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .open(path)
}

fn staged(dir: &Path, mut input: impl Read, expected: Hash) -> io::Result<NamedTempFile> {
    let mut tmp = NamedTempFile::new_in(dir)?;
    io::copy(&mut input, &mut tmp)?;
    tmp.as_file().sync_all()?;
    verify(tmp.path(), expected)?;
    Ok(tmp)
}

fn can_replace(exe: &Path) -> io::Result<()> {
    // Windows blocks write access to a mapped executable. Never stop a process.
    OpenOptions::new()
        .write(true)
        .share_mode(0)
        .open(exe)
        .map(drop)
        .map_err(|e| match e.raw_os_error() {
            Some(5 | 32 | 33 | 1224) => io::Error::new(
                io::ErrorKind::WouldBlock,
                "Закройте Luce Explorer, включая значок в трее, и проверьте права записи.",
            ),
            _ => e,
        })
}

fn notices(dir: &Path) -> io::Result<()> {
    for (name, data) in [("LICENSE", LICENSE), ("THIRD-PARTY-NOTICES.md", NOTICES)] {
        let path = dir.join(name);
        if !exists(&path)? {
            let mut tmp = NamedTempFile::new_in(dir)?;
            tmp.write_all(data)?;
            tmp.persist_noclobber(path)?;
        }
    }
    Ok(())
}

#[derive(PartialEq, Debug)]
enum Outcome {
    Current,
    Updated,
    Deferred,
    Pinned,
}

impl Package<'_> {
    fn ensure(&self, exe: &Path, retry: bool) -> io::Result<Outcome> {
        let dir = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let modules = dir.parent().ok_or(io::ErrorKind::InvalidInput)?;
        for folder in [modules, dir] {
            if !exists(folder)? {
                fs::create_dir(folder)?;
            }
        }
        let _guard = lock(dir)?;
        let state = receipt(dir)?;
        if !exists(exe)? {
            notices(dir)?;
            let tmp = staged(dir, GzDecoder::new(self.gzip), self.hash)?;
            tmp.persist_noclobber(exe)?;
            save(
                dir,
                Receipt {
                    bundle: self.hash,
                    previous: None,
                    pinned: false,
                },
            )?;
            return Ok(Outcome::Current);
        }
        let current = digest(exe)?;
        if current == self.hash {
            notices(dir)?;
            if state.is_none_or(|s| s.bundle != current || s.pinned) {
                save(
                    dir,
                    Receipt {
                        bundle: current,
                        previous: state.and_then(|s| s.previous).filter(|h| *h != current),
                        pinned: false,
                    },
                )?;
            }
            return Ok(Outcome::Current);
        }
        if let Some(s) = state {
            if s.bundle != current && s.previous != Some(current) {
                return Err(io::Error::other(
                    "Файл Explorer изменён вне Luce Core. Обновление отменено.",
                ));
            }
            if !retry && s.pinned && s.bundle == self.hash {
                return Ok(Outcome::Pinned);
            }
        } else if hex(current) != LEGACY {
            return Err(io::Error::other(
                "Неизвестная копия Explorer. Файл оставлен без изменений.",
            ));
        }
        if let Err(e) = can_replace(exe) {
            return if e.kind() == io::ErrorKind::WouldBlock {
                Ok(Outcome::Deferred)
            } else {
                Err(e)
            };
        }
        let tmp = staged(dir, GzDecoder::new(self.gzip), self.hash)?;
        let old = backup(dir, current);
        if exists(&old)? {
            verify(&old, current)?;
        } else {
            staged(dir, File::open(exe)?, current)?.persist_noclobber(&old)?;
        }
        notices(dir)?;
        verify(exe, current)?;
        // Publish both accepted hashes first. After an interruption the old
        // executable is still valid and a pending update can be retried.
        let next = Receipt {
            bundle: self.hash,
            previous: Some(current),
            pinned: false,
        };
        save(dir, next)?;
        if let Err(e) = tmp.persist(exe) {
            if let Some(old_state) = state {
                save(dir, old_state)?;
            }
            return Err(e.error);
        }
        if let Err(e) = verify(exe, self.hash) {
            restore(dir, exe, next)?;
            return Err(e);
        }
        if let Some(stale) = state.and_then(|s| s.previous).filter(|h| *h != current) {
            let path = backup(dir, stale);
            if exists(&path).unwrap_or(false) && verify(&path, stale).is_ok() {
                let _ = fs::remove_file(path);
            }
        }
        Ok(Outcome::Updated)
    }
}

fn restore(dir: &Path, exe: &Path, state: Receipt) -> io::Result<()> {
    let previous = state
        .previous
        .ok_or_else(|| io::Error::other("Нет резервной копии."))?;
    let path = backup(dir, previous);
    if !exists(&path)? {
        return Err(io::ErrorKind::NotFound.into());
    }
    let tmp = staged(dir, File::open(path)?, previous)?;
    save(
        dir,
        Receipt {
            pinned: true,
            ..state
        },
    )?;
    if let Err(e) = tmp.persist(exe) {
        save(dir, state)?;
        return Err(e.error);
    }
    verify(exe, previous)
}

fn rollback(exe: &Path, expected: Hash) -> io::Result<()> {
    retry_file_access(|| rollback_once(exe, expected))
}

// A just-exited process can still have a mapped image on Windows. Start
// each attempt from the lock and integrity checks, never from the rename.
fn retry_file_access(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for delay in [50, 100, 200, 400] {
        match action() {
            Err(e)
                if matches!(e.raw_os_error(), Some(5 | 32 | 33 | 1224))
                    || e.kind() == io::ErrorKind::WouldBlock =>
            {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            result => return result,
        }
    }
    action()
}

fn rollback_once(exe: &Path, expected: Hash) -> io::Result<()> {
    let dir = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if !exists(dir.parent().ok_or(io::ErrorKind::InvalidInput)?)? || !exists(dir)? || !exists(exe)?
    {
        return Err(io::ErrorKind::NotFound.into());
    }
    let _guard = lock(dir)?;
    let state = receipt(dir)?
        .filter(|s| s.bundle == expected)
        .ok_or_else(|| io::Error::other("Нет резервной копии для этой сборки."))?;
    verify(exe, expected)?;
    can_replace(exe)?;
    restore(dir, exe, state)
}

pub(super) fn install(exe: &Path) -> io::Result<()> {
    BUNDLE.ensure(exe, false).map(|_| ())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Recovery {
    Rollback,
    Retry,
}

pub(super) fn recovery(exe: &Path) -> Option<Recovery> {
    let dir = exe.parent()?;
    let state = receipt(dir).ok()??;
    let old = backup(dir, state.previous?);
    if state.bundle != HASH || !exists(&old).ok()? || !old.is_file() {
        return None;
    }
    Some(if state.pinned {
        Recovery::Retry
    } else {
        Recovery::Rollback
    })
}

impl Recovery {
    pub(super) fn apply(self, exe: &Path) -> io::Result<()> {
        match self {
            Self::Rollback => rollback(exe, HASH),
            Self::Retry => match BUNDLE.ensure(exe, true)? {
                Outcome::Deferred => Err(io::Error::other(
                    "Закройте Explorer и проверьте права записи.",
                )),
                _ => Ok(()),
            },
        }
    }
}

// The tray owns the event only while retrying. The UI is a separate
// process, and an event for another portable installation must not match.
fn pending_name(exe: &Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<_> = exe
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    let id = ring::digest::digest(&SHA256, &path);
    format!(
        r"Local\LuceExplorerPending-{}",
        hex(id.as_ref().try_into().unwrap())
    )
}

pub(super) fn update_pending(exe: &Path) -> bool {
    ExitSignal::open(&pending_name(exe)).is_ok()
}

// Only a verified --after-update restart requests a live handoff. An ordinary
// Core launch (including sign-in) must never close the user's windows.
fn request_restart(exe: &Path) -> io::Result<ExitSignal> {
    let path = exe.canonicalize()?.to_string_lossy().to_lowercase();
    let id = ring::digest::digest(&SHA256, path.as_bytes());
    let event = ExitSignal::create(&format!(
        r"Local\LuceExplorerSave-{}",
        hex(id.as_ref().try_into().unwrap())
    ))?;
    event.notify()?;
    Ok(event)
}

fn saved_session(exe: &Path) -> bool {
    let Some(dir) = exe.parent() else {
        return false;
    };
    fs::read_dir(dir.join("Luce Profile/Core Restart")).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let path = entry.path();
            path.extension().is_some_and(|ext| ext == "json")
                && path
                    .file_stem()
                    .and_then(|s| s.to_str()?.parse::<u32>().ok())
                    .is_some()
                && entry.file_type().is_ok_and(|t| t.is_file())
        })
    })
}

fn reopen(exe: &Path, hash: Hash) -> io::Result<std::process::Child> {
    // Start only a verified binary. --background avoids inventing a window
    // for a tray-only session. The module restores its own window snapshots.
    verify(exe, hash)?;
    std::process::Command::new(exe)
        .current_dir(exe.parent().ok_or(io::ErrorKind::InvalidInput)?)
        .arg("--background")
        .spawn()
}

// Do not unpack a module just because Core starts. Once installed, the
// module can also be opened directly by Windows, without visiting the UI.
pub(crate) fn update_installed_explorer(core: &Path) {
    use crate::config::append_log;
    let exe = core.join("Modules/Luce Explorer").join(super::EXE);
    let log = core.join("luce-core.log");
    std::thread::spawn(move || {
        let mut waiting = None;
        let mut request = None;
        let after_update = std::env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "--after-update");
        while exe.is_file() {
            if waiting.is_none() || can_replace(&exe).is_ok() {
                match BUNDLE.ensure(&exe, false) {
                    Ok(Outcome::Deferred) => {
                        if waiting.is_none() {
                            waiting = ExitSignal::create(&pending_name(&exe)).ok();
                            if after_update {
                                match request_restart(&exe) {
                                    Ok(event) => request = Some(event),
                                    Err(e) => append_log(
                                        &log,
                                        &format!("Не удалось запросить перезапуск Explorer: {e}"),
                                    ),
                                }
                            }
                            append_log(&log, "Ожидание завершения операций и выхода Explorer.");
                        }
                    }
                    Ok(outcome @ (Outcome::Updated | Outcome::Current)) => {
                        drop(request);
                        if outcome == Outcome::Updated {
                            append_log(
                                &log,
                                "Luce Explorer обновлён. Предыдущая версия сохранена.",
                            );
                        }
                        if saved_session(&exe) && can_replace(&exe).is_ok() {
                            match reopen(&exe, HASH) {
                                Ok(_) => {
                                    append_log(&log, "Explorer запущен для восстановления сеанса.")
                                }
                                Err(e) => append_log(
                                    &log,
                                    &format!("Откройте Explorer для восстановления вкладок: {e}"),
                                ),
                            }
                        }
                        break;
                    }
                    Ok(_) => break,
                    Err(e) if matches!(e.raw_os_error(), Some(32 | 33)) => {}
                    Err(e) => {
                        append_log(&log, &format!("Обновление Luce Explorer отменено: {e}"));
                        break;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(if request.is_some() {
                1
            } else {
                15
            }));
        }
    });
}

#[cfg(test)]
mod tests;
