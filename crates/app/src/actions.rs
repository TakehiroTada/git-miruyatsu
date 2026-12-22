//! Application-wide actions and their key bindings.

use gpui_kit::{App, KeyBinding, Menu, MenuItem};

gpui_kit::actions!(
    gitmiru,
    [
        OpenRepository,
        CloseTab,
        NextTab,
        PreviousTab,
        ToggleAppearance,
        Quit,
    ]
);

pub const WORKSPACE_CONTEXT: &str = "Workspace";

/// A key binding using the platform's primary modifier: `cmd` on macOS,
/// `ctrl` elsewhere. Key strings must be `'static`, hence a macro.
#[macro_export]
macro_rules! secondary {
    ($mac:expr, $keys:literal) => {
        if $mac {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

pub fn init(cx: &mut App) {
    let mac = cx.platform_info().is_mac();
    let context = Some(WORKSPACE_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(secondary!(mac, "o"), OpenRepository, context),
        KeyBinding::new(secondary!(mac, "w"), CloseTab, context),
        KeyBinding::new("ctrl-tab", NextTab, context),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, context),
        KeyBinding::new(secondary!(mac, "q"), Quit, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());

    cx.set_menus([
        Menu::new("Gitみるやつ").items([MenuItem::action("終了", Quit)]),
        Menu::new("ファイル").items([
            MenuItem::action("リポジトリを開く…", OpenRepository),
            MenuItem::separator(),
            MenuItem::action("タブを閉じる", CloseTab),
        ]),
        Menu::new("表示").items([
            MenuItem::action("ライト / ダーク切替", ToggleAppearance),
            MenuItem::separator(),
            MenuItem::action("次のタブ", NextTab),
            MenuItem::action("前のタブ", PreviousTab),
        ]),
    ]);
}
