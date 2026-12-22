//! Branches, tags, remotes, stashes and HEAD.

use crate::{Repository, Result, log::Oid};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefKind {
    LocalBranch,
    RemoteBranch { remote: String },
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefInfo {
    /// Full name, e.g. `refs/heads/main`.
    pub full_name: String,
    /// Short name, e.g. `main`, `origin/main`, `v1.0`.
    pub name: String,
    pub kind: RefKind,
    /// The commit the ref points at (tags are peeled).
    pub target: Oid,
    /// Upstream short name, for local branches that track one.
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Whether HEAD points at this local branch.
    pub is_head: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StashInfo {
    pub index: usize,
    pub target: Oid,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Head {
    /// On a branch, with its current commit (`None` before the first commit).
    Branch {
        name: String,
        target: Option<Oid>,
    },
    Detached {
        target: Oid,
    },
    #[default]
    Unknown,
}

impl Head {
    pub fn target(&self) -> Option<&Oid> {
        match self {
            Head::Branch { target, .. } => target.as_ref(),
            Head::Detached { target } => Some(target),
            Head::Unknown => None,
        }
    }

    pub fn branch(&self) -> Option<&str> {
        match self {
            Head::Branch { name, .. } => Some(name),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Refs {
    pub head: Head,
    pub refs: Vec<RefInfo>,
    pub stashes: Vec<StashInfo>,
}

impl Refs {
    pub fn local_branches(&self) -> impl Iterator<Item = &RefInfo> {
        self.refs
            .iter()
            .filter(|r| matches!(r.kind, RefKind::LocalBranch))
    }

    pub fn remote_branches(&self) -> impl Iterator<Item = &RefInfo> {
        self.refs
            .iter()
            .filter(|r| matches!(r.kind, RefKind::RemoteBranch { .. }))
    }

    pub fn tags(&self) -> impl Iterator<Item = &RefInfo> {
        self.refs.iter().filter(|r| matches!(r.kind, RefKind::Tag))
    }

    /// Refs pointing at `id`, local branches first.
    pub fn at<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a RefInfo> + 'a {
        self.refs.iter().filter(move |r| &*r.target == id)
    }
}

impl Repository {
    pub fn head(&self) -> Result<Head> {
        let target = self
            .run_string(["rev-parse", "--verify", "--quiet", "HEAD"])
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(Oid::from);
        let symbolic = self
            .run_string(["symbolic-ref", "--quiet", "--short", "HEAD"])
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Ok(match (symbolic, target) {
            (Some(name), target) => Head::Branch { name, target },
            (None, Some(target)) => Head::Detached { target },
            (None, None) => Head::Unknown,
        })
    }

    pub fn refs(&self) -> Result<Refs> {
        let head = self.head()?;
        let output = self.run_string([
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(*objectname)%00%(upstream:short)%00%(upstream:track,nobracket)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ])?;
        let mut refs = parse_refs(&output, head.branch());
        // Local branches, then remotes, then tags; each alphabetically.
        refs.sort_by(|a, b| {
            let rank = |kind: &RefKind| match kind {
                RefKind::LocalBranch => 0,
                RefKind::RemoteBranch { .. } => 1,
                RefKind::Tag => 2,
            };
            rank(&a.kind)
                .cmp(&rank(&b.kind))
                .then_with(|| a.name.cmp(&b.name))
        });
        let stashes = self.stashes()?;
        Ok(Refs {
            head,
            refs,
            stashes,
        })
    }

    pub fn stashes(&self) -> Result<Vec<StashInfo>> {
        if !self.rev_exists("refs/stash") {
            return Ok(Vec::new());
        }
        let output = self.run_string(["stash", "list", "-z", "--format=%H%x1f%gs"])?;
        Ok(output
            .split('\0')
            .filter(|record| !record.is_empty())
            .enumerate()
            .filter_map(|(index, record)| {
                let (target, message) = record.split_once('\u{1f}')?;
                Some(StashInfo {
                    index,
                    target: target.trim().into(),
                    message: message.to_owned(),
                })
            })
            .collect())
    }
}

fn parse_refs(output: &str, head_branch: Option<&str>) -> Vec<RefInfo> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\0');
            let full_name = fields.next()?;
            let object = fields.next()?;
            let peeled = fields.next().unwrap_or("");
            let upstream = fields.next().unwrap_or("");
            let track = fields.next().unwrap_or("");
            let (kind, name) = if let Some(name) = full_name.strip_prefix("refs/heads/") {
                (RefKind::LocalBranch, name)
            } else if let Some(name) = full_name.strip_prefix("refs/remotes/") {
                if name.ends_with("/HEAD") {
                    // `origin/HEAD` is an alias, not a branch.
                    return None;
                }
                let remote = name.split('/').next().unwrap_or("").to_owned();
                (RefKind::RemoteBranch { remote }, name)
            } else {
                (RefKind::Tag, full_name.strip_prefix("refs/tags/")?)
            };
            let target = if peeled.is_empty() { object } else { peeled };
            let (ahead, behind) = parse_track(track);
            Some(RefInfo {
                full_name: full_name.to_owned(),
                name: name.to_owned(),
                is_head: kind == RefKind::LocalBranch && Some(name) == head_branch,
                kind,
                target: target.into(),
                upstream: (!upstream.is_empty()).then(|| upstream.to_owned()),
                ahead,
                behind,
            })
        })
        .collect()
}

/// Parses `ahead 2, behind 1` / `ahead 3` / `gone` / ``.
fn parse_track(track: &str) -> (u32, u32) {
    let mut ahead = 0;
    let mut behind = 0;
    for part in track.split(',') {
        let mut words = part.split_whitespace();
        match (words.next(), words.next().and_then(|n| n.parse().ok())) {
            (Some("ahead"), Some(n)) => ahead = n,
            (Some("behind"), Some(n)) => behind = n,
            _ => {}
        }
    }
    (ahead, behind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::test_support::Fixture;

    #[test]
    fn track_parsing() {
        assert_eq!(parse_track("ahead 2, behind 1"), (2, 1));
        assert_eq!(parse_track("behind 4"), (0, 4));
        assert_eq!(parse_track("gone"), (0, 0));
        assert_eq!(parse_track(""), (0, 0));
    }

    #[test]
    fn reads_branches_tags_stashes_and_head() {
        let fixture = Fixture::new();
        let first = fixture.commit("a.txt", "1", "first");
        fixture.git(&["tag", "-a", "v1", "-m", "release"]);
        fixture.git(&["branch", "feature/x"]);
        fixture.write("a.txt", "dirty");
        fixture.git(&["stash", "push", "-q", "-m", "wip"]);

        let refs = fixture.repo.refs().unwrap();
        assert_eq!(
            refs.head,
            Head::Branch {
                name: "main".into(),
                target: Some(first.as_str().into())
            }
        );
        let names: Vec<&str> = refs.refs.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["feature/x", "main", "v1"]);
        assert!(refs.refs[1].is_head);
        // The annotated tag is peeled to the commit.
        assert_eq!(&*refs.refs[2].target, first.as_str());
        assert_eq!(refs.stashes.len(), 1);
        assert!(refs.stashes[0].message.contains("wip"));
        assert_eq!(refs.at(&first).count(), 3);
    }

    #[test]
    fn detached_and_unborn_heads() {
        let fixture = Fixture::new();
        assert_eq!(
            fixture.repo.head().unwrap(),
            Head::Branch {
                name: "main".into(),
                target: None
            }
        );
        let id = fixture.commit("a.txt", "1", "first");
        fixture.git(&["checkout", "-q", "--detach"]);
        assert_eq!(
            fixture.repo.head().unwrap(),
            Head::Detached {
                target: id.as_str().into()
            }
        );
    }
}
