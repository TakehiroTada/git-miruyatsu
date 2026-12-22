//! The data model of one open repository, shared by its views.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::{AppContext as _, Context, EventEmitter, Task};
use miru_git::{History, Refs, Repository};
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
        let head_row = refs.head.target().and_then(|id| history.get(id));
        Ok(Self {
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
}

pub struct RepoState {
    pub repository: Repository,
    pub snapshot: Option<Arc<Snapshot>>,
    pub loading: bool,
    pub error: Option<String>,
    generation: usize,
    _load_task: Task<()>,
}

impl EventEmitter<RepoEvent> for RepoState {}

impl RepoState {
    pub fn new(repository: Repository, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            repository,
            snapshot: None,
            loading: false,
            error: None,
            generation: 0,
            _load_task: Task::ready(()),
        };
        this.reload(cx);
        this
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
