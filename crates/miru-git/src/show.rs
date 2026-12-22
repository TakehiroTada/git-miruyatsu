//! One commit in full: message and patch.

use crate::{Error, Repository, Result, log::is_object_id};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitDetail {
    pub id: String,
    /// The full message, subject included.
    pub message: String,
    pub committer_name: String,
    pub committer_email: String,
    pub committer_time: i64,
    /// Unified patch against the first parent (or the empty tree for a root
    /// commit), with `a/` and `b/` prefixes.
    pub patch: String,
}

impl CommitDetail {
    /// The message without its subject line.
    pub fn body(&self) -> &str {
        self.message
            .split_once('\n')
            .map(|(_, body)| body.trim())
            .unwrap_or("")
    }
}

/// Options shared by every patch we produce, so the parser sees one format.
pub(crate) const PATCH_ARGS: &[&str] = &[
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--find-renames",
    "--src-prefix=a/",
    "--dst-prefix=b/",
];

impl Repository {
    pub fn commit_detail(&self, id: &str) -> Result<CommitDetail> {
        if !is_object_id(id) {
            return Err(Error::Parse(format!("invalid commit id {id:?}")));
        }
        let header = self.run_string([
            "show",
            "--no-show-signature",
            "--encoding=UTF-8",
            "--no-patch",
            "--format=%cn%x1f%ce%x1f%ct%x1f%B",
            id,
            "--",
        ])?;
        let mut fields = header.splitn(4, '\u{1f}');
        let committer_name = fields.next().unwrap_or("").to_owned();
        let committer_email = fields.next().unwrap_or("").to_owned();
        let committer_time = fields.next().and_then(|t| t.parse().ok()).unwrap_or(0);
        let message = fields.next().unwrap_or("").trim_end().to_owned();

        // A merge is shown against its first parent: the combined format
        // can't be drawn as a two-sided diff.
        let mut args = vec![
            "show",
            "--no-show-signature",
            "--format=",
            "--first-parent",
            "--patch",
        ];
        args.extend_from_slice(PATCH_ARGS);
        args.extend([id, "--"]);
        let patch = String::from_utf8_lossy(&self.run(args)?).into_owned();
        Ok(CommitDetail {
            id: id.to_owned(),
            message,
            committer_name,
            committer_email,
            committer_time,
            patch,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::repo::test_support::Fixture;

    #[test]
    fn shows_message_and_patch() {
        let fixture = Fixture::new();
        let first = fixture.commit("a.txt", "one\n", "first");
        fixture.write("a.txt", "one\ntwo\n");
        fixture.git(&["add", "a.txt"]);
        fixture.git(&["commit", "-q", "-m", "second\n\n本文です\n2行目"]);
        let id = fixture.git(&["rev-parse", "HEAD"]).trim().to_owned();

        let detail = fixture.repo.commit_detail(&id).unwrap();
        assert_eq!(detail.message, "second\n\n本文です\n2行目");
        assert_eq!(detail.body(), "本文です\n2行目");
        assert_eq!(detail.committer_name, "Test User");
        assert!(detail.patch.contains("diff --git a/a.txt b/a.txt"));
        assert!(detail.patch.contains("+two"));

        // Root commits diff against the empty tree.
        let root = fixture.repo.commit_detail(&first).unwrap();
        assert!(root.patch.contains("new file mode"));
    }

    #[test]
    fn rejects_option_like_ids() {
        let fixture = Fixture::new();
        assert!(fixture.repo.commit_detail("--output=/tmp/x").is_err());
    }
}
