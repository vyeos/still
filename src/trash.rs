//! Files on their way out: to the Recycle Bin or Trash, never gone for good, and
//! back from there.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};

/// What this system calls it.
pub const NAME: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };

/// A file in the trash, to bring it back.
pub struct Trashed {
    pub path: PathBuf,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    place: system::Place,
}

/// Moves a file to the trash. An error leaves it where it was.
pub fn delete(path: &Path) -> Result<Trashed> {
    // The trash knows files by their full names.
    let path = std::path::absolute(path)?;
    let place = system::delete(&path).map_err(|err| anyhow!("This file can't go to the {NAME}: {err}."))?;
    if std::fs::symlink_metadata(&path).is_ok() {
        bail!("This file can't go to the {NAME}.");
    }
    Ok(Trashed { path, place })
}

impl Trashed {
    /// Puts the file back where it was, unless another has its name by now.
    pub fn restore(&self) -> Result<()> {
        if std::fs::symlink_metadata(&self.path).is_ok() {
            bail!("Another file has its name now.");
        }
        system::restore(self).map_err(|err| anyhow!("Can't bring it back from the {NAME}: {err}."))
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::path::{Path, PathBuf};

    use anyhow::{Context as _, Result, anyhow};
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    /// Where in the Trash it is.
    pub type Place = PathBuf;

    pub fn delete(path: &Path) -> Result<Place> {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str().context("its name can't be read")?));
        let mut place = None;
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, Some(&mut place))
            .map_err(|err| anyhow!("{}", err.localizedDescription().to_string().trim_end_matches('.')))?;
        let place = place.and_then(|url| url.path()).context("it is there, but its place isn't known")?;
        Ok(place.to_string().into())
    }

    pub fn restore(file: &super::Trashed) -> Result<()> {
        Ok(std::fs::rename(&file.place, &file.path)?)
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    use std::path::Path;

    use anyhow::{Context as _, Result, anyhow};
    use trash::os_limited::{list, restore_all};

    /// Found by its old name when it is wanted: listing the trash takes a while.
    pub type Place = ();

    pub fn delete(path: &Path) -> Result<Place> {
        apart(|| trash::delete(path)).map_err(plain)
    }

    pub fn restore(file: &super::Trashed) -> Result<()> {
        let same = |found: &Path| match (found.parent(), file.path.parent()) {
            // Links on the way to the folder may be named or followed.
            (Some(a), Some(b)) => {
                found.file_name() == file.path.file_name() && (a == b || a.canonicalize().ok() == b.canonicalize().ok())
            }
            _ => false,
        };
        let items = apart(list).map_err(plain)?;
        // The latest of that name.
        let item = items.into_iter().filter(|i| same(&i.original_path())).max_by_key(|i| i.time_deleted);
        let item = item.context("it isn't there any more")?;
        apart(|| restore_all([item])).map_err(plain)
    }

    /// Runs `work` on a thread of its own. Windows' Recycle Bin wants one that is a
    /// single-threaded apartment, and GPUI's background threads belong to the other
    /// kind for good: there it refuses every file.
    fn apart<T: Send>(work: impl FnOnce() -> T + Send) -> T {
        if !cfg!(windows) {
            return work();
        }
        std::thread::scope(|threads| threads.spawn(work).join()).unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }

    fn plain(err: trash::Error) -> anyhow::Error {
        match err {
            trash::Error::Os { description, .. } | trash::Error::Unknown { description } => {
                anyhow!("{}", description.trim().trim_end_matches('.'))
            }
            trash::Error::CouldNotAccess { target } => anyhow!("{target} can't be reached"),
            other => anyhow!("{}", other.to_string().trim().trim_end_matches('.')),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        round_trip("trash");
    }

    /// Still does this on GPUI's background threads, which are Windows' thread pool:
    /// another kind than the Recycle Bin wants.
    #[cfg(windows)]
    #[test]
    fn there_and_back_from_a_background_thread() {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
        std::thread::spawn(|| {
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.unwrap();
            round_trip("trash-background");
            unsafe { CoUninitialize() };
        })
        .join()
        .unwrap();
    }

    /// Through the system's own trash, and back out of it.
    fn round_trip(folder: &str) {
        let dir = crate::save::tests::folder(folder);
        let path = dir.join("still test photo.png");
        std::fs::write(&path, b"first").unwrap();
        let first = delete(&path).unwrap();
        assert!(!path.exists());
        std::fs::write(&path, b"second").unwrap();
        assert!(first.restore().unwrap_err().to_string().contains("name"), "never over another file");
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        std::fs::remove_file(&path).unwrap();
        first.restore().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert!(delete(&dir.join("not there.png")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
