//! A folder that is followed when somebody renames or moves it.
//!
//! A roll is an ordinary folder, and a file manager can rename it while it is
//! open here. A path then names nothing, or worse, is made again as a second,
//! nearly empty roll. Holding the folder itself open keeps hold of the right
//! one: on Linux `/proc/self/fd/<n>` is that folder whatever it is called now.

use std::fs::File;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Folder {
    opened: PathBuf,
    handle: Option<File>,
}

impl Folder {
    /// Hold on to the folder at `path`. One that cannot be opened just keeps its path.
    pub fn open(path: &Path) -> Self {
        Self { opened: path.to_owned(), handle: File::open(path).ok().filter(|f| f.metadata().is_ok_and(|m| m.is_dir())) }
    }

    /// Where the folder is now. The path it was opened by, while that still leads to it.
    pub fn now(&self) -> PathBuf {
        if self.is_at(&self.opened) {
            return self.opened.clone();
        }
        self.by_handle().and_then(|p| std::fs::read_link(p).ok()).filter(|p| self.is_at(p)).unwrap_or_else(|| self.opened.clone())
    }

    /// `path`, which was inside the folder when the folder was at `base`, where it is now. Paths
    /// outside the folder come back as they are.
    pub fn follow(&self, base: &Path, path: &Path) -> PathBuf {
        match path.strip_prefix(base) {
            Ok(rest) => self.now().join(rest),
            Err(_) => path.to_owned(),
        }
    }

    /// A path to a file in the folder that keeps working through a rename. For opening and
    /// renaming only: it means nothing to another program or after this is dropped.
    pub(crate) fn steady(&self, name: &std::ffi::OsStr) -> PathBuf {
        self.by_handle().filter(|p| p.exists()).unwrap_or_else(|| self.opened.clone()).join(name)
    }

    #[cfg(target_os = "linux")]
    fn by_handle(&self) -> Option<PathBuf> {
        use std::os::fd::AsRawFd;
        self.handle.as_ref().map(|f| PathBuf::from(format!("/proc/self/fd/{}", f.as_raw_fd())))
    }

    #[cfg(not(target_os = "linux"))]
    fn by_handle(&self) -> Option<PathBuf> {
        None
    }

    #[cfg(unix)]
    fn is_at(&self, path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let ours = self.handle.as_ref().and_then(|f| f.metadata().ok());
        match (ours, std::fs::metadata(path)) {
            (Some(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
            _ => false,
        }
    }

    #[cfg(not(unix))]
    fn is_at(&self, path: &Path) -> bool {
        path.is_dir()
    }
}

/// Write `dest` by way of `.name.part` beside it, so that a failure leaves no half file and the
/// old file, if any. The folder may be renamed meanwhile. Returns what `write` gave and where the
/// file ended up.
pub(crate) fn write_whole<T, E: From<std::io::Error>>(dest: &Path, write: impl FnOnce(&Path) -> Result<T, E>) -> Result<(T, PathBuf), E> {
    let name = dest.file_name().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name"))?;
    let folder = Folder::open(dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")));
    let part = folder.steady(std::ffi::OsStr::new(&format!(".{}.part", name.to_string_lossy())));
    match write(&part).and_then(|v| std::fs::rename(&part, folder.steady(name)).map(|()| v).map_err(E::from)) {
        Ok(v) => Ok((v, folder.now().join(name))),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nv-folder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a")).unwrap();
        dir
    }

    #[test]
    fn a_folder_is_followed_through_renames_and_moves() {
        let dir = scratch("follow");
        let (a, b) = (dir.join("a"), dir.join("b"));
        let folder = Folder::open(&a);
        assert_eq!(folder.now(), a);
        std::fs::rename(&a, &b).unwrap();
        assert_eq!(folder.now(), b);
        // Another folder that takes the old name is not it.
        std::fs::create_dir(&a).unwrap();
        assert_eq!(folder.now(), b);
        assert_eq!(folder.follow(&a, &a.join("raw/x.tif")), b.join("raw/x.tif"));
        assert_eq!(folder.follow(&a, Path::new("/else/x.tif")), Path::new("/else/x.tif"));
        std::fs::rename(&dir, dir.with_extension("moved")).unwrap();
        assert_eq!(folder.now(), dir.with_extension("moved").join("b"), "with a folder above it");
        let _ = std::fs::remove_dir_all(dir.with_extension("moved"));
    }

    #[test]
    fn a_folder_renamed_during_a_write_still_gets_its_file() {
        let dir = scratch("write");
        let (a, b) = (dir.join("a"), dir.join("b"));
        let (_, at) = write_whole(&a.join("x.tif"), |part| {
            std::fs::write(part, b"scan")?;
            std::fs::rename(&a, &b)
        })
        .unwrap();
        assert_eq!(at, b.join("x.tif"));
        assert_eq!(std::fs::read(&at).unwrap(), b"scan");
        assert_eq!(std::fs::read_dir(&b).unwrap().count(), 1, "no part file");
        assert!(!a.exists(), "the old name is not made again");
        let failed = write_whole(&at, |part| std::fs::write(part, b"half").and(Err::<(), _>(std::io::Error::other("no"))));
        assert!(failed.is_err() && std::fs::read(&at).unwrap() == b"scan", "the old file stays");
        assert_eq!(std::fs::read_dir(&b).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
