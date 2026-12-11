//! Where Chatterino keeps its files.
//!
//! Ported from `singletons/Paths.cpp` and `common/Modes.cpp`. The layout
//! under the root is the same as the C++ app's (`Settings`, `Cache`,
//! `Logs`, ...). The root itself is different on purpose: the Rust app
//! uses `Chatterino2-Rust` so it never overwrites the settings of an
//! installed C++ Chatterino running beside it. [`Paths::cpp_root`] points
//! at the C++ folder for importing.

use std::io;
use std::path::{Path, PathBuf};

/// The app-data folder and its subfolders (`Paths::initSubDirectories`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// `rootAppDataDirectory`.
    pub root: PathBuf,
    pub settings: PathBuf,
    /// The default cache folder; see [`Paths::cache_directory`].
    pub cache: PathBuf,
    pub logs: PathBuf,
    pub misc: PathBuf,
    /// `ProfileAvatars/twitch`.
    pub avatars: PathBuf,
    pub plugins: PathBuf,
    pub themes: PathBuf,
    pub crashdumps: PathBuf,
    pub dictionaries: PathBuf,
    /// Whether this is a portable install (`Modes::isPortable`).
    pub portable: bool,
}

impl Paths {
    /// Finds the root and creates every subfolder.
    ///
    /// `portable_dir` is `--portable-dir` style override. Without it, the
    /// app is portable if `modes` next to the executable has a line
    /// `portable`, and then the executable's folder is the root.
    pub fn new(portable_dir: Option<PathBuf>) -> io::Result<Self> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let portable = portable_dir.is_some() || exe_dir.as_deref().is_some_and(is_portable);
        let root = match (portable_dir, exe_dir) {
            (Some(dir), _) => dir,
            (None, Some(dir)) if portable => dir,
            _ => app_data_location(RUST_APP_NAME)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no app data folder"))?,
        };
        Self::at(root, portable)
    }

    /// The layout under `root`, creating every folder.
    pub fn at(root: PathBuf, portable: bool) -> io::Result<Self> {
        let make = |name: &str| -> io::Result<PathBuf> {
            let path = root.join(name);
            std::fs::create_dir_all(&path)?;
            Ok(path)
        };
        std::fs::create_dir_all(&root)?;
        Ok(Self {
            settings: make("Settings")?,
            cache: make("Cache")?,
            logs: make("Logs")?,
            misc: make("Misc")?,
            avatars: make(&format!(
                "ProfileAvatars{}twitch",
                std::path::MAIN_SEPARATOR
            ))?,
            plugins: make("Plugins")?,
            themes: make("Themes")?,
            crashdumps: make("Crashes")?,
            dictionaries: make("Dictionaries")?,
            root,
            portable,
        })
    }

    /// `Paths::cacheDirectory`: the `/cache/path` setting if it is set,
    /// otherwise `Cache` under the root.
    pub fn cache_directory(&self, setting: &str) -> PathBuf {
        if setting.is_empty() {
            self.cache.clone()
        } else {
            let path = PathBuf::from(setting);
            let _ = std::fs::create_dir_all(&path);
            path
        }
    }

    /// The installed C++ Chatterino's root, which may not exist.
    pub fn cpp_root() -> Option<PathBuf> {
        app_data_location(CPP_APP_NAME)
    }
}

/// The Rust app's folder name under the platform's app data folder.
#[cfg(windows)]
const RUST_APP_NAME: &str = "Chatterino2-Rust";
#[cfg(not(windows))]
const RUST_APP_NAME: &str = "chatterino-rust";

/// `QStandardPaths::AppDataLocation` for the application name
/// `chatterino`; on Windows Chatterino renames it to `Chatterino2`, since
/// Chatterino 1 owns `Chatterino`.
#[cfg(windows)]
const CPP_APP_NAME: &str = "Chatterino2";
#[cfg(not(windows))]
const CPP_APP_NAME: &str = "chatterino";

/// `QStandardPaths::writableLocation(AppDataLocation)` for `name`.
fn app_data_location(name: &str) -> Option<PathBuf> {
    let env = |key| {
        std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        env("APPDATA")?
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support")
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))?
    };
    Some(base.join(name))
}

/// `Modes`: a `modes` file next to the executable with a line `portable`.
fn is_portable(exe_dir: &Path) -> bool {
    std::fs::read_to_string(exe_dir.join("modes"))
        .is_ok_and(|text| text.lines().any(|l| l.trim() == "portable"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("c2-paths-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn creates_the_cpp_layout() {
        let root = temp("layout");
        let paths = Paths::at(root.clone(), false).unwrap();
        for dir in [
            "Settings", "Cache", "Logs", "Misc", "Plugins", "Themes", "Crashes",
        ] {
            assert!(root.join(dir).is_dir(), "{dir}");
        }
        assert!(root.join("ProfileAvatars").join("twitch").is_dir());
        assert_eq!(paths.cache_directory(""), root.join("Cache"));
        let custom = root.join("custom");
        assert_eq!(paths.cache_directory(custom.to_str().unwrap()), custom);
        assert!(custom.is_dir());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn modes_file_makes_it_portable() {
        let dir = temp("modes");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_portable(&dir));
        std::fs::write(dir.join("modes"), "externally-packaged\r\n portable \n").unwrap();
        assert!(is_portable(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn override_is_portable() {
        let dir = temp("override");
        let paths = Paths::new(Some(dir.clone())).unwrap();
        assert!(paths.portable);
        assert_eq!(paths.root, dir);
        let _ = std::fs::remove_dir_all(dir);
    }
}
