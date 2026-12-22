#![allow(unused_imports)]
use gpui_kit::component::menu::ContextMenuExt as _;

use super::history::{DraggedRef, drag_preview};

use super::*;

impl RepoView {
    pub(super) fn render_graph(
        &self,
        snapshot: Option<Arc<Snapshot>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let state = self.state.read(cx);
        let Some(snapshot) = snapshot else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .map(|this| match &state.error {
                    Some(error) => this
                        .child(div().font_semibold().child("履歴を読み込めませんでした"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(error.clone()),
                        ),
                    None => this.child(Spinner::new()).child("履歴を読み込み中…"),
                })
                .into_any_element();
        };
        if snapshot.history.commits.is_empty() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child("まだコミットがありません")
                .into_any_element();
        }

        let graph_width = graph::graph_width(snapshot.max_lanes);
        let selected = self.selected.filter(|_| !self.wip_selected);
        let hits = self.search_hits.as_ref().map(|hits| hits.matches.clone());
        let toolbar = self.render_search_bar(cx);
        let wip = self.render_wip_row(&snapshot, graph_width, window, cx);
        let view = cx.entity().downgrade();
        let focused = self.graph_focus.is_focused(window);
        let header = h_flex()
            .h(px(28.))
            .flex_none()
            .px_2()
            .gap_2()
            .text_xs()
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.table_head)
            .child(
                div()
                    .w(px(REFS_COLUMN))
                    .flex_none()
                    .child("ブランチ / タグ"),
            )
            .child(div().w(graph_width).flex_none().child("グラフ"))
            .child(div().flex_1().child("コミットメッセージ"))
            .child(div().w(px(AUTHOR_COLUMN)).flex_none().child("作成者"))
            .child(div().w(px(DATE_COLUMN)).flex_none().child("日時"))
            .child(div().w(px(SHA_COLUMN)).flex_none().child("SHA"));

        let list = uniform_list(
            "commits",
            snapshot.history.commits.len(),
            move |range, _, cx| {
                let theme = cx.theme();
                range
                    .map(|ix| {
                        let commit = &snapshot.history.commits[ix];
                        let row = &snapshot.rows[ix];
                        let is_selected = selected == Some(ix);
                        let dimmed = hits.as_ref().is_some_and(|hits| !hits[ix]);
                        let is_head = snapshot.head_row == Some(ix as u32);
                        let background = if is_selected {
                            theme.list_active
                        } else {
                            theme.background
                        };
                        let view = view.clone();
                        let refs: Vec<&RefInfo> = snapshot
                            .refs_by_row
                            .get(&(ix as u32))
                            .map(|refs| refs.iter().map(|&i| &snapshot.refs.refs[i]).collect())
                            .unwrap_or_default();
                        h_flex()
                            .id(("commit", ix))
                            .h(px(ROW_HEIGHT))
                            .w_full()
                            .px_2()
                            .gap_2()
                            .text_sm()
                            .bg(background)
                            .when(dimmed, |this| this.opacity(0.35))
                            .border_l_2()
                            .border_color(if is_selected && focused {
                                theme.primary
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|this| {
                                if is_selected {
                                    this
                                } else {
                                    this.bg(theme.list_hover)
                                }
                            })
                            .child({
                                let labels = render_ref_labels(
                                    &refs,
                                    lane_color(row.color),
                                    theme.foreground,
                                );
                                // Branch labels can be dragged onto another
                                // row to merge or rebase.
                                match refs.first() {
                                    Some(first) => div()
                                        .id(("refs", ix))
                                        .flex_none()
                                        .cursor_grab()
                                        .on_drag(DraggedRef((*first).clone()), drag_preview)
                                        .child(labels)
                                        .into_any_element(),
                                    None => labels,
                                }
                            })
                            .child(graph_cell(
                                row.clone(),
                                NodeStyle {
                                    background,
                                    is_head,
                                },
                                graph_width,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(row.is_merge, |this| {
                                        this.text_color(theme.muted_foreground)
                                    })
                                    .child(if commit.summary.is_empty() {
                                        SharedString::from("(メッセージなし)")
                                    } else {
                                        SharedString::from(commit.summary.clone())
                                    }),
                            )
                            .child(
                                div()
                                    .w(px(AUTHOR_COLUMN))
                                    .flex_none()
                                    .truncate()
                                    .text_color(theme.muted_foreground)
                                    .child(commit.author_name.clone()),
                            )
                            .child(
                                div()
                                    .w(px(DATE_COLUMN))
                                    .flex_none()
                                    .truncate()
                                    .text_color(theme.muted_foreground)
                                    .child(relative_time(commit.author_time)),
                            )
                            .child(
                                div()
                                    .w(px(SHA_COLUMN))
                                    .flex_none()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(commit.short_id().to_owned()),
                            )
                            .on_click({
                                let view = view.clone();
                                move |_, window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.graph_focus.focus(window, cx);
                                        this.select(ix, cx);
                                    });
                                }
                            })
                            .drag_over::<DraggedRef>(|style, _, _, cx| {
                                style.bg(cx.theme().list_active)
                            })
                            .on_drop({
                                let view = view.clone();
                                let id = commit.id.clone();
                                let target = refs
                                    .iter()
                                    .find(|r| matches!(r.kind, RefKind::LocalBranch))
                                    .or(refs.first())
                                    .map(|r| (*r).clone());
                                move |dragged: &DraggedRef, window, cx| {
                                    let (dragged, target, id) =
                                        (dragged.0.clone(), target.clone(), id.clone());
                                    let _ = view.update(cx, |this, cx| {
                                        this.on_ref_dropped(dragged, target, id, window, cx)
                                    });
                                }
                            })
                            .context_menu({
                                let id = commit.id.clone();
                                move |menu, window, cx| {
                                    RepoView::commit_menu(
                                        view.clone(),
                                        id.clone(),
                                        is_head,
                                        menu,
                                        window,
                                        cx,
                                    )
                                }
                            })
                            .into_any_element()
                    })
                    .collect()
            },
        )
        .size_full()
        .track_scroll(&self.graph_scroll);

        v_flex()
            .size_full()
            .child(toolbar)
            .child(header)
            .children(wip)
            .child(
                div()
                    .id("graph")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .track_focus(&self.graph_focus)
                    .key_context(GRAPH_CONTEXT)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.graph_focus.focus(window, cx)),
                    )
                    .child(list)
                    .child(Scrollbar::vertical(&self.graph_scroll)),
            )
            .into_any_element()
    }
}

/// Branch and tag pills for the refs column; the first is coloured like the
/// commit's lane, the rest collapse into `+N`.
fn render_ref_labels(refs: &[&RefInfo], color: Hsla, foreground: Hsla) -> AnyElement {
    let mut row = h_flex()
        .w(px(REFS_COLUMN))
        .flex_none()
        .gap_1()
        .overflow_hidden()
        .justify_end();
    if let Some(first) = refs.first() {
        let prefix = match first.kind {
            RefKind::LocalBranch if first.is_head => "✓ ",
            RefKind::Tag => "🏷 ",
            _ => "",
        };
        row = row.child(
            div()
                .min_w_0()
                .max_w(px(REFS_COLUMN - 36.))
                .h(px(20.))
                .px_1p5()
                .flex()
                .items_center()
                .rounded(px(4.))
                .bg(color.opacity(0.25))
                .border_1()
                .border_color(color)
                .text_xs()
                .text_color(foreground)
                .when(first.is_head, |this| this.font_semibold())
                .child(div().truncate().child(format!("{prefix}{}", first.name))),
        );
        if refs.len() > 1 {
            row = row.child(
                div()
                    .flex_none()
                    .h(px(20.))
                    .px_1()
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .bg(color.opacity(0.15))
                    .text_xs()
                    .text_color(foreground)
                    .child(format!("+{}", refs.len() - 1)),
            );
        }
    }
    row.into_any_element()
}

impl RepoView {
    fn render_search_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let count = self.search_hits.as_ref().map(|hits| {
            let rows = &hits.rows;
            let current = self
                .selected
                .and_then(|selected| rows.iter().position(|&row| row == selected));
            match current {
                Some(ix) => format!("{} / {}", ix + 1, rows.len()),
                None => format!("{} 件", rows.len()),
            }
        });
        let has_hits = self
            .search_hits
            .as_ref()
            .is_some_and(|hits| !hits.rows.is_empty());
        h_flex()
            .h(px(40.))
            .flex_none()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div().w(px(340.)).child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .prefix(gpui_kit::component::Icon::new(IconName::Search).xsmall()),
                ),
            )
            .when_some(count, |this, count| {
                this.child(
                    div()
                        .px_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(count),
                )
            })
            .child(
                Button::new("search-previous")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronUp)
                    .tooltip_with_action("前の検索結果", &PreviousMatch, Some(REPO_CONTEXT))
                    .disabled(!has_hits)
                    .on_click(cx.listener(|this, _, _, cx| this.step_search(-1, cx))),
            )
            .child(
                Button::new("search-next")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronDown)
                    .tooltip_with_action("次の検索結果", &NextMatch, Some(REPO_CONTEXT))
                    .disabled(!has_hits)
                    .on_click(cx.listener(|this, _, _, cx| this.step_search(1, cx))),
            )
            .child(div().flex_1())
            .child(
                Button::new("refresh")
                    .ghost()
                    .xsmall()
                    .icon(IconName::RefreshCw)
                    .tooltip_with_action("再読み込み", &Refresh, Some(REPO_CONTEXT))
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            )
            .into_any_element()
    }
}

impl RepoView {
    /// The "work in progress" row above the history, when the working tree
    /// has changes.
    fn render_wip_row(
        &self,
        snapshot: &Snapshot,
        graph_width: gpui_kit::Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let status = self.status(cx).filter(|status| !status.is_clean())?;
        let theme = cx.theme().clone();
        let lane = snapshot
            .head_row
            .map(|row| snapshot.rows[row as usize].lane)
            .unwrap_or(0);
        let color = snapshot
            .head_row
            .map(|row| lane_color(snapshot.rows[row as usize].color))
            .unwrap_or(theme.muted_foreground);
        let selected = self.wip_selected;
        let focused = self.graph_focus.is_focused(window);
        let summary = format!(
            "// WIP  未ステージ {}・ステージ済み {}",
            status.unstaged.len() + status.conflicted.len(),
            status.staged.len()
        );
        Some(
            h_flex()
                .id("wip-row")
                .h(px(ROW_HEIGHT))
                .flex_none()
                .w_full()
                .px_2()
                .gap_2()
                .text_sm()
                .border_l_2()
                .border_color(if selected && focused {
                    theme.primary
                } else {
                    gpui_kit::transparent_black()
                })
                .bg(if selected {
                    theme.list_active
                } else {
                    theme.background
                })
                .hover(|this| this.bg(theme.list_hover))
                .child(div().w(px(REFS_COLUMN)).flex_none())
                .child(graph::wip_cell(lane, color, graph_width))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .italic()
                        .text_color(theme.muted_foreground)
                        .child(summary),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.graph_focus.focus(window, cx);
                    this.select_wip(cx);
                }))
                .into_any_element(),
        )
    }
}
