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
