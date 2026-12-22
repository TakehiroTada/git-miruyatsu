//! Staging, discarding and committing.

use std::{fs, io::Read as _};

use crate::{Error, Repository, Result, show::PATCH_ARGS};

/// Untracked files larger than this are not turned into a patch.
const MAX_UNTRACKED_PATCH: u64 = 4 * 1024 * 1024;

impl Repository {
    /// Unified patch of one path: index → working tree (`staged == false`)
    /// or HEAD → index (`staged == true`).
    pub fn diff_path(&self, path: &str, staged: bool) -> Result<String> {
        let mut args = vec!["diff"];
        if staged {
            args.push("--cached");
        }
        args.extend_from_slice(PATCH_ARGS);
        args.extend(["--", path]);
        Ok(String::from_utf8_lossy(&self.run(args)?).into_owned())
    }

    /// A conflicted file (with its conflict markers) compared to HEAD.
    pub fn conflict_patch(&self, path: &str) -> Result<String> {
        let mut args = vec!["diff"];
        args.extend_from_slice(PATCH_ARGS);
        args.extend(["HEAD", "--", path]);
        Ok(String::from_utf8_lossy(&self.run(args)?).into_owned())
    }

    /// A "new file" patch for an untracked path, built without git so it
    /// works the same on every platform.
    pub fn untracked_patch(&self, path: &str) -> Result<String> {
        let full = self.workdir().join(path);
        let metadata = fs::metadata(&full)?;
        let header = format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n"
        );
        if metadata.len() > MAX_UNTRACKED_PATCH {
            return Ok(format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\nBinary files /dev/null and b/{path} differ\n"
            ));
        }
        let mut bytes = Vec::new();
        fs::File::open(&full)?.read_to_end(&mut bytes)?;
        if bytes.iter().take(8000).any(|&b| b == 0) {
            return Ok(format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\nBinary files /dev/null and b/{path} differ\n"
            ));
        }
        let text = String::from_utf8_lossy(&bytes);
        if text.is_empty() {
            return Ok(format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\n"
            ));
        }
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let mut patch = header;
        patch.push_str(&format!("@@ -0,0 +1,{} @@\n", lines.len()));
        for line in &lines {
            patch.push('+');
            patch.push_str(
                line.strip_suffix('\n')
                    .unwrap_or(line)
                    .trim_end_matches('\r'),
            );
            patch.push('\n');
        }
        if !text.ends_with('\n') {
            patch.push_str("\\ No newline at end of file\n");
        }
        Ok(patch)
    }

    /// `git add` the given paths (new, modified or deleted).
    pub fn stage_paths(&self, paths: &[&str]) -> Result<()> {
        let mut args = vec!["add", "-A", "--"];
        args.extend_from_slice(paths);
        self.run(args).map(drop)
    }

    pub fn stage_all(&self) -> Result<()> {
        self.run(["add", "-A"]).map(drop)
    }

    /// Removes the given paths from the index, keeping working-tree changes.
    pub fn unstage_paths(&self, paths: &[&str]) -> Result<()> {
        let mut args = if self.rev_exists("HEAD") {
            vec!["reset", "-q", "HEAD", "--"]
        } else {
            vec!["rm", "--cached", "-r", "-q", "--ignore-unmatch", "--"]
        };
        args.extend_from_slice(paths);
        self.run(args).map(drop)
    }

    pub fn unstage_all(&self) -> Result<()> {
        if self.rev_exists("HEAD") {
            self.run(["reset", "-q"]).map(drop)
        } else {
            self.run(["rm", "--cached", "-r", "-q", "--ignore-unmatch", "--", "."])
                .map(drop)
        }
    }

    /// Throws away working-tree changes of tracked paths (back to the
    /// index), and deletes untracked ones.
    pub fn discard_paths(&self, tracked: &[&str], untracked: &[&str]) -> Result<()> {
        if !tracked.is_empty() {
            let mut args = vec!["checkout", "-q", "--"];
            args.extend_from_slice(tracked);
            self.run(args)?;
        }
        if !untracked.is_empty() {
            let mut args = vec!["clean", "-f", "-q", "--"];
            args.extend_from_slice(untracked);
            self.run(args)?;
        }
        Ok(())
    }

    /// Applies a patch built by [`crate::FilePatch::partial`]: to the index
    /// (`cached`) or to the working tree, forwards or in reverse.
    pub fn apply_patch(&self, patch: &str, cached: bool, reverse: bool) -> Result<()> {
        let mut args = vec!["apply", "--recount", "--whitespace=nowarn"];
        if cached {
            args.push("--cached");
        }
        if reverse {
            args.push("-R");
        }
        args.push("-");
        self.run_with_input(args, patch.as_bytes()).map(drop)
    }

    /// Commits the index. Hooks run as usual; their output is returned in
    /// the error on failure.
    pub fn commit(&self, message: &str, amend: bool) -> Result<()> {
        if message.trim().is_empty() {
            return Err(Error::Git("コミットメッセージを入力してください".into()));
        }
        let mut args = vec!["commit", "--quiet", "--file=-", "--cleanup=strip"];
        if amend {
            args.push("--amend");
        }
        self.run_with_input(args, message.as_bytes()).map(drop)
    }

    /// The message of HEAD, for amending.
    pub fn head_message(&self) -> Result<String> {
        if !self.rev_exists("HEAD") {
            return Ok(String::new());
        }
        Ok(self
            .run_string(["log", "-1", "--format=%B", "HEAD", "--"])?
            .trim_end()
            .to_owned())
    }
}

#[cfg(test)]
mod tests {
    use crate::{ApplyDirection, FilePatch, Side, repo::test_support::Fixture};

    fn file_lines(n: usize, changed: &[usize]) -> String {
        (1..=n)
            .map(|i| {
                if changed.contains(&i) {
                    format!("line {i} changed\n")
                } else {
                    format!("line {i}\n")
                }
            })
            .collect()
    }

    #[test]
    fn stage_and_unstage_files() {
        let fixture = Fixture::new();
        fixture.commit("a.txt", "1\n", "first");
        fixture.write("a.txt", "2\n");
        fixture.write("new.txt", "new\n");
        fixture.repo.stage_paths(&["a.txt", "new.txt"]).unwrap();
        assert_eq!(fixture.repo.status().unwrap().staged.len(), 2);
        fixture.repo.unstage_paths(&["new.txt"]).unwrap();
        let status = fixture.repo.status().unwrap();
        assert_eq!(status.staged.len(), 1);
        assert_eq!(status.unstaged.len(), 1);
        fixture.repo.unstage_all().unwrap();
        assert!(fixture.repo.status().unwrap().staged.is_empty());
        fixture.repo.stage_all().unwrap();
        assert_eq!(fixture.repo.status().unwrap().staged.len(), 2);
    }

    #[test]
    fn unstage_works_before_the_first_commit() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "1\n");
        fixture.repo.stage_all().unwrap();
        fixture.repo.unstage_paths(&["a.txt"]).unwrap();
        let status = fixture.repo.status().unwrap();
        assert!(status.staged.is_empty());
        assert_eq!(status.unstaged.len(), 1);
    }

    #[test]
    fn stage_some_lines_then_unstage_them() {
        let fixture = Fixture::new();
        fixture.commit("f.txt", &file_lines(30, &[]), "first");
        fixture.write("f.txt", &file_lines(30, &[2, 25]));

        let patch = FilePatch::parse(&fixture.repo.diff_path("f.txt", false).unwrap()).unwrap();
        assert_eq!(patch.hunks.len(), 2);
        // Stage only the change at line 2 (both its - and + lines).
        let range = patch.range_between((Side::Old, 2), (Side::New, 2)).unwrap();
        let partial = patch
            .partial(ApplyDirection::Forward, |ix| range.contains(&ix))
            .unwrap();
        fixture.repo.apply_patch(&partial, true, false).unwrap();

        let staged = fixture.repo.diff_path("f.txt", true).unwrap();
        assert!(staged.contains("+line 2 changed"));
        assert!(!staged.contains("line 25 changed"));
        let unstaged = fixture.repo.diff_path("f.txt", false).unwrap();
        assert!(unstaged.contains("+line 25 changed"));
        assert!(!unstaged.contains("line 2 changed"));

        // Unstage it again from the staged patch.
        let staged = FilePatch::parse(&staged).unwrap();
        let all = staged.partial(ApplyDirection::Reverse, |_| true).unwrap();
        fixture.repo.apply_patch(&all, true, true).unwrap();
        assert!(fixture.repo.diff_path("f.txt", true).unwrap().is_empty());
    }

    #[test]
    fn discard_lines_and_files() {
        let fixture = Fixture::new();
        fixture.commit("f.txt", &file_lines(30, &[]), "first");
        fixture.write("f.txt", &file_lines(30, &[2, 25]));
        let patch = FilePatch::parse(&fixture.repo.diff_path("f.txt", false).unwrap()).unwrap();
        let hunk = patch.hunks[1].lines.clone();
        let partial = patch
            .partial(ApplyDirection::Reverse, |ix| hunk.contains(&ix))
            .unwrap();
        fixture.repo.apply_patch(&partial, false, true).unwrap();
        let text = std::fs::read_to_string(fixture.path().join("f.txt")).unwrap();
        assert!(text.contains("line 2 changed"));
        assert!(!text.contains("line 25 changed"));

        fixture.write("junk.txt", "x");
        fixture
            .repo
            .discard_paths(&["f.txt"], &["junk.txt"])
            .unwrap();
        assert!(fixture.repo.status().unwrap().is_clean());
    }

    #[test]
    fn commit_and_amend() {
        let fixture = Fixture::new();
        fixture.write("a.txt", "1\n");
        fixture.repo.stage_all().unwrap();
        assert!(fixture.repo.commit("  \n", false).is_err());
        fixture
            .repo
            .commit("最初のコミット\n\n本文", false)
            .unwrap();
        assert_eq!(
            fixture.repo.head_message().unwrap(),
            "最初のコミット\n\n本文"
        );
        fixture.repo.commit("言い直し", true).unwrap();
        assert_eq!(fixture.repo.head_message().unwrap(), "言い直し");
        assert_eq!(fixture.repo.history(10).unwrap().commits.len(), 1);
    }

    #[test]
    fn untracked_patch_is_a_new_file() {
        let fixture = Fixture::new();
        fixture.write("n.txt", "a\nb");
        let patch = fixture.repo.untracked_patch("n.txt").unwrap();
        assert!(patch.contains("@@ -0,0 +1,2 @@\n+a\n+b\n\\ No newline at end of file\n"));
        fixture.write("bin.dat", "a\0b");
        assert!(
            fixture
                .repo
                .untracked_patch("bin.dat")
                .unwrap()
                .contains("Binary files")
        );
    }
}
