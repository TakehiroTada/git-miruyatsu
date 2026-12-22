//! Watches a repository for changes made outside the app.

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
};

use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

/// What a batch of file events requires us to re-read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Branches, tags or HEAD moved: reload history and refs.
    pub refs: bool,
    /// The index or working tree changed: reload status.
    pub status: bool,
}

impl Changes {
    pub fn any(self) -> bool {
        self.refs || self.status
    }

    fn merge(&mut self, other: Changes) {
        self.refs |= other.refs;
        self.status |= other.status;
    }
}

pub struct RepoWatcher {
    _watcher: RecommendedWatcher,
    events: Receiver<notify::Result<notify::Event>>,
    workdir: PathBuf,
    git_dir: PathBuf,
}

impl RepoWatcher {
    pub fn new(workdir: &Path, git_dir: &Path) -> notify::Result<Self> {
        let (tx, events) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(tx)?;
        watcher.watch(workdir, RecursiveMode::Recursive)?;
        // A worktree's git dir lives outside the working tree.
        if !git_dir.starts_with(workdir) {
            watcher.watch(git_dir, RecursiveMode::Recursive)?;
        }
        Ok(Self {
            _watcher: watcher,
            events,
            workdir: workdir.to_path_buf(),
            git_dir: git_dir.to_path_buf(),
        })
    }

    /// Drains pending events without blocking.
    pub fn poll(&self) -> Changes {
        let mut changes = Changes::default();
        while let Ok(event) = self.events.try_recv() {
            match event {
                Ok(event) => {
                    for path in &event.paths {
                        changes.merge(classify(path, &self.workdir, &self.git_dir));
                    }
                }
                // Overflow or a backend error: re-read everything.
                Err(_) => changes.merge(Changes {
                    refs: true,
                    status: true,
                }),
            }
        }
        changes
    }
}

/// Decides what a changed path affects.
pub fn classify(path: &Path, workdir: &Path, git_dir: &Path) -> Changes {
    if let Ok(relative) = path.strip_prefix(git_dir) {
        let relative = relative.to_string_lossy().replace('\\', "/");
        let refs = relative == "HEAD"
            || relative == "packed-refs"
            || relative == "FETCH_HEAD"
            || relative == "MERGE_HEAD"
            || relative.starts_with("refs/");
        // Merges, rebases, cherry-picks and reverts in progress.
        let operation = matches!(
            relative.as_str(),
            "MERGE_HEAD" | "CHERRY_PICK_HEAD" | "REVERT_HEAD" | "ORIG_HEAD"
        ) || relative.starts_with("rebase-merge")
            || relative.starts_with("rebase-apply");
        let refs = refs || operation;
        let status = relative == "index" || relative == "HEAD" || operation;
        let lock = relative.ends_with(".lock");
        return Changes {
            refs: refs && !lock,
            status: status && !lock,
        };
    }
    if path.starts_with(workdir) {
        return Changes {
            refs: false,
            status: true,
        };
    }
    Changes::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_paths() {
        let work = Path::new("/r");
        let git = Path::new("/r/.git");
        let c = |p: &str| classify(Path::new(p), work, git);
        assert_eq!(
            c("/r/src/main.rs"),
            Changes {
                refs: false,
                status: true
            }
        );
        assert_eq!(
            c("/r/.git/index"),
            Changes {
                refs: false,
                status: true
            }
        );
        assert_eq!(c("/r/.git/index.lock"), Changes::default());
        assert_eq!(
            c("/r/.git/HEAD"),
            Changes {
                refs: true,
                status: true
            }
        );
        assert_eq!(
            c("/r/.git/refs/heads/main"),
            Changes {
                refs: true,
                status: false
            }
        );
        assert_eq!(c("/r/.git/refs/heads/main.lock"), Changes::default());
        assert_eq!(c("/r/.git/objects/ab/cdef"), Changes::default());
        assert_eq!(c("/r/.git/logs/HEAD"), Changes::default());
        assert_eq!(c("/elsewhere/x"), Changes::default());
    }
}
