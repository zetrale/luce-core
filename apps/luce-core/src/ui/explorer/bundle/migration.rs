use super::super::{bindings, State, EXE};
use super::{can_replace, digest, exists, lock, receipt, verify, Hash, HASH};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

const RECORD: &str = "previous-handler.json";

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
struct Previous {
    exe: PathBuf,
    hash: Hash,
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::ui::explorer) struct Migration {
    standalone: PathBuf,
    original: Option<Hash>,
}

fn copies(desktop: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    ["Luce Explorer Compact", "Luce Explorer"]
        .into_iter()
        .map(|folder| desktop.join(folder).join(EXE))
}

fn load(dir: &Path) -> io::Result<Previous> {
    let path = dir.join(RECORD);
    if !exists(&path)? {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(serde_json::from_reader(File::open(path)?.take(32768))?)
}

pub(in crate::ui::explorer) fn detect(module: &Path, state: State) -> Option<Migration> {
    let desktop = dirs::desktop_dir()?;
    match state {
        State::Conflict => {
            let standalone = copies(&desktop)
                .find(|p| p.is_file() && matches!(bindings::read(p), Ok(State::On)))?;
            Some(Migration {
                standalone,
                original: None,
            })
        }
        State::On => {
            let previous = load(module.parent()?).ok()?;
            copies(&desktop)
                .any(|p| p == previous.exe)
                .then_some(Migration {
                    standalone: previous.exe,
                    original: Some(previous.hash),
                })
        }
        _ => None,
    }
}

// Keep the destination executable open without sharing writes or deletion
// from the last integrity check until the registry transaction has committed.
fn hold(path: &Path) -> io::Result<File> {
    if !exists(path)? || !exists(path.parent().ok_or(io::ErrorKind::InvalidInput)?)? {
        return Err(io::Error::other(
            "Копия Explorer отсутствует. Привязки не изменены.",
        ));
    }
    OpenOptions::new().read(true).share_mode(1).open(path)
}

impl Migration {
    pub(super) fn source_folder(&self) -> Option<PathBuf> {
        self.standalone.parent().map(Path::to_owned)
    }

    pub(in crate::ui::explorer) fn label(&self) -> &'static str {
        if self.original.is_some() {
            "Вернуть папки и Win+E отдельному Explorer"
        } else {
            "Перенести папки и Win+E во встроенный Explorer"
        }
    }

    pub(in crate::ui::explorer) fn confirm(&self, module: &Path) -> Result<(), String> {
        let (from, to) = if self.original.is_some() {
            (module, self.standalone.as_path())
        } else {
            (self.standalone.as_path(), module)
        };
        if rfd::MessageDialog::new()
            .set_title(self.label())
            .set_description(format!(
                "Сейчас папки и Win+E открывает\n{}\n\nПосле перехода\n{}\n\nВыйдите из обеих копий через трей. Сохраните папку отдельного Explorer для возврата. Автозапуск и перехват окон не изменятся. Продолжить?",
                from.display(), to.display()
            ))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show() != rfd::MessageDialogResult::Yes {
            return Ok(());
        }
        if self.original.is_none() {
            can_replace(&self.standalone).map_err(|e| e.to_string())?;
            super::super::prepare(module)?;
        }
        self.apply(module, bindings::transfer)
            .map_err(|e| format!("Не удалось перенести привязки. {e}"))
    }

    fn apply(
        &self,
        module: &Path,
        transfer: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let dir = module.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if !exists(dir)? || !exists(dir.parent().ok_or(io::ErrorKind::InvalidInput)?)? {
            return Err(io::ErrorKind::NotFound.into());
        }
        let _guard = lock(dir)?;
        for path in [module, &self.standalone] {
            if exists(path)? {
                can_replace(path)?;
            }
        }
        let _old = hold(&self.standalone)?;
        let record = dir.join(RECORD);
        if let Some(hash) = self.original {
            let previous = load(dir)?;
            if previous.exe != self.standalone || previous.hash != hash {
                return Err(io::Error::other("Данные возврата изменились."));
            }
            verify(&self.standalone, hash).map_err(|_| io::Error::other(
                "Отдельный Explorer изменился. Для возврата восстановите исходный EXE либо выключите замену, чтобы использовать Проводник Windows.",
            ))?;
            transfer(module, &self.standalone)?;
            let _ = fs::remove_file(record);
        } else {
            let _new = hold(module)?;
            let state = receipt(dir)?
                .filter(|s| s.bundle == HASH)
                .ok_or_else(|| io::Error::other("Проверьте установку встроенного Explorer."))?;
            verify(
                module,
                if state.pinned {
                    state.previous.ok_or(io::ErrorKind::InvalidData)?
                } else {
                    HASH
                },
            )?;
            let previous = Previous {
                exe: self.standalone.clone(),
                hash: digest(&self.standalone)?,
            };
            // A crash after commit must never leave the user without a return path.
            exists(&record)?;
            let mut tmp = NamedTempFile::new_in(dir)?;
            serde_json::to_writer(&mut tmp, &previous)?;
            tmp.as_file().sync_all()?;
            tmp.persist(&record)?;
            if let Err(e) = transfer(&self.standalone, module) {
                let _ = fs::remove_file(record);
                return Err(e);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_only_to_unchanged_original_after_confirmed_transfer() {
        let root = tempfile::tempdir().unwrap();
        let desktop = root.path().join("Desktop");
        let old = copies(&desktop).next().unwrap();
        fs::create_dir_all(old.parent().unwrap()).unwrap();
        fs::write(&old, b"original").unwrap();
        let module = root.path().join("Modules/Luce Explorer").join(EXE);
        super::super::install(&module).unwrap();
        let dir = module.parent().unwrap();
        let forward = Migration {
            standalone: old.clone(),
            original: None,
        };
        let busy = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&old)
            .unwrap();
        assert!(forward.apply(&module, |_, _| panic!()).is_err());
        drop(busy);
        assert!(forward
            .apply(&module, |_, _| Err(io::ErrorKind::AlreadyExists.into()))
            .is_err());
        assert!(!dir.join(RECORD).exists());
        forward
            .apply(&module, |from, to| {
                assert_eq!((from, to), (old.as_path(), module.as_path()));
                assert!(dir.join(RECORD).is_file());
                Ok(())
            })
            .unwrap();
        let undo = Migration {
            standalone: old.clone(),
            original: Some(load(dir).unwrap().hash),
        };
        fs::remove_file(&old).unwrap();
        assert!(undo.apply(&module, |_, _| panic!()).is_err());
        fs::write(&old, b"different").unwrap();
        assert!(undo.apply(&module, |_, _| panic!()).is_err());
        fs::write(&old, b"original").unwrap();
        undo.apply(&module, |from, to| {
            assert_eq!((from, to), (module.as_path(), old.as_path()));
            Ok(())
        })
        .unwrap();
        assert!(!dir.join(RECORD).exists());
        assert_eq!(fs::read(&old).unwrap(), b"original");
    }
}
