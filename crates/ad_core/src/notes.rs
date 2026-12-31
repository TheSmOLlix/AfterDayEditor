//! What the player keeps: saves, settings and logins. A file on a computer or a phone, an entry
//! of the browser's storage on the web, where there are no files.

use std::io;
use std::path::{Path, PathBuf};

#[cfg(not(target_arch = "wasm32"))]
mod place {
    use super::*;
    use std::fs;
    use std::io::Write;

    pub fn read(path: &Path) -> io::Result<String> {
        fs::read_to_string(path)
    }

    pub fn write(path: &Path, text: &str) -> io::Result<()> {
        replace(path, text, false)
    }

    pub fn write_through(path: &Path, text: &str) -> io::Result<()> {
        replace(path, text, true)
    }

    fn replace(path: &Path, text: &str, through: bool) -> io::Result<()> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let unfinished = path.with_extension("new");
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&unfinished)?;
        file.write_all(text.as_bytes())?;
        if through {
            file.sync_all()?;
        }
        drop(file);
        fs::rename(unfinished, path)
    }

    pub fn remove(path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    pub fn list(folder: &Path) -> Vec<PathBuf> {
        crate::files::list(folder)
    }
}

#[cfg(target_arch = "wasm32")]
mod place {
    use super::*;

    fn storage() -> io::Result<web_sys::Storage> {
        web_sys::window()
            .and_then(|window| window.local_storage().ok().flatten())
            .ok_or_else(|| io::Error::other("the browser keeps nothing for this page"))
    }

    fn name(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    pub fn read(path: &Path) -> io::Result<String> {
        let text = storage()?.get_item(&name(path)).ok().flatten();
        text.ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    pub fn write(path: &Path, text: &str) -> io::Result<()> {
        storage()?
            .set_item(&name(path), text)
            .map_err(|_| io::Error::other("the browser's storage is full"))
    }

    pub fn write_through(path: &Path, text: &str) -> io::Result<()> {
        write(path, text)
    }

    pub fn remove(path: &Path) -> io::Result<()> {
        let _ = storage()?.remove_item(&name(path));
        Ok(())
    }

    pub fn list(folder: &Path) -> Vec<PathBuf> {
        let Ok(storage) = storage() else {
            return Vec::new();
        };
        let mut notes: Vec<PathBuf> = (0..storage.length().unwrap_or(0))
            .filter_map(|i| storage.key(i).ok().flatten())
            .map(PathBuf::from)
            .filter(|path| path.parent() == Some(folder))
            .collect();
        notes.sort();
        notes
    }
}

pub fn read(path: &Path) -> io::Result<String> {
    place::read(path)
}

/// Only this user can read it: it may hold a login. A crash in the middle leaves the old text as
/// it was.
pub fn write(path: &Path, text: &str) -> io::Result<()> {
    place::write(path, text)
}

/// Like `write`, but the text is on the disk itself afterwards, so not even an empty battery can
/// take it. That may last longer than a frame: not for the thread that draws.
pub fn write_through(path: &Path, text: &str) -> io::Result<()> {
    place::write_through(path, text)
}

pub fn remove(path: &Path) -> io::Result<()> {
    place::remove(path)
}

/// What is directly in a folder, sorted.
pub fn list(folder: &Path) -> Vec<PathBuf> {
    place::list(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_replaced_listed_and_removed() {
        let folder = std::env::temp_dir().join(format!("ad_notes_{}", uuid::Uuid::new_v4()));
        let (one, two) = (folder.join("one.json"), folder.join("two.json"));
        assert!(list(&folder).is_empty());
        write(&two, "2").unwrap();
        write(&one, "first").unwrap();
        write_through(&one, "second").unwrap();
        assert_eq!(read(&one).unwrap(), "second");
        // Nothing unfinished is left behind.
        assert_eq!(list(&folder), [one.clone(), two]);
        remove(&one).unwrap();
        assert!(read(&one).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
