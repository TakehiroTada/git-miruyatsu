//! One open repository: sidebar, commit graph, details and diffs.

mod details;
mod diff_pane;
mod graph_table;
mod history;
mod ops;
mod sidebar;
mod wip_panel;
mod worktree;

use worktree::LineAction;

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable as _, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    UniformListScrollHandle, WeakEntity, Window,
    component::{
        ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        diff::{Diff, DiffFile, DiffFileStatus, DiffMode, DiffSide, DiffState},
        h_flex,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        notification::Notification,
        resizable::{h_resizable, resizable_panel},
        scroll::Scrollbar,
        spinner::Spinner,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, uniform_list,
};
use miru_git::{
    ApplyDirection, ChangeKind, CommitDetail, FilePatch, FileStatus, Oid, RefInfo, RefKind,
    Repository, Side, WorkingTreeStatus,
};

use crate::{
    actions::*,
    format::{format_time, relative_time},
    graph::{self, NodeStyle, ROW_HEIGHT, graph_cell, lane_color},
    repo_state::{RepoEvent, RepoState, Snapshot},
};

const REFS_COLUMN: f32 = 160.;
const AUTHOR_COLUMN: f32 = 110.;
const DATE_COLUMN: f32 = 84.;
const SHA_COLUMN: f32 = 64.;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Section {
    Local,
    Remote,
    Tags,
    Stashes,
}

impl Section {
    fn label(self) -> &'static str {
        match self {
            Section::Local => "ローカル",
            Section::Remote => "リモート",
            Section::Tags => "タグ",
            Section::Stashes => "スタッシュ",
        }
    }
}

#[derive(Clone, Debug)]
enum SidebarRow {
    Header {
        section: Section,
        count: usize,
        collapsed: bool,
    },
    Ref {
        ref_ix: usize,
    },
    Stash {
        stash_ix: usize,
    },
}

/// The selected commit's message and changes.
enum Detail {
    None,
    Loading,
    Loaded {
        id: Oid,
        detail: Arc<CommitDetail>,
        files: Arc<Vec<DiffFile>>,
    },
    Failed(String),
}

/// Commits matching the search box.
#[derive(Clone)]
struct SearchHits {
    /// Whether each row matches.
    matches: Arc<Vec<bool>>,
    /// The matching rows, in order.
    rows: Arc<Vec<usize>>,
}

/// Whether `commit` matches a lower-cased search `query`.
fn commit_matches(commit: &miru_git::Commit, query: &str) -> bool {
    commit.id.starts_with(query)
        || commit.summary.to_lowercase().contains(query)
        || commit.author_name.to_lowercase().contains(query)
        || commit.author_email.to_lowercase().contains(query)
}

/// Where the open diff comes from.
#[derive(Clone)]
enum DiffSource {
    /// A file of the selected commit.
    Commit,
    /// A working-tree file: its unstaged or staged changes.
    Worktree {
        staged: bool,
        untracked: bool,
        /// The same patch, parsed for building partial patches. `None` for
        /// binary files and pure mode changes.
        patch: Option<Arc<FilePatch>>,
    },
}

pub struct RepoView {
    state: Entity<RepoState>,
    /// The "work in progress" row is selected instead of a commit.
    wip_selected: bool,
    diff_source: DiffSource,
    _worktree_diff_task: Task<()>,
    summary: Entity<InputState>,
    description: Entity<TextareaState>,
    amend: bool,
    /// Select the WIP row when the next status shows changes.
    show_wip_on_status: bool,
    detail: Detail,
    detail_generation: usize,
    _detail_task: Task<()>,
    diff: Entity<DiffState>,
    /// The file shown in the centre pane instead of the graph.
    diff_path: Option<SharedString>,
    files_scroll: UniformListScrollHandle,
    search: Entity<InputState>,
    /// When searching: whether each row matches, and the matching rows.
    search_hits: Option<SearchHits>,
    selected: Option<usize>,
    graph_scroll: UniformListScrollHandle,
    graph_focus: FocusHandle,
    sidebar_scroll: UniformListScrollHandle,
    sidebar_filter: Entity<InputState>,
    collapsed: HashSet<Section>,
    _subscriptions: Vec<Subscription>,
}

impl RepoView {
    pub fn new(repository: Repository, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| RepoState::new(repository, cx));
        let sidebar_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("ブランチ・タグを絞り込み"));
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("コミットを検索（メッセージ・作成者・SHA）")
        });
        let diff = cx.new(|cx| DiffState::new([], cx).with_mode(DiffMode::Unified));
        let summary =
            cx.new(|cx| InputState::new(window, cx).placeholder("コミットの概要（必須）"));
        let description =
            cx.new(|cx| TextareaState::new(window, cx).placeholder("詳細な説明（任意）"));
        let graph_focus = cx.focus_handle().tab_stop(true);
        graph_focus.focus(window, cx);
        let subscriptions = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &state,
                window,
                |this, _, event: &RepoEvent, window, cx| match event {
                    RepoEvent::Reloaded => this.on_reloaded(cx),
                    RepoEvent::StatusChanged => this.on_status_changed(cx),
                    RepoEvent::OperationFailed { title, message } => {
                        window.push_notification(
                            Notification::error(message.clone()).title(title.clone()),
                            cx,
                        );
                    }
                    RepoEvent::OperationSucceeded { message } => {
                        window.push_notification(Notification::success(message.clone()), cx);
                    }
                },
            ),
            cx.subscribe_in(
                &summary,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.commit(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
            cx.subscribe(&sidebar_filter, |_, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => this.update_search(cx),
                InputEvent::PressEnter { shift, .. } => {
                    this.step_search(if *shift { -1 } else { 1 }, cx)
                }
                _ => {}
            }),
            cx.observe(&diff, |_, _, cx| cx.notify()),
        ];
        Self {
            state,
            wip_selected: false,
            diff_source: DiffSource::Commit,
            _worktree_diff_task: Task::ready(()),
            summary,
            description,
            amend: false,
            show_wip_on_status: false,
            detail: Detail::None,
            detail_generation: 0,
            _detail_task: Task::ready(()),
            diff,
            diff_path: None,
            files_scroll: UniformListScrollHandle::new(),
            search,
            search_hits: None,
            selected: None,
            graph_scroll: UniformListScrollHandle::new(),
            graph_focus,
            sidebar_scroll: UniformListScrollHandle::new(),
            sidebar_filter,
            collapsed: HashSet::from([Section::Tags]),
            _subscriptions: subscriptions,
        }
    }

    pub fn repository<'a>(&self, cx: &'a gpui_kit::App) -> &'a Repository {
        &self.state.read(cx).repository
    }

    pub fn title(&self, cx: &gpui_kit::App) -> SharedString {
        self.repository(cx).name().into()
    }

    fn snapshot(&self, cx: &gpui_kit::App) -> Option<Arc<Snapshot>> {
        self.state.read(cx).snapshot.clone()
    }

    fn on_reloaded(&mut self, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot(cx) else {
            return;
        };
        let len = snapshot.history.commits.len();
        match self.selected {
            Some(ix) if ix < len => {}
            _ => {
                self.selected = snapshot
                    .head_row
                    .map(|row| row as usize)
                    .or((len > 0).then_some(0));
                if let Some(ix) = self.selected {
                    self.graph_scroll.scroll_to_item(ix, ScrollStrategy::Center);
                }
            }
        }
        self.update_search(cx);
        self.load_detail(cx);
        cx.notify();
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot(cx) else {
            return;
        };
        if ix >= snapshot.history.commits.len() {
            return;
        }
        if self.wip_selected {
            self.wip_selected = false;
            self.close_diff(cx);
        }
        if self.selected != Some(ix) {
            log::debug!("select row {ix}");
            self.selected = Some(ix);
            self.load_detail(cx);
        }
        self.graph_scroll
            .scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn select_id(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot(cx) else {
            return;
        };
        if let Some(row) = snapshot.history.get(id) {
            self.select(row as usize, cx);
            self.graph_scroll
                .scroll_to_item(row as usize, ScrollStrategy::Center);
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot(cx) else {
            return;
        };
        let len = snapshot.history.commits.len();
        if self.wip_selected {
            if delta > 0 && len > 0 {
                self.select(0, cx);
            }
            return;
        }
        if len == 0 {
            return;
        }
        if delta < 0 && self.selected == Some(0) && self.has_wip(cx) {
            self.select_wip(cx);
            return;
        }
        let ix = self
            .selected
            .unwrap_or(0)
            .saturating_add_signed(delta)
            .min(len - 1);
        self.select(ix, cx);
    }

    fn copy_sha(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot(cx) else {
            return;
        };
        if let Some(commit) = self
            .selected
            .and_then(|ix| snapshot.history.commits.get(ix))
        {
            cx.write_to_clipboard(ClipboardItem::new_string(commit.id.to_string()));
            window.push_notification("コミット SHA をコピーしました", cx);
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| state.reload(cx));
    }

    fn selected_id(&self, cx: &gpui_kit::App) -> Option<Oid> {
        let snapshot = self.snapshot(cx)?;
        Some(snapshot.history.commits.get(self.selected?)?.id.clone())
    }

    // ---------------------------------------------------------------- details

    /// Loads message and patch of the selected commit in the background.
    fn load_detail(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_id(cx) else {
            self.detail = Detail::None;
            self.close_diff(cx);
            return;
        };
        if matches!(&self.detail, Detail::Loaded { id: loaded, .. } if *loaded == id) {
            return;
        }
        self.detail_generation += 1;
        let generation = self.detail_generation;
        log::debug!("loading detail {id} (generation {generation})");
        self.detail = Detail::Loading;
        let repository = self.repository(cx).clone();
        self._detail_task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let detail = repository.commit_detail(&id).map_err(|e| e.to_string())?;
                    let files = DiffFile::parse(&detail.patch).map_err(|e| e.to_string())?;
                    Ok::<_, String>((id, detail, files))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.detail_generation != generation {
                    return;
                }
                match result {
                    Ok((id, detail, files)) => {
                        let files = Arc::new(files);
                        this.detail = Detail::Loaded {
                            id,
                            detail: Arc::new(detail),
                            files: files.clone(),
                        };
                        // Keep the open diff on the same path if this commit
                        // touches it too; otherwise go back to the graph.
                        let diff_path = match this.diff_source {
                            DiffSource::Commit => this.diff_path.clone(),
                            DiffSource::Worktree { .. } => None,
                        };
                        match diff_path {
                            Some(path) if files.iter().any(|f| *f.path() == path) => {
                                this.open_file(path, cx)
                            }
                            Some(_) => this.close_diff(cx),
                            None => {}
                        }
                    }
                    Err(error) => this.detail = Detail::Failed(error),
                }
                cx.notify();
            });
        });
        cx.notify();
    }

    fn detail_files(&self) -> Option<Arc<Vec<DiffFile>>> {
        match &self.detail {
            Detail::Loaded { files, .. } => Some(files.clone()),
            _ => None,
        }
    }

    // ------------------------------------------------------------------ diffs

    fn open_file(&mut self, path: SharedString, cx: &mut Context<Self>) {
        let Some(files) = self.detail_files() else {
            return;
        };
        let Some(ix) = files.iter().position(|file| *file.path() == path) else {
            return;
        };
        let file = files[ix].clone();
        self.diff
            .update(cx, |state, cx| state.set_files([file], cx));
        self.diff_source = DiffSource::Commit;
        self.diff_path = Some(path);
        self.files_scroll
            .scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn ensure_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.focused(cx).is_none() {
            self.graph_focus.focus(window, cx);
        }
    }

    fn close_diff(&mut self, cx: &mut Context<Self>) {
        if self.diff_path.take().is_some() {
            self.diff.update(cx, |state, cx| state.set_files([], cx));
            cx.notify();
        }
    }

    fn move_file(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.wip_selected {
            let entries = self.wip_entries(cx);
            if entries.is_empty() {
                return;
            }
            let current = match (&self.diff_source, &self.diff_path) {
                (DiffSource::Worktree { staged, .. }, Some(path)) => entries
                    .iter()
                    .position(|(file, s)| s == staged && file.path == path.as_str()),
                _ => None,
            };
            let ix = match current {
                Some(ix) => ix.saturating_add_signed(delta).min(entries.len() - 1),
                None => 0,
            };
            let (file, staged) = entries[ix].clone();
            self.open_worktree_file(file.path, staged, cx);
            return;
        }
        let Some(files) = self.detail_files() else {
            return;
        };
        if files.is_empty() {
            return;
        }
        let current = self
            .diff_path
            .as_ref()
            .and_then(|path| files.iter().position(|file| file.path() == path));
        let ix = match current {
            Some(ix) => ix.saturating_add_signed(delta).min(files.len() - 1),
            None => 0,
        };
        self.open_file(files[ix].path().clone(), cx);
    }

    fn toggle_diff_mode(&mut self, cx: &mut Context<Self>) {
        self.diff.update(cx, |state, cx| {
            let mode = match state.mode() {
                DiffMode::Unified => DiffMode::Split,
                _ => DiffMode::Unified,
            };
            state.set_mode(mode, cx);
        });
    }

    // ----------------------------------------------------------------- search

    fn update_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let Some(snapshot) = self.snapshot(cx).filter(|_| !query.is_empty()) else {
            if self.search_hits.take().is_some() {
                cx.notify();
            }
            return;
        };
        let hits: Vec<bool> = snapshot
            .history
            .commits
            .iter()
            .map(|commit| commit_matches(commit, &query))
            .collect();
        let rows: Vec<usize> = hits
            .iter()
            .enumerate()
            .filter_map(|(ix, hit)| hit.then_some(ix))
            .collect();
        let first = rows
            .iter()
            .copied()
            .find(|&row| row >= self.selected.unwrap_or(0))
            .or(rows.first().copied());
        self.search_hits = Some(SearchHits {
            matches: Arc::new(hits),
            rows: Arc::new(rows),
        });
        if let Some(row) = first {
            self.select(row, cx);
            self.graph_scroll
                .scroll_to_item(row, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn step_search(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(SearchHits { rows, .. }) = self.search_hits.clone() else {
            return;
        };
        if rows.is_empty() {
            return;
        }
        let current = self.selected.unwrap_or(0);
        let target = if delta > 0 {
            rows.iter()
                .copied()
                .find(|&row| row > current)
                .unwrap_or(rows[0])
        } else {
            rows.iter()
                .rev()
                .copied()
                .find(|&row| row < current)
                .unwrap_or(rows[rows.len() - 1])
        };
        self.select(target, cx);
        self.graph_scroll
            .scroll_to_item(target, ScrollStrategy::Center);
    }

    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_diff(cx);
        self.search.read(cx).focus_handle(cx).focus(window, cx);
    }
}

impl Render for RepoView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = self.snapshot(cx);
        let rem = window.rem_size();
        let sidebar = self.render_sidebar(snapshot.clone(), cx);
        let center = if self.diff_path.is_some() {
            self.render_diff_pane(cx)
        } else {
            self.render_graph(snapshot.clone(), window, cx)
        };
        let details = if self.wip_selected {
            self.render_wip_panel(window, cx)
        } else {
            self.render_details(snapshot.clone(), cx)
        };
        let status = self.render_status_bar(snapshot.as_ref(), cx);
        let toolbar = self.render_toolbar(cx);
        let banner = self.render_operation_banner(cx);
        v_flex()
            .size_full()
            .key_context(REPO_CONTEXT)
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.move_selection(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select(0, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| {
                let len = this.snapshot(cx).map_or(0, |s| s.history.commits.len());
                if len > 0 {
                    this.select(len - 1, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &JumpToHead, _, cx| {
                if let Some(row) = this.snapshot(cx).and_then(|s| s.head_row) {
                    this.select(row as usize, cx);
                    this.graph_scroll
                        .scroll_to_item(row as usize, ScrollStrategy::Center);
                }
            }))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| this.reload(cx)))
            .on_action(cx.listener(|this, _: &CopySha, window, cx| this.copy_sha(window, cx)))
            .on_action(cx.listener(|this, _: &CloseDiff, window, cx| {
                this.close_diff(cx);
                this.graph_focus.focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextFile, _, cx| this.move_file(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousFile, _, cx| this.move_file(-1, cx)))
            .on_action(cx.listener(|this, _: &ToggleDiffMode, _, cx| this.toggle_diff_mode(cx)))
            .on_action(
                cx.listener(|this, _: &FocusSearch, window, cx| this.focus_search(window, cx)),
            )
            .on_action(cx.listener(|this, _: &NextMatch, _, cx| this.step_search(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousMatch, _, cx| this.step_search(-1, cx)))
            .on_action(cx.listener(|this, _: &CommitChanges, window, cx| this.commit(window, cx)))
            .on_action(cx.listener(|this, _: &StageAll, _, cx| this.stage_all(cx)))
            .on_action(cx.listener(|this, _: &UnstageAll, _, cx| this.unstage_all(cx)))
            .on_action(cx.listener(|this, _: &ShowWip, _, cx| this.select_wip(cx)))
            .on_action(cx.listener(|this, _: &StageSelection, window, cx| {
                this.apply_selection(LineAction::Stage, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &UnstageSelection, window, cx| {
                this.apply_selection(LineAction::Unstage, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Fetch, _, cx| this.fetch(cx)))
            .on_action(cx.listener(|this, _: &UndoLast, window, cx| this.confirm_undo(window, cx)))
            .on_action(cx.listener(|this, _: &ContinueOperation, window, cx| {
                this.continue_operation(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &AbortOperation, window, cx| this.confirm_abort(window, cx)),
            )
            .on_action(cx.listener(|this, _: &Pull, window, cx| {
                this.pull(miru_git::PullMode::FastForwardOnly, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Push, window, cx| this.push(false, window, cx)))
            .on_action(
                cx.listener(|this, _: &NewBranch, window, cx| this.new_branch_at_head(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &StashChanges, window, cx| this.stash_changes(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PopStash, window, cx| this.pop_latest_stash(window, cx)),
            )
            // Keep shortcuts working after a click that focuses nothing
            // (a right-click, a closed dialog).
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.ensure_focus(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| this.ensure_focus(window, cx)),
            )
            .child(toolbar)
            .children(banner)
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("repo-panes")
                        .child(
                            resizable_panel()
                                .size(rem * 16.)
                                .size_range(rem * 10. ..rem * 30.)
                                .child(sidebar),
                        )
                        .child(resizable_panel().child(center))
                        .child(
                            resizable_panel()
                                .size(rem * 22.)
                                .size_range(rem * 16. ..rem * 48.)
                                .child(details),
                        ),
                ),
            )
            .child(status)
    }
}

#[cfg(test)]
mod tests {
    use super::commit_matches;

    #[test]
    fn search_matches_message_author_and_sha_prefix() {
        let commit = miru_git::Commit {
            id: "abc123def4567890abc123def4567890abc123de".into(),
            parents: vec![],
            parent_ids: vec![],
            author_name: "山田 太郎".into(),
            author_email: "taro@example.com".into(),
            author_time: 0,
            summary: "Fix Login バグ".into(),
        };
        assert!(commit_matches(&commit, "login"));
        assert!(commit_matches(&commit, "バグ"));
        assert!(commit_matches(&commit, "山田"));
        assert!(commit_matches(&commit, "taro@"));
        assert!(commit_matches(&commit, "abc123"));
        assert!(!commit_matches(&commit, "123def"));
        assert!(!commit_matches(&commit, "logout"));
    }
}
