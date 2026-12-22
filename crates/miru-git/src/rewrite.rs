//! History-changing operations: merge, rebase, cherry-pick, revert, reset,
//! operations interrupted by conflicts, and undo through the reflog.

use std::{ffi::OsStr, fs};

use crate::{Error, Repository, Result};

/// How `merge` may integrate the other branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeMode {
    /// Fast-forward when possible, otherwise a merge commit.
    Default,
    /// Always create a merge commit.
    NoFastForward,
    /// Only fast-forward; fail otherwise.
    FastForwardOnly,
    /// Stage the combined changes without committing (`--squash`).
    Squash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

/// What a history operation left behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Finished.
    Done,
    /// Stopped on conflicts; resolve them, then continue or abort.
    Conflicts,
}

/// An operation git has started but not finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InProgress {
    Merge,
    Rebase {
        /// The branch being rebased, e.g. `feature`.
        branch: Option<String>,
        /// (current step, total steps).
        step: Option<(u32, u32)>,
        interactive: bool,
    },
    CherryPick,
    Revert,
}

impl InProgress {
    /// Whether `skip` applies (dropping the current commit).
    pub fn can_skip(&self) -> bool {
        !matches!(self, InProgress::Merge)
    }
}

/// What "undo" would revert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoAction {
    /// The reflog message of the action, e.g. `commit: Fix crash`.
    pub description: String,
    kind: UndoKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum UndoKind {
    /// Switch back to where a checkout came from.
    Checkout { target: String },
    /// Move the current branch (or detached HEAD) back.
    Reset { target: String },
}

impl Repository {
    /// Runs git with `GIT_EDITOR` disabled, so commands that would open an
    /// editor (continue, squash, revert) accept the prepared message.
    fn run_no_editor<I, S>(&self, args: I) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = self
            .command()
            .env("GIT_EDITOR", ":")
            .env("GIT_SEQUENCE_EDITOR", ":")
            .args(args)
            .output()
            .map_err(Error::Spawn)?;
        crate::repo::check(output)
    }

    /// Runs an operation that may stop on conflicts: a failure that leaves
    /// an operation in progress means conflicts, not an error.
    fn run_stoppable(&self, args: &[&str]) -> Result<Outcome> {
        match self.run_no_editor(args) {
            Ok(_) => Ok(if self.in_progress().is_some() {
                Outcome::Conflicts
            } else {
                Outcome::Done
            }),
            Err(error) => {
                if self.in_progress().is_some() && self.has_conflicts()? {
                    Ok(Outcome::Conflicts)
                } else {
                    Err(error)
                }
            }
        }
    }

    fn has_conflicts(&self) -> Result<bool> {
        Ok(!self
            .run_string(["diff", "--name-only", "--diff-filter=U"])?
            .trim()
            .is_empty())
    }

    fn parent_count(&self, rev: &str) -> Result<usize> {
        let output = self.run_string(["rev-list", "--parents", "-n", "1", rev, "--"])?;
        Ok(output.split_whitespace().count().saturating_sub(1))
    }

    /// Merges `rev` into the current branch.
    pub fn merge(&self, rev: &str, mode: MergeMode) -> Result<Outcome> {
        let mut args = vec!["merge", "--no-edit"];
        match mode {
            MergeMode::Default => {}
            MergeMode::NoFastForward => args.push("--no-ff"),
            MergeMode::FastForwardOnly => args.push("--ff-only"),
            MergeMode::Squash => args.push("--squash"),
        }
        args.push(rev);
        self.run_stoppable(&args)
    }

    /// Rebases the current branch onto `onto`.
    pub fn rebase(&self, onto: &str) -> Result<Outcome> {
        self.run_stoppable(&["rebase", onto])
    }

    /// Applies the changes of `rev` on top of HEAD as a new commit.
    pub fn cherry_pick(&self, rev: &str) -> Result<Outcome> {
        if self.parent_count(rev)? > 1 {
            self.run_stoppable(&["cherry-pick", "-m", "1", rev])
        } else {
            self.run_stoppable(&["cherry-pick", rev])
        }
    }

    /// Creates a commit undoing `rev`.
    pub fn revert(&self, rev: &str) -> Result<Outcome> {
        if self.parent_count(rev)? > 1 {
            self.run_stoppable(&["revert", "--no-edit", "-m", "1", rev])
        } else {
            self.run_stoppable(&["revert", "--no-edit", rev])
        }
    }

    /// Moves the current branch (or detached HEAD) to `rev`.
    pub fn reset(&self, rev: &str, mode: ResetMode) -> Result<()> {
        let mode = match mode {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        };
        self.run(["reset", "-q", mode, rev, "--"])?;
        Ok(())
    }

    /// The operation git is in the middle of, if any.
    pub fn in_progress(&self) -> Option<InProgress> {
        let git_dir = self.git_dir();
        let read = |name: &str| {
            fs::read_to_string(git_dir.join(name))
                .ok()
                .map(|s| s.trim().to_owned())
        };
        for (dir, interactive) in [("rebase-merge", true), ("rebase-apply", false)] {
            if git_dir.join(dir).is_dir() {
                // `git am` also uses rebase-apply.
                if dir == "rebase-apply" && git_dir.join("rebase-apply/applying").exists() {
                    continue;
                }
                let branch = read(&format!("{dir}/head-name"))
                    .map(|name| name.trim_start_matches("refs/heads/").to_owned())
                    .filter(|name| name != "detached HEAD");
                let (current, total) = if dir == "rebase-merge" {
                    (read("rebase-merge/msgnum"), read("rebase-merge/end"))
                } else {
                    (read("rebase-apply/next"), read("rebase-apply/last"))
                };
                let step = current
                    .and_then(|c| c.parse().ok())
                    .zip(total.and_then(|t| t.parse().ok()));
                let interactive = interactive && git_dir.join("rebase-merge/interactive").exists();
                return Some(InProgress::Rebase {
                    branch,
                    step,
                    interactive,
                });
            }
        }
        if git_dir.join("MERGE_HEAD").exists() {
            return Some(InProgress::Merge);
        }
        if git_dir.join("CHERRY_PICK_HEAD").exists() {
            return Some(InProgress::CherryPick);
        }
        if git_dir.join("REVERT_HEAD").exists() {
            return Some(InProgress::Revert);
        }
        None
    }

    /// Continues the operation in progress once conflicts are resolved.
    pub fn continue_operation(&self) -> Result<Outcome> {
        let Some(operation) = self.in_progress() else {
            return Ok(Outcome::Done);
        };
        if self.has_conflicts()? {
            return Err(Error::Git(
                "未解決のコンフリクトがあります。すべて解決してから続行してください".into(),
            ));
        }
        match operation {
            InProgress::Merge => {
                // Without an editor git keeps the "# Conflicts:" comments
                // unless told to strip them.
                self.run_stoppable(&["commit", "--no-edit", "--cleanup=strip", "--quiet"])
            }
            InProgress::Rebase { .. } => self.run_stoppable(&["rebase", "--continue"]),
            InProgress::CherryPick => self.run_stoppable(&["cherry-pick", "--continue"]),
            InProgress::Revert => self.run_stoppable(&["revert", "--continue"]),
        }
    }

    /// Abandons the operation in progress, restoring the state before it.
    pub fn abort_operation(&self) -> Result<()> {
        let args: &[&str] = match self.in_progress() {
            None => return Ok(()),
            Some(InProgress::Merge) => &["merge", "--abort"],
            Some(InProgress::Rebase { .. }) => &["rebase", "--abort"],
            Some(InProgress::CherryPick) => &["cherry-pick", "--abort"],
            Some(InProgress::Revert) => &["revert", "--abort"],
        };
        self.run_no_editor(args)?;
        Ok(())
    }

    /// Skips the commit that stopped a rebase, cherry-pick or revert.
    pub fn skip_operation(&self) -> Result<Outcome> {
        match self.in_progress() {
            Some(InProgress::Rebase { .. }) => self.run_stoppable(&["rebase", "--skip"]),
            Some(InProgress::CherryPick) => self.run_stoppable(&["cherry-pick", "--skip"]),
            Some(InProgress::Revert) => self.run_stoppable(&["revert", "--skip"]),
            _ => Err(Error::Git("スキップできる操作がありません".into())),
        }
    }

    /// Resolves a conflicted file by taking one side whole, and marks it
    /// resolved. `ours` is HEAD's side (during a rebase, the branch being
    /// rebased onto).
    pub fn resolve_with_side(&self, path: &str, ours: bool) -> Result<()> {
        self.run([
            "checkout",
            if ours { "--ours" } else { "--theirs" },
            "--",
            path,
        ])?;
        self.mark_resolved(path)
    }

    /// Marks a conflicted file resolved with its current contents.
    pub fn mark_resolved(&self, path: &str) -> Result<()> {
        if self.workdir().join(path).exists() {
            self.run(["add", "--", path])?;
        } else {
            self.run(["rm", "--quiet", "--cached", "--", path])?;
        }
        Ok(())
    }

    /// Opens the configured merge tool for a conflicted file and waits for
    /// it to close.
    pub fn run_mergetool(&self, path: &str) -> Result<()> {
        self.run(["mergetool", "--no-prompt", "--", path])?;
        Ok(())
    }

    /// The most recent undoable action, from the reflog.
    pub fn undo_action(&self) -> Result<Option<UndoAction>> {
        if self.in_progress().is_some() {
            return Ok(None);
        }
        let head_log = self.reflog("HEAD", 2)?;
        let Some((_, message)) = head_log.first() else {
            return Ok(None);
        };
        if let Some(rest) = message.strip_prefix("checkout: moving from ") {
            let Some((from, _)) = rest.split_once(" to ") else {
                return Ok(None);
            };
            return Ok(Some(UndoAction {
                description: message.clone(),
                kind: UndoKind::Checkout {
                    target: from.to_owned(),
                },
            }));
        }
        // Commits, merges, rebases and resets: move the branch back to
        // where it was. The branch's own reflog has one entry per action,
        // where HEAD's has one per rebased commit.
        let log = match self.head()?.branch() {
            Some(branch) => self.reflog(&format!("refs/heads/{branch}"), 2)?,
            None => head_log,
        };
        match log.as_slice() {
            [(_, message), (previous, _), ..] => Ok(Some(UndoAction {
                description: message.clone(),
                kind: UndoKind::Reset {
                    target: previous.clone(),
                },
            })),
            _ => Ok(None),
        }
    }

    /// Reverts `action`. Fails rather than losing uncommitted changes.
    pub fn undo(&self, action: &UndoAction) -> Result<()> {
        match &action.kind {
            UndoKind::Checkout { target } => {
                if self.rev_exists(&format!("refs/heads/{target}")) {
                    self.checkout_branch(target)
                } else {
                    self.checkout_detached(target)
                }
            }
            UndoKind::Reset { target } => {
                self.run(["reset", "-q", "--keep", target])?;
                Ok(())
            }
        }
    }

    /// (commit, message) of the newest `count` reflog entries of `reference`.
    fn reflog(&self, reference: &str, count: usize) -> Result<Vec<(String, String)>> {
        let output = match self.run_string([
            "reflog",
            "show",
            &format!("-n{count}"),
            "--format=%H%x00%gs",
            reference,
            "--",
        ]) {
            Ok(output) => output,
            // No reflog yet (fresh repository).
            Err(_) => return Ok(Vec::new()),
        };
        Ok(output
            .lines()
            .filter_map(|line| line.split_once('\0'))
            .map(|(id, message)| (id.to_owned(), message.to_owned()))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::test_support::Fixture;

    /// main: a — b, topic: a — c (touching the same file as b on conflict).
    fn diverged(conflict: bool) -> Fixture {
        let fixture = Fixture::new();
        fixture.commit("a.txt", "base\n", "a");
        fixture.git(&["branch", "topic"]);
        fixture.commit("b.txt", "main\n", "b");
        fixture.git(&["checkout", "-q", "topic"]);
        if conflict {
            fixture.commit("b.txt", "topic\n", "c");
        } else {
            fixture.commit("c.txt", "topic\n", "c");
        }
        fixture.git(&["checkout", "-q", "main"]);
        fixture
    }

    fn subject(fixture: &Fixture, rev: &str) -> String {
        fixture
            .git(&["log", "-1", "--format=%s", rev])
            .trim()
            .to_owned()
    }

    #[test]
    fn merge_modes() {
        let fixture = diverged(false);
        let repo = &fixture.repo;
        assert!(repo.merge("topic", MergeMode::FastForwardOnly).is_err());
        assert_eq!(
            repo.merge("topic", MergeMode::Default).unwrap(),
            Outcome::Done
        );
        assert_eq!(repo.parent_count("HEAD").unwrap(), 2);
        assert_eq!(repo.in_progress(), None);
    }

    #[test]
    fn merge_conflict_continue_and_abort() {
        let fixture = diverged(true);
        let repo = &fixture.repo;
        assert_eq!(
            repo.merge("topic", MergeMode::Default).unwrap(),
            Outcome::Conflicts
        );
        assert_eq!(repo.in_progress(), Some(InProgress::Merge));
        assert_eq!(repo.status().unwrap().conflicted.len(), 1);
        assert!(repo.continue_operation().is_err());
        repo.abort_operation().unwrap();
        assert_eq!(repo.in_progress(), None);
        assert!(repo.status().unwrap().is_clean());

        // Resolve by taking theirs, then continue.
        repo.merge("topic", MergeMode::Default).unwrap();
        repo.resolve_with_side("b.txt", false).unwrap();
        assert_eq!(repo.continue_operation().unwrap(), Outcome::Done);
        assert_eq!(repo.in_progress(), None);
        assert_eq!(
            fs::read_to_string(fixture.path().join("b.txt")).unwrap(),
            "topic\n"
        );
        assert_eq!(repo.parent_count("HEAD").unwrap(), 2);
        let message = fixture.git(&["log", "-1", "--format=%B"]);
        assert!(!message.contains('#'), "{message}");
    }

    #[test]
    fn rebase_with_conflict_and_skip() {
        let fixture = diverged(false);
        let repo = &fixture.repo;
        repo.checkout_branch("topic").unwrap();
        assert_eq!(repo.rebase("main").unwrap(), Outcome::Done);
        assert_eq!(subject(&fixture, "HEAD~1"), "b");

        let fixture = diverged(true);
        let repo = &fixture.repo;
        repo.checkout_branch("topic").unwrap();
        assert_eq!(repo.rebase("main").unwrap(), Outcome::Conflicts);
        assert!(matches!(
            repo.in_progress(),
            Some(InProgress::Rebase { branch: Some(ref b), .. }) if b == "topic"
        ));
        assert_eq!(repo.skip_operation().unwrap(), Outcome::Done);
        assert_eq!(repo.in_progress(), None);
        assert_eq!(subject(&fixture, "HEAD"), "b");
    }

    #[test]
    fn rebase_continue_after_resolving() {
        let fixture = diverged(true);
        let repo = &fixture.repo;
        repo.checkout_branch("topic").unwrap();
        repo.rebase("main").unwrap();
        fixture.write("b.txt", "both\n");
        repo.mark_resolved("b.txt").unwrap();
        assert_eq!(repo.continue_operation().unwrap(), Outcome::Done);
        assert_eq!(subject(&fixture, "HEAD"), "c");
        assert_eq!(subject(&fixture, "HEAD~1"), "b");
    }

    #[test]
    fn cherry_pick_revert_reset() {
        let fixture = diverged(false);
        let repo = &fixture.repo;
        let topic = fixture.git(&["rev-parse", "topic"]).trim().to_owned();
        assert_eq!(repo.cherry_pick(&topic).unwrap(), Outcome::Done);
        assert_eq!(subject(&fixture, "HEAD"), "c");
        assert!(fixture.path().join("c.txt").exists());

        assert_eq!(repo.revert("HEAD").unwrap(), Outcome::Done);
        assert!(subject(&fixture, "HEAD").starts_with("Revert"));
        assert!(!fixture.path().join("c.txt").exists());

        repo.reset("HEAD~2", ResetMode::Hard).unwrap();
        assert_eq!(subject(&fixture, "HEAD"), "b");
        repo.reset("HEAD~1", ResetMode::Soft).unwrap();
        assert_eq!(repo.status().unwrap().staged.len(), 1);
    }

    #[test]
    fn undo_commit_checkout_and_merge() {
        let fixture = diverged(false);
        let repo = &fixture.repo;

        // Undo a commit: the branch moves back, nothing else changes.
        let before = fixture.git(&["rev-parse", "HEAD"]);
        fixture.commit("d.txt", "d", "d");
        let action = repo.undo_action().unwrap().unwrap();
        assert!(action.description.starts_with("commit"), "{action:?}");
        repo.undo(&action).unwrap();
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), before);

        // Undo a checkout.
        repo.checkout_branch("topic").unwrap();
        let action = repo.undo_action().unwrap().unwrap();
        repo.undo(&action).unwrap();
        assert_eq!(repo.head().unwrap().branch(), Some("main"));

        // Undo a merge.
        repo.merge("topic", MergeMode::NoFastForward).unwrap();
        let action = repo.undo_action().unwrap().unwrap();
        assert!(action.description.starts_with("merge"), "{action:?}");
        repo.undo(&action).unwrap();
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), before);
    }

    #[test]
    fn undo_a_rebase_restores_the_branch() {
        let fixture = diverged(false);
        let repo = &fixture.repo;
        repo.checkout_branch("topic").unwrap();
        let before = fixture.git(&["rev-parse", "HEAD"]);
        repo.rebase("main").unwrap();
        let action = repo.undo_action().unwrap().unwrap();
        assert!(action.description.starts_with("rebase"), "{action:?}");
        repo.undo(&action).unwrap();
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), before);
    }
}
