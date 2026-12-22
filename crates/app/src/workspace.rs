//! The window's root view: repository tabs, or the welcome screen.

use std::path::PathBuf;

use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, ExternalPaths, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, Styled as _, Window,
    component::{
        ActiveTheme as _, IconName, Sizable as _, StyledExt as _, Theme, ThemeMode, TitleBar,
        WindowExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        list::ListItem,
        notification::Notification,
        tab::{Tab, TabBar},
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
};
use miru_git::Repository;

use crate::{actions::*, repo_view::RepoView, settings::Settings};

pub struct Workspace {
    tabs: Vec<Entity<RepoView>>,
    active: usize,
    settings: Settings,
    focus: FocusHandle,
}

impl Workspace {
    pub fn new(paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = Settings::load();
        let mode = match settings.dark_mode {
            Some(false) => ThemeMode::Light,
            _ => ThemeMode::Dark,
        };
        Theme::change(mode, Some(window), cx);
        window.set_window_title("Gitみるやつ");

        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut this = Self {
            tabs: Vec::new(),
            active: 0,
            settings,
            focus,
        };

        let initial = if paths.is_empty() {
            this.settings.open_repositories.clone()
        } else {
            paths
        };
        for path in initial {
            this.open_path(path, window, cx);
        }
        this
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Resolve on a background thread: `git rev-parse` can be slow on
        // network drives, and the window must stay responsive.
        let task =
            cx.background_spawn(async move { Repository::open(&path).map_err(|e| (path, e)) });
        cx.spawn_in(window, async move |this, window| {
            let result = task.await;
            let _ = this.update_in(window, |this, window, cx| match result {
                Ok(repository) => this.add_repository(repository, window, cx),
                Err((path, error)) => {
                    if this.settings.recent_repositories.contains(&path) {
                        this.settings.remove_recent(&path);
                        this.settings.open_repositories.retain(|open| open != &path);
                        this.settings.save();
                    }
                    window.push_notification(
                        Notification::error(error.to_string()).title("リポジトリを開けません"),
                        cx,
                    );
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn add_repository(
        &mut self,
        repository: Repository,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workdir = repository.workdir().to_path_buf();
        if let Some(ix) = self
            .tabs
            .iter()
            .position(|tab| tab.read(cx).repository(cx).workdir() == workdir)
        {
            self.active = ix;
            cx.notify();
            return;
        }
        let view = cx.new(|cx| RepoView::new(repository, window, cx));
        self.tabs.push(view);
        self.active = self.tabs.len() - 1;
        self.settings.push_recent(&workdir);
        cx.add_recent_document(&workdir);
        self.persist_open_tabs(cx);
        cx.notify();
    }

    fn persist_open_tabs(&mut self, cx: &mut Context<Self>) {
        self.settings.open_repositories = self
            .tabs
            .iter()
            .map(|tab| tab.read(cx).repository(cx).workdir().to_path_buf())
            .collect();
        self.settings.save();
    }

    fn prompt_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("開く".into()),
        });
        cx.spawn_in(window, async move |this, window| {
            let Some(path) = paths
                .await
                .ok()
                .and_then(|result| result.ok())
                .flatten()
                .and_then(|paths| paths.into_iter().next())
            else {
                return;
            };
            let _ = this.update_in(window, |this, window, cx| this.open_path(path, window, cx));
        })
        .detach();
    }

    fn close_tab(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        self.tabs.remove(ix);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        }
        self.persist_open_tabs(cx);
        cx.notify();
    }

    fn cycle_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let len = self.tabs.len() as isize;
        self.active = ((self.active as isize + delta).rem_euclid(len)) as usize;
        cx.notify();
    }

    fn toggle_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = !cx.theme().is_dark();
        Theme::change(
            if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            Some(window),
            cx,
        );
        self.settings.dark_mode = Some(dark);
        self.settings.save();
        cx.notify();
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let tabs = self.tabs.iter().enumerate().map(|(ix, tab)| {
            let title = tab.read(cx).title(cx);
            Tab::new().label(title).suffix(
                Button::new(SharedString::from(format!("close-tab-{ix}")))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Close)
                    .tooltip("タブを閉じる")
                    .on_click(cx.listener(move |this, _, _, cx| this.close_tab(ix, cx))),
            )
        });
        TitleBar::new()
            .child(
                h_flex()
                    .size_full()
                    .gap_2()
                    .pr_2()
                    .child(div().text_sm().font_semibold().child("Gitみるやつ"))
                    .when(!self.tabs.is_empty(), |this| {
                        this.child(
                            TabBar::new("repo-tabs")
                                .small()
                                .children(tabs)
                                .selected_index(self.active)
                                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                    this.active = *ix;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("open-repo")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Plus)
                            .tooltip_with_action(
                                "リポジトリを開く",
                                &OpenRepository,
                                Some(WORKSPACE_CONTEXT),
                            )
                            .on_click(
                                cx.listener(|this, _, window, cx| this.prompt_open(window, cx)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("appearance")
                            .ghost()
                            .xsmall()
                            .icon(if cx.theme().is_dark() {
                                IconName::Sun
                            } else {
                                IconName::Moon
                            })
                            .tooltip("ライト / ダーク切替")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_appearance(window, cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let recent = self.settings.recent_repositories.clone();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_6()
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(div().text_3xl().font_bold().child("Gitみるやつ"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("リポジトリをドロップするか、開いてください"),
                    ),
            )
            .child(
                Button::new("welcome-open")
                    .primary()
                    .icon(IconName::FolderOpen)
                    .label("リポジトリを開く…")
                    .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
            )
            .when(!recent.is_empty(), |this| {
                this.child(
                    v_flex()
                        .w(gpui_kit::px(520.))
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("最近使ったリポジトリ"),
                        )
                        .children(recent.into_iter().enumerate().map(|(ix, path)| {
                            let name = path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            let display = path.display().to_string();
                            ListItem::new(("recent", ix))
                                .rounded(cx.theme().radius)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .gap_3()
                                        .child(div().font_medium().child(name))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(display),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_path(path.clone(), window, cx)
                                }))
                        })),
                )
            })
            .into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        let content = match self.tabs.get(self.active) {
            Some(tab) => tab.clone().into_any_element(),
            None => self.render_welcome(cx),
        };
        v_flex()
            .id("workspace")
            .key_context(WORKSPACE_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(
                cx.listener(|this, _: &OpenRepository, window, cx| this.prompt_open(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CloseTab, _, cx| this.close_tab(this.active, cx)))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| this.cycle_tab(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, _, cx| this.cycle_tab(-1, cx)))
            .on_action(cx.listener(|this, _: &ToggleAppearance, window, cx| {
                this.toggle_appearance(window, cx)
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                for path in paths.paths() {
                    this.open_path(path.clone(), window, cx);
                }
            }))
            .child(self.render_title_bar(cx))
            .child(div().flex_1().min_h_0().child(content))
    }
}

impl gpui_kit::Focusable for Workspace {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}
