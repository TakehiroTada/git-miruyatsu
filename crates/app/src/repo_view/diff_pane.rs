#![allow(unused_imports)]
use super::*;

impl RepoView {
    /// The centre pane while a file is open: a header and the diff.
    pub(super) fn render_diff_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(path) = self.diff_path.clone() else {
            return div().into_any_element();
        };
        let state = self.diff.read(cx);
        let mode = state.mode();
        let file = state.files().first().cloned();
        let files = self.detail_files().unwrap_or_default();
        let position = files.iter().position(|f| *f.path() == path);
        let (directory, filename) = path.rsplit_once('/').unwrap_or(("", path.as_str()));

        let header = h_flex()
            .h(px(40.))
            .flex_none()
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.table_head)
            .child(
                Button::new("close-diff")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .label("グラフ")
                    .tooltip_with_action("グラフに戻る", &CloseDiff, Some(REPO_CONTEXT))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_diff(cx);
                        this.graph_focus.focus(window, cx);
                    })),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .text_sm()
                    .child(div().font_semibold().child(filename.to_owned()))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(directory.to_owned()),
                    ),
            )
            .when_some(file.as_ref(), |this, file| {
                this.child(
                    h_flex()
                        .gap_2()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .child(
                            div()
                                .text_color(theme.green)
                                .child(format!("+{}", file.additions())),
                        )
                        .child(
                            div()
                                .text_color(theme.red)
                                .child(format!("−{}", file.deletions())),
                        ),
                )
            })
            .when_some(position, |this, ix| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("{} / {}", ix + 1, files.len())),
                )
            })
            .child(
                Button::new("previous-file")
                    .ghost()
                    .small()
                    .icon(IconName::ChevronUp)
                    .tooltip_with_action("前のファイル", &PreviousFile, Some(REPO_CONTEXT))
                    .disabled(position.is_none_or(|ix| ix == 0))
                    .on_click(cx.listener(|this, _, _, cx| this.move_file(-1, cx))),
            )
            .child(
                Button::new("next-file")
                    .ghost()
                    .small()
                    .icon(IconName::ChevronDown)
                    .tooltip_with_action("次のファイル", &NextFile, Some(REPO_CONTEXT))
                    .disabled(position.is_none_or(|ix| ix + 1 >= files.len()))
                    .on_click(cx.listener(|this, _, _, cx| this.move_file(1, cx))),
            )
            .child(
                Button::new("diff-mode")
                    .outline()
                    .small()
                    .label(if mode == DiffMode::Split {
                        "Split"
                    } else {
                        "Unified"
                    })
                    .tooltip_with_action(
                        "Unified / Split 切替",
                        &ToggleDiffMode,
                        Some(REPO_CONTEXT),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_diff_mode(cx))),
            );

        let body = match &file {
            Some(file) if file.is_binary() => {
                centered_note("バイナリファイルのため差分を表示できません", &theme)
            }
            Some(file) if !file.has_changes() => {
                centered_note("内容の変更はありません（モード変更・リネームのみ）", &theme)
            }
            Some(_) => Diff::new(&self.diff)
                .line_number(true)
                .soft_wrap(false)
                .into_any_element(),
            None => centered_note("差分を読み込み中…", &theme),
        };

        // The diff pane borrows the graph's focus handle so repository
        // shortcuts keep working while it replaces the graph.
        v_flex()
            .id("diff-pane")
            .size_full()
            .track_focus(&self.graph_focus)
            .key_context("DiffPane")
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

pub(super) fn centered_note(text: &'static str, theme: &gpui_kit::component::Theme) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .text_sm()
        .text_color(theme.muted_foreground)
        .child(text)
        .into_any_element()
}
