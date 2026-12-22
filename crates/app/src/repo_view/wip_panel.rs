//! The right-hand panel for the WIP row: unstaged and staged files and the
//! commit message.

use gpui_kit::component::menu::DropdownMenu as _;

use super::*;

#[derive(Clone)]
enum WipRow {
    Header { staged: bool, count: usize },
    File { file: FileStatus, staged: bool },
    Empty { staged: bool },
}

fn kind_color(kind: ChangeKind, theme: &gpui_kit::component::Theme) -> Hsla {
    match kind {
        ChangeKind::Added | ChangeKind::Untracked => theme.green,
        ChangeKind::Deleted => theme.red,
        ChangeKind::Renamed | ChangeKind::Copied => theme.blue,
        ChangeKind::Conflicted => theme.warning,
        ChangeKind::Modified | ChangeKind::TypeChanged => theme.yellow,
    }
}

impl RepoView {
    pub(super) fn render_wip_panel(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let status = self.status(cx).unwrap_or_default();
        let busy = self.state.read(cx).busy > 0;

        let mut rows = Vec::new();
        let unstaged: Vec<FileStatus> = status
            .conflicted
            .iter()
            .chain(&status.unstaged)
            .cloned()
            .collect();
        rows.push(WipRow::Header {
            staged: false,
            count: unstaged.len(),
        });
        if unstaged.is_empty() {
            rows.push(WipRow::Empty { staged: false });
        }
        rows.extend(unstaged.into_iter().map(|file| WipRow::File {
            file,
            staged: false,
        }));
        rows.push(WipRow::Header {
            staged: true,
            count: status.staged.len(),
        });
        if status.staged.is_empty() {
            rows.push(WipRow::Empty { staged: true });
        }
        rows.extend(
            status
                .staged
                .iter()
                .cloned()
                .map(|file| WipRow::File { file, staged: true }),
        );
        let rows = Arc::new(rows);

        let open = match (&self.diff_source, &self.diff_path) {
            (DiffSource::Worktree { staged, .. }, Some(path)) => Some((path.clone(), *staged)),
            _ => None,
        };
        let view = cx.entity().downgrade();
        let list = uniform_list("wip-files", rows.len(), {
            let rows = rows.clone();
            move |range, _, cx| {
                let theme = cx.theme().clone();
                range
                    .map(|ix| {
                        let view = view.clone();
                        match rows[ix].clone() {
                            WipRow::Header { staged, count } => h_flex()
                                .id(("wip-header", ix))
                                .h(px(32.))
                                .w_full()
                                .px_3()
                                .gap_2()
                                .text_xs()
                                .font_semibold()
                                .text_color(theme.muted_foreground)
                                .child(if staged {
                                    format!("ステージ済み {count}")
                                } else {
                                    format!("未ステージ {count}")
                                })
                                .child(div().flex_1())
                                .when(count > 0, |this| {
                                    this.child(
                                        Button::new(("wip-all", ix))
                                            .xsmall()
                                            .outline()
                                            .label(if staged {
                                                "すべて解除"
                                            } else {
                                                "すべてステージ"
                                            })
                                            .on_click(move |_, _, cx| {
                                                let _ = view.update(cx, |this, cx| {
                                                    if staged {
                                                        this.unstage_all(cx)
                                                    } else {
                                                        this.stage_all(cx)
                                                    }
                                                });
                                            }),
                                    )
                                })
                                .into_any_element(),
                            WipRow::Empty { staged } => div()
                                .h(px(28.))
                                .px_3()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(if staged {
                                    "ファイルをステージするとここに表示されます"
                                } else {
                                    "変更はありません"
                                })
                                .into_any_element(),
                            WipRow::File { file, staged } => {
                                let is_open = open.as_ref().is_some_and(|(path, s)| {
                                    *s == staged && path.as_str() == file.path
                                });
                                let (directory, filename) = file
                                    .path
                                    .rsplit_once('/')
                                    .map(|(d, f)| (d.to_owned(), f.to_owned()))
                                    .unwrap_or((String::new(), file.path.clone()));
                                let path = file.path.clone();
                                let action_path = file.path.clone();
                                let discard_file = file.clone();
                                let discard_view = view.clone();
                                let action_view = view.clone();
                                let group: SharedString = format!("wip-row-{ix}").into();
                                h_flex()
                                    .id(("wip-file", ix))
                                    .group(group.clone())
                                    .h(px(28.))
                                    .w_full()
                                    .px_3()
                                    .gap_2()
                                    .text_sm()
                                    .cursor_pointer()
                                    .when(is_open, |this| this.bg(theme.list_active))
                                    .hover(|this| this.bg(theme.list_hover))
                                    .child(
                                        div()
                                            .w(px(14.))
                                            .flex_none()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(kind_color(file.kind, &theme))
                                            .child(file.kind.letter()),
                                    )
                                    .child(div().flex_none().child(filename))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(directory),
                                    )
                                    .when(file.kind == ChangeKind::Conflicted, |this| {
                                        let path = file.path.clone();
                                        let view = view.clone();
                                        this.child(
                                            Button::new(("wip-resolve", ix))
                                                .xsmall()
                                                .outline()
                                                .label("解決")
                                                .dropdown_menu(move |menu, _, _| {
                                                    let entry =
                                                        |label: &str, ours: Option<bool>| {
                                                            let path = path.clone();
                                                            super::ops::menu_item(
                                                                &view,
                                                                label.to_owned(),
                                                                move |this, _, cx| {
                                                                    this.resolve_conflict(
                                                                        path.clone(),
                                                                        ours,
                                                                        cx,
                                                                    )
                                                                },
                                                            )
                                                        };
                                                    let tool = {
                                                        let path = path.clone();
                                                        super::ops::menu_item(
                                                            &view,
                                                            "マージツールで開く",
                                                            move |this, window, cx| {
                                                                this.open_mergetool(
                                                                    path.clone(),
                                                                    window,
                                                                    cx,
                                                                )
                                                            },
                                                        )
                                                    };
                                                    menu.item(entry(
                                                        "現在の内容で解決済みにする",
                                                        None,
                                                    ))
                                                    .separator()
                                                    .item(entry("自分側（ours）を採用", Some(true)))
                                                    .item(entry(
                                                        "取り込む側（theirs）を採用",
                                                        Some(false),
                                                    ))
                                                    .separator()
                                                    .item(tool)
                                                }),
                                        )
                                    })
                                    .when(file.kind != ChangeKind::Conflicted, |this| {
                                        this.child(
                                            h_flex()
                                                .flex_none()
                                                .gap_1()
                                                .invisible()
                                                .group_hover(group, |this| this.visible())
                                                .when(
                                                    !staged && file.kind != ChangeKind::Conflicted,
                                                    |this| {
                                                        this.child(
                                                            Button::new(("wip-discard", ix))
                                                                .ghost()
                                                                .xsmall()
                                                                .icon(IconName::Undo2)
                                                                .tooltip("変更を破棄")
                                                                .on_click(move |_, window, cx| {
                                                                    cx.stop_propagation();
                                                                    let file = discard_file.clone();
                                                                    let _ = discard_view.update(
                                                                    cx,
                                                                    |this, cx| {
                                                                        this.confirm_discard_file(
                                                                            file, window, cx,
                                                                        )
                                                                    },
                                                                );
                                                                }),
                                                        )
                                                    },
                                                )
                                                .child(
                                                    Button::new(("wip-toggle", ix))
                                                        .xsmall()
                                                        .outline()
                                                        .icon(if staged {
                                                            IconName::Minus
                                                        } else {
                                                            IconName::Plus
                                                        })
                                                        .tooltip(if staged {
                                                            "ステージ解除"
                                                        } else {
                                                            "ステージ"
                                                        })
                                                        .on_click(move |_, _, cx| {
                                                            cx.stop_propagation();
                                                            let path = action_path.clone();
                                                            let _ = action_view.update(
                                                                cx,
                                                                |this, cx| {
                                                                    if staged {
                                                                        this.unstage_file(path, cx)
                                                                    } else {
                                                                        this.stage_file(path, cx)
                                                                    }
                                                                },
                                                            );
                                                        }),
                                                ),
                                        )
                                    })
                                    .on_click(move |_, window, cx| {
                                        let path = path.clone();
                                        let _ = view.update(cx, |this, cx| {
                                            this.open_worktree_file(path, staged, cx);
                                            this.graph_focus.focus(window, cx);
                                        });
                                    })
                                    .into_any_element()
                            }
                        }
                    })
                    .collect()
            }
        })
        .size_full()
        .track_scroll(&self.files_scroll);

        let staged_count = status.staged.len();
        let can_commit = self.can_commit(cx);
        let summary_len = self.summary.read(cx).value().chars().count();
        let composer = v_flex()
            .flex_none()
            .p_3()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("コミットメッセージ")
                    .child(div().flex_1())
                    .child(
                        div()
                            .when(summary_len > 72, |this| this.text_color(theme.warning))
                            .child(format!("{summary_len}")),
                    ),
            )
            .child(Input::new(&self.summary).small())
            .child(Textarea::new(&self.description).h(px(96.)).small())
            .child(
                Checkbox::new("amend")
                    .label("直前のコミットを修正 (amend)")
                    .checked(self.amend)
                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                        this.set_amend(*checked, window, cx)
                    })),
            )
            .child(
                Button::new("commit")
                    .primary()
                    .w_full()
                    .loading(busy)
                    .label(if self.amend {
                        "コミットを修正".to_owned()
                    } else if staged_count > 0 {
                        format!("{staged_count} 件の変更をコミット")
                    } else {
                        "コミット".to_owned()
                    })
                    .tooltip_with_action("コミット", &CommitChanges, Some(REPO_CONTEXT))
                    .disabled(!can_commit)
                    .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx))),
            );

        let _ = window;
        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .child(
                v_flex()
                    .flex_none()
                    .p_3()
                    .gap_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().text_base().font_semibold().child("作業中の変更"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        match &status.branch {
                            Some(branch) => {
                                format!("{branch} に {} 件の変更", status.change_count())
                            }
                            None => format!("detached HEAD に {} 件の変更", status.change_count()),
                        },
                    )),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .child(Scrollbar::vertical(&self.files_scroll)),
            )
            .child(composer)
            .into_any_element()
    }
}
