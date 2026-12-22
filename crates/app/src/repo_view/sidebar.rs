#![allow(unused_imports)]
use gpui_kit::component::menu::ContextMenuExt as _;

use super::history::{DraggedRef, drag_preview};

use super::*;

impl RepoView {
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

    pub(super) fn render_sidebar(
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
                                    .on_drag(DraggedRef(info.clone()), drag_preview)
                                    .drag_over::<DraggedRef>(|style, _, _, cx| {
                                        style.bg(cx.theme().list_active)
                                    })
                                    .on_drop({
                                        let view = view.clone();
                                        let info = info.clone();
                                        move |dragged: &DraggedRef, window, cx| {
                                            let (dragged, info) = (dragged.0.clone(), info.clone());
                                            let _ = view.update(cx, |this, cx| {
                                                let target = info.target.clone();
                                                this.on_ref_dropped(
                                                    dragged,
                                                    Some(info),
                                                    target,
                                                    window,
                                                    cx,
                                                )
                                            });
                                        }
                                    })
                                    .on_click({
                                        let view = view.clone();
                                        let info = info.clone();
                                        move |event, _, cx| {
                                            let info = info.clone();
                                            let _ = view.update(cx, |this, cx| {
                                                if event.click_count() >= 2 {
                                                    this.checkout_ref(info, cx);
                                                } else {
                                                    this.select_id(&target, cx);
                                                }
                                            });
                                        }
                                    })
                                    .context_menu({
                                        let info = info.clone();
                                        move |menu, _, cx| {
                                            let current = view
                                                .upgrade()
                                                .and_then(|v| v.read(cx).current_branch(cx));
                                            RepoView::ref_menu(
                                                view.clone(),
                                                info.clone(),
                                                current,
                                                menu,
                                            )
                                        }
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
                                    .context_menu({
                                        let index = stash.index;
                                        move |menu, _, _| {
                                            RepoView::stash_menu(view.clone(), index, menu)
                                        }
                                    })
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
}
