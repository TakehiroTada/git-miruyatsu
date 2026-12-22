//! Branches, tags, checkout and stashes.

use crate::{Error, Repository, Result};

impl Repository {
    /// Whether `name` is a valid new branch name.
    pub fn is_valid_branch_name(&self, name: &str) -> bool {
        !name.is_empty()
            && !name.starts_with('-')
            && self.run(["check-ref-format", "--branch", name]).is_ok()
    }

    /// Whether `name` is a valid new tag name.
    pub fn is_valid_tag_name(&self, name: &str) -> bool {
        !name.is_empty()
            && !name.starts_with('-')
            && self
                .run(["check-ref-format", &format!("refs/tags/{name}")])
                .is_ok()
    }

    /// Switches to a local branch.
    pub fn checkout_branch(&self, name: &str) -> Result<()> {
        self.run(["checkout", "-q", name, "--"])?;
        Ok(())
    }

    /// Checks out a remote branch: switches to the local branch of the same
    /// name if it exists, otherwise creates it tracking the remote one.
    /// `remote_branch` is the short name, e.g. `origin/feature`.
    pub fn checkout_remote_branch(&self, remote_branch: &str, local_name: &str) -> Result<()> {
        if self.rev_exists(&format!("refs/heads/{local_name}")) {
            return self.checkout_branch(local_name);
        }
        self.run([
            "checkout",
            "-q",
            "--track",
            "-b",
            local_name,
            remote_branch,
            "--",
        ])?;
        Ok(())
    }

    /// Detaches HEAD at a commit.
    pub fn checkout_detached(&self, rev: &str) -> Result<()> {
        self.run(["checkout", "-q", "--detach", rev, "--"])?;
        Ok(())
    }

    /// Creates a branch at `start` (a commit or ref), optionally switching
    /// to it.
    pub fn create_branch(&self, name: &str, start: &str, checkout: bool) -> Result<()> {
        if !self.is_valid_branch_name(name) {
            return Err(Error::Git(format!("ブランチ名 '{name}' は使用できません")));
        }
        if checkout {
            self.run(["checkout", "-q", "-b", name, start, "--"])?;
        } else {
            self.run(["branch", "--no-track", name, start])?;
        }
        Ok(())
    }

    /// Deletes a local branch. Without `force`, git refuses to delete a
    /// branch that is not merged into its upstream or HEAD.
    pub fn delete_branch(&self, name: &str, force: bool) -> Result<()> {
        self.run(["branch", if force { "-D" } else { "-d" }, "--", name])?;
        Ok(())
    }

    pub fn rename_branch(&self, old: &str, new: &str) -> Result<()> {
        if !self.is_valid_branch_name(new) {
            return Err(Error::Git(format!("ブランチ名 '{new}' は使用できません")));
        }
        self.run(["branch", "-m", "--", old, new])?;
        Ok(())
    }

    /// Creates a tag at `target`; annotated when `message` is non-empty.
    pub fn create_tag(&self, name: &str, target: &str, message: Option<&str>) -> Result<()> {
        if !self.is_valid_tag_name(name) {
            return Err(Error::Git(format!("タグ名 '{name}' は使用できません")));
        }
        match message.map(str::trim).filter(|m| !m.is_empty()) {
            Some(message) => {
                self.run_with_input(
                    ["tag", "-a", "--cleanup=strip", "-F", "-", name, target],
                    message.as_bytes(),
                )?;
            }
            None => {
                // With `tag.gpgSign` set git would turn even a lightweight tag
                // into a signed one and ask for a message.
                self.run(["-c", "tag.gpgSign=false", "tag", name, target])?;
            }
        }
        Ok(())
    }

    pub fn delete_tag(&self, name: &str) -> Result<()> {
        self.run(["tag", "-d", name])?;
        Ok(())
    }

    /// Stashes the working tree and index, including untracked files.
    pub fn stash_save(&self, message: Option<&str>, include_untracked: bool) -> Result<()> {
        let mut args = vec!["stash", "push", "--quiet"];
        if include_untracked {
            args.push("--include-untracked");
        }
        if let Some(message) = message.map(str::trim).filter(|m| !m.is_empty()) {
            args.extend(["--message", message]);
        }
        self.run(args)?;
        Ok(())
    }

    /// Applies `stash@{index}`, restoring the index too where possible.
    pub fn stash_apply(&self, index: usize) -> Result<()> {
        self.run(["stash", "apply", "--quiet", &format!("stash@{{{index}}}")])?;
        Ok(())
    }

    pub fn stash_pop(&self, index: usize) -> Result<()> {
        self.run(["stash", "pop", "--quiet", &format!("stash@{{{index}}}")])?;
        Ok(())
    }

    pub fn stash_drop(&self, index: usize) -> Result<()> {
        self.run(["stash", "drop", "--quiet", &format!("stash@{{{index}}}")])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::repo::test_support::Fixture;

    fn branches(fixture: &Fixture) -> Vec<String> {
        fixture
            .git(&["for-each-ref", "--format=%(refname:short)", "refs/heads"])
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn creates_renames_and_deletes_branches() {
        let fixture = Fixture::new();
        let first = fixture.commit("a.txt", "1", "first");
        let repo = &fixture.repo;

        repo.create_branch("topic", &first, false).unwrap();
        assert_eq!(branches(&fixture), ["main", "topic"]);
        assert_eq!(repo.head().unwrap().branch(), Some("main"));

        repo.rename_branch("topic", "feature/x").unwrap();
        assert_eq!(branches(&fixture), ["feature/x", "main"]);

        repo.checkout_branch("feature/x").unwrap();
        assert_eq!(repo.head().unwrap().branch(), Some("feature/x"));
        fixture.commit("b.txt", "2", "second");
        repo.checkout_branch("main").unwrap();

        // Not merged: a plain delete fails, a forced one succeeds.
        assert!(repo.delete_branch("feature/x", false).is_err());
        repo.delete_branch("feature/x", true).unwrap();
        assert_eq!(branches(&fixture), ["main"]);

        assert!(repo.create_branch("bad..name", "HEAD", false).is_err());
        assert!(repo.create_branch("-x", "HEAD", false).is_err());

        repo.create_branch("new", "HEAD", true).unwrap();
        assert_eq!(repo.head().unwrap().branch(), Some("new"));
    }

    #[test]
    fn detached_checkout() {
        let fixture = Fixture::new();
        let first = fixture.commit("a.txt", "1", "first");
        fixture.commit("a.txt", "2", "second");
        fixture.repo.checkout_detached(&first).unwrap();
        let head = fixture.repo.head().unwrap();
        assert_eq!(head.branch(), None);
        assert_eq!(head.target().map(|t| t.to_string()), Some(first));
    }

    #[test]
    fn tags() {
        let fixture = Fixture::new();
        let first = fixture.commit("a.txt", "1", "first");
        let repo = &fixture.repo;
        repo.create_tag("v1", &first, None).unwrap();
        repo.create_tag("v2", &first, Some("Release 2\n")).unwrap();
        assert_eq!(fixture.git(&["cat-file", "-t", "v1"]).trim(), "commit");
        assert_eq!(fixture.git(&["cat-file", "-t", "v2"]).trim(), "tag");
        assert!(repo.create_tag("v1", &first, None).is_err());
        assert!(repo.create_tag("bad tag", &first, None).is_err());
        // Lightweight tags work even when the user signs tags by default.
        fixture.git(&["config", "tag.gpgSign", "true"]);
        repo.create_tag("v3", &first, None).unwrap();
        assert_eq!(fixture.git(&["cat-file", "-t", "v3"]).trim(), "commit");
        fixture.git(&["config", "tag.gpgSign", "false"]);
        repo.delete_tag("v3").unwrap();
        repo.delete_tag("v1").unwrap();
        assert_eq!(fixture.git(&["tag"]).trim(), "v2");
    }

    #[test]
    fn stash_round_trip() {
        let fixture = Fixture::new();
        fixture.commit("a.txt", "1", "first");
        let repo = &fixture.repo;
        fixture.write("a.txt", "changed");
        fixture.write("new.txt", "untracked");
        repo.stash_save(Some("work"), true).unwrap();
        assert!(repo.status().unwrap().is_clean());
        let stashes = repo.refs().unwrap().stashes;
        assert_eq!(stashes.len(), 1);
        assert!(stashes[0].message.contains("work"));

        repo.stash_apply(0).unwrap();
        assert_eq!(repo.refs().unwrap().stashes.len(), 1);
        assert!(!repo.status().unwrap().is_clean());
        fixture.git(&["checkout", "--", "a.txt"]);
        fixture.git(&["clean", "-fq"]);

        repo.stash_pop(0).unwrap();
        assert!(repo.refs().unwrap().stashes.is_empty());
        assert_eq!(
            std::fs::read_to_string(fixture.path().join("new.txt")).unwrap(),
            "untracked"
        );

        repo.stash_save(None, false).unwrap();
        repo.stash_drop(0).unwrap();
        assert!(repo.refs().unwrap().stashes.is_empty());
    }
}
