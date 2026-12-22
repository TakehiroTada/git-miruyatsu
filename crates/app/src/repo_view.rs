//! One open repository: sidebar, commit graph and details.

use std::{collections::HashSet, sync::Arc};

use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, Window,
    component::{
        ActiveTheme as _, IconName, Sizable as _, StyledExt as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Input, InputEvent, InputState},
        resizable::{h_resizable, resizable_panel},
        scroll::Scrollbar,
        spinner::Spinner,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, uniform_list,
};
use miru_git::{RefInfo, RefKind, Repository};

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

pub struct RepoView {
    state: Entity<RepoState>,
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
        let graph_focus = cx.focus_handle().tab_stop(true);
        graph_focus.focus(window, cx);
        let subscriptions = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.subscribe(&state, |this, _, event: &RepoEvent, cx| match event {
                RepoEvent::Reloaded => this.on_reloaded(cx),
            }),
            cx.subscribe(&sidebar_filter, |_, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
        ];
        Self {
            state,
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
        cx.notify();
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot(cx) else {
            return;
        };
        if ix >= snapshot.history.commits.len() {
            return;
        }
        self.selected = Some(ix);
        self.graph_scroll
            .scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn select_id(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot(cx) else {
            return;
        };
        if let Some(row) = snapshot.history.get(id) {
            self.selected = Some(row as usize);
            self.graph_scroll
                .scroll_to_item(row as usize, ScrollStrategy::Center);
            cx.notify();
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(snapshot) = self.snapshot(cx) else {
            return;
        };
        let len = snapshot.history.commits.len();
        if len == 0 {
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

    // ---------------------------------------------------------------- sidebar

    fn sidebar_rows(&self, snapshot: &Snapshot, cx: &gpui_kit::App) -> Vec<SidebarRow> {
        let filter = self.sidebar_filter.read(cx).value().to_lowercase();
        let matches = |name: &str| filter.is_empty() || name.to_lowercase().contains(&filter);
        let mut rows = Vec::new();
        let mut push_section = |section: Section, items: Vec<SidebarRow>| {
            let collapsed = self.collapsed.contains(&section) && filter.is_empty();
            rows.push(SidebarRow::Header {
                section,
                count: items.len(),
                collapsed,
            });
            if !collapsed {
                rows.extend(items);
            }
        };
        let refs_of = |kind: fn(&RefKind) -> bool| -> Vec<SidebarRow> {
            snapshot
                .refs
                .refs
                .iter()
                .enumerate()
                .filter(|(_, info)| kind(&info.kind) && matches(&info.name))
                .map(|(ref_ix, _)| SidebarRow::Ref { ref_ix })
                .collect()
        };
        push_section(
            Section::Local,
            refs_of(|kind| matches!(kind, RefKind::LocalBranch)),
        );
        push_section(
            Section::Remote,
            refs_of(|kind| matches!(kind, RefKind::RemoteBranch { .. })),
        );
        push_section(Section::Tags, refs_of(|kind| matches!(kind, RefKind::Tag)));
        let stashes = snapshot
            .refs
            .stashes
            .iter()
            .enumerate()
            .filter(|(_, stash)| matches(&stash.message))
            .map(|(stash_ix, _)| SidebarRow::Stash { stash_ix })
            .collect();
        push_section(Section::Stashes, stashes);
        rows
    }

    fn render_sidebar(
        &self,
        snapshot: Option<Arc<Snapshot>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = snapshot
            .as_ref()
            .map(|snapshot| self.sidebar_rows(snapshot, cx))
            .unwrap_or_default();
        let rows = Arc::new(rows);
        let view = cx.entity().downgrade();
        let theme = cx.theme().clone();
        let list = {
            let rows = rows.clone();
            uniform_list("sidebar", rows.len(), move |range, _, _cx| {
                let Some(snapshot) = snapshot.clone() else {
                    return Vec::new();
                };
                range
                    .map(|ix| {
                        let row = rows[ix].clone();
                        let view = view.clone();
                        let base = h_flex()
                            .id(("sidebar-row", ix))
                            .h(px(26.))
                            .w_full()
                            .px_2()
                            .gap_1p5()
                            .rounded(theme.radius)
                            .text_sm()
                            .cursor_pointer()
                            .hover(|this| this.bg(theme.sidebar_accent));
                        match row {
                            SidebarRow::Header {
                                section,
                                count,
                                collapsed,
                            } => base
                                .mt_1()
                                .text_xs()
                                .font_semibold()
                                .text_color(theme.muted_foreground)
                                .child(
                                    gpui_kit::component::Icon::new(if collapsed {
                                        IconName::ChevronRight
                                    } else {
                                        IconName::ChevronDown
                                    })
                                    .xsmall(),
                                )
                                .child(section.label())
                                .child(div().flex_1())
                                .child(count.to_string())
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        if !this.collapsed.remove(&section) {
                                            this.collapsed.insert(section);
                                        }
                                        cx.notify();
                                    });
                                })
                                .into_any_element(),
                            SidebarRow::Ref { ref_ix } => {
                                let info = &snapshot.refs.refs[ref_ix];
                                let target = info.target.clone();
                                let color = snapshot
                                    .history
                                    .get(&info.target)
                                    .map(|row| lane_color(snapshot.rows[row as usize].color))
                                    .unwrap_or(theme.muted_foreground);
                                base.pl_5()
                                    .when(info.is_head, |this| this.font_semibold())
                                    .child(div().size(px(8.)).flex_none().rounded_full().bg(color))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(info.name.clone()),
                                    )
                                    .when(info.ahead > 0 || info.behind > 0, |this| {
                                        this.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(format!("↑{} ↓{}", info.ahead, info.behind)),
                                        )
                                    })
                                    .when(info.is_head, |this| {
                                        this.child(
                                            gpui_kit::component::Icon::new(IconName::Check)
                                                .xsmall()
                                                .text_color(theme.success),
                                        )
                                    })
                                    .on_click(move |_, _, cx| {
                                        let _ =
                                            view.update(cx, |this, cx| this.select_id(&target, cx));
                                    })
                                    .into_any_element()
                            }
                            SidebarRow::Stash { stash_ix } => {
                                let stash = &snapshot.refs.stashes[stash_ix];
                                base.pl_5()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("stash@{{{}}}", stash.index))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(stash.message.clone()),
                                    )
                                    .into_any_element()
                            }
                        }
                    })
                    .collect()
            })
            .size_full()
            .track_scroll(&self.sidebar_scroll)
        };
        v_flex()
            .size_full()
            .bg(cx.theme().sidebar)
            .child(
                div()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(Input::new(&self.sidebar_filter).small().cleanable(true)),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .px_1()
                    .child(list)
                    .child(Scrollbar::vertical(&self.sidebar_scroll)),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------------ graph

    fn render_graph(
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
        let selected = self.selected;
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
                            .child(render_ref_labels(
                                &refs,
                                lane_color(row.color),
                                theme.foreground,
                            ))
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
                            .on_click(move |_, window, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.graph_focus.focus(window, cx);
                                    this.select(ix, cx);
                                });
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
            .child(header)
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

    // ---------------------------------------------------------------- details

    fn render_details(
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
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .bg(theme.sidebar)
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
            .child(
                h_flex()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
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
                    .gap_1()
                    .text_sm()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().font_medium().child(commit.author_name.clone()))
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("<{}>", commit.author_email)),
                            ),
                    )
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(format_time(commit.author_time)),
                    ),
            )
            .when(!parents.is_empty(), |this| {
                this.child(
                    h_flex()
                        .gap_2()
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
            })
            .into_any_element()
    }

    fn render_status_bar(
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
            .when(state.loading, |this| this.child("更新中…"))
            .child(div().flex_1())
            .child(state.repository.workdir().display().to_string())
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

impl Render for RepoView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = self.snapshot(cx);
        let rem = window.rem_size();
        let sidebar = self.render_sidebar(snapshot.clone(), cx);
        let graph = self.render_graph(snapshot.clone(), window, cx);
        let details = self.render_details(snapshot.clone(), cx);
        let status = self.render_status_bar(snapshot.as_ref(), cx);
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
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("repo-panes")
                        .child(
                            resizable_panel()
                                .size(rem * 16.)
                                .size_range(rem * 10. ..rem * 30.)
                                .child(sidebar),
                        )
                        .child(resizable_panel().child(graph))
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
