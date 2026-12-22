# git-miruyatsu 設計書

GPUI (Rust) で作る、Windows / macOS / Linux 対応の GitKraken ライクな Git クライアント。

- ステータス: v0.2（2026-12-22, 実装開始に合わせて技術選定を更新。差分は §12 参照）
- 方針: **まず高速で見やすい「ビューワー」を完成させ、その上に操作系（stage / commit / branch / merge …）を段階的に積む**

---

## 1. ゴールと非ゴール

### ゴール
1. **大規模リポジトリでも滑らかに動くコミットグラフ**（Linux カーネル級 100 万コミットでもスクロールが 60fps）
2. GitKraken 風の 3 ペイン UI（左: ref 一覧 / 中央: グラフ / 右: 詳細）
3. コミット・作業ツリーの差分表示（シンタックスハイライト、unified / split）
4. 3 OS で同一バイナリ構成・同一操作感（ショートカットは Cmd/Ctrl を自動切替）
5. 日本語環境で問題なく使える（CJK フォントフォールバック、IME でのコミットメッセージ入力）

### 非ゴール（少なくとも v1 では）
- Git の独自実装による書き込み系（push/pull/merge/rebase は `git` CLI に委譲）
- GitHub/GitLab の PR・Issue 連携、アカウント管理
- 組み込みエディタ／マージツール（コンフリクト解消は外部ツール起動まで）

---

## 2. 技術スタック

| 用途 | 採用 | 理由 |
|---|---|---|
| UI | **gpui 0.3**（Zed 製）を **gpui-kit 1.1** 経由で利用 | GPU 描画・高速。Metal / Direct3D 11 / WGPU(Vulkan) で 3 OS 対応 |
| UI 部品 | **gpui-component 1.1**（gpui-kit に同梱） | 仮想リスト、Resizable パネル、Tab、Input(IME 対応)、**Diff ビュー（unified/split・行選択・syntect ハイライト内蔵）**、通知、メニュー |
| Git（読み書きとも） | **`git` CLI** をサブプロセス実行 | ユーザーの認証ヘルパー / SSH / hooks / config をそのまま尊重できる。挙動が公式と一致。出力は `-z` / porcelain 形式で受けて `miru-git` でパース |
| Git 高速読み取り（将来） | gix（gitoxide） | 超大規模リポジトリで CLI がボトルネックになったら `miru-git` 内部で差し替え |
| 差分表示・ハイライト | gpui-component の `Diff` + `syntect` feature | `git diff` の unified patch をそのまま `DiffFile::parse` に渡せる |
| ファイル監視 | **notify**（+ debouncer） | `.git/` と作業ツリーの変更検知 |
| 設定 | serde + toml, `dirs` | `~/.config/git-miruyatsu/settings.toml` 等 OS 標準パス |
| ログ | tracing / tracing-subscriber | |
| テスト | insta（スナップショット）, tempfile, gpui の `TestAppContext` | |
| 配布 | cargo-packager（.app/.dmg, .msi, AppImage/.deb） | |

> **非同期ランタイム**: tokio は使わず、GPUI の executor（`cx.spawn` / `cx.background_spawn`）に統一する。
> **バージョン固定**: GPUI は 1.0 前で API が動くため、`gpui` と `gpui-component` は互換の取れた組み合わせを `Cargo.lock` + 明示バージョン（または git rev）で固定する。

---

## 3. 全体アーキテクチャ

```
┌──────────────────────────── miru-app (bin, GPUI) ────────────────────────────┐
│  Workspace ─┬─ Toolbar / RepoTabs                                            │
│             ├─ Sidebar (refs tree)                                           │
│             ├─ GraphView (virtual table + graph canvas)                      │
│             ├─ DetailPanel (commit detail / WIP staging)                     │
│             └─ DiffView                                                      │
│                    ▲  observe / subscribe                                    │
│             RepoState (Entity) ── Jobs(Task) ── FsWatcher                    │
└───────────────┬──────────────────────────────┬────────────────────────────────┘
                │ (GPUI非依存・同期API)          │
        ┌───────▼────────┐             ┌───────▼────────┐
        │   miru-git     │             │   miru-graph   │
        │ GitBackend     │──commits──▶ │ lane layout    │
        │ (gix + git CLI)│             │ (pure, testable)│
        └────────────────┘             └────────────────┘
```

### Cargo workspace

```
git-miruyatsu/
├─ Cargo.toml                 # [workspace]
├─ crates/
│  ├─ miru-git/               # Git 抽象・ドメインモデル（GPUI 非依存）
│  │   ├─ model.rs            # CommitId, CommitMeta, Ref, FileChange, Diff, Status...
│  │   ├─ backend.rs          # trait GitBackend
│  │   ├─ gix_backend.rs      # 読み取り実装
│  │   └─ cli.rs              # git CLI 実行（書き込み・fetch/push）
│  ├─ miru-graph/             # コミットグラフのレーン割当（純粋ロジック）
│  └─ app/                    # GPUI アプリ本体（パッケージ git-miruyatsu, バイナリ gitmiru）
└─ assets/                    # アイコン, フォント, テーマ, syntect dump
```

**原則**: Git とグラフのロジックは GPUI に一切依存させない。UI を差し替えても／ヘッドレスでもテストできるようにする。

---

## 4. Git 層（miru-git）

### 4.1 ドメインモデル（抜粋）

```rust
/// 読み込んだコミットに振る連番。Oid(20/32byte) の代わりに内部で使う
pub struct CommitIdx(u32);

pub struct CommitNode {            // グラフ計算に必要な最小情報（全件メモリ保持）
    pub oid: gix::ObjectId,
    pub parents: SmallVec<[CommitIdx; 2]>,
    pub commit_time: i64,
}

pub struct CommitMeta {            // 表示用（可視範囲だけ遅延ロード + LRU）
    pub summary: SharedString,
    pub author_name: SharedString,
    pub author_email: SharedString,
    pub author_time: i64,
}

pub enum RefKind { LocalBranch, RemoteBranch { remote: String }, Tag, Stash, Head }
pub struct RefInfo { pub name: String, pub kind: RefKind, pub target: CommitIdx, pub upstream: Option<UpstreamInfo> }

pub struct FileChange { pub path: RepoPath, pub old_path: Option<RepoPath>, pub status: ChangeKind, pub additions: u32, pub deletions: u32 }
pub struct WorkingTreeStatus { pub staged: Vec<FileChange>, pub unstaged: Vec<FileChange>, pub conflicted: Vec<RepoPath>, pub head: HeadState }
pub struct FileDiff { pub hunks: Vec<Hunk>, pub binary: bool, ... }
```

### 4.2 Backend トレイト

```rust
pub trait GitBackend: Send + Sync {
    // ---- 読み取り（gix）----
    fn walk_commits(&self, opts: WalkOptions, sink: &mut dyn FnMut(CommitBatch) -> ControlFlow<()>) -> Result<()>;
    fn commit_meta(&self, oids: &[ObjectId]) -> Result<Vec<CommitMeta>>;
    fn commit_detail(&self, oid: ObjectId) -> Result<CommitDetail>;      // 全文メッセージ, committer, 変更ファイル
    fn refs(&self) -> Result<Vec<RefInfo>>;
    fn status(&self) -> Result<WorkingTreeStatus>;
    fn diff_commit_file(&self, oid: ObjectId, path: &RepoPath) -> Result<FileDiff>;
    fn diff_worktree_file(&self, path: &RepoPath, staged: bool) -> Result<FileDiff>;

    // ---- 書き込み（git CLI）: Phase 3 以降 ----
    fn stage(&self, paths: &[RepoPath]) -> Result<()>;
    fn stage_patch(&self, patch: &str) -> Result<()>;   // hunk/行単位: `git apply --cached`
    fn commit(&self, msg: &str, amend: bool) -> Result<()>;
    fn checkout(&self, target: &str) -> Result<()>;
    fn fetch / pull / push(...) -> Result<()>;          // 進捗は stderr をパースしてストリーム
    ...
}
```

- **コミット走査**: `--topo-order` 相当で全ブランチ・タグ・HEAD・stash から走査。`.git/objects/info/commit-graph` があれば gix が利用し高速化。数千件ずつ `CommitBatch` でストリームし、UI は届いた分から描画（最初の画面は 100ms 以内を目標）。
- **CLI 実行**: `git` の場所は PATH 探索 + 設定で上書き可。Windows では `CREATE_NO_WINDOW` でコンソールを出さない。`LANG=C`/`GIT_TERMINAL_PROMPT=0` 等を設定し、出力は porcelain / `-z` 形式で受ける。
- **エラー**: `thiserror` で `GitError` を定義し、UI ではトースト／ダイアログに変換。

---

## 5. コミットグラフ（miru-graph）

### 5.1 レーン割当アルゴリズム

入力はトポロジカル順（子→親）の `CommitNode` 列。出力は行ごとの描画情報。

```rust
pub struct GraphRow {
    pub node_lane: u16,
    pub node_color: u8,
    pub kind: NodeKind,                       // Normal / Merge / Stash / WorkingTree
    pub edges: SmallVec<[Edge; 4]>,           // この行を通過・合流・分岐する線
}
pub struct Edge { pub from_lane: u16, pub to_lane: u16, pub color: u8, pub part: EdgePart } // Top半分 / Bottom半分 / 通過
```

処理（1 コミットあたり O(レーン数)）:

```
active: Vec<Option<(expected_parent: CommitIdx, color)>>   // 各レーンが次に待っているコミット

for commit in topo_order:
    lanes_waiting = active で commit を待っているレーン群
    my_lane = lanes_waiting の最左（無ければ空きレーン or 右端に新設 = ブランチの先端）
    lanes_waiting の他レーン → my_lane へ合流する線を出し、そのレーンを解放
    通過中の他レーンには縦線を出す

    parents[0] → my_lane を引き継ぐ（同じ色＝同じ枝）
    parents[1..] → 既にどこかのレーンが待っていればそこへ斜め線
                   なければ空きレーンを確保して新しい色で分岐線
    parents が空 → my_lane を解放（root commit）
```

- **色**: レーン新設時にパレットから順番に割当（GitKraken 同様、ブランチごとに色が保たれる）。
- **レーン詰め**: 解放されたレーンは再利用して横幅の肥大化を防ぐ。上限（例: 表示 30 レーン）を超えた分は省略表示。
- **インクリメンタル**: `active` 状態を保持したままバッチ単位で計算を継続できる設計にする。リフレッシュ時は「変更のあった先頭部分だけ再計算」も将来検討（初期は全再計算 + バックグラウンド）。
- **WIP 行**: 作業ツリーに変更があれば先頭に仮想ノード（点線の丸）を HEAD のレーンに置く。
- **テスト**: 小さな DAG（直線 / 分岐 / マージ / octopus / 複数 root）をテキスト形式で書き、出力を ASCII 描画して insta でスナップショット比較。

### 5.2 メモリ見積もり
100 万コミット × `CommitNode`(≒48B) + `GraphRow`(≒40B) ≒ 90MB。表示用 `CommitMeta` は可視範囲 ± 数百行のみ LRU でロードするので一定。

---

## 6. UI 設計（miru-app）

### 6.1 画面レイアウト

```
┌───────────────────────────────────────────────────────────────────────────────┐
│ [repo-a ×] [repo-b ×] [+]                                                     │ RepoTabs
│ ⟲ Fetch  ↓ Pull  ↑ Push  ⑂ Branch  ⧉ Stash  ⧉ Pop      🔍 Search  ⌘K          │ Toolbar
├──────────────┬────────────────────────────────────────────────┬───────────────┤
│ ▾ LOCAL   3  │ BRANCH/TAG     GRAPH    MESSAGE        AUTHOR DATE│ commit a1b2c3 │
│   ● main     │                ◌        // WIP (3 files)          │ Fix crash ... │
│     feat/x   │ [main][origin] ●        Fix crash on ...  take 2h │ ─────────────│
│ ▾ REMOTE     │                │ ●      Add graph view    take 5h │ author / date │
│   ▸ origin   │ [feat/x]       │ ●      WIP layout        take 1d │ parents: 9f.. │
│ ▾ TAGS       │                ●─┘      Merge branch ...  bob  2d │ ─────────────│
│   v0.1.0     │ [v0.1.0]       ●        Initial commit    bob  3d │ M src/main.rs│
│ ▸ STASHES    │                                                    │ A src/graph..│
│ ▸ WORKTREES  │                                                    │ [Tree|List]  │
├──────────────┴────────────────────────────────────────────────┴───────────────┤
│ main ↑1 ↓0  ·  1,234 commits  ·  watching                                      │ StatusBar
└───────────────────────────────────────────────────────────────────────────────┘
```

- 中央でファイルをクリックすると **DiffView が中央ペインを置き換え**（GitKraken 同様、Esc / ×でグラフに戻る）。
- 各ペイン幅はドラッグで変更可能・設定に保存。
- WIP 行選択時、右ペインは **Unstaged / Staged 一覧 + コミットメッセージ入力（Summary / Description）** に切り替わる。

### 6.2 View / Entity 構成

```
App
└─ Workspace (Window root view)
   ├─ RepoTabs
   └─ RepoView × N（タブごと。非アクティブは描画しないが状態は保持）
       ├─ model: Entity<RepoState>
       ├─ Sidebar        … refs をツリー表示（`feature/foo` を / で階層化）、フィルタ入力
       ├─ GraphView      … uniform_list による仮想スクロール表
       ├─ DetailPanel    … CommitDetail or WipPanel
       └─ DiffView       … 仮想スクロール、unified/split 切替
```

**RepoState（Entity）** がリポジトリ単位の唯一の真実:

```rust
pub struct RepoState {
    backend: Arc<dyn GitBackend>,
    commits: Arc<CommitStore>,          // CommitNode 列 + Oid→Idx マップ
    graph: Arc<Vec<GraphRow>>,
    meta_cache: LruCache<CommitIdx, CommitMeta>,
    refs: Vec<RefInfo>, refs_by_commit: HashMap<CommitIdx, SmallVec<[RefId; 2]>>,
    status: Option<WorkingTreeStatus>,
    selection: Selection,               // 選択コミット/WIP, 選択ファイル
    load: LoadState,                    // Loading{progress} / Ready / Error
    jobs: JobQueue,                     // 実行中の Task を保持（drop でキャンセル）
}
pub enum RepoEvent { CommitsLoaded, RefsChanged, StatusChanged, SelectionChanged, JobFinished(JobId, Result<..>) }
```

- View は `cx.observe(&repo_state)` / `cx.subscribe` で再描画。
- 重い処理は `cx.spawn(async move |this, cx| { let r = cx.background_spawn(...).await; this.update(cx, ...) })` パターン。
- 書き込み系は `JobQueue` で **直列実行**（同一リポジトリへの並行書き込みで index.lock 競合を避ける）。

### 6.3 グラフ描画

- `uniform_list` で行高固定（例: 28px）の仮想リスト。1 行 = `[refラベル | graph cell | message | author | date | sha]`。
- graph cell は `canvas()` + `PathBuilder` で描画:
  - 縦線: 行の上端→下端の直線
  - 合流 / 分岐: 半行分のベジェ曲線（GitKraken 風の丸いカーブ）
  - ノード: 円（通常）/ 二重円（merge）/ 点線円（WIP）。将来はアバター画像（Gravatar 等、オプトイン）
- 列の幅はテーブルヘッダのドラッグで変更。graph 列幅は「表示レーン数 × レーン幅」から自動 + 手動上限。
- 選択行・HEAD・ホバーのハイライト。ref ラベルはブランチ色と同色のピル表示、HEAD は強調、ローカルとリモートが同じコミットならまとめて表示。

### 6.4 アクションとキーバインド

GPUI の `actions!` で定義し、OS 別にキーマップを読み込む（`secondary` = mac は Cmd、他は Ctrl）。

| Action | mac | win/linux |
|---|---|---|
| OpenRepository | ⌘O | Ctrl+O |
| CommandPalette | ⌘⇧P / ⌘K | Ctrl+Shift+P |
| SearchCommits | ⌘F | Ctrl+F |
| Fetch / Pull / Push | ⌘⇧F / ⌘⇧L / ⌘⇧K… | Ctrl+… |
| SelectPrev/Next commit | ↑ / ↓ (j / k) | 同 |
| JumpToHead | ⌘H | Ctrl+H |
| ToggleDiffMode | ⌘D | Ctrl+D |
| StageFile / UnstageFile | S / U（WIPパネル） | 同 |
| CloseTab | ⌘W | Ctrl+W |

右クリックのコンテキストメニュー（コミット: checkout / branch 作成 / cherry-pick / revert / reset / SHA コピー、ブランチ: checkout / merge / rebase / delete / rename）。

### 6.5 リフレッシュ戦略

- `notify` で `.git/HEAD`, `.git/refs/**`, `.git/packed-refs`, `.git/index` と作業ツリーを監視し 200–300ms デバウンス。
  - refs/HEAD 変化 → refs 再読込 + コミット再走査（バックグラウンド）
  - index / 作業ツリー変化 → status のみ再計算
- `.gitignore` 対象の大量変更（`target/` など）は無視。
- ウィンドウがフォーカスを得た時にも軽量リフレッシュ。

### 6.6 テーマ・フォント

- ダーク / ライト。gpui-component の Theme をベースにグラフ用パレット（8–12 色）を追加。
- UI フォントとモノスペースフォントを設定可能。**日本語フォールバック**（例: mac: Hiragino Sans, win: Yu Gothic UI / Meiryo, linux: Noto Sans CJK JP）を既定で指定。

---

## 7. 機能ロードマップ

| Phase | 内容 | 完了条件 |
|---|---|---|
| **0. 土台** | workspace 構成、GPUI ウィンドウ、リポジトリを開く（ダイアログ / D&D / CLI 引数 `miru <path>`）、最近使ったリポジトリ、3 OS の CI ビルド | 3 OS で空ウィンドウ + リポジトリ名表示 |
| **1. グラフビュー** | コミット走査（ストリーム）、レーン割当、仮想スクロール描画、ref ラベル、サイドバー | linux.git を開いてスクロールが滑らか |
| **2. 詳細・差分** | コミット詳細パネル、変更ファイル一覧（tree/list）、DiffView（unified/split、ハイライト、単語差分）、コミット検索（メッセージ / 作者 / SHA） | 任意コミットの任意ファイルの diff が見られる |
| **3. 作業ツリー** | WIP 行、status、ファイル/hunk/行単位の stage・unstage・discard、コミット（amend 含む）、fs 監視 | GitKraken 同等の staging 体験 |
| **4. ブランチ・リモート** | checkout、branch 作成/削除/rename、tag、stash（save/apply/pop/drop）、fetch/pull/push（進捗表示）、upstream ahead/behind | 日常操作がアプリ内で完結 |
| **5. 高度な操作** | merge / rebase / cherry-pick / revert / reset、コンフリクト一覧と外部マージツール起動、グラフ上の D&D でマージ/リベース、undo（reflog ベース） | |
| **6. その他** | blame、ファイル履歴、interactive rebase、submodule/worktree、複数ウィンドウ、設定 UI、自動アップデート | |

---

## 8. クロスプラットフォーム上の注意

| OS | 注意点 |
|---|---|
| macOS | Metal。`.app` バンドル化、コード署名・notarization。メニューバー（App / File / Edit / View / Repository / Window）を `cx.set_menus` で定義 |
| Windows | DirectX 11。パスの `\` と `/`、長いパス、CRLF 表示、`git.exe` 探索（Git for Windows）、子プロセスのコンソール非表示、MSI/署名 |
| Linux | Vulkan 必須（古い GPU / VM ではソフトウェアレンダラ案内）。Wayland / X11 両対応、ビルド依存（libxkbcommon, libwayland, libvulkan, fontconfig 等）を README に明記。AppImage / .deb |
| 共通 | `RepoPath` 型でリポジトリ相対パスを `/` 区切りに正規化して扱い、OS パスへの変換は境界でのみ行う |

---

## 9. テスト・品質

- **miru-graph**: DAG → ASCII スナップショット（insta）。プロパティテスト（proptest）で「全エッジが親に到達する」「レーン衝突しない」を検証。
- **miru-git**: `tempfile` 上で `git` CLI を使ってフィクスチャリポジトリを生成し、backend の出力を検証。
- **miru-app**: `gpui::TestAppContext` で RepoState の状態遷移とアクション処理をテスト。
- **ベンチ**: criterion で「100 万コミットの走査 + レイアウト」時間を計測し回帰を監視。
- **CI**: GitHub Actions で macOS / Windows / Ubuntu の build + test + clippy + fmt。

---

## 10. リスクと対策

| リスク | 対策 |
|---|---|
| GPUI の API 破壊的変更・ドキュメント不足 | バージョン固定。Zed 本体のコード（`git_ui`, `editor` の uniform_list 等）を参照実装として読む。UI 層を薄く保つ |
| gpui-component と gpui のバージョン追従ずれ | gpui-component が要求する gpui に合わせる。必要なら fork |
| gix の未成熟な機能（status/diff の一部） | `GitBackend` 実装内で機能ごとに git CLI へフォールバックできる構造にしておく |
| 超大規模リポジトリでの初期ロード | ストリーム描画 + commit-graph 利用、表示用メタデータは遅延ロード |
| Linux の GPU 環境差 | 起動時のレンダラ初期化失敗を検出してエラーメッセージ表示 |

---

## 11. 未決事項（要確認）

1. **スコープ**: v1 は「閲覧専用ビューワー（Phase 0–2）」で一区切りにするか、staging / commit（Phase 3）まで含めるか
2. **gpui-component の採用可否**: 依存を増やしたくなければ必要部品（仮想テーブル・Resizable・Input）を自作（工数増）
3. **アプリ名・バイナリ名**: 仮に `git-miruyatsu` / コマンド `miru`
4. **ライセンス**: GPUI は Apache-2.0。本プロジェクトのライセンス
5. **アバター表示**: Gravatar 等の外部通信を行うか（既定オフ推奨）

---

## 12. 実装メモ（v0.1 → v0.2 の変更点）

- **Git アクセスは当面すべて `git` CLI**。設計当初は読み取りを gix にする案だったが、(1) ユーザー設定・hooks との完全一致、(2) gix の API 追従コスト、(3) ビルド時間を考慮し、`miru-git` の内部実装として CLI に一本化した。公開 API は `Repository` のメソッドに閉じているので、性能が必要になった箇所だけ後から gix に差し替えられる。
- **コミット読み込み**は `git log --topo-order -z` を 1 回実行して全件パースする（既定上限 50,000 件、設定可能）。表示用メタデータの遅延ロードは上限を超える規模が必要になった時点で導入する。
- **差分表示**は gpui-component の `Diff` を採用し、独自の `miru-highlight` クレートは作らない。行単位ステージングは `Diff` の行選択（`DiffLineRange`）を `miru-git` の patch ビルダーで部分パッチに変換し、`git apply --cached` で適用する。
- **UI 検証**には gpui-kit の `driver` feature（`cargo run --features driver` + `GPUI_KIT_DRIVER=stdin`）でスクリーンショットを撮る。
- **作業ツリーの監視**は notify でワークツリーと `.git` を再帰監視し、400 ms ごとにイベントをまとめて処理する。`.git/refs`・`HEAD`・`packed-refs` の変化は履歴の再読み込み、`index` やワークツリーの変化は `git status` の再取得のみ行う。自分自身の git 操作中（`busy`）は監視結果を無視し、操作の完了時に明示的に再取得する。
- **書き込み操作**（stage / unstage / discard / 部分適用 / commit）は `RepoState::run_operation` でリポジトリごとに直列化し、失敗時は通知を表示する。部分パッチは `git apply --recount --cached [-R]` で適用するため、hunk ヘッダの行数ずれは git 側で補正される。
- **WIP 行**: 作業ツリーに変更があるとき、グラフ最上段に HEAD のレーンから伸びる破線ノードとして表示する。選択すると右ペインがステージング／コミットパネルに切り替わる。
- **リモート操作**（fetch / pull / push）は `--progress` を付けて実行し、stderr の `\r` 区切りの進捗行をパースしてツールバーに表示する。キャンセルは子プロセスを kill する。失敗時は進捗行を除き、`error:` / `fatal:` / `hint:` / `[rejected]` の行だけを通知に表示する。プルは既定で `--ff-only`、ドロップダウンでマージ / リベースを選べる。強制プッシュは `--force-with-lease` のみ。
- **認証**: `GIT_TERMINAL_PROMPT=0` のため対話的なパスワード入力はできず、credential helper / ssh-agent に依存する（askpass 対応は今後の課題）。
- **軽量タグ**はユーザー設定の `tag.gpgSign` に関わらず `-c tag.gpgSign=false` で作成する（署名付きの注釈タグへの暗黙の変換を避けるため）。
- **作業途中の操作**（merge / rebase / cherry-pick / revert の途中停止）は `.git` 内の `MERGE_HEAD`・`rebase-merge/`・`CHERRY_PICK_HEAD`・`REVERT_HEAD` から判定し、ステータスと一緒に読み込む。続行するときは `GIT_EDITOR=:` を設定し、エディタを開かずに用意済みのメッセージを使う。
- **取り消し（undo）**: HEAD の reflog の最新エントリが checkout なら移動元へ戻る。それ以外（commit / merge / rebase / reset）は現在のブランチの reflog の 1 つ前へ `reset --keep` する（未コミットの変更を失う場合は git が拒否する）。
- **ドラッグ＆ドロップ**: ブランチのラベル（グラフ・サイドバー）をコミット行やブランチへドロップすると、チェックアウト中のブランチとの関係に応じて、マージ / リベース / リセットの選択肢を出す。
