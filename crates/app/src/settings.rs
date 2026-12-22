//! Persistent application state: recently opened repositories and UI choices.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

const MAX_RECENT: usize = 15;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub recent_repositories: Vec<PathBuf>,
    pub open_repositories: Vec<PathBuf>,
    pub dark_mode: Option<bool>,
}

impl Settings {
    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("git-miruyatsu").join("settings.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                log::warn!(
                    "ignoring unreadable settings at {}: {error}",
                    path.display()
                );
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        let result = (|| -> anyhow::Result<()> {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = path.with_extension("json.tmp");
            fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
            fs::rename(&tmp, &path)?;
            Ok(())
        })();
        if let Err(error) = result {
            log::warn!("couldn't save settings to {}: {error}", path.display());
        }
    }

    pub fn push_recent(&mut self, path: &Path) {
        self.recent_repositories.retain(|recent| recent != path);
        self.recent_repositories.insert(0, path.to_path_buf());
        self.recent_repositories.truncate(MAX_RECENT);
    }

    pub fn remove_recent(&mut self, path: &Path) {
        self.recent_repositories.retain(|recent| recent != path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_list_is_deduplicated_and_bounded() {
        let mut settings = Settings::default();
        for ix in 0..20 {
            settings.push_recent(Path::new(&format!("/repo/{ix}")));
        }
        settings.push_recent(Path::new("/repo/5"));
        assert_eq!(settings.recent_repositories.len(), MAX_RECENT);
        assert_eq!(settings.recent_repositories[0], Path::new("/repo/5"));
        assert_eq!(
            settings
                .recent_repositories
                .iter()
                .filter(|path| *path == Path::new("/repo/5"))
                .count(),
            1
        );
    }
}
