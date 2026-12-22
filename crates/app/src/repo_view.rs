//! One open repository: the content of a tab.

use gpui_kit::{
    Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window,
    component::{ActiveTheme as _, StyledExt as _, v_flex},
    div,
};
use miru_git::Repository;

pub struct RepoView {
    repository: Repository,
}

impl RepoView {
    pub fn new(repository: Repository, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { repository }
    }

    pub fn repository(&self) -> &Repository {
        &self.repository
    }

    pub fn title(&self) -> SharedString {
        self.repository.name().into()
    }
}

impl Render for RepoView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .child(div().text_xl().font_semibold().child(self.title()))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.repository.workdir().display().to_string()),
            )
    }
}
