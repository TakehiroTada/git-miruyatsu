//! Working tree status: `git status --porcelain=v2`.

use crate::{Repository, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Untracked,
    Conflicted,
}

impl ChangeKind {
    fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            b'A' => ChangeKind::Added,
            b'M' => ChangeKind::Modified,
            b'D' => ChangeKind::Deleted,
            b'R' => ChangeKind::Renamed,
            b'C' => ChangeKind::Copied,
            b'T' => ChangeKind::TypeChanged,
            _ => return None,
        })
    }

    /// The `git status --short` letter.
    pub fn letter(self) -> &'static str {
        match self {
            ChangeKind::Added => "A",
            ChangeKind::Modified => "M",
            ChangeKind::Deleted => "D",
            ChangeKind::Renamed => "R",
            ChangeKind::Copied => "C",
            ChangeKind::TypeChanged => "T",
            ChangeKind::Untracked => "?",
            ChangeKind::Conflicted => "U",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStatus {
    /// Path relative to the repository root, `/`-separated.
    pub path: String,
    /// The source of a rename or copy.
    pub original_path: Option<String>,
    pub kind: ChangeKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkingTreeStatus {
    /// Changes in the index (would be committed).
    pub staged: Vec<FileStatus>,
    /// Changes in the working tree not yet staged, untracked files included.
    pub unstaged: Vec<FileStatus>,
    /// Paths with unresolved merge conflicts.
    pub conflicted: Vec<FileStatus>,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
}

impl WorkingTreeStatus {
    pub fn is_clean(&self) -> bool {
        self.staged.is_empty() && self.unstaged.is_empty() && self.conflicted.is_empty()
    }

    pub fn change_count(&self) -> usize {
        self.staged.len() + self.unstaged.len() + self.conflicted.len()
    }
}

impl Repository {
    pub fn status(&self) -> Result<WorkingTreeStatus> {
        let output = self.run([
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
        ])?;
        Ok(parse_status(&String::from_utf8_lossy(&output)))
    }
}

fn parse_status(output: &str) -> WorkingTreeStatus {
    let mut status = WorkingTreeStatus::default();
    let mut records = output.split('\0').filter(|record| !record.is_empty());
    while let Some(record) = records.next() {
        let bytes = record.as_bytes();
        match bytes[0] {
            b'#' => {
                let mut words = record[2..].splitn(2, ' ');
                match (words.next(), words.next()) {
                    (Some("branch.head"), Some(head)) if head != "(detached)" => {
                        status.branch = Some(head.to_owned())
                    }
                    (Some("branch.upstream"), Some(upstream)) => {
                        status.upstream = Some(upstream.to_owned())
                    }
                    (Some("branch.ab"), Some(ab)) => {
                        for part in ab.split(' ') {
                            if let Some(n) = part.strip_prefix('+') {
                                status.ahead = n.parse().unwrap_or(0);
                            } else if let Some(n) = part.strip_prefix('-') {
                                status.behind = n.parse().unwrap_or(0);
                            }
                        }
                    }
                    _ => {}
                }
            }
            // 1 XY sub mH mI mW hH hI path
            b'1' => {
                let fields: Vec<&str> = record.splitn(9, ' ').collect();
                if fields.len() == 9 {
                    push_entry(&mut status, fields[1].as_bytes(), fields[8], None);
                }
            }
            // 2 XY sub mH mI mW hH hI Xscore path \0 origPath
            b'2' => {
                let fields: Vec<&str> = record.splitn(10, ' ').collect();
                let original = records.next().map(str::to_owned);
                if fields.len() == 10 {
                    push_entry(&mut status, fields[1].as_bytes(), fields[9], original);
                }
            }
            // u XY sub m1 m2 m3 mW h1 h2 h3 path
            b'u' => {
                let fields: Vec<&str> = record.splitn(11, ' ').collect();
                if fields.len() == 11 {
                    status.conflicted.push(FileStatus {
                        path: fields[10].to_owned(),
                        original_path: None,
                        kind: ChangeKind::Conflicted,
                    });
                }
            }
            b'?' => status.unstaged.push(FileStatus {
                path: record[2..].to_owned(),
                original_path: None,
                kind: ChangeKind::Untracked,
            }),
            _ => {}
        }
    }
    status
}

fn push_entry(status: &mut WorkingTreeStatus, xy: &[u8], path: &str, original: Option<String>) {
    let (x, y) = (xy.first().copied(), xy.get(1).copied());
    if let Some(kind) = x.and_then(ChangeKind::from_code) {
        status.staged.push(FileStatus {
            path: path.to_owned(),
            original_path: original
                .clone()
                .filter(|_| matches!(kind, ChangeKind::Renamed | ChangeKind::Copied)),
            kind,
        });
    }
    if let Some(kind) = y.and_then(ChangeKind::from_code) {
        status.unstaged.push(FileStatus {
            path: path.to_owned(),
            original_path: None,
            kind,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::test_support::Fixture;

    #[test]
    fn parses_porcelain_v2() {
        let output = "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
1 M. N... 100644 100644 100644 aaa bbb staged.txt\0\
1 .M N... 100644 100644 100644 aaa bbb unstaged file.txt\0\
1 MM N... 100644 100644 100644 aaa bbb both.txt\0\
2 R. N... 100644 100644 100644 aaa bbb R100 new name.txt\0old name.txt\0\
u UU N... 100644 100644 100644 100644 a b c conflict.txt\0\
? 新規.txt\0";
        let status = parse_status(output);
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        assert_eq!((status.ahead, status.behind), (2, 1));
        let staged: Vec<&str> = status.staged.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(staged, ["staged.txt", "both.txt", "new name.txt"]);
        assert_eq!(
            status.staged[2].original_path.as_deref(),
            Some("old name.txt")
        );
        let unstaged: Vec<&str> = status.unstaged.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(unstaged, ["unstaged file.txt", "both.txt", "新規.txt"]);
        assert_eq!(status.unstaged[2].kind, ChangeKind::Untracked);
        assert_eq!(status.conflicted[0].path, "conflict.txt");
    }

    #[test]
    fn reads_a_real_working_tree() {
        let fixture = Fixture::new();
        fixture.commit("a.txt", "1\n", "first");
        fixture.write("a.txt", "2\n");
        fixture.write("dir/b.txt", "new\n");
        fixture.write("c.txt", "staged\n");
        fixture.git(&["add", "c.txt"]);
        let status = fixture.repo.status().unwrap();
        assert_eq!(status.staged.len(), 1);
        assert_eq!(status.staged[0].kind, ChangeKind::Added);
        assert_eq!(status.unstaged.len(), 2);
        assert!(status.unstaged.iter().any(|f| f.path == "dir/b.txt"));
        assert!(!status.is_clean());
    }
}
