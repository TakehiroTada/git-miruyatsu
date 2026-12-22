# Gitみるやつ (git-miruyatsu)

GPUI (Rust) で作る、Windows / macOS / Linux 対応の GitKraken ライクな Git クライアント。

- コマンド名: `gitmiru`
- 設計: [DESIGN.md](DESIGN.md)

## 必要なもの

- Rust (stable, edition 2024)
- Git 2.30 以降（`PATH` 上、または環境変数 `GITMIRU_GIT` で指定）
- Linux のみ: Vulkan 対応 GPU / ドライバと、ビルド用に以下のパッケージ

  ```sh
  sudo apt install -y gcc g++ clang libfontconfig-dev libwayland-dev \
    libxkbcommon-x11-dev libx11-xcb-dev libssl-dev libzstd-dev libasound2-dev libvulkan1
  ```

## ビルドと実行

```sh
cargo run --release -- /path/to/repo   # リポジトリを開いて起動
cargo install --path crates/app        # `gitmiru` コマンドとしてインストール
gitmiru .                              # カレントディレクトリのリポジトリを開く
```

引数なしで起動すると前回開いていたリポジトリを復元します。ウィンドウへのフォルダのドラッグ＆ドロップでも開けます。

## 主な機能とショートカット

macOS では `Cmd`、Windows / Linux では `Ctrl` です。

| 機能 | 操作 |
| --- | --- |
| リポジトリを開く / タブを閉じる | `Cmd+O` / `Cmd+W` |
| コミットの移動 | `↑` `↓`（`k` `j`）、`Home` `End`、HEAD へ `Cmd+Shift+H` |
| 変更ファイルの差分を開く | `Enter`、`]` `[`（差分表示中は `Cmd+]` `Cmd+[`） |
| Unified / Split の切り替え | `Cmd+D` |
| コミット検索 | `Cmd+F`、次 / 前 `Cmd+G` / `Cmd+Shift+G` |
| 作業中の変更（WIP）を表示 | `Cmd+Shift+W`、またはグラフ最上段の WIP 行 |
| すべてステージ / すべて解除 | `Cmd+Shift+S` / `Cmd+Shift+U` |
| 選択行をステージ / 解除 | 差分の行番号をクリック・ドラッグで選択して `s` / `u` |
| コミット | `Cmd+Enter` |
| フェッチ / プル / プッシュ | `Cmd+Shift+F` / `Cmd+Shift+L` / `Cmd+Shift+K`（ツールバーからプル方式や強制プッシュを選択） |
| 新しいブランチ | `Cmd+B`、コミット行・ブランチの右クリックメニュー |
| チェックアウト | サイドバーのブランチをダブルクリック、または右クリックメニュー |
| ブランチ名の変更・削除、タグの作成・削除・プッシュ | サイドバー / コミット行の右クリックメニュー |
| スタッシュ / 最新をポップ | `Cmd+Alt+S` / `Cmd+Alt+P`（個別の適用・削除はサイドバーの右クリック） |
| マージ / リベース | ブランチの右クリック、またはブランチのラベルを別の行へドラッグ＆ドロップ |
| cherry-pick / revert / reset | コミット行の右クリック |
| コンフリクトの解決 | 上部のバナー（続行 / スキップ / 中止）と、作業中の変更パネルの「解決」メニュー |
| 直前の操作を取り消す | ツールバーの「元に戻す」（reflog を使用） |
| 再読み込み | `Cmd+R` / `F5`（通常はファイル監視で自動更新） |

リモート操作は `git` コマンドをそのまま実行するため、認証には普段お使いの credential helper（macOS のキーチェーン、Git Credential Manager など）や ssh-agent が使われます。アプリからパスワードを入力するプロンプトはまだありません。

## 開発

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# UI をスクリプトで操作してスクリーンショットを撮る（デバッグビルドのみ）
printf 'wait 1500\nscreenshot /tmp/shot.png\nquit\n' \
  | GPUI_KIT_DRIVER=stdin cargo run --features driver -- .
```

## ライセンス

MIT OR Apache-2.0
