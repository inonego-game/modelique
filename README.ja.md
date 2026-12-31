<p align="right">
  <a href="README.md">English</a> · <a href="README.ko.md">한국어</a> · <b>日本語</b> · <a href="README.zh-CN.md">简体中文</a>
</p>

<h1 align="center">modelique</h1>

<p align="center">
  <b>モデリングまわりの作業を、コマンドラインから一手ずつ行うひとつのプログラム。</b><br>
  どの変更も目で見て、比べて、元に戻せるので、スクリプトや AI エージェントに向いています。
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/version-0.1.0-6366f1.svg" alt="Version 0.1.0">
  <img src="https://img.shields.io/badge/rust-2024_edition-orange.svg?logo=rust" alt="Rust 2024 edition">
  <img src="https://img.shields.io/badge/files-.blend_%7C_GLB_%7C_OBJ-0f766e.svg" alt="Files: .blend, GLB and OBJ">
  <a href="#ai-エージェントと使う"><img src="https://img.shields.io/badge/agent-skill-8A2BE2.svg" alt="Agent skill"></a>
</p>

## modelique とは

modelique は `.blend`、`.glb`、`.obj` を作業フォルダーに開きます。すべてのコマンドはそのフォルダーに対して働き、元の
ファイルはそのまま残ります。`save` と `export` は新しいファイルを書きます。ウィンドウのない、ひとつのプログラムです。

- **やったことを確かめる**: `render` は読める頂点番号付きでモデルを描き、変更の前後を並べます。
- **何でも元に戻せる**: 変更ひとつが `undo` の一手です。
- **古い状態に基づく変更を防ぐ**: 変更するコマンドは、どの状態を見て出したかを指定します。その後フォルダーが変わって
  いれば拒否されます。
- **仕上げた場所を守る**: `mesh select` で名前を付け、`mesh lock` すると、どのコマンドもそこを動かしません。
- **悪い面を見つける**: `check` は、つぶれた面、折れた面、裏返った面、互いに突き抜けている面を数えます。
- **左右を同じに**: `symmetry` を入れると、片側の変更が反対側にも入ります。

## セクション

| セクション | 用途 | 現状 |
|---|---|---|
| `mesh` | メッシュを手で直す: エッジの流れを整える、名前付きの点で形を変える、設計からクアッドを作る | 使える |
| `make` | 新しく作る | コマンドはまだありません |
| `weathering` | 使用と風雨の年月を加える | コマンドはまだありません |
| `texture` | モデルに表面を付ける | コマンドはまだありません |

## mesh セクション

### comb: エッジの流れを整える

クアッドメッシュの点を動かして線をなめらかに流し、参照モデルの表面に保ちます。面は増やしも減らしもしません。
グラフィックカードがあればそれで、なければ CPU で計算します。

<p align="center">
  <img src="docs/images/comb.png" alt="左は面が不揃いな水差し、右は同じ面を整えた水差し" width="80%">
</p>

### mold: 名前付きの点で形を変える

名前を付けた点を動かすと、まわりの表面がついてきます。完成したトポロジーを、同じ種類の別のモデルに合わせることも
できます。

<p align="center">
  <img src="docs/images/mold.png" alt="水差しと、注ぎ口を前と上に引き出した同じ水差し" width="80%">
</p>

### knit: 設計からクアッドを作る

どんな点、線、領域が必要かを書き、参照モデルの画像の上で点を指定します。knit は領域をクアッドで埋めます。穴を
ふさいだり、面の列を足したり減らしたりもします。

<p align="center">
  <img src="docs/images/knit.png" alt="水差しのスキャンに印を付けた設計図と、そこから作った 1,008 枚の四角形の面" width="80%">
</p>

## インストール

[Rust](https://rustup.rs/) の現行の安定版と C コンパイラーが必要です(Windows では、Rust がもともと要求する MSVC
ビルドツールのもの)。

```bash
cargo install --git https://github.com/inonego-game/modelique
```

modelique は Windows で開発し、使っています。ほかの OS は試していません。グラフィックカードは Vulkan、Direct3D 12、
Metal を通して使います。

[Blender](https://www.blender.org/download/) 5.2 は任意です。必要なのは `.blend` ファイルだけで、それを読み書きする
コマンドがバックグラウンドで実行します。環境変数 `MODELIQUE_BLENDER`、`config.toml` の `[tools] blender`、`PATH`、
既定のインストールフォルダーの順に探します。

## はじめ方

モデル `scan.glb` をもとに作ったリトポロジー `retopo.obj` を整えます。

```bash
modelique open retopo.obj --source scan.glb --into w
modelique render --work w

modelique mesh select all --around 0 --rings 999 --work w --state 2
modelique mesh comb tidy --region all --work w --state 3
modelique render --region all --compare --work w

modelique check --work w
modelique save --out retopo_tidy.obj --work w
```

`render` は描いた画像のパスを表示します。どの応答も `state <n>` で終わり、変更するコマンドはその番号を `--state` で
受け取ります。結果が気に入らなければ、最後の番号を指定して `modelique undo` を実行します。

`all` は点 0 につながるすべてを選びます。開口部のあるメッシュでは、先に開口部を整え、線が曲がるべき点を指定して
ください。[mesh-comb.md](references/mesh-comb.md) に説明があります。メッシュオブジェクトが複数あるファイルは複数の
パーツとして開くので、`--part` でどれかを指定します。

## ファイル

| ファイル | `open` と `save` | `import`、参照モデル |
|---|---|---|
| `.blend`(Blender が必要) | 可 | 可 |
| `.glb` | 可 | 可 |
| `.obj` | 可 | 可 |
| `.npz` | 可 | 可 |
| `.gltf`、`.ply` | | 可 |

- ファイルは丸ごと開き、メッシュオブジェクトごとにパーツになります。
- `save` は開いたファイルと同じ形式で、そのファイルをもとに書くので、modelique が取り込まないものは残ります。
  `export` は新しい `.glb`、`.obj`、`.blend` を書きます。
- `.obj` にはシェイプキーとウェイトがなく、`.glb` は三角形を持ちます。これらが大事なら `.blend` を使ってください。
- 最初のメッシュがないときは、`mesh new <名前> --source scan.glb` で空のパーツから始め、`knit` で埋めます。
- `.fbx` などの形式は、先に上の形式で書き出してください。

## AI エージェントと使う

このリポジトリーはスキルでもあります。[SKILL.md](SKILL.md) が、各コマンドをいつどう使うかをエージェントに伝えます。
エージェントのスキルフォルダーにクローンして、そこでビルドしてください。Claude Code の場合:

```bash
git clone https://github.com/inonego-game/modelique "$HOME/.claude/skills/modelique"
cd "$HOME/.claude/skills/modelique"
cargo build --release
```

Codex では代わりに `$HOME/.agents/skills/modelique` を使います。

## コマンド

| コマンド | 内容 |
|---|---|
| `open` | ファイルを新しい作業フォルダーに開く。直して保存し直す対象 |
| `import` | モデルを素材として取り込む |
| `save`、`export` | 開いたファイルに変更を入れて書く、新しいファイルを書く |
| `status`、`undo` | フォルダーの内容、直近の手を戻す |
| `symmetry` | パーツの左右を同じに保つ |
| `render` | モデルを PNG に描く |
| `check` | 悪い面とエッジを数える |
| `daemon status`、`daemon stop` | グラフィックカードを開いたままにするプロセス |
| `mesh select`、`list`、`lock`、`unlock` | 場所に名前を付ける、一覧、固定、解除 |
| `mesh source`、`new`、`front` | 点を保つモデル、空のパーツ、正面の向き |
| `mesh mirror` | 半分のパーツを全体にする |
| `mesh cut`、`check` | エッジに点を入れる、検査(参照モデルとの比較も) |
| `mesh comb check`、`keep`、`tidy` | 不ぞろいなエッジの流れを見つけて整える |
| `mesh mold mark`、`measure`、`move`、`fit` | 点の指定、計測、形の変更、別のモデルへの適合 |
| `mesh knit load`、`plan`、`mark`、`fill` | 設計から面を作る |
| `mesh knit set`、`add` | 列を増減する、線に沿って列を足す |

`modelique --help` はコマンドの一覧を、`modelique mesh --help` はセクションのコマンドを表示します。どのコマンドも
`--help` と `--json` を受け付けます。

## ドキュメント

| 文書 | 内容(英語) |
|---|---|
| [SKILL.md](SKILL.md) | 作業の順序、状態番号、対称、開く、見る |
| [mesh.md](references/mesh.md) | パーツ、参照モデル、選択、固定、検査、保存 |
| [mesh-comb.md](references/mesh-comb.md) | エッジの流れを整える |
| [mesh-mold.md](references/mesh-mold.md) | 形の変更と、別のモデルへの適合 |
| [mesh-knit.md](references/mesh-knit.md) | 面を作る、列を変える |

## 知っておくこと

- modelique はエッジの行き先を決めません。あなたかエージェントが決め、画像を見て結果を判断します。
- `comb` は、線の途中の極のような壊れた配置は直せません。先に面を変えてください。
- 対称は自分で入れるまで切れています。ミラーモディファイアーは読みません。半分は `mesh mirror` で全体にします。
- 新しい面や点には UV、ウェイト、シェイプキーがないことがあります。何がないままかは `save` が知らせます。

## ライセンス

[MIT](LICENSE)
