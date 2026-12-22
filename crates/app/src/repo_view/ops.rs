//! Branches, tags, stashes and remotes: the toolbar, context menus and the
//! dialogs behind them.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    App,
    assets::IconName as Lucide,
    component::{
        Icon,
        button::DropdownButton,
        menu::{PopupMenu, PopupMenuItem},
    },
};
use miru_git::{PullMode, ResetMode};

use super::*;

/// A text dialog: one or two inputs and an optional checkbox.
pub(super) struct Prompt {
    pub title: SharedString,
    pub description: Option<SharedString>,
    pub ok_text: SharedString,
    /// (placeholder, initial value); the first one is required.
    pub fields: Vec<(SharedString, String)>,
    pub checkbox: Option<(SharedString, bool)>,
    /// Whether the first field may be left empty.
    pub allow_empty: bool,
}

pub(super) struct PromptValues {
    pub texts: Vec<String>,
    pub checked: bool,
}

type ViewFn = Rc<dyn Fn(&mut RepoView, &mut Window, &mut Context<RepoView>)>;
type RunFn = Rc<dyn Fn(&mut RepoView, &mut Window, &mut Context<RepoView>) -> bool>;
type Submit = Rc<dyn Fn(&mut RepoView, PromptValues, &mut Window, &mut Context<RepoView>)>;

/// The branch name a remote branch would get locally: `origin/a/b` → `a/b`.
fn local_name(info: &RefInfo) -> String {
    match &info.kind {
        RefKind::RemoteBranch { remote } => info
            .name
            .strip_prefix(&format!("{remote}/"))
            .unwrap_or(&info.name)
            .to_owned(),
        _ => info.name.clone(),
    }
}

fn short(id: &str) -> &str {
    &id[..id.len().min(7)]
}

impl RepoView {
    pub(super) fn current_branch(&self, cx: &App) -> Option<String> {
        self.snapshot(cx)
            .and_then(|s| s.refs.head.branch().map(str::to_owned))
    }

    fn notify_error(&self, title: &str, message: &str, window: &mut Window, cx: &mut App) {
        window.push_notification(
            Notification::error(message.to_owned()).title(title.to_owned()),
            cx,
        );
    }

    // ---- dialogs -------------------------------------------------------

    pub(super) fn open_prompt(
        &mut self,
        prompt: Prompt,
        submit: impl Fn(&mut RepoView, PromptValues, &mut Window, &mut Context<RepoView>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inputs: Rc<Vec<Entity<InputState>>> = Rc::new(
            prompt
                .fields
                .iter()
                .map(|(placeholder, initial)| {
                    let placeholder = placeholder.clone();
                    let initial = initial.clone();
                    cx.new(|cx| {
                        let mut state = InputState::new(window, cx).placeholder(placeholder);
                        state.set_value(initial, window, cx);
                        state
                    })
                })
                .collect(),
        );
        let checked = Rc::new(Cell::new(
            prompt.checkbox.as_ref().is_some_and(|(_, on)| *on),
        ));
        let submit: Submit = Rc::new(submit);
        let allow_empty = prompt.allow_empty;
        // Reads the fields and runs `submit`; false keeps the dialog open.
        // Enter in an input confirms the dialog through its own key binding.
        let run: RunFn = {
            let inputs = inputs.clone();
            let checked = checked.clone();
            Rc::new(move |this, window, cx| {
                let texts: Vec<String> = inputs
                    .iter()
                    .map(|input| input.read(cx).value().trim().to_owned())
                    .collect();
                if !allow_empty && texts.first().is_none_or(|t| t.is_empty()) {
                    return false;
                }
                submit(
                    this,
                    PromptValues {
                        texts,
                        checked: checked.get(),
                    },
                    window,
                    cx,
                );
                true
            })
        };

        let view = cx.entity().downgrade();
        let Prompt {
            title,
            description,
            ok_text,
            checkbox,
            ..
        } = prompt;
        let dialog_inputs = inputs.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            let run = run.clone();
            let checked = checked.clone();
            alert
                .title(title.clone())
                .when_some(description.clone(), |this, d| this.description(d))
                .child(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .children(dialog_inputs.iter().map(Input::new))
                        .when_some(checkbox.clone(), |this, (label, _)| {
                            let checked = checked.clone();
                            this.child(
                                Checkbox::new("prompt-check")
                                    .label(label)
                                    .checked(checked.get())
                                    .on_click(move |value: &bool, window, _| {
                                        checked.set(*value);
                                        window.refresh();
                                    }),
                            )
                        }),
                )
                .show_cancel(true)
                .ok_text(ok_text.clone())
                .cancel_text("キャンセル")
                .on_close(refocus(view.clone()))
                .on_ok(move |_, window, cx| {
                    view.update(cx, |this, cx| run(this, window, cx))
                        .unwrap_or(true)
                })
        });
        if let Some(first) = inputs.first() {
            let handle = first.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    /// A yes/no dialog for a destructive action.
    fn confirm(
        &mut self,
        title: impl Into<SharedString>,
        description: impl Into<SharedString>,
        ok_text: impl Into<SharedString>,
        action: impl Fn(&mut RepoView, &mut Context<RepoView>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, description, ok_text) = (title.into(), description.into(), ok_text.into());
        let view = cx.entity().downgrade();
        let action = Rc::new(action);
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            let action = action.clone();
            alert
                .title(title.clone())
                .description(description.clone())
                .show_cancel(true)
                .ok_text(ok_text.clone())
                .cancel_text("キャンセル")
                .on_close(refocus(view.clone()))
                .on_ok(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| action(this, cx));
                    true
                })
        });
    }

    // ---- checkout ------------------------------------------------------

    pub(super) fn checkout_ref(&mut self, info: RefInfo, cx: &mut Context<Self>) {
        if info.is_head {
            return;
        }
        let local = local_name(&info);
        let name = info.name.clone();
        self.operation(
            "チェックアウトできませんでした",
            true,
            move |repo| match info.kind {
                RefKind::LocalBranch => repo.checkout_branch(&name),
                RefKind::RemoteBranch { .. } => repo.checkout_remote_branch(&name, &local),
                RefKind::Tag => repo.checkout_detached(&format!("refs/tags/{name}")),
            },
            cx,
        )
        .detach();
    }

    pub(super) fn checkout_commit(&mut self, id: Oid, cx: &mut Context<Self>) {
        self.operation(
            "チェックアウトできませんでした",
            true,
            move |repo| repo.checkout_detached(&id),
            cx,
        )
        .detach();
    }

    // ---- branches ------------------------------------------------------

    /// Asks for a name and creates a branch at `start`.
    pub(super) fn prompt_new_branch(
        &mut self,
        start: String,
        start_label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_prompt(
            Prompt {
                title: "新しいブランチ".into(),
                description: Some(format!("{start_label} から作成します").into()),
                ok_text: "作成".into(),
                fields: vec![("ブランチ名".into(), String::new())],
                checkbox: Some(("作成後にチェックアウト".into(), true)),
                allow_empty: false,
            },
            move |this, values, _, cx| {
                let name = values.texts[0].clone();
                let start = start.clone();
                let checkout = values.checked;
                this.operation(
                    "ブランチを作成できませんでした",
                    true,
                    move |repo| repo.create_branch(&name, &start, checkout),
                    cx,
                )
                .detach();
            },
            window,
            cx,
        );
    }

    /// New branch from HEAD (toolbar / shortcut).
    pub(super) fn new_branch_at_head(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.current_branch(cx).unwrap_or_else(|| "HEAD".to_owned());
        self.prompt_new_branch("HEAD".into(), label, window, cx);
    }

    fn prompt_rename_branch(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_prompt(
            Prompt {
                title: "ブランチ名を変更".into(),
                description: Some(format!("{name} の新しい名前").into()),
                ok_text: "変更".into(),
                fields: vec![("ブランチ名".into(), name.clone())],
                checkbox: None,
                allow_empty: false,
            },
            move |this, values, _, cx| {
                let (old, new) = (name.clone(), values.texts[0].clone());
                if old == new {
                    return;
                }
                this.operation(
                    "ブランチ名を変更できませんでした",
                    true,
                    move |repo| repo.rename_branch(&old, &new),
                    cx,
                )
                .detach();
            },
            window,
            cx,
        );
    }

    fn confirm_delete_branch(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_prompt_confirm_delete(name, window, cx);
    }

    /// Delete dialog with a "force" checkbox for unmerged branches.
    fn open_prompt_confirm_delete(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity().downgrade();
        let force = Rc::new(Cell::new(false));
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            let name = name.clone();
            let force = force.clone();
            let checkbox_force = force.clone();
            alert
                .title("ブランチを削除しますか？")
                .description(format!("ローカルブランチ {name} を削除します。"))
                .child(
                    Checkbox::new("force-delete")
                        .label("マージされていなくても削除する")
                        .checked(force.get())
                        .on_click(move |value: &bool, window, _| {
                            checkbox_force.set(*value);
                            window.refresh();
                        }),
                )
                .show_cancel(true)
                .ok_text("削除")
                .cancel_text("キャンセル")
                .on_close(refocus(view.clone()))
                .on_ok(move |_, _, cx| {
                    let name = name.clone();
                    let force = force.get();
                    let _ = view.update(cx, |this, cx| {
                        this.operation(
                            "ブランチを削除できませんでした",
                            true,
                            move |repo| repo.delete_branch(&name, force),
                            cx,
                        )
                        .detach();
                    });
                    true
                })
        });
    }

    fn confirm_delete_remote_branch(
        &mut self,
        info: RefInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let RefKind::RemoteBranch { remote } = info.kind.clone() else {
            return;
        };
        let branch = local_name(&info);
        self.confirm(
            "リモートブランチを削除しますか？",
            format!("{remote} 上のブランチ {branch} を削除します。元に戻せません。"),
            "削除",
            move |this, cx| {
                let (remote, branch) = (remote.clone(), branch.clone());
                this.remote_operation(
                    "リモートブランチの削除",
                    format!("{remote}/{branch} を削除しました"),
                    move |repo, progress, cancel| {
                        repo.delete_remote_branch(&remote, &branch, progress, cancel)
                    },
                    cx,
                );
            },
            window,
            cx,
        );
    }

    // ---- tags ----------------------------------------------------------

    pub(super) fn prompt_new_tag(
        &mut self,
        target: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_prompt(
            Prompt {
                title: "新しいタグ".into(),
                description: Some(
                    format!(
                        "{label} にタグを付けます。メッセージを入力すると注釈付きタグになります"
                    )
                    .into(),
                ),
                ok_text: "作成".into(),
                fields: vec![
                    ("タグ名（例: v1.0.0）".into(), String::new()),
                    ("メッセージ（任意）".into(), String::new()),
                ],
                checkbox: None,
                allow_empty: false,
            },
            move |this, values, _, cx| {
                let target = target.clone();
                let name = values.texts[0].clone();
                let message = values.texts.get(1).cloned().unwrap_or_default();
                this.operation(
                    "タグを作成できませんでした",
                    true,
                    move |repo| repo.create_tag(&name, &target, Some(&message)),
                    cx,
                )
                .detach();
            },
            window,
            cx,
        );
    }

    fn confirm_delete_tag(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm(
            "タグを削除しますか？",
            format!("ローカルのタグ {name} を削除します（リモートのタグは残ります）。"),
            "削除",
            move |this, cx| {
                let name = name.clone();
                this.operation(
                    "タグを削除できませんでした",
                    true,
                    move |repo| repo.delete_tag(&name),
                    cx,
                )
                .detach();
            },
            window,
            cx,
        );
    }

    fn push_tag(&mut self, name: String, cx: &mut Context<Self>) {
        let message = format!("タグ {name} をプッシュしました");
        self.remote_operation(
            "タグのプッシュ",
            message,
            move |repo, progress, cancel| {
                let remote = default_remote(repo)?;
                repo.push_tag(&name, &remote, progress, cancel)
            },
            cx,
        );
    }

    // ---- stashes -------------------------------------------------------

    pub(super) fn stash_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_wip(cx) {
            window.push_notification("スタッシュする変更がありません", cx);
            return;
        }
        self.open_prompt(
            Prompt {
                title: "変更をスタッシュ".into(),
                description: Some("作業中の変更（未追跡ファイルを含む）を退避します".into()),
                ok_text: "スタッシュ".into(),
                fields: vec![("メッセージ（任意）".into(), String::new())],
                checkbox: None,
                allow_empty: true,
            },
            |this, values, _, cx| {
                let message = values.texts[0].clone();
                this.operation(
                    "スタッシュできませんでした",
                    true,
                    move |repo| repo.stash_save(Some(&message), true),
                    cx,
                )
                .detach();
            },
            window,
            cx,
        );
    }

    pub(super) fn stash_apply(&mut self, index: usize, pop: bool, cx: &mut Context<Self>) {
        self.operation(
            if pop {
                "スタッシュをポップできませんでした"
            } else {
                "スタッシュを適用できませんでした"
            },
            true,
            move |repo| {
                if pop {
                    repo.stash_pop(index)
                } else {
                    repo.stash_apply(index)
                }
            },
            cx,
        )
        .detach();
    }

    pub(super) fn pop_latest_stash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot(cx).is_none_or(|s| s.refs.stashes.is_empty()) {
            window.push_notification("スタッシュがありません", cx);
            return;
        }
        self.stash_apply(0, true, cx);
    }

    fn confirm_drop_stash(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm(
            "スタッシュを削除しますか？",
            format!("stash@{{{index}}} を削除します。元に戻せません。"),
            "削除",
            move |this, cx| {
                this.operation(
                    "スタッシュを削除できませんでした",
                    true,
                    move |repo| repo.stash_drop(index),
                    cx,
                )
                .detach();
            },
            window,
            cx,
        );
    }

    // ---- remotes -------------------------------------------------------

    fn remote_operation(
        &mut self,
        title: &str,
        success: String,
        operation: impl FnOnce(
            &Repository,
            &mut dyn FnMut(miru_git::Progress),
            &miru_git::CancelToken,
        ) -> miru_git::Result<()>
        + Send
        + 'static,
        cx: &mut Context<Self>,
    ) {
        self.state
            .update(cx, |state, cx| {
                state.run_remote_operation(title, success, operation, cx)
            })
            .detach();
    }

    pub(super) fn fetch(&mut self, cx: &mut Context<Self>) {
        self.remote_operation(
            "フェッチ",
            "フェッチしました".into(),
            |repo, progress, cancel| repo.fetch(None, progress, cancel),
            cx,
        );
    }

    pub(super) fn pull(&mut self, mode: PullMode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(branch) = self.current_branch(cx) else {
            self.notify_error(
                "プルできません",
                "ブランチをチェックアウトしていません（detached HEAD）",
                window,
                cx,
            );
            return;
        };
        self.remote_operation(
            "プル",
            format!("{branch} をプルしました"),
            move |repo, progress, cancel| {
                if repo.upstream(&branch)?.is_none() {
                    return Err(miru_git::Error::Git(format!(
                        "{branch} に上流ブランチ（upstream）が設定されていません。先にプッシュしてください"
                    )));
                }
                repo.pull(mode, progress, cancel)
            },
            cx,
        );
    }

    pub(super) fn push(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(branch) = self.current_branch(cx) else {
            self.notify_error(
                "プッシュできません",
                "ブランチをチェックアウトしていません（detached HEAD）",
                window,
                cx,
            );
            return;
        };
        if force {
            self.confirm(
                "強制プッシュしますか？",
                format!(
                    "{branch} をリモートに強制プッシュします（--force-with-lease）。リモートにしかないコミットは失われます。"
                ),
                "強制プッシュ",
                move |this, cx| this.push_branch(branch.clone(), true, cx),
                window,
                cx,
            );
        } else {
            self.push_branch(branch, false, cx);
        }
    }

    fn push_branch(&mut self, branch: String, force: bool, cx: &mut Context<Self>) {
        self.remote_operation(
            "プッシュ",
            format!("{branch} をプッシュしました"),
            move |repo, progress, cancel| {
                let remote = default_remote(repo)?;
                repo.push(&branch, &remote, force, progress, cancel)
            },
            cx,
        );
    }

    pub(super) fn cancel_remote(&mut self, cx: &mut Context<Self>) {
        if let Some(remote) = &self.state.read(cx).remote {
            remote.cancel();
        }
    }

    // ---- menus ---------------------------------------------------------

    /// Context menu entries for a branch or tag.
    pub(super) fn ref_menu(
        view: WeakEntity<RepoView>,
        info: RefInfo,
        current: Option<String>,
        menu: PopupMenu,
    ) -> PopupMenu {
        let item = |label: &str, f: ViewFn| {
            let view = view.clone();
            PopupMenuItem::new(label.to_owned()).on_click(move |_, window, cx| {
                let f = f.clone();
                let _ = view.update(cx, |this, cx| f(this, window, cx));
            })
        };
        let name = info.name.clone();
        let target = info.target.to_string();
        let is_head = info.is_head;
        // Merge / rebase with the checked-out branch.
        let integrate = |menu: PopupMenu| -> PopupMenu {
            let Some(current) = current.clone().filter(|_| !is_head) else {
                return menu;
            };
            // Short names give git's usual messages ("Merge branch 'x'").
            let rev = info.name.clone();
            let merge = {
                let (rev, name) = (rev.clone(), name.clone());
                menu_item(
                    &view,
                    format!("{name} を {current} にマージ…"),
                    move |this, window, cx| {
                        this.prompt_merge(rev.clone(), name.clone(), window, cx)
                    },
                )
            };
            let rebase = {
                let (rev, name) = (rev.clone(), name.clone());
                menu_item(
                    &view,
                    format!("{current} を {name} にリベース…"),
                    move |this, window, cx| {
                        this.confirm_rebase(rev.clone(), name.clone(), window, cx)
                    },
                )
            };
            menu.separator().item(merge).item(rebase)
        };
        match &info.kind {
            RefKind::LocalBranch => {
                let checkout = {
                    let info = info.clone();
                    item(
                        &format!("{name} をチェックアウト"),
                        Rc::new(move |this, _, cx| this.checkout_ref(info.clone(), cx)),
                    )
                    .disabled(is_head)
                };
                let new_branch = {
                    let name = name.clone();
                    item(
                        "ここから新しいブランチ…",
                        Rc::new(move |this, window, cx| {
                            this.prompt_new_branch(name.clone(), name.clone(), window, cx)
                        }),
                    )
                };
                let rename = {
                    let name = name.clone();
                    item(
                        "名前を変更…",
                        Rc::new(move |this, window, cx| {
                            this.prompt_rename_branch(name.clone(), window, cx)
                        }),
                    )
                };
                let push = {
                    let name = name.clone();
                    item(
                        "プッシュ",
                        Rc::new(move |this, _, cx| this.push_branch(name.clone(), false, cx)),
                    )
                };
                let delete = {
                    let name = name.clone();
                    item(
                        "削除…",
                        Rc::new(move |this, window, cx| {
                            this.confirm_delete_branch(name.clone(), window, cx)
                        }),
                    )
                    .disabled(is_head)
                    .danger()
                };
                integrate(menu.item(checkout).item(new_branch).item(rename))
                    .separator()
                    .item(push)
                    .separator()
                    .item(delete)
            }
            RefKind::RemoteBranch { .. } => {
                let local = local_name(&info);
                let checkout = {
                    let info = info.clone();
                    item(
                        &format!("{local} としてチェックアウト"),
                        Rc::new(move |this, _, cx| this.checkout_ref(info.clone(), cx)),
                    )
                };
                let new_branch = {
                    let name = name.clone();
                    item(
                        "ここから新しいブランチ…",
                        Rc::new(move |this, window, cx| {
                            this.prompt_new_branch(name.clone(), name.clone(), window, cx)
                        }),
                    )
                };
                let delete = {
                    let info = info.clone();
                    item(
                        "リモートから削除…",
                        Rc::new(move |this, window, cx| {
                            this.confirm_delete_remote_branch(info.clone(), window, cx)
                        }),
                    )
                    .danger()
                };
                integrate(menu.item(checkout).item(new_branch))
                    .separator()
                    .item(delete)
            }
            RefKind::Tag => {
                let checkout = {
                    let info = info.clone();
                    item(
                        "チェックアウト（detached）",
                        Rc::new(move |this, _, cx| this.checkout_ref(info.clone(), cx)),
                    )
                };
                let new_branch = {
                    let name = name.clone();
                    let target = target.clone();
                    item(
                        "ここから新しいブランチ…",
                        Rc::new(move |this, window, cx| {
                            this.prompt_new_branch(target.clone(), name.clone(), window, cx)
                        }),
                    )
                };
                let push = {
                    let name = name.clone();
                    item(
                        "リモートにプッシュ",
                        Rc::new(move |this, _, cx| this.push_tag(name.clone(), cx)),
                    )
                };
                let delete = {
                    let name = name.clone();
                    item(
                        "削除…",
                        Rc::new(move |this, window, cx| {
                            this.confirm_delete_tag(name.clone(), window, cx)
                        }),
                    )
                    .danger()
                };
                integrate(menu.item(checkout).item(new_branch))
                    .separator()
                    .item(push)
                    .separator()
                    .item(delete)
            }
        }
    }

    pub(super) fn stash_menu(
        view: WeakEntity<RepoView>,
        index: usize,
        menu: PopupMenu,
    ) -> PopupMenu {
        let item = |label: &str, f: ViewFn| {
            let view = view.clone();
            PopupMenuItem::new(label.to_owned()).on_click(move |_, window, cx| {
                let f = f.clone();
                let _ = view.update(cx, |this, cx| f(this, window, cx));
            })
        };
        menu.item(item(
            "適用",
            Rc::new(move |this, _, cx| this.stash_apply(index, false, cx)),
        ))
        .item(item(
            "ポップ（適用して削除）",
            Rc::new(move |this, _, cx| this.stash_apply(index, true, cx)),
        ))
        .separator()
        .item(
            item(
                "削除…",
                Rc::new(move |this, window, cx| this.confirm_drop_stash(index, window, cx)),
            )
            .danger(),
        )
    }

    /// Context menu entries for a commit row.
    pub(super) fn commit_menu(
        view: WeakEntity<RepoView>,
        id: Oid,
        is_head: bool,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let item = |label: &str, f: ViewFn| {
            let view = view.clone();
            PopupMenuItem::new(label.to_owned()).on_click(move |_, window, cx| {
                let f = f.clone();
                let _ = view.update(cx, |this, cx| f(this, window, cx));
            })
        };
        let label = short(&id).to_owned();
        let branch = {
            let (id, label) = (id.to_string(), label.clone());
            item(
                "ここにブランチを作成…",
                Rc::new(move |this, window, cx| {
                    this.prompt_new_branch(id.clone(), label.clone(), window, cx)
                }),
            )
        };
        let tag = {
            let (id, label) = (id.to_string(), label.clone());
            item(
                "ここにタグを作成…",
                Rc::new(move |this, window, cx| {
                    this.prompt_new_tag(id.clone(), label.clone(), window, cx)
                }),
            )
        };
        let checkout = {
            let id = id.clone();
            item(
                "このコミットをチェックアウト（detached）",
                Rc::new(move |this, _, cx| this.checkout_commit(id.clone(), cx)),
            )
        };
        let copy = {
            let id = id.to_string();
            item(
                "SHA をコピー",
                Rc::new(move |_, window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                    window.push_notification("SHA をコピーしました", cx);
                }),
            )
        };
        let cherry_pick = {
            let id = id.clone();
            menu_item(
                &view,
                "cherry-pick（HEAD に適用）",
                move |this, window, cx| this.cherry_pick(id.clone(), window, cx),
            )
            .disabled(is_head)
        };
        let revert = {
            let id = id.clone();
            menu_item(
                &view,
                "revert（打ち消すコミットを作成）",
                move |this, window, cx| this.revert_commit(id.clone(), window, cx),
            )
        };
        let reset_view = view.clone();
        let reset_id = id.clone();
        menu.item(branch)
            .item(tag)
            .separator()
            .item(checkout)
            .separator()
            .item(cherry_pick)
            .item(revert)
            .submenu("ここにリセット", window, cx, move |menu, _, _| {
                let entry = |label: &str, mode: ResetMode| {
                    let id = reset_id.clone();
                    menu_item(&reset_view, label.to_owned(), move |this, window, cx| {
                        this.confirm_reset(id.clone(), mode, window, cx)
                    })
                };
                menu.item(entry("soft（変更をステージに残す）", ResetMode::Soft))
                    .item(entry("mixed（変更を作業ツリーに残す）", ResetMode::Mixed))
                    .item(entry("hard（変更を破棄）…", ResetMode::Hard).danger())
            })
            .separator()
            .item(copy)
    }

    // ---- toolbar -------------------------------------------------------

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let state = self.state.read(cx);
        let running = state.remote.is_some();
        let head = state.status.clone();
        let (ahead, behind) = head
            .as_ref()
            .filter(|s| s.upstream.is_some())
            .map(|s| (s.ahead, s.behind))
            .unwrap_or_default();
        let has_stash = self
            .snapshot(cx)
            .is_some_and(|s| !s.refs.stashes.is_empty());
        let has_wip = self.has_wip(cx);

        let count = |n: u32| -> AnyElement {
            div()
                .when(n == 0, |this| this.invisible())
                .min_w(px(14.))
                .text_xs()
                .text_color(theme.primary)
                .child(n.to_string())
                .into_any_element()
        };

        let fetch = Button::new("toolbar-fetch")
            .ghost()
            .small()
            .icon(Icon::new(Lucide::CloudDownload))
            .label("フェッチ")
            .tooltip_with_action("すべてのリモートからフェッチ", &Fetch, Some(REPO_CONTEXT))
            .disabled(running)
            .on_click(cx.listener(|this, _, _, cx| this.fetch(cx)));

        let pull = DropdownButton::new("toolbar-pull")
            .button(
                Button::new("toolbar-pull-main")
                    .ghost()
                    .small()
                    .icon(Icon::new(Lucide::ArrowDownToLine))
                    .label("プル")
                    .tooltip_with_action("fast-forward でプル", &Pull, Some(REPO_CONTEXT))
                    .disabled(running)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.pull(PullMode::FastForwardOnly, window, cx)
                    })),
            )
            .ghost()
            .small()
            .dropdown_menu({
                let view = cx.entity().downgrade();
                move |menu, _, _| {
                    let entry = |label: &str, mode: PullMode| {
                        let view = view.clone();
                        PopupMenuItem::new(label.to_owned()).on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| this.pull(mode, window, cx));
                        })
                    };
                    menu.item(entry("fast-forward のみ", PullMode::FastForwardOnly))
                        .item(entry("マージ", PullMode::Merge))
                        .item(entry("リベース", PullMode::Rebase))
                }
            });

        let push = DropdownButton::new("toolbar-push")
            .button(
                Button::new("toolbar-push-main")
                    .ghost()
                    .small()
                    .icon(Icon::new(Lucide::ArrowUpFromLine))
                    .label("プッシュ")
                    .tooltip_with_action("現在のブランチをプッシュ", &Push, Some(REPO_CONTEXT))
                    .disabled(running)
                    .on_click(cx.listener(|this, _, window, cx| this.push(false, window, cx))),
            )
            .ghost()
            .small()
            .dropdown_menu({
                let view = cx.entity().downgrade();
                move |menu, _, _| {
                    let normal = view.clone();
                    let force = view.clone();
                    menu.item(
                        PopupMenuItem::new("プッシュ").on_click(move |_, window, cx| {
                            let _ = normal.update(cx, |this, cx| this.push(false, window, cx));
                        }),
                    )
                    .item(
                        PopupMenuItem::new("強制プッシュ（--force-with-lease）…")
                            .danger()
                            .on_click(move |_, window, cx| {
                                let _ = force.update(cx, |this, cx| this.push(true, window, cx));
                            }),
                    )
                }
            });

        let undo = self.snapshot(cx).and_then(|s| s.undo.clone());
        let undo = Button::new("toolbar-undo")
            .ghost()
            .small()
            .icon(IconName::Undo2)
            .label("元に戻す")
            .tooltip(match &undo {
                Some(action) => format!("取り消す: {}", action.description),
                None => "取り消せる操作がありません".to_owned(),
            })
            .disabled(undo.is_none() || state.busy > 0)
            .on_click(cx.listener(|this, _, window, cx| this.confirm_undo(window, cx)));

        let branch = Button::new("toolbar-branch")
            .ghost()
            .small()
            .icon(Icon::new(Lucide::GitBranchPlus))
            .label("ブランチ")
            .tooltip_with_action("HEAD から新しいブランチ", &NewBranch, Some(REPO_CONTEXT))
            .on_click(cx.listener(|this, _, window, cx| this.new_branch_at_head(window, cx)));

        let stash = Button::new("toolbar-stash")
            .ghost()
            .small()
            .icon(Icon::new(Lucide::Archive))
            .label("スタッシュ")
            .tooltip_with_action(
                "作業中の変更をスタッシュ",
                &StashChanges,
                Some(REPO_CONTEXT),
            )
            .disabled(!has_wip)
            .on_click(cx.listener(|this, _, window, cx| this.stash_changes(window, cx)));

        let pop = Button::new("toolbar-pop")
            .ghost()
            .small()
            .icon(Icon::new(Lucide::ArchiveRestore))
            .label("ポップ")
            .tooltip_with_action("最新のスタッシュをポップ", &PopStash, Some(REPO_CONTEXT))
            .disabled(!has_stash)
            .on_click(cx.listener(|this, _, window, cx| this.pop_latest_stash(window, cx)));

        let progress = state.remote.as_ref().map(|remote| {
            let percent = remote.progress.percent;
            h_flex()
                .gap_2()
                .min_w_0()
                .text_xs()
                .child(Spinner::new().small())
                .child(div().font_semibold().child(format!("{}中…", remote.title)))
                .child(
                    div()
                        .w(px(120.))
                        .h(px(4.))
                        .flex_none()
                        .rounded_full()
                        .bg(theme.border)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(theme.primary)
                                .w(px(120. * f32::from(percent.unwrap_or(0)) / 100.)),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(320.))
                        .truncate()
                        .text_color(theme.muted_foreground)
                        .child(remote.progress.message.clone()),
                )
                .child(
                    Button::new("toolbar-cancel")
                        .xsmall()
                        .outline()
                        .label("キャンセル")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_remote(cx))),
                )
        });

        h_flex()
            .h(px(40.))
            .flex_none()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .child(undo)
            .child(div().w(px(1.)).h(px(20.)).mx_1().bg(theme.border))
            .child(fetch)
            .child(pull)
            .child(count(behind))
            .child(push)
            .child(count(ahead))
            .child(div().w(px(1.)).h(px(20.)).mx_1().bg(theme.border))
            .child(branch)
            .child(stash)
            .child(pop)
            .child(div().flex_1())
            .children(progress)
            .into_any_element()
    }
}

/// The remote to push to when a branch has no upstream: `origin` if it
/// exists, else the only / first remote.
fn default_remote(repo: &Repository) -> miru_git::Result<String> {
    let remotes = repo.remotes()?;
    if remotes.iter().any(|r| r == "origin") {
        return Ok("origin".into());
    }
    remotes
        .into_iter()
        .next()
        .ok_or_else(|| miru_git::Error::Git("リモートが設定されていません".into()))
}

/// Gives keyboard focus back to the graph once a dialog has closed, so
/// shortcuts keep working.
pub(super) fn refocus(
    view: WeakEntity<RepoView>,
) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
    move |_, window, cx| {
        let view = view.clone();
        window.defer(cx, move |window, cx| {
            let _ = view.update(cx, |this, cx| this.graph_focus.focus(window, cx));
        });
    }
}

/// A menu entry that runs `f` on the view.
pub(super) fn menu_item(
    view: &WeakEntity<RepoView>,
    label: impl Into<SharedString>,
    f: impl Fn(&mut RepoView, &mut Window, &mut Context<RepoView>) + 'static,
) -> PopupMenuItem {
    let view = view.clone();
    let f = Rc::new(f);
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let f = f.clone();
        let _ = view.update(cx, |this, cx| f(this, window, cx));
    })
}
