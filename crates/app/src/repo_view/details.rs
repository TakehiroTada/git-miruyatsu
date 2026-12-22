#![allow(unused_imports)]
use super::*;

/// One-letter status and its colour, as in `git status --short`.
pub(super) fn status_badge(
    status: DiffFileStatus,
    theme: &gpui_kit::component::Theme,
) -> (&'static str, Hsla) {
    match status {
        DiffFileStatus::Added => ("A", theme.green),
        DiffFileStatus::Deleted => ("D", theme.red),
        DiffFileStatus::Renamed => ("R", theme.blue),
        DiffFileStatus::Copied => ("C", theme.blue),
        DiffFileStatus::Conflicted => ("U", theme.warning),
        DiffFileStatus::Modified => ("M", theme.yellow),
        _ => ("·", theme.muted_foreground),
    }
}

impl RepoView {
    pub(super) fn render_details(
        &self,
        snapshot: Option<Arc<Snapshot>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let Some((snapshot, ix)) = snapshot.zip(self.selected) else {
            return div().size_full().bg(theme.sidebar).into_any_element();
        };
        let Some(commit) = snapshot.history.commits.get(ix) else {
            return div().size_full().into_any_element();
        };
        let parents = commit.parent_ids.clone();
        let (body, committer) = match &self.detail {
            Detail::Loaded { detail, .. } => (
                detail.body().to_owned(),
                (detail.committer_name != commit.author_name).then(|| {
                    format!(
                        "コミッター: {}  {}",
                        detail.committer_name,
                        format_time(detail.committer_time)
                    )
                }),
            ),
            _ => (String::new(), None),
        };

        let info = v_flex()
            .flex_none()
            .p_3()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_base()
                    .font_semibold()
                    .child(if commit.summary.is_empty() {
                        "(メッセージなし)".to_owned()
                    } else {
                        commit.summary.clone()
                    }),
            )
            .when(!body.is_empty(), |this| {
                this.child(
                    div()
                        .id("commit-body")
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .whitespace_normal()
                        .child(body),
                )
            })
            .child(
                h_flex()
                    .gap_1()
                    .text_xs()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(commit.id.to_string()),
                    )
                    .child(
                        Button::new("copy-sha")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Copy)
                            .tooltip("SHA をコピー")
                            .on_click(cx.listener(|this, _, window, cx| this.copy_sha(window, cx))),
                    ),
            )
            .child(
                v_flex()
                    .gap_0p5()
                    .text_sm()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().font_medium().child(commit.author_name.clone()))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("<{}>", commit.author_email)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format_time(commit.author_time)),
                    )
                    .when_some(committer, |this, committer| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(committer),
                        )
                    }),
            )
            .when(!parents.is_empty(), |this| {
                this.child(
                    h_flex()
                        .gap_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("親:")
                        .children(parents.into_iter().enumerate().map(|(i, parent)| {
                            let short: String = parent.chars().take(7).collect();
                            Button::new(("parent", i))
                                .ghost()
                                .xsmall()
                                .label(short)
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.select_id(&parent, cx)),
                                )
                        })),
                )
            });

        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .child(info)
            .child(self.render_file_list(cx))
            .into_any_element()
    }

    fn render_file_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let files = match &self.detail {
            Detail::Loaded { files, .. } => files.clone(),
            Detail::Loading => {
                return v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(Spinner::new())
                    .into_any_element();
            }
            Detail::Failed(error) => {
                return div()
                    .flex_1()
                    .p_3()
                    .text_sm()
                    .text_color(theme.danger)
                    .child(error.clone())
                    .into_any_element();
            }
            Detail::None => return div().flex_1().into_any_element(),
        };
        let (additions, deletions) = files.iter().fold((0, 0), |(a, d), file| {
            (a + file.additions(), d + file.deletions())
        });
        let selected = self.diff_path.clone();
        let view = cx.entity().downgrade();
        let list = uniform_list("changed-files", files.len(), {
            let files = files.clone();
            move |range, _, cx| {
                let theme = cx.theme();
                range
                    .map(|ix| {
                        let file = &files[ix];
                        let path = file.path().clone();
                        let (directory, filename) =
                            path.rsplit_once('/').unwrap_or(("", path.as_str()));
                        let (letter, color) = status_badge(file.status(), theme);
                        let is_selected = selected.as_ref() == Some(&path);
                        let view = view.clone();
                        h_flex()
                            .id(("file", ix))
                            .w_full()
                            .h(px(28.))
                            .px_3()
                            .gap_2()
                            .text_sm()
                            .cursor_pointer()
                            .when(is_selected, |this| this.bg(theme.list_active))
                            .hover(|this| this.bg(theme.list_hover))
                            .child(
                                div()
                                    .w(px(14.))
                                    .flex_none()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(color)
                                    .child(letter),
                            )
                            .child(div().flex_none().child(filename.to_owned()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(directory.to_owned()),
                            )
                            .when(!file.is_binary(), |this| {
                                this.child(
                                    h_flex()
                                        .flex_none()
                                        .gap_1()
                                        .text_xs()
                                        .font_family(theme.mono_font_family.clone())
                                        .when(file.additions() > 0, |this| {
                                            this.child(
                                                div()
                                                    .text_color(theme.green)
                                                    .child(format!("+{}", file.additions())),
                                            )
                                        })
                                        .when(file.deletions() > 0, |this| {
                                            this.child(
                                                div()
                                                    .text_color(theme.red)
                                                    .child(format!("−{}", file.deletions())),
                                            )
                                        }),
                                )
                            })
                            .on_click(move |_, window, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.open_file(path.clone(), cx);
                                    this.graph_focus.focus(window, cx);
                                });
                            })
                            .into_any_element()
                    })
                    .collect()
            }
        })
        .size_full()
        .track_scroll(&self.files_scroll);

        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .h(px(30.))
                    .flex_none()
                    .px_3()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("変更ファイル {}", files.len()))
                    .child(div().flex_1())
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .child(format!("+{additions} −{deletions}")),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .child(Scrollbar::vertical(&self.files_scroll)),
            )
            .into_any_element()
    }

    pub(super) fn render_status_bar(
        &self,
        snapshot: Option<&Arc<Snapshot>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let state = self.state.read(cx);
        let head = snapshot.map(|s| match &s.refs.head {
            miru_git::Head::Branch { name, .. } => name.clone(),
            miru_git::Head::Detached { target } => format!("HEAD ({})", &target[..7]),
            miru_git::Head::Unknown => "HEAD".into(),
        });
        h_flex()
            .h(px(26.))
            .flex_none()
            .px_3()
            .gap_4()
            .text_xs()
            .text_color(theme.muted_foreground)
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.status_bar)
            .when_some(head, |this, head| this.child(format!("⎇ {head}")))
            .when_some(snapshot, |this, snapshot| {
                this.child(format!("{} コミット", snapshot.history.commits.len()))
                    .when(snapshot.history.truncated, |this| {
                        this.child(
                            div()
                                .text_color(theme.warning)
                                .child("（上限に達したため古い履歴は省略）"),
                        )
                    })
            })
            .when_some(
                state.status.as_ref().filter(|s| !s.is_clean()),
                |this, status| {
                    this.child(
                        div()
                            .text_color(theme.warning)
                            .child(format!("● {} 件の変更", status.change_count())),
                    )
                },
            )
            .when_some(
                state
                    .status
                    .as_ref()
                    .filter(|s| s.upstream.is_some() && (s.ahead > 0 || s.behind > 0)),
                |this, status| this.child(format!("↑{} ↓{}", status.ahead, status.behind)),
            )
            .when(state.busy > 0, |this| this.child("実行中…"))
            .when(state.loading, |this| this.child("更新中…"))
            .child(div().flex_1())
            .child(state.repository.workdir().display().to_string())
            .into_any_element()
    }
}
