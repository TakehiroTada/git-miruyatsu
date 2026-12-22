//! Remotes: fetch, pull and push with progress and cancellation.

use std::{
    io::Read as _,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{Error, Repository, Result};

/// One progress report from a long-running git command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// The latest progress line, e.g. `Receiving objects:  45% (450/1000)`.
    pub message: String,
    /// The percentage in that line, if any.
    pub percent: Option<u8>,
}

impl Progress {
    fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        let line = line.strip_prefix("remote:").map(str::trim).unwrap_or(line);
        if line.is_empty() {
            return None;
        }
        let percent = line.find('%').and_then(|end| {
            let start = line[..end]
                .rfind(|c: char| !c.is_ascii_digit())
                .map_or(0, |i| i + 1);
            line[start..end].parse::<u8>().ok()
        });
        Some(Self {
            message: line.to_owned(),
            percent,
        })
    }
}

/// Cancels a running remote operation from another thread.
#[derive(Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
    child: Arc<Mutex<Option<std::process::Child>>>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Ok(mut child) = self.child.lock()
            && let Some(child) = child.as_mut()
        {
            let _ = child.kill();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// How `pull` integrates the upstream changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullMode {
    FastForwardOnly,
    Merge,
    Rebase,
}

/// A local branch's upstream, split into remote and branch on the remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    pub remote: String,
    /// Full ref on the remote, e.g. `refs/heads/main`.
    pub remote_ref: String,
}

impl Repository {
    /// Names of the configured remotes.
    pub fn remotes(&self) -> Result<Vec<String>> {
        Ok(self
            .run_string(["remote"])?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// The upstream of a local branch, if it has one.
    pub fn upstream(&self, branch: &str) -> Result<Option<Upstream>> {
        let output = self.run_string([
            "for-each-ref",
            "--format=%(upstream:remotename)%00%(upstream:remoteref)",
            &format!("refs/heads/{branch}"),
        ])?;
        let line = output.lines().next().unwrap_or_default();
        let mut parts = line.split('\0');
        match (parts.next(), parts.next()) {
            (Some(remote), Some(remote_ref)) if !remote.is_empty() && !remote_ref.is_empty() => {
                Ok(Some(Upstream {
                    remote: remote.to_owned(),
                    remote_ref: remote_ref.to_owned(),
                }))
            }
            _ => Ok(None),
        }
    }

    /// `git fetch` from one remote, or all of them, pruning deleted
    /// branches.
    pub fn fetch(
        &self,
        remote: Option<&str>,
        progress: &mut dyn FnMut(Progress),
        cancel: &CancelToken,
    ) -> Result<()> {
        let mut args = vec!["fetch", "--progress", "--prune", "--tags"];
        match remote {
            Some(remote) => args.push(remote),
            None => args.push("--all"),
        }
        self.run_remote(&args, progress, cancel)
    }

    /// `git pull` of the current branch from its upstream.
    pub fn pull(
        &self,
        mode: PullMode,
        progress: &mut dyn FnMut(Progress),
        cancel: &CancelToken,
    ) -> Result<()> {
        let mode = match mode {
            PullMode::FastForwardOnly => "--ff-only",
            PullMode::Merge => "--no-rebase",
            PullMode::Rebase => "--rebase",
        };
        self.run_remote(&["pull", "--progress", "--no-edit", mode], progress, cancel)
    }

    /// Pushes local `branch`. Pushes to its upstream when it has one;
    /// otherwise to `remote` under the same name, setting the upstream.
    pub fn push(
        &self,
        branch: &str,
        remote: &str,
        force_with_lease: bool,
        progress: &mut dyn FnMut(Progress),
        cancel: &CancelToken,
    ) -> Result<()> {
        let mut args = vec!["push".to_owned(), "--progress".to_owned()];
        if force_with_lease {
            args.push("--force-with-lease".into());
        }
        match self.upstream(branch)? {
            Some(upstream) => {
                args.push(upstream.remote);
                args.push(format!("refs/heads/{branch}:{}", upstream.remote_ref));
            }
            None => {
                args.push("--set-upstream".into());
                args.push(remote.to_owned());
                args.push(format!("refs/heads/{branch}:refs/heads/{branch}"));
            }
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.run_remote(&args, progress, cancel)
    }

    /// Pushes a tag to `remote`.
    pub fn push_tag(
        &self,
        tag: &str,
        remote: &str,
        progress: &mut dyn FnMut(Progress),
        cancel: &CancelToken,
    ) -> Result<()> {
        let refspec = format!("refs/tags/{tag}:refs/tags/{tag}");
        self.run_remote(&["push", "--progress", remote, &refspec], progress, cancel)
    }

    /// Deletes a branch on a remote, e.g. `origin` / `feature`.
    pub fn delete_remote_branch(
        &self,
        remote: &str,
        branch: &str,
        progress: &mut dyn FnMut(Progress),
        cancel: &CancelToken,
    ) -> Result<()> {
        let refspec = format!(":refs/heads/{branch}");
        self.run_remote(&["push", "--progress", remote, &refspec], progress, cancel)
    }

    /// Runs a network command, reporting stderr progress lines as they
    /// arrive.
    fn run_remote(
        &self,
        args: &[&str],
        progress: &mut dyn FnMut(Progress),
        cancel: &CancelToken,
    ) -> Result<()> {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut child = self
            .command()
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(Error::Spawn)?;
        let mut stderr = child.stderr.take().expect("stderr is piped");
        *cancel.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);

        // Progress lines end in `\r` (updates) or `\n`.
        let mut all = Vec::new();
        let mut line = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let read = match stderr.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            for &byte in &buffer[..read] {
                if byte == b'\r' || byte == b'\n' {
                    if let Some(p) = Progress::parse(&String::from_utf8_lossy(&line)) {
                        progress(p);
                    }
                    if byte == b'\n' {
                        all.extend_from_slice(&line);
                        all.push(b'\n');
                    }
                    line.clear();
                } else {
                    line.push(byte);
                }
            }
        }
        all.extend_from_slice(&line);

        let child = cancel
            .child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let status = match child {
            Some(mut child) => child.wait().map_err(Error::Spawn)?,
            None => return Err(Error::Cancelled),
        };
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if status.success() {
            Ok(())
        } else {
            Err(Error::Git(error_summary(&String::from_utf8_lossy(&all))))
        }
    }
}

/// The meaningful part of a failed network command's stderr: error, fatal,
/// hint and rejection lines, without the progress noise.
fn error_summary(stderr: &str) -> String {
    let important: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| *l != "hint:" && !l.starts_with("hint: Disable this message"))
        .filter(|l| {
            l.starts_with("error:")
                || l.starts_with("fatal:")
                || l.starts_with("hint:")
                || l.starts_with("! ")
                || l.starts_with("remote: error")
                || l.contains("[rejected]")
                || l.contains("[remote rejected]")
        })
        .collect();
    if important.is_empty() {
        stderr
            .lines()
            .filter(|l| Progress::parse(l).is_some_and(|p| p.percent.is_none()))
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned()
    } else {
        important.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::test_support::{Fixture, git};

    #[test]
    fn parses_progress_lines() {
        assert_eq!(
            Progress::parse("Receiving objects:  45% (450/1000), 1.2 MiB | 3 MiB/s"),
            Some(Progress {
                message: "Receiving objects:  45% (450/1000), 1.2 MiB | 3 MiB/s".into(),
                percent: Some(45),
            })
        );
        assert_eq!(
            Progress::parse("remote: Counting objects: 100% (5/5), done.").map(|p| p.percent),
            Some(Some(100))
        );
        assert_eq!(
            Progress::parse("From /tmp/x").map(|p| p.percent),
            Some(None)
        );
        assert_eq!(Progress::parse("   "), None);
    }

    #[test]
    fn summarises_errors() {
        let stderr = "Counting objects: 100% (3/3), done.\nTo /tmp/remote\n ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs to '/tmp/remote'\nhint: Updates were rejected\n";
        assert_eq!(
            error_summary(stderr),
            "! [rejected]        main -> main (fetch first)\nerror: failed to push some refs to '/tmp/remote'\nhint: Updates were rejected"
        );
    }

    /// A clone of `origin` (a bare repository seeded with one commit).
    fn clone_pair() -> (tempfile::TempDir, Fixture) {
        let seed = Fixture::new();
        seed.commit("a.txt", "1", "first");
        let bare = tempfile::tempdir().unwrap();
        git(
            bare.path(),
            &["clone", "-q", "--bare", seed.path().to_str().unwrap(), "."],
        );
        let clone = Fixture::new();
        clone.git(&["remote", "add", "origin", bare.path().to_str().unwrap()]);
        clone.git(&["fetch", "-q", "origin"]);
        clone.git(&["checkout", "-q", "-B", "main", "--track", "origin/main"]);
        (bare, clone)
    }

    #[test]
    fn fetch_pull_push() {
        let (bare, clone) = clone_pair();
        let repo = &clone.repo;
        let cancel = CancelToken::new();
        let mut reports = Vec::new();
        let mut progress = |p: Progress| reports.push(p);

        assert_eq!(repo.remotes().unwrap(), ["origin"]);
        assert_eq!(
            repo.upstream("main").unwrap(),
            Some(Upstream {
                remote: "origin".into(),
                remote_ref: "refs/heads/main".into()
            })
        );

        // Push a new commit.
        let second = clone.commit("a.txt", "2", "second");
        repo.push("main", "origin", false, &mut progress, &cancel)
            .unwrap();
        assert_eq!(git(bare.path(), &["rev-parse", "main"]).trim(), second);

        // A new branch gets an upstream.
        repo.create_branch("topic", "HEAD", false).unwrap();
        repo.push("topic", "origin", false, &mut progress, &cancel)
            .unwrap();
        assert!(repo.upstream("topic").unwrap().is_some());

        // Someone else pushes; fetch and pull bring it in.
        let other = Fixture::new();
        other.git(&["remote", "add", "origin", bare.path().to_str().unwrap()]);
        other.git(&["fetch", "-q", "origin"]);
        other.git(&["checkout", "-q", "-B", "main", "origin/main"]);
        let third = other.commit("b.txt", "3", "third");
        other.git(&["push", "-q", "origin", "main"]);

        repo.fetch(None, &mut progress, &cancel).unwrap();
        assert_eq!(clone.git(&["rev-parse", "origin/main"]).trim(), third);
        repo.pull(PullMode::FastForwardOnly, &mut progress, &cancel)
            .unwrap();
        assert_eq!(clone.git(&["rev-parse", "HEAD"]).trim(), third);

        // Diverged: ff-only fails, push is rejected with a summary.
        other.commit("b.txt", "4", "fourth");
        other.git(&["push", "-q", "origin", "main"]);
        clone.commit("c.txt", "5", "fifth");
        let error = repo
            .push("main", "origin", false, &mut progress, &cancel)
            .unwrap_err()
            .to_string();
        assert!(error.contains("rejected"), "{error}");
        assert!(
            repo.pull(PullMode::FastForwardOnly, &mut progress, &cancel)
                .is_err()
        );
        repo.pull(PullMode::Rebase, &mut progress, &cancel).unwrap();
        repo.push("main", "origin", false, &mut progress, &cancel)
            .unwrap();

        // Tags and remote branch deletion.
        repo.create_tag("v1", "HEAD", None).unwrap();
        repo.push_tag("v1", "origin", &mut progress, &cancel)
            .unwrap();
        assert!(git(bare.path(), &["tag"]).contains("v1"));
        repo.delete_remote_branch("origin", "topic", &mut progress, &cancel)
            .unwrap();
        assert!(!git(bare.path(), &["branch"]).contains("topic"));
    }

    #[test]
    fn cancelled_before_start() {
        let (_bare, clone) = clone_pair();
        let cancel = CancelToken::new();
        cancel.cancel();
        let result = clone.repo.fetch(None, &mut |_| {}, &cancel);
        assert!(matches!(result, Err(Error::Cancelled)));
    }
}
