use flate2::read::GzDecoder;
use ring::digest::{Context, SHA256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use tempfile::NamedTempFile;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/explorer.gz"));
const HASH: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/explorer.sha256"));
const LICENSE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/LICENSE"));
const NOTICES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/THIRD-PARTY-NOTICES.md"));

fn verify(path: &Path) -> io::Result<()> {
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
    if hash.finish().as_ref() != HASH {
        return Err(io::Error::other(
            "В папке модуля другая или повреждённая версия. Файл оставлен без изменений.",
        ));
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

pub(super) fn install(exe: &Path) -> io::Result<()> {
    let dir = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let modules = dir.parent().ok_or(io::ErrorKind::InvalidInput)?;
    for folder in [modules, dir] {
        if !exists(folder)? {
            fs::create_dir(folder)?;
        }
    }
    let installed = exists(exe)?;
    if installed {
        verify(exe)?;
    }
    for (name, data) in [("LICENSE", LICENSE), ("THIRD-PARTY-NOTICES.md", NOTICES)] {
        let path = dir.join(name);
        if !exists(&path)? {
            let mut tmp = NamedTempFile::new_in(dir)?;
            tmp.write_all(data)?;
            tmp.persist_noclobber(path)?;
        }
    }
    if !installed {
        let mut tmp = NamedTempFile::new_in(dir)?;
        io::copy(&mut GzDecoder::new(PAYLOAD), &mut tmp)?;
        tmp.as_file().sync_all()?;
        verify(tmp.path())?;
        tmp.persist_noclobber(exe)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpack_and_reopen_preserves_profile_and_refuses_unknown_exe() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("Modules/Luce Explorer");
        let path = dir.join("Luce Explorer.exe");
        install(&path).unwrap();
        verify(&path).unwrap();
        assert_eq!(fs::read(dir.join("LICENSE")).unwrap(), LICENSE);
        assert_eq!(
            fs::read(dir.join("THIRD-PARTY-NOTICES.md")).unwrap(),
            NOTICES
        );
        let profile = dir.join("Luce Profile");
        fs::create_dir(&profile).unwrap();
        let settings = profile.join("settings.toml");
        fs::write(&settings, b"test").unwrap();
        install(&path).unwrap();
        assert_eq!(fs::read(settings).unwrap(), b"test");
        fs::write(&path, b"other").unwrap();
        assert!(install(&path).is_err());
        assert_eq!(fs::read(path).unwrap(), b"other");
    }
}
