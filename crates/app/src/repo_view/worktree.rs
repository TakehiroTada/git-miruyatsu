//! Working-tree changes: the WIP row, staging, discarding and committing.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LineAction {
    Stage,
    Unstage,
    Discard,
}

impl LineAction {
    fn failure_title(self) -> &'static str {
        match self {
            LineAction::Stage => "ステージできませんでした",
            LineAction::Unstage => "ステージ解除できませんでした",
            LineAction::Discard => "変更を破棄できませんでした",
        }
    }
}

impl RepoView {
    pub(super) fn status(&self, cx: &gpui_kit::App) -> Option<Arc<WorkingTreeStatus>> {
        self.state.read(cx).status.clone()
    }

    pub(super) fn has_wip(&self, cx: &gpui_kit::App) -> bool {
        self.status(cx).is_some_and(|status| !status.is_clean())
    }

    pub(super) fn select_wip(&mut self, cx: &mut Context<Self>) {
        if !self.has_wip(cx) {
            return;
        }
        if !self.wip_selected {
            self.wip_selected = true;
            self.close_diff(cx);
        }
        self.graph_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    pub(super) fn on_status_changed(&mut self, cx: &mut Context<Self>) {
        let Some(status) = self.status(cx) else {
            return;
        };
        if self.show_wip_on_status && !status.is_clean() {
            self.show_wip_on_status = false;
            self.select_wip(cx);
        }
        if self.wip_selected && status.is_clean() {
            self.wip_selected = false;
            self.close_diff(cx);
            if let Some(row) = self.snapshot(cx).and_then(|s| s.head_row) {
                self.selected = None;
                self.select(row as usize, cx);
            }
            return;
        }
        // Keep an open working-tree diff in step with the files on disk.
        if let (DiffSource::Worktree { staged, .. }, Some(path)) =
            (self.diff_source.clone(), self.diff_path.clone())
        {
            let in_list = |staged: bool| {
                let list = if staged {
                    &status.staged
                } else {
                    &status.unstaged
                };
                list.iter().any(|file| file.path == path.as_str())
                    || (!staged && status.conflicted.iter().any(|f| f.path == path.as_str()))
            };
            if in_list(staged) {
                self.open_worktree_file(path.to_string(), staged, cx);
            } else if in_list(!staged) {
                self.open_worktree_file(path.to_string(), !staged, cx);
            } else {
                self.close_diff(cx);
            }
        }
        cx.notify();
    }

    /// Unstaged (conflicts first), then staged entries, as the panel lists
    /// them.
    pub(super) fn wip_entries(&self, cx: &gpui_kit::App) -> Vec<(FileStatus, bool)> {
        let Some(status) = self.status(cx) else {
            return Vec::new();
        };
        status
            .conflicted
            .iter()
            .chain(&status.unstaged)
            .map(|file| (file.clone(), false))
            .chain(status.staged.iter().map(|file| (file.clone(), true)))
            .collect()
    }

    pub(super) fn open_worktree_file(
        &mut self,
        path: String,
        staged: bool,
        cx: &mut Context<Self>,
    ) {
        let untracked = !staged
            && self.status(cx).is_some_and(|status| {
                status
                    .unstaged
                    .iter()
                    .any(|f| f.path == path && f.kind == ChangeKind::Untracked)
            });
        let conflicted = self
            .status(cx)
            .is_some_and(|status| status.conflicted.iter().any(|f| f.path == path));
        let repository = self.repository(cx).clone();
        let shared_path: SharedString = path.clone().into();
        self._worktree_diff_task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let patch = if conflicted {
                        repository.conflict_patch(&path)
                    } else if untracked {
                        repository.untracked_patch(&path)
                    } else {
                        repository.diff_path(&path, staged)
                    }
                    .map_err(|e| e.to_string())?;
                    let files = DiffFile::parse(&patch).map_err(|e| e.to_string())?;
                    Ok::<_, String>((files, FilePatch::parse(&patch)))
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok((files, patch)) => {
                    this.diff_source = DiffSource::Worktree {
                        staged,
                        untracked,
                        // A conflict diff is against HEAD, not the index:
                        // no line-level staging.
                        patch: patch.filter(|_| !conflicted).map(Arc::new),
                    };
                    this.diff_path = Some(shared_path);
                    this.diff.update(cx, |state, cx| {
                        state.set_files(files.into_iter().take(1), cx)
                    });
                    cx.notify();
                }
                Err(error) => log::warn!("couldn't diff working tree file: {error}"),
            });
        });
    }

    pub(super) fn operation(
        &mut self,
        title: &str,
        reload_history: bool,
        operation: impl FnOnce(&Repository) -> miru_git::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        self.state.update(cx, |state, cx| {
            state.run_operation(title, reload_history, operation, cx)
        })
    }

    pub(super) fn stage_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.operation(
            "ステージできませんでした",
            false,
            move |repo| repo.stage_paths(&[&path]),
            cx,
        )
        .detach();
    }

    pub(super) fn unstage_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.operation(
            "ステージ解除できませんでした",
            false,
            move |repo| repo.unstage_paths(&[&path]),
            cx,
        )
        .detach();
    }

    pub(super) fn stage_all(&mut self, cx: &mut Context<Self>) {
        self.operation(
            "ステージできませんでした",
            false,
            |repo| repo.stage_all(),
            cx,
        )
        .detach();
    }

    pub(super) fn unstage_all(&mut self, cx: &mut Context<Self>) {
        self.operation(
            "ステージ解除できませんでした",
            false,
            |repo| repo.unstage_all(),
            cx,
        )
        .detach();
    }

    /// Asks before throwing away a file's working-tree changes.
    pub(super) fn confirm_discard_file(
        &mut self,
        file: FileStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity().downgrade();
        let untracked = file.kind == ChangeKind::Untracked;
        let description = if untracked {
            format!(
                "未追跡ファイル {} を削除します。元に戻せません。",
                file.path
            )
        } else {
            format!(
                "{} の未ステージの変更を破棄します。元に戻せません。",
                file.path
            )
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            let path = file.path.clone();
            alert
                .title("変更を破棄しますか？")
                .description(description.clone())
                .show_cancel(true)
                .ok_text("破棄")
                .cancel_text("キャンセル")
                .on_close(super::ops::refocus(view.clone()))
                .on_ok(move |_, _, cx| {
                    let path = path.clone();
                    let _ = view.update(cx, |this, cx| {
                        this.operation(
                            "変更を破棄できませんでした",
                            false,
                            move |repo| {
                                if untracked {
                                    repo.discard_paths(&[], &[&path])
                                } else {
                                    repo.discard_paths(&[&path], &[])
                                }
                            },
                            cx,
                        )
                        .detach();
                    });
                    true
                })
        });
    }

    /// Stages, unstages or discards the lines selected in the diff (or the
    /// hunks they touch).
    pub(super) fn apply_selection(
        &mut self,
        action: LineAction,
        whole_hunks: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let DiffSource::Worktree {
            staged,
            untracked: false,
            patch: Some(patch),
        } = self.diff_source.clone()
        else {
            window.push_notification("このファイルは行単位で操作できません", cx);
            return;
        };
        let valid = match action {
            LineAction::Stage | LineAction::Discard => !staged,
            LineAction::Unstage => staged,
        };
        if !valid {
            return;
        }
        let Some(range) = self.diff.read(cx).selected_lines() else {
            window.push_notification(
                "差分の行番号をクリック・ドラッグして行を選択してください",
                cx,
            );
            return;
        };
        let side = |side: DiffSide| match side {
            DiffSide::Original => Side::Old,
            _ => Side::New,
        };
        let Some(mut lines) = patch.range_between(
            (side(range.side()), range.start()),
            (side(range.end_side()), range.end()),
        ) else {
            return;
        };
        if whole_hunks {
            let start = patch.hunk_at(*lines.start()).map(|h| h.lines.start);
            let end = patch.hunk_at(*lines.end()).map(|h| h.lines.end - 1);
            if let (Some(start), Some(end)) = (start, end) {
                lines = start..=end;
            }
        }
        let direction = match action {
            LineAction::Stage => ApplyDirection::Forward,
            LineAction::Unstage | LineAction::Discard => ApplyDirection::Reverse,
        };
        let Some(partial) = patch.partial(direction, |ix| lines.contains(&ix)) else {
            window.push_notification("選択範囲に変更行がありません", cx);
            return;
        };
        self.diff
            .update(cx, |state, cx| state.set_selected_lines(None, cx));
        let cached = action != LineAction::Discard;
        let reverse = direction == ApplyDirection::Reverse;
        let run = move |this: &mut Self, cx: &mut Context<Self>| {
            this.operation(
                action.failure_title(),
                false,
                move |repo| repo.apply_patch(&partial, cached, reverse),
                cx,
            )
            .detach();
        };
        if action == LineAction::Discard {
            let view = cx.entity().downgrade();
            let run = Arc::new(Mutex::new(Some(run)));
            window.open_alert_dialog(cx, move |alert, _, _| {
                let view = view.clone();
                let run = run.clone();
                alert
                    .title("選択した変更を破棄しますか？")
                    .description("作業ツリーから選択行の変更を取り消します。元に戻せません。")
                    .show_cancel(true)
                    .ok_text("破棄")
                    .cancel_text("キャンセル")
                    .on_close(super::ops::refocus(view.clone()))
                    .on_ok(move |_, _, cx| {
                        if let Some(run) = run.lock().ok().and_then(|mut r| r.take()) {
                            let _ = view.update(cx, run);
                        }
                        true
                    })
            });
        } else {
            run(self, cx);
        }
    }

    pub(super) fn set_amend(&mut self, amend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.amend = amend;
        cx.notify();
        if !amend || !self.summary.read(cx).value().is_empty() {
            return;
        }
        // Start from the commit being amended.
        let repository = self.repository(cx).clone();
        cx.spawn_in(window, async move |this, window| {
            let message = window
                .background_spawn(async move { repository.head_message() })
                .await
                .unwrap_or_default();
            let (summary, body) = match message.split_once('\n') {
                Some((summary, body)) => (summary.to_owned(), body.trim().to_owned()),
                None => (message, String::new()),
            };
            let _ = this.update_in(window, |this, window, cx| {
                if this.amend && this.summary.read(cx).value().is_empty() {
                    this.summary
                        .update(cx, |input, cx| input.set_value(summary, window, cx));
                    this.description
                        .update(cx, |input, cx| input.set_value(body, window, cx));
                }
            });
        })
        .detach();
    }

    pub(super) fn can_commit(&self, cx: &gpui_kit::App) -> bool {
        let has_staged = self.status(cx).is_some_and(|s| !s.staged.is_empty());
        let has_summary = !self.summary.read(cx).value().trim().is_empty();
        has_summary && (has_staged || self.amend) && self.state.read(cx).busy == 0
    }

    pub(super) fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_commit(cx) {
            if self.status(cx).is_some_and(|s| s.staged.is_empty()) && !self.amend {
                window.push_notification("ステージされた変更がありません", cx);
            }
            return;
        }
        let summary = self.summary.read(cx).value().trim().to_owned();
        let body = self.description.read(cx).value().trim().to_owned();
        let message = if body.is_empty() {
            summary
        } else {
            format!("{summary}\n\n{body}")
        };
        let amend = self.amend;
        let task = self.operation(
            "コミットできませんでした",
            true,
            move |repo| repo.commit(&message, amend),
            cx,
        );
        cx.spawn_in(window, async move |this, window| {
            if task.await {
                let _ = this.update_in(window, |this, window, cx| {
                    this.summary
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    this.description
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    this.amend = false;
                    window.push_notification(Notification::success("コミットしました"), cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
