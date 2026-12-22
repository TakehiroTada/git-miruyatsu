//! Commit history for the graph.

use std::collections::HashMap;

use crate::{Error, Repository, Result};

/// A full object id in hex (40 chars for SHA-1, 64 for SHA-256).
pub type Oid = std::sync::Arc<str>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: Oid,
    /// Row indices of the parents inside the same [`History`]; parents that
    /// were not loaded (beyond the limit, or in a shallow clone) are left out.
    pub parents: Vec<u32>,
    /// Full ids of all parents, loaded or not.
    pub parent_ids: Vec<Oid>,
    pub author_name: String,
    pub author_email: String,
    /// Author time, seconds since the Unix epoch.
    pub author_time: i64,
    pub summary: String,
}

impl Commit {
    pub fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(7)]
    }
}

/// Commits in topological order, newest first.
#[derive(Clone, Debug, Default)]
pub struct History {
    pub commits: Vec<Commit>,
    pub index: HashMap<Oid, u32>,
    /// Whether the limit cut the history short.
    pub truncated: bool,
}

impl History {
    pub fn get(&self, id: &str) -> Option<u32> {
        self.index.get(id).copied()
    }
}

const FIELD: char = '\u{1f}';

impl Repository {
    /// Loads up to `limit` commits reachable from any branch, tag, remote
    /// branch or HEAD (stashes excluded), in topological order.
    pub fn history(&self, limit: usize) -> Result<History> {
        let has_head = self.rev_exists("HEAD");
        if !has_head && self.run_string(["for-each-ref", "--count=1"])?.is_empty() {
            // A fresh repository without commits.
            return Ok(History::default());
        }
        let format = format!("--format=%H{FIELD}%P{FIELD}%an{FIELD}%ae{FIELD}%at{FIELD}%s");
        let max_count = format!("--max-count={}", limit + 1);
        let mut args = vec![
            "log",
            "--no-show-signature",
            "--encoding=UTF-8",
            "--topo-order",
            "-z",
            &max_count,
            &format,
            "--exclude=refs/stash",
            "--all",
        ];
        if has_head {
            // A detached HEAD is not covered by --all.
            args.push("HEAD");
        }
        args.push("--");
        let output = self.run(args)?;
        parse_history(&String::from_utf8_lossy(&output), limit)
    }
}

fn parse_history(output: &str, limit: usize) -> Result<History> {
    let mut commits = Vec::new();
    for record in output.split('\0') {
        let record = record.trim_start_matches('\n');
        if record.is_empty() {
            continue;
        }
        let mut fields = record.splitn(6, FIELD);
        let mut next = || {
            fields
                .next()
                .ok_or_else(|| Error::Parse(format!("incomplete log record {record:?}")))
        };
        let id = next()?;
        let parents = next()?;
        let author_name = next()?;
        let author_email = next()?;
        let author_time = next()?;
        let summary = next()?;
        if !is_object_id(id) {
            return Err(Error::Parse(format!("invalid commit id {id:?}")));
        }
        commits.push(Commit {
            id: id.into(),
            parents: Vec::new(),
            parent_ids: parents.split_whitespace().map(Oid::from).collect(),
            author_name: author_name.to_owned(),
            author_email: author_email.to_owned(),
            author_time: author_time.parse().unwrap_or(0),
            summary: summary.to_owned(),
        });
    }
    let truncated = commits.len() > limit;
    commits.truncate(limit);

    let index: HashMap<Oid, u32> = commits
        .iter()
        .enumerate()
        .map(|(ix, commit)| (commit.id.clone(), ix as u32))
        .collect();
    for (ix, commit) in commits.iter_mut().enumerate() {
        commit.parents = commit
            .parent_ids
            .iter()
            .filter_map(|id| index.get(id).copied())
            // Topological order puts parents after children; anything else
            // would break the graph layout, so drop it defensively.
            .filter(|&parent| parent as usize > ix)
            .collect();
    }
    Ok(History {
        commits,
        index,
        truncated,
    })
}

pub(crate) fn is_object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::test_support::Fixture;

    #[test]
    fn parses_records_with_unicode_and_empty_subjects() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let output = format!(
            "{a}\u{1f}{b}\u{1f}李明\u{1f}li@example.com\u{1f}1700000000\u{1f}修正: タブ\tと絵文字 🦀\0\n{b}\u{1f}\u{1f}Bob\u{1f}bob@example.com\u{1f}1690000000\u{1f}\0"
        );
        let history = parse_history(&output, 100).unwrap();
        assert_eq!(history.commits.len(), 2);
        assert_eq!(history.commits[0].author_name, "李明");
        assert_eq!(history.commits[0].summary, "修正: タブ\tと絵文字 🦀");
        assert_eq!(history.commits[0].parents, vec![1]);
        assert!(history.commits[1].summary.is_empty());
        assert!(history.commits[1].parents.is_empty());
        assert!(!history.truncated);
    }

    #[test]
    fn limit_truncates_and_drops_unloaded_parents() {
        let ids: Vec<String> = (0..3).map(|ix| format!("{ix}").repeat(40)).collect();
        let output = format!(
            "{}\u{1f}{}\u{1f}A\u{1f}a@x\u{1f}1\u{1f}one\0{}\u{1f}{}\u{1f}A\u{1f}a@x\u{1f}1\u{1f}two\0{}\u{1f}\u{1f}A\u{1f}a@x\u{1f}1\u{1f}three\0",
            ids[0], ids[1], ids[1], ids[2], ids[2]
        );
        let history = parse_history(&output, 2).unwrap();
        assert!(history.truncated);
        assert_eq!(history.commits.len(), 2);
        assert!(history.commits[1].parents.is_empty());
        assert_eq!(history.commits[1].parent_ids.len(), 1);
    }

    #[test]
    fn reads_branches_and_merges_from_a_real_repository() {
        let fixture = Fixture::new();
        fixture.commit("a.txt", "1", "first");
        fixture.git(&["checkout", "-q", "-b", "feature"]);
        fixture.commit("b.txt", "2", "on feature");
        fixture.git(&["checkout", "-q", "main"]);
        fixture.commit("a.txt", "3", "on main");
        fixture.git(&["merge", "-q", "--no-ff", "-m", "merge feature", "feature"]);

        let history = fixture.repo.history(100).unwrap();
        let summaries: Vec<&str> = history.commits.iter().map(|c| c.summary.as_str()).collect();
        assert_eq!(summaries.len(), 4);
        assert_eq!(summaries[0], "merge feature");
        assert_eq!(summaries[3], "first");
        assert_eq!(history.commits[0].parents.len(), 2);
        assert_eq!(history.commits[0].author_name, "Test User");
    }

    #[test]
    fn empty_repository_has_no_history() {
        let fixture = Fixture::new();
        assert!(fixture.repo.history(100).unwrap().commits.is_empty());
    }
}
