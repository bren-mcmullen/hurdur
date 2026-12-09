//! Operating-system differences: home and config locations, executables and file identity.
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Device and file number. Survives renames and changes when a file is replaced.
pub type FileId = (u64, u64);
/// File identity, length and modification time.
pub type FileStamp = (FileId, u64, Option<SystemTime>);

fn var(key: &str) -> Option<OsString> {
    env::var_os(key).filter(|v| !v.is_empty())
}

pub fn home() -> PathBuf {
    var("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Herdr's default config file, honoring `HERDR_CONFIG_PATH`.
pub fn herdr_config() -> PathBuf {
    if let Some(path) = var("HERDR_CONFIG_PATH") {
        return path.into();
    }
    home().join(".config").join("herdr").join("config.toml")
}

/// Per-user and system font directories.
pub fn font_dirs() -> Vec<PathBuf> {
    let home = home();
    if cfg!(target_os = "macos") {
        vec![home.join("Library/Fonts"), "/Library/Fonts".into()]
    } else {
        vec![
            var("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or(home.join(".local/share"))
                .join("fonts"),
            home.join(".fonts"),
            "/usr/local/share/fonts".into(),
            "/usr/share/fonts".into(),
        ]
    }
}

#[cfg(unix)]
pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(unix)]
pub fn identity(_file: &File, meta: &fs::Metadata) -> io::Result<FileId> {
    use std::os::unix::fs::MetadataExt;
    Ok((meta.dev(), meta.ino()))
}

/// Identity, length and modification time without reading the file.
pub fn stamp(path: &Path) -> io::Result<FileStamp> {
    #[cfg(unix)]
    let (id, meta) = {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(path)?;
        ((meta.dev(), meta.ino()), meta)
    };
    Ok((id, meta.len(), meta.modified().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn identity_follows_the_file_not_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.jsonl");
        fs::write(&path, "a\n").unwrap();
        let first = stamp(&path).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"b\n")
            .unwrap();
        let grown = stamp(&path).unwrap();
        assert_eq!(grown.0, first.0);
        assert_eq!(grown.1, 4);
        let file = File::open(&path).unwrap();
        assert_eq!(identity(&file, &file.metadata().unwrap()).unwrap(), first.0);
        drop(file);
        let next = dir.path().join("next");
        fs::write(&next, "c\n").unwrap();
        fs::rename(&next, &path).unwrap();
        assert_ne!(stamp(&path).unwrap().0, first.0);
    }
}
