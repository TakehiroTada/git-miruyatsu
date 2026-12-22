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
        Refresh,
        SelectPrevious,
        SelectNext,
        SelectFirst,
        SelectLast,
        JumpToHead,
        CopySha,
        CloseDiff,
        NextFile,
        PreviousFile,
        ToggleDiffMode,
        FocusSearch,
        NextMatch,
        PreviousMatch,
        CommitChanges,
        StageAll,
        UnstageAll,
        ShowWip,
        StageSelection,
        UnstageSelection,
        Fetch,
        Pull,
        Push,
        NewBranch,
        StashChanges,
        PopStash,
        UndoLast,
        ContinueOperation,
        AbortOperation,
    ]
);

pub const WORKSPACE_CONTEXT: &str = "Workspace";
pub const REPO_CONTEXT: &str = "Repository";
pub const GRAPH_CONTEXT: &str = "Graph";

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
        KeyBinding::new(secondary!(mac, "r"), Refresh, Some(REPO_CONTEXT)),
        KeyBinding::new("f5", Refresh, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "shift-h"), JumpToHead, Some(REPO_CONTEXT)),
        KeyBinding::new("up", SelectPrevious, Some(GRAPH_CONTEXT)),
        KeyBinding::new("k", SelectPrevious, Some(GRAPH_CONTEXT)),
        KeyBinding::new("down", SelectNext, Some(GRAPH_CONTEXT)),
        KeyBinding::new("j", SelectNext, Some(GRAPH_CONTEXT)),
        KeyBinding::new("home", SelectFirst, Some(GRAPH_CONTEXT)),
        KeyBinding::new("end", SelectLast, Some(GRAPH_CONTEXT)),
        KeyBinding::new(secondary!(mac, "c"), CopySha, Some(GRAPH_CONTEXT)),
        KeyBinding::new("escape", CloseDiff, Some(REPO_CONTEXT)),
        KeyBinding::new("]", NextFile, Some(GRAPH_CONTEXT)),
        KeyBinding::new("[", PreviousFile, Some(GRAPH_CONTEXT)),
        KeyBinding::new("enter", NextFile, Some(GRAPH_CONTEXT)),
        KeyBinding::new(secondary!(mac, "]"), NextFile, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "["), PreviousFile, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "d"), ToggleDiffMode, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "f"), FocusSearch, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "g"), NextMatch, Some(REPO_CONTEXT)),
        KeyBinding::new(
            secondary!(mac, "shift-g"),
            PreviousMatch,
            Some(REPO_CONTEXT),
        ),
        KeyBinding::new(secondary!(mac, "enter"), CommitChanges, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "shift-s"), StageAll, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "shift-u"), UnstageAll, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "shift-w"), ShowWip, Some(REPO_CONTEXT)),
        KeyBinding::new("s", StageSelection, Some("DiffPane")),
        KeyBinding::new("u", UnstageSelection, Some("DiffPane")),
        KeyBinding::new(secondary!(mac, "shift-f"), Fetch, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "shift-l"), Pull, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "shift-k"), Push, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "b"), NewBranch, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "alt-s"), StashChanges, Some(REPO_CONTEXT)),
        KeyBinding::new(secondary!(mac, "alt-p"), PopStash, Some(REPO_CONTEXT)),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());

    cx.set_menus([
        Menu::new("Gitみるやつ").items([MenuItem::action("終了", Quit)]),
        Menu::new("ファイル").items([
            MenuItem::action("リポジトリを開く…", OpenRepository),
            MenuItem::separator(),
            MenuItem::action("タブを閉じる", CloseTab),
        ]),
        Menu::new("リポジトリ").items([
            MenuItem::action("再読み込み", Refresh),
            MenuItem::action("HEAD へ移動", JumpToHead),
            MenuItem::action("コミット SHA をコピー", CopySha),
            MenuItem::separator(),
            MenuItem::action("コミットを検索", FocusSearch),
            MenuItem::action("次の検索結果", NextMatch),
            MenuItem::action("前の検索結果", PreviousMatch),
        ]),
        Menu::new("変更").items([
            MenuItem::action("作業中の変更を表示", ShowWip),
            MenuItem::action("すべてステージ", StageAll),
            MenuItem::action("すべてステージ解除", UnstageAll),
            MenuItem::action("選択行をステージ", StageSelection),
            MenuItem::action("選択行をステージ解除", UnstageSelection),
            MenuItem::separator(),
            MenuItem::action("コミット", CommitChanges),
        ]),
        Menu::new("ブランチ").items([
            MenuItem::action("フェッチ", Fetch),
            MenuItem::action("プル", Pull),
            MenuItem::action("プッシュ", Push),
            MenuItem::separator(),
            MenuItem::action("新しいブランチ…", NewBranch),
            MenuItem::separator(),
            MenuItem::action("変更をスタッシュ…", StashChanges),
            MenuItem::action("最新のスタッシュをポップ", PopStash),
            MenuItem::separator(),
            MenuItem::action("直前の操作を取り消す…", UndoLast),
            MenuItem::action("マージ / リベースを続行", ContinueOperation),
            MenuItem::action("マージ / リベースを中止…", AbortOperation),
        ]),
        Menu::new("差分").items([
            MenuItem::action("次のファイル", NextFile),
            MenuItem::action("前のファイル", PreviousFile),
            MenuItem::action("Unified / Split 切替", ToggleDiffMode),
            MenuItem::action("グラフに戻る", CloseDiff),
        ]),
        Menu::new("表示").items([
            MenuItem::action("ライト / ダーク切替", ToggleAppearance),
            MenuItem::separator(),
            MenuItem::action("次のタブ", NextTab),
            MenuItem::action("前のタブ", PreviousTab),
        ]),
    ]);
}
