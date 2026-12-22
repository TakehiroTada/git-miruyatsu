//! Git access for Gitみるやつ.
//!
//! Everything goes through the `git` command line so the user's own
//! configuration (credentials, hooks, signing, attributes) applies exactly as
//! it does in a terminal. Output is requested in machine-readable formats
//! (`-z`, porcelain) and parsed here; the UI never parses Git output itself.

mod branch;
mod log;
mod patch;
mod refs;
mod remote;
mod repo;
mod rewrite;
mod show;
mod status;
mod worktree;

pub use log::{Commit, History, Oid};
pub use patch::{ApplyDirection, FilePatch, Hunk, LineKind, PatchLine, Side};
pub use refs::{Head, RefInfo, RefKind, Refs, StashInfo};
pub use remote::{CancelToken, Progress, PullMode, Upstream};
pub use repo::{Repository, git_executable, git_version};
pub use rewrite::{InProgress, MergeMode, Outcome, ResetMode, UndoAction};
pub use show::CommitDetail;
pub use status::{ChangeKind, FileStatus, WorkingTreeStatus};

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} does not exist")]
    NotFound(PathBuf),
    #[error("{0} is not inside a Git repository")]
    NotARepository(PathBuf),
    #[error("couldn't run git: {0}. Is Git installed and on PATH?")]
    Spawn(#[source] std::io::Error),
    #[error("{0}")]
    Git(String),
    #[error("unexpected output from git: {0}")]
    Parse(String),
    #[error("キャンセルされました")]
    Cancelled,
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
