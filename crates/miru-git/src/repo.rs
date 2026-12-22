use std::{
    ffi::OsStr,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use crate::{Error, Result};

/// A Git repository on disk, accessed through the `git` command line.
///
/// Every method is synchronous and may block: call them from a background
/// thread. The type is cheap to clone.
#[derive(Clone, Debug)]
pub struct Repository {
    workdir: PathBuf,
    git_dir: PathBuf,
    git: PathBuf,
}

impl Repository {
    /// Opens the repository containing `path` (any directory inside its
    /// working tree works).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(path, git_executable())
    }

    /// Like [`Repository::open`], with an explicit `git` executable.
    pub fn open_with(path: impl AsRef<Path>, git: PathBuf) -> Result<Self> {
        let path = path.as_ref();
        if !path.is_dir() {
            return Err(Error::NotFound(path.to_path_buf()));
        }
        let output = base_command(&git)
            .arg("-C")
            .arg(path)
            .args(["rev-parse", "--show-toplevel", "--absolute-git-dir"])
            .output()
            .map_err(Error::Spawn)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if stderr.contains("not a git repository") {
                return Err(Error::NotARepository(path.to_path_buf()));
            }
            return Err(Error::Git(stderr.trim().to_owned()));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut lines = stdout.lines();
        let (Some(workdir), Some(git_dir)) = (lines.next(), lines.next()) else {
            return Err(Error::NotARepository(path.to_path_buf()));
        };
        Ok(Self {
            workdir: normalize(PathBuf::from(workdir)),
            git_dir: normalize(PathBuf::from(git_dir)),
            git,
        })
    }

    /// The root of the working tree.
    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// The `.git` directory (or the worktree's git dir).
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The repository's display name: its working tree's directory name.
    pub fn name(&self) -> String {
        self.workdir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.workdir.display().to_string())
    }

    /// A `git` command running in this repository.
    pub(crate) fn command(&self) -> Command {
        let mut command = base_command(&self.git);
        command.arg("-C").arg(&self.workdir);
        command
    }

    /// Runs git and returns stdout, failing on a non-zero exit.
    pub(crate) fn run<I, S>(&self, args: I) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = self.command().args(args).output().map_err(Error::Spawn)?;
        check(output)
    }

    /// Runs git and returns stdout as (lossy) UTF-8.
    pub(crate) fn run_string<I, S>(&self, args: I) -> Result<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Ok(String::from_utf8_lossy(&self.run(args)?).into_owned())
    }

    /// Runs git with `stdin` piped in.
    #[allow(dead_code)] // used by staging and commit (Phase 3)
    pub(crate) fn run_with_input<I, S>(&self, args: I, input: &[u8]) -> Result<Vec<u8>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut child = self
            .command()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(Error::Spawn)?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let input = input.to_vec();
        // Write on another thread so a large input cannot deadlock against a
        // full stdout pipe.
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let output = child.wait_with_output().map_err(Error::Spawn)?;
        let _ = writer.join();
        check(output)
    }

    /// Whether `rev` names an existing object.
    pub(crate) fn rev_exists(&self, rev: &str) -> bool {
        self.command()
            .args(["rev-parse", "--verify", "--quiet", rev])
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }
}

fn check(output: Output) -> Result<Vec<u8>> {
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Err(Error::Git(if stderr.is_empty() { stdout } else { stderr }))
    }
}

fn base_command(git: &Path) -> Command {
    let mut command = Command::new(git);
    command
        .arg("--no-pager")
        .arg("-c")
        .arg("core.quotepath=false")
        .arg("-c")
        .arg("color.ui=false")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// The `git` executable: `GITMIRU_GIT` if set, otherwise `git` from `PATH`.
pub fn git_executable() -> PathBuf {
    std::env::var_os("GITMIRU_GIT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("git"))
}

/// The installed git version, e.g. `git version 2.47.0`.
pub fn git_version() -> Result<String> {
    let output = base_command(&git_executable())
        .arg("--version")
        .output()
        .map_err(Error::Spawn)?;
    Ok(String::from_utf8_lossy(&check(output)?).trim().to_owned())
}

/// On Windows, git prints `C:/x/y`; turn it into a native path.
fn normalize(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(path.to_string_lossy().replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        path
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::{fs, path::Path, process::Command};

    use tempfile::TempDir;

    use super::Repository;

    /// A throwaway repository with a fixed identity.
    pub struct Fixture {
        pub dir: TempDir,
        pub repo: Repository,
    }

    impl Fixture {
        pub fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            git(dir.path(), &["init", "-q", "-b", "main"]);
            git(dir.path(), &["config", "user.name", "Test User"]);
            git(dir.path(), &["config", "user.email", "test@example.com"]);
            git(dir.path(), &["config", "commit.gpgsign", "false"]);
            git(dir.path(), &["config", "tag.gpgsign", "false"]);
            git(dir.path(), &["config", "core.autocrlf", "false"]);
            let repo = Repository::open(dir.path()).unwrap();
            Self { dir, repo }
        }

        pub fn path(&self) -> &Path {
            self.dir.path()
        }

        pub fn write(&self, name: &str, contents: &str) {
            let path = self.path().join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, contents).unwrap();
        }

        pub fn git(&self, args: &[&str]) -> String {
            git(self.path(), args)
        }

        pub fn commit(&self, name: &str, contents: &str, message: &str) -> String {
            self.write(name, contents);
            self.git(&["add", "--", name]);
            self.git(&["commit", "-q", "-m", message]);
            self.git(&["rev-parse", "HEAD"]).trim().to_owned()
        }
    }

    pub fn git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_DATE", "2026-01-02T03:04:05Z")
            .env("GIT_COMMITTER_DATE", "2026-01-02T03:04:05Z")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::Fixture;
    use crate::{Error, Repository};

    #[test]
    fn opens_from_a_subdirectory() {
        let fixture = Fixture::new();
        fixture.write("a/b/file.txt", "x");
        let repo = Repository::open(fixture.path().join("a/b")).unwrap();
        assert_eq!(
            repo.workdir().canonicalize().unwrap(),
            fixture.path().canonicalize().unwrap()
        );
        assert!(repo.git_dir().ends_with(".git"));
    }

    #[test]
    fn rejects_plain_directories() {
        let dir = tempfile::tempdir().unwrap();
        // A temp dir could sit inside a repository on some machines; use a
        // ceiling so discovery stops at the temp dir.
        let result = Repository::open(dir.path().join("missing"));
        assert!(matches!(result, Err(Error::NotFound(_))));
    }
}
