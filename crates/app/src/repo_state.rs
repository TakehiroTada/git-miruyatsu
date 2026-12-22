//! The data model of one open repository, shared by its views.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui_kit::{AppContext as _, Context, EventEmitter, Task};
use miru_git::{
    CancelToken, History, InProgress, Progress, Refs, Repository, UndoAction, WorkingTreeStatus,
};
use miru_graph::GraphRow;

use crate::graph::PALETTE_SIZE;

/// How many commits to load. GitKraken-sized histories load in well under a
/// second; larger ones are truncated with a notice.
pub const COMMIT_LIMIT: usize = 50_000;

/// Everything read from Git in one refresh, built on a background thread.
pub struct Snapshot {
    pub history: History,
    pub rows: Vec<GraphRow>,
    /// Widest row, in lanes.
    pub max_lanes: u16,
    pub refs: Refs,
    /// Row index → indices into `refs.refs`.
    pub refs_by_row: HashMap<u32, Vec<usize>>,
    /// Row of the commit HEAD points at.
    pub head_row: Option<u32>,
    /// What "undo" would revert, from the reflog.
    pub undo: Option<UndoAction>,
}

impl Snapshot {
    fn load(repository: &Repository) -> miru_git::Result<Self> {
        let history = repository.history(COMMIT_LIMIT)?;
        let refs = repository.refs()?;
        let parents: Vec<Vec<u32>> = history
            .commits
            .iter()
            .map(|commit| commit.parents.clone())
            .collect();
        let rows = miru_graph::layout(&parents, PALETTE_SIZE);
        let max_lanes = rows.iter().map(|row| row.width).max().unwrap_or(1);
        let mut refs_by_row: HashMap<u32, Vec<usize>> = HashMap::new();
        for (ix, info) in refs.refs.iter().enumerate() {
            if let Some(row) = history.get(&info.target) {
                refs_by_row.entry(row).or_default().push(ix);
            }
        }
        // The checked-out branch gets the visible label on its row.
        for indices in refs_by_row.values_mut() {
            indices.sort_by_key(|&ix| !refs.refs[ix].is_head);
        }
        let head_row = refs.head.target().and_then(|id| history.get(id));
        let undo = repository.undo_action().ok().flatten();
        Ok(Self {
            undo,
            history,
            rows,
            max_lanes,
            refs,
            refs_by_row,
            head_row,
        })
    }
}

pub enum RepoEvent {
    /// A refresh finished and replaced the snapshot.
    Reloaded,
    /// The working tree status was re-read.
    StatusChanged,
    /// A Git operation failed; the message is git's own.
    OperationFailed { title: String, message: String },
    /// A long-running operation finished; worth telling the user.
    OperationSucceeded { message: String },
}

/// A network operation in flight, shown with a progress bar.
pub struct RemoteOperation {
    pub title: String,
    pub progress: Progress,
    cancel: CancelToken,
}

impl RemoteOperation {
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

/// How often the progress of a network operation is repainted.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// How often file-system events are collected. Bursts (a build, a checkout)
/// within one interval cost a single refresh.
const WATCH_INTERVAL: Duration = Duration::from_millis(400);

pub struct RepoState {
    pub repository: Repository,
    pub snapshot: Option<Arc<Snapshot>>,
    pub status: Option<Arc<WorkingTreeStatus>>,
    /// A merge / rebase / cherry-pick / revert stopped part-way.
    pub in_progress: Option<InProgress>,
    pub loading: bool,
    pub error: Option<String>,
    /// Operations running or queued.
    pub busy: usize,
    /// The running fetch / pull / push, if any.
    pub remote: Option<RemoteOperation>,
    generation: usize,
    status_generation: usize,
    /// Serializes write operations: concurrent git commands would fight over
    /// `index.lock`.
    op_lock: Arc<Mutex<()>>,
    _load_task: Task<()>,
    _status_task: Task<()>,
    _watch_task: Task<()>,
}

impl EventEmitter<RepoEvent> for RepoState {}

impl RepoState {
    pub fn new(repository: Repository, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            repository,
            snapshot: None,
            status: None,
            in_progress: None,
            loading: false,
            error: None,
            busy: 0,
            remote: None,
            generation: 0,
            status_generation: 0,
            op_lock: Arc::default(),
            _load_task: Task::ready(()),
            _status_task: Task::ready(()),
            _watch_task: Task::ready(()),
        };
        this.reload(cx);
        this.reload_status(cx);
        this.start_watching(cx);
        this
    }

    fn start_watching(&mut self, cx: &mut Context<Self>) {
        let watcher = match crate::watcher::RepoWatcher::new(
            self.repository.workdir(),
            self.repository.git_dir(),
        ) {
            Ok(watcher) => watcher,
            Err(error) => {
                log::warn!("file watching disabled: {error}");
                return;
            }
        };
        self._watch_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH_INTERVAL).await;
                let changes = watcher.poll();
                if !changes.any() {
                    continue;
                }
                let alive = this.update(cx, |this, cx| {
                    // Our own operations refresh when they finish.
                    if this.busy > 0 {
                        return;
                    }
                    if changes.refs {
                        this.reload(cx);
                    }
                    if changes.status {
                        this.reload_status(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
    }

    /// Re-reads `git status` in the background.
    pub fn reload_status(&mut self, cx: &mut Context<Self>) {
        self.status_generation += 1;
        let generation = self.status_generation;
        let repository = self.repository.clone();
        self._status_task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    repository
                        .status()
                        .map(|status| (status, repository.in_progress()))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.status_generation != generation {
                    return;
                }
                match result {
                    Ok((status, in_progress)) => {
                        let status = Arc::new(status);
                        if this.status.as_deref() != Some(&*status)
                            || this.in_progress != in_progress
                        {
                            this.status = Some(status);
                            this.in_progress = in_progress;
                            cx.emit(RepoEvent::StatusChanged);
                            cx.notify();
                        }
                    }
                    Err(error) => log::warn!("git status failed: {error}"),
                }
            });
        });
    }

    /// Runs a write operation in the background, one at a time, then
    /// refreshes what it may have changed.
    pub fn run_operation(
        &mut self,
        title: impl Into<String>,
        reload_history: bool,
        operation: impl FnOnce(&Repository) -> miru_git::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let task = self.run_operation_with(title, reload_history, operation, cx);
        cx.spawn(async move |_, _| task.await.is_some())
    }

    /// Like [`Self::run_operation`], returning the operation's value on
    /// success.
    pub fn run_operation_with<T: Send + 'static>(
        &mut self,
        title: impl Into<String>,
        reload_history: bool,
        operation: impl FnOnce(&Repository) -> miru_git::Result<T> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Option<T>> {
        let title = title.into();
        let repository = self.repository.clone();
        let lock = self.op_lock.clone();
        self.busy += 1;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    operation(&repository)
                })
                .await;
            this.update(cx, |this, cx| {
                this.busy -= 1;
                if let Err(error) = &result {
                    cx.emit(RepoEvent::OperationFailed {
                        title,
                        message: error.to_string(),
                    });
                }
                this.reload_status(cx);
                if reload_history {
                    this.reload(cx);
                }
                cx.notify();
                result.ok()
            })
            .ok()
            .flatten()
        })
    }

    /// Runs a network operation (fetch, pull, push) in the background with
    /// progress reporting and cancellation. One at a time; history and status
    /// are reloaded afterwards.
    pub fn run_remote_operation(
        &mut self,
        title: impl Into<String>,
        success: impl Into<String>,
        operation: impl FnOnce(
            &Repository,
            &mut dyn FnMut(Progress),
            &CancelToken,
        ) -> miru_git::Result<()>
        + Send
        + 'static,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let title = title.into();
        let success = success.into();
        if let Some(running) = &self.remote {
            cx.emit(RepoEvent::OperationFailed {
                title: format!("{title}できません"),
                message: format!("{}が実行中です", running.title),
            });
            return Task::ready(false);
        }
        let cancel = CancelToken::new();
        self.remote = Some(RemoteOperation {
            title: title.clone(),
            progress: Progress::default(),
            cancel: cancel.clone(),
        });
        self.busy += 1;
        cx.notify();

        let repository = self.repository.clone();
        let lock = self.op_lock.clone();
        let latest = Arc::new(Mutex::new(None::<Progress>));
        let done = Arc::new(AtomicBool::new(false));
        let work = cx.background_spawn({
            let latest = latest.clone();
            let done = done.clone();
            async move {
                let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut report = |progress: Progress| {
                    *latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(progress);
                };
                let result = operation(&repository, &mut report, &cancel);
                done.store(true, Ordering::SeqCst);
                result
            }
        });
        cx.spawn(async move |this, cx| {
            while !done.load(Ordering::SeqCst) {
                cx.background_executor().timer(PROGRESS_INTERVAL).await;
                let update = latest.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(progress) = update {
                    let alive = this.update(cx, |this, cx| {
                        if let Some(remote) = &mut this.remote {
                            remote.progress = progress;
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            }
            let result = work.await;
            this.update(cx, |this, cx| {
                this.busy -= 1;
                this.remote = None;
                match &result {
                    Ok(()) => cx.emit(RepoEvent::OperationSucceeded { message: success }),
                    Err(miru_git::Error::Cancelled) => {}
                    Err(error) => cx.emit(RepoEvent::OperationFailed {
                        title: format!("{title}に失敗しました"),
                        message: error.to_string(),
                    }),
                }
                this.reload_status(cx);
                this.reload(cx);
                cx.notify();
                result.is_ok()
            })
            .unwrap_or(false)
        })
    }

    /// Re-reads history and refs in the background.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        let repository = self.repository.clone();
        self._load_task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { Snapshot::load(&repository) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(snapshot) => {
                        this.snapshot = Some(Arc::new(snapshot));
                        this.error = None;
                        cx.emit(RepoEvent::Reloaded);
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
                cx.notify();
            });
        });
        cx.notify();
    }
}
