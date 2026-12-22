//! Merge, rebase, cherry-pick, revert, reset, conflicts, undo, and
//! drag-and-drop of branches onto the graph.

use std::rc::Rc;

use gpui_kit::{App, Render, component::Icon};
use miru_git::{InProgress, MergeMode, Outcome, ResetMode};

use super::{
    ops::{Prompt, refocus},
    *,
};

/// A branch or tag being dragged.
#[derive(Clone)]
pub(super) struct DraggedRef(pub RefInfo);

/// The floating label under the pointer while dragging a ref.
pub(super) struct DragPreview(SharedString);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .text_xs()
            .font_semibold()
            .shadow_md()
            .child(self.0.clone())
    }
}

pub(super) fn drag_preview(
    dragged: &DraggedRef,
    _: gpui_kit::Point<gpui_kit::Pixels>,
    _: &mut Window,
    cx: &mut App,
) -> Entity<DragPreview> {
    cx.new(|_| DragPreview(dragged.0.name.clone().into()))
}

fn in_progress_label(operation: &InProgress) -> String {
    match operation {
        InProgress::Merge => "マージ中".into(),
        InProgress::Rebase {
            branch,
            step,
            interactive,
        } => {
            let mut label = if *interactive {
                "インタラクティブリベース中".to_owned()
            } else {
                "リベース中".to_owned()
            };
            if let Some(branch) = branch {
                label = format!("{branch} を{label}");
            }
            if let Some((current, total)) = step {
                label.push_str(&format!("（{current} / {total}）"));
            }
            label
        }
        InProgress::CherryPick => "cherry-pick 中".into(),
        InProgress::Revert => "revert 中".into(),
    }
}

impl RepoView {
    /// Runs an operation that may stop on conflicts. On conflicts the WIP
    /// panel opens so they can be resolved.
    pub(super) fn history_operation(
        &mut self,
        title: &str,
        operation: impl FnOnce(&Repository) -> miru_git::Result<Outcome> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = self.state.update(cx, |state, cx| {
            state.run_operation_with(title, true, operation, cx)
        });
        cx.spawn_in(window, async move |this, window| {
            if task.await == Some(Outcome::Conflicts) {
                let _ = this.update_in(window, |this, window, cx| {
                    window.push_notification(
                        Notification::warning(
                            "コンフリクトを解決してから「続行」を押してください。中止すると元に戻ります。",
                        )
                        .title("コンフリクトが発生しました"),
                        cx,
                    );
                    // Status may not be re-read yet: open the WIP panel once
                    // it shows the conflicts.
                    this.show_wip_on_status = true;
                    this.select_wip(cx);
                });
            }
        })
        .detach();
    }

    /// Asks how to merge `rev` into the current branch.
    pub(super) fn prompt_merge(
        &mut self,
        rev: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.current_branch(cx) else {
            window.push_notification(
                Notification::error("ブランチをチェックアウトしてからマージしてください")
                    .title("マージできません"),
                cx,
            );
            return;
        };
        self.open_prompt(
            Prompt {
                title: "マージ".into(),
                description: Some(format!("{label} を {current} にマージします").into()),
                ok_text: "マージ".into(),
                fields: Vec::new(),
                checkbox: Some(("常にマージコミットを作成する（--no-ff）".into(), false)),
                allow_empty: true,
            },
            move |this, values, window, cx| {
                let rev = rev.clone();
                let mode = if values.checked {
                    MergeMode::NoFastForward
                } else {
                    MergeMode::Default
                };
                this.history_operation(
                    "マージできませんでした",
                    move |repo| repo.merge(&rev, mode),
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    pub(super) fn confirm_rebase(
        &mut self,
        onto: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.current_branch(cx) else {
            window.push_notification(
                Notification::error("ブランチをチェックアウトしてからリベースしてください")
                    .title("リベースできません"),
                cx,
            );
            return;
        };
        self.open_prompt(
            Prompt {
                title: "リベース".into(),
                description: Some(
                    format!(
                        "{current} のコミットを {label} の上に付け直します。プッシュ済みのコミットを書き換える場合は強制プッシュが必要になります。"
                    )
                    .into(),
                ),
                ok_text: "リベース".into(),
                fields: Vec::new(),
                checkbox: None,
                allow_empty: true,
            },
            move |this, _, window, cx| {
                let onto = onto.clone();
                this.history_operation(
                    "リベースできませんでした",
                    move |repo| repo.rebase(&onto),
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    pub(super) fn cherry_pick(&mut self, id: Oid, window: &mut Window, cx: &mut Context<Self>) {
        self.history_operation(
            "cherry-pick できませんでした",
            move |repo| repo.cherry_pick(&id),
            window,
            cx,
        );
    }

    pub(super) fn revert_commit(&mut self, id: Oid, window: &mut Window, cx: &mut Context<Self>) {
        self.history_operation(
            "revert できませんでした",
            move |repo| repo.revert(&id),
            window,
            cx,
        );
    }

    pub(super) fn confirm_reset(
        &mut self,
        id: Oid,
        mode: ResetMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.current_branch(cx).unwrap_or_else(|| "HEAD".to_owned());
        let short = id[..id.len().min(7)].to_owned();
        let (name, detail) = match mode {
            ResetMode::Soft => ("soft", "変更はステージされた状態で残ります。"),
            ResetMode::Mixed => ("mixed", "変更は未ステージの状態で残ります。"),
            ResetMode::Hard => (
                "hard",
                "作業ツリーとステージの変更はすべて失われます。元に戻せません。",
            ),
        };
        self.open_prompt(
            Prompt {
                title: format!("{name} リセット").into(),
                description: Some(format!("{target} を {short} に移動します。{detail}").into()),
                ok_text: "リセット".into(),
                fields: Vec::new(),
                checkbox: None,
                allow_empty: true,
            },
            move |this, _, _, cx| {
                let id = id.clone();
                this.operation(
                    "リセットできませんでした",
                    true,
                    move |repo| repo.reset(&id, mode),
                    cx,
                )
                .detach();
            },
            window,
            cx,
        );
    }

    // ---- operations in progress ----------------------------------------

    pub(super) fn continue_operation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_operation(
            "続行できませんでした",
            |repo| repo.continue_operation(),
            window,
            cx,
        );
    }

    pub(super) fn skip_operation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_operation(
            "スキップできませんでした",
            |repo| repo.skip_operation(),
            window,
            cx,
        );
    }

    pub(super) fn confirm_abort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(operation) = self.state.read(cx).in_progress.clone() else {
            return;
        };
        self.open_prompt(
            Prompt {
                title: "中止しますか？".into(),
                description: Some(
                    format!(
                        "{}の操作を中止し、開始前の状態に戻します。コンフリクトの解決内容は失われます。",
                        in_progress_label(&operation)
                    )
                    .into(),
                ),
                ok_text: "中止".into(),
                fields: Vec::new(),
                checkbox: None,
                allow_empty: true,
            },
            |this, _, _, cx| {
                this.operation(
                    "中止できませんでした",
                    true,
                    |repo| repo.abort_operation(),
                    cx,
                )
                .detach();
            },
            window,
            cx,
        );
    }

    pub(super) fn resolve_conflict(
        &mut self,
        path: String,
        ours: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self.operation(
            "コンフリクトを解決できませんでした",
            false,
            move |repo| match ours {
                Some(ours) => repo.resolve_with_side(&path, ours),
                None => repo.mark_resolved(&path),
            },
            cx,
        )
        .detach();
    }

    /// Opens `git mergetool` for a file. Runs outside the operation queue:
    /// the tool may stay open for a long time.
    pub(super) fn open_mergetool(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repository = self.repository(cx).clone();
        let state = self.state.downgrade();
        cx.spawn_in(window, async move |_, window| {
            let result = window
                .background_spawn(async move { repository.run_mergetool(&path) })
                .await;
            let _ = window.update(|window, cx| {
                if let Err(error) = result {
                    window.push_notification(
                        Notification::error(error.to_string())
                            .title("マージツールを起動できませんでした"),
                        cx,
                    );
                }
                let _ = state.update(cx, |state, cx| state.reload_status(cx));
            });
        })
        .detach();
    }

    // ---- undo ----------------------------------------------------------

    pub(super) fn confirm_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.snapshot(cx).and_then(|s| s.undo.clone()) else {
            window.push_notification("取り消せる操作がありません", cx);
            return;
        };
        self.open_prompt(
            Prompt {
                title: "直前の操作を取り消しますか？".into(),
                description: Some(
                    format!(
                        "「{}」を取り消します。未コミットの変更が失われる場合は実行されません。",
                        action.description
                    )
                    .into(),
                ),
                ok_text: "取り消す".into(),
                fields: Vec::new(),
                checkbox: None,
                allow_empty: true,
            },
            move |this, _, _, cx| {
                let action = action.clone();
                this.operation(
                    "取り消せませんでした",
                    true,
                    move |repo| repo.undo(&action),
                    cx,
                )
                .detach();
            },
            window,
            cx,
        );
    }

    // ---- drag and drop -------------------------------------------------

    /// A ref was dropped on a commit row (with `target` the row's ref, if
    /// it has one) or on a ref in the sidebar.
    pub(super) fn on_ref_dropped(
        &mut self,
        dragged: RefInfo,
        target: Option<RefInfo>,
        target_commit: Oid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target
            .as_ref()
            .is_some_and(|t| t.full_name == dragged.full_name)
            || dragged.target == target_commit
        {
            return;
        }
        let current = self.current_branch(cx);
        let target_label = target
            .as_ref()
            .map(|t| t.name.clone())
            .unwrap_or_else(|| target_commit[..7.min(target_commit.len())].to_owned());
        let target_rev = target
            .as_ref()
            .map(|t| t.name.clone())
            .unwrap_or_else(|| target_commit.to_string());
        let target_is_head = target
            .as_ref()
            .is_some_and(|t| matches!(t.kind, RefKind::LocalBranch) && t.is_head);
        let dragged_is_head = matches!(dragged.kind, RefKind::LocalBranch) && dragged.is_head;

        type Choice = (
            String,
            Rc<dyn Fn(&mut RepoView, &mut Window, &mut Context<RepoView>)>,
        );
        let mut choices: Vec<Choice> = Vec::new();
        if target_is_head {
            let rev = dragged.name.clone();
            choices.push((
                format!("{} を {} にマージ", dragged.name, target_label),
                Rc::new(move |this, window, cx| {
                    let rev = rev.clone();
                    this.history_operation(
                        "マージできませんでした",
                        move |repo| repo.merge(&rev, MergeMode::Default),
                        window,
                        cx,
                    );
                }),
            ));
        }
        if dragged_is_head {
            let onto = target_rev.clone();
            choices.push((
                format!("{} を {} にリベース", dragged.name, target_label),
                Rc::new(move |this, window, cx| {
                    let onto = onto.clone();
                    this.history_operation(
                        "リベースできませんでした",
                        move |repo| repo.rebase(&onto),
                        window,
                        cx,
                    );
                }),
            ));
            if target.is_none() || current.is_some() {
                let id = target_commit.clone();
                choices.push((
                    format!("{} を {} にリセット（mixed）", dragged.name, target_label),
                    Rc::new(move |this, window, cx| {
                        this.confirm_reset(id.clone(), ResetMode::Mixed, window, cx)
                    }),
                ));
            }
        }
        if choices.is_empty() {
            window.push_notification(
                Notification::info(
                    "マージは「マージ先」、リベースは「付け直すブランチ」をチェックアウトしてからドラッグしてください",
                )
                .title(format!("{} → {}", dragged.name, target_label)),
                cx,
            );
            return;
        }

        let view = cx.entity().downgrade();
        let title = format!("{} → {}", dragged.name, target_label);
        window.open_alert_dialog(cx, move |alert, _, _| {
            let choices = choices.clone();
            let view = view.clone();
            alert
                .title(title.clone())
                .child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .children(choices.into_iter().enumerate().map(|(ix, (label, run))| {
                            let view = view.clone();
                            Button::new(("drop-choice", ix))
                                .w_full()
                                .when(ix == 0, |b| b.primary())
                                .when(ix > 0, |b| b.outline())
                                .label(label)
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let run = run.clone();
                                    let _ = view.update(cx, |this, cx| run(this, window, cx));
                                })
                        })),
                )
                .ok_text("キャンセル")
                .ok_variant(gpui_kit::component::button::ButtonVariant::default())
                .on_close(refocus(view.clone()))
        });
    }

    // ---- banner --------------------------------------------------------

    /// Shown above the graph while an operation is stopped on conflicts.
    pub(super) fn render_operation_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.state.read(cx);
        let operation = state.in_progress.clone()?;
        let conflicts = state.status.as_ref().map_or(0, |s| s.conflicted.len());
        let busy = state.busy > 0;
        let theme = cx.theme().clone();
        Some(
            h_flex()
                .flex_none()
                .px_3()
                .py_2()
                .gap_2()
                .bg(theme.warning.opacity(0.15))
                .border_b_1()
                .border_color(theme.warning)
                .text_sm()
                .child(Icon::new(IconName::TriangleAlert).text_color(theme.warning))
                .child(div().font_semibold().child(in_progress_label(&operation)))
                .child(
                    div()
                        .flex_1()
                        .text_color(theme.muted_foreground)
                        .child(if conflicts > 0 {
                            format!("未解決のコンフリクト {conflicts} 件。右の「作業中の変更」で解決してください")
                        } else {
                            "コンフリクトはすべて解決済みです。「続行」で完了します".to_owned()
                        }),
                )
                .child(
                    Button::new("op-continue")
                        .small()
                        .primary()
                        .label("続行")
                        .disabled(conflicts > 0 || busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.continue_operation(window, cx)
                        })),
                )
                .when(operation.can_skip(), |this| {
                    this.child(
                        Button::new("op-skip")
                            .small()
                            .outline()
                            .label("このコミットをスキップ")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.skip_operation(window, cx)
                            })),
                    )
                })
                .child(
                    Button::new("op-abort")
                        .small()
                        .outline()
                        .label("中止")
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.confirm_abort(window, cx)),
                        ),
                )
                .into_any_element(),
        )
    }
}
