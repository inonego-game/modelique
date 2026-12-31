<p align="right">
  <a href="README.md">English</a> · <a href="README.ko.md">한국어</a> · <a href="README.ja.md">日本語</a> · <b>简体中文</b>
</p>

<h1 align="center">modelique</h1>

<p align="center">
  <b>一个程序，从命令行一步一步地完成建模周边的工作。</b><br>
  每一处改动都能看到、比较和撤销，因此适合脚本和 AI 智能体。
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/version-0.1.0-6366f1.svg" alt="Version 0.1.0">
  <img src="https://img.shields.io/badge/rust-2024_edition-orange.svg?logo=rust" alt="Rust 2024 edition">
  <img src="https://img.shields.io/badge/files-.blend_%7C_GLB_%7C_OBJ-0f766e.svg" alt="Files: .blend, GLB and OBJ">
  <a href="#配合-ai-智能体使用"><img src="https://img.shields.io/badge/agent-skill-8A2BE2.svg" alt="Agent skill"></a>
</p>

## modelique 是什么

modelique 把 `.blend`、`.glb` 或 `.obj` 打开到一个工作文件夹中。所有命令都在这个文件夹上工作，你的文件保持原样：
`save` 和 `export` 写出新文件。它是一个没有窗口的单一程序。

- **看得见做了什么**：`render` 绘制模型，带可读的点编号，并把改动前后并排显示。
- **任何改动都能撤销**：每次改动是 `undo` 的一步。
- **不接受过时的改动**：修改命令要写明它是依据哪个状态发出的；如果文件夹之后变过，就会被拒绝。
- **保护已完成的部分**：用 `mesh select` 命名，再用 `mesh lock` 锁定，任何命令都不会移动它。
- **找出坏面**：`check` 统计被压扁、折叠、翻转或相互穿插的面。
- **两侧一致**：打开 `symmetry`，一侧的改动会同步到另一侧。

## 分区

| 分区 | 用途 | 现状 |
|---|---|---|
| `mesh` | 手工修改网格：整理边的走向、按命名点改形、按方案生成四边面 | 可用 |
| `make` | 从头制作 | 暂无命令 |
| `weathering` | 加上岁月的使用与风化痕迹 | 暂无命令 |
| `texture` | 为模型添加表面 | 暂无命令 |

## mesh 分区

### comb：整理边的走向

移动四边面网格的点，让线条顺畅，并让它们保持在参考模型的表面上。它从不增减面。有显卡时用显卡计算，否则用处理器。

<p align="center">
  <img src="docs/images/comb.png" alt="左边是布线凌乱的水壶，右边是整理后的同一组四边面" width="80%">
</p>

### mold：按命名点改形

移动一个命名点，周围的表面随之变化。它也能把做好的拓扑套到同类的另一个模型上。

<p align="center">
  <img src="docs/images/mold.png" alt="一个水壶，以及壶嘴向前上方拉出后的同一个水壶" width="80%">
</p>

### knit：按方案生成四边面

你写下需要哪些点、线和区域，并在参考模型的图片上标出这些点。knit 用四边面填充区域。它还能补洞，以及增减面的行。

<p align="center">
  <img src="docs/images/knit.png" alt="标在水壶扫描模型上的图样，以及由此生成的 1,008 个四边面" width="80%">
</p>

## 安装

需要 [Rust](https://rustup.rs/) 当前的稳定版，以及一个 C 编译器（在 Windows 上就是 Rust 本来就要求的 MSVC 生成工具中的
那个）。

```bash
cargo install --git https://github.com/inonego-game/modelique
```

modelique 在 Windows 上开发和使用；其他系统未经测试。显卡通过 Vulkan、Direct3D 12 或 Metal 使用。

[Blender](https://www.blender.org/download/) 5.2 是可选的。只有 `.blend` 文件需要它：读写这类文件的命令会在后台运行它。
按以下顺序查找：环境变量 `MODELIQUE_BLENDER`、`config.toml` 中的 `[tools] blender`、`PATH`、默认安装文件夹。

## 快速开始

整理 `retopo.obj`，一个依据模型 `scan.glb` 做的重拓扑：

```bash
modelique open retopo.obj --source scan.glb --into w
modelique render --work w

modelique mesh select all --around 0 --rings 999 --work w --state 2
modelique mesh comb tidy --region all --work w --state 3
modelique render --region all --compare --work w

modelique check --work w
modelique save --out retopo_tidy.obj --work w
```

`render` 会打印所绘图片的路径。每个回答都以 `state <n>` 结尾，修改命令用 `--state` 接收这个编号。如果结果不满意，用最后
的编号运行 `modelique undo`。

`all` 选中与 0 号点相连的全部内容。对有开口的网格，请先整理开口，并指明线应当转折的点，说明见
[mesh-comb.md](references/mesh-comb.md)。含多个网格物体的文件会打开为多个部件，这时用 `--part` 指明是哪一个。

## 文件

| 文件 | `open` 和 `save` | `import` 或作参考模型 |
|---|---|---|
| `.blend`（需要 Blender） | 支持 | 支持 |
| `.glb` | 支持 | 支持 |
| `.obj` | 支持 | 支持 |
| `.npz` | 支持 | 支持 |
| `.gltf`、`.ply` | | 支持 |

- 文件整体打开，每个网格物体成为一个部件。
- `save` 按打开时的文件类型、以该文件为基础写出，所以 modelique 不读取的内容会保留。`export` 写出新的 `.glb`、`.obj`
  或 `.blend`。
- `.obj` 没有形态键和权重，`.glb` 保存的是三角形；这些重要时请用 `.blend`。
- 一开始没有网格时，用 `mesh new <名称> --source scan.glb` 从空部件开始，再由 `knit` 填充。
- `.fbx` 等其他格式，请先导出为上述格式之一。

## 配合 AI 智能体使用

本仓库同时也是一个技能：[SKILL.md](SKILL.md) 告诉智能体何时以及如何使用各个命令。把它克隆到智能体的技能文件夹并在那里
构建。以 Claude Code 为例：

```bash
git clone https://github.com/inonego-game/modelique "$HOME/.claude/skills/modelique"
cd "$HOME/.claude/skills/modelique"
cargo build --release
```

Codex 请改用 `$HOME/.agents/skills/modelique`。

## 命令

| 命令 | 作用 |
|---|---|
| `open` | 把文件打开到新的工作文件夹，用于修改后存回 |
| `import` | 导入模型作素材 |
| `save`、`export` | 把改动写进打开的文件，或写出新文件 |
| `status`、`undo` | 查看文件夹内容；撤销最近几步 |
| `symmetry` | 保持部件左右一致 |
| `render` | 把模型画成 PNG |
| `check` | 统计坏面和坏边 |
| `daemon status`、`daemon stop` | 让显卡保持打开的进程 |
| `mesh select`、`list`、`lock`、`unlock` | 给位置命名、列出、锁定、解锁 |
| `mesh source`、`new`、`front` | 点所贴附的模型、空部件、正面方向 |
| `mesh mirror` | 把半个部件补成完整的 |
| `mesh cut`、`check` | 在边上加点；检查，也可对照参考模型 |
| `mesh comb check`、`keep`、`tidy` | 找出并理顺不均匀的边走向 |
| `mesh mold mark`、`measure`、`move`、`fit` | 标点、测量、改形、套到另一个模型 |
| `mesh knit load`、`plan`、`mark`、`fill` | 按方案生成面 |
| `mesh knit set`、`add` | 增减行数，或沿一条线加一行 |

`modelique --help` 列出命令，`modelique mesh --help` 列出该分区的命令，每个命令都支持 `--help` 和 `--json`。

## 文档

| 文档 | 内容（英文） |
|---|---|
| [SKILL.md](SKILL.md) | 工作顺序、状态编号、对称、打开、查看 |
| [mesh.md](references/mesh.md) | 部件、参考模型、选择、锁定、检查、保存 |
| [mesh-comb.md](references/mesh-comb.md) | 整理边的走向 |
| [mesh-mold.md](references/mesh-mold.md) | 改形，以及套到另一个模型 |
| [mesh-knit.md](references/mesh-knit.md) | 生成面、增减行 |

## 须知

- modelique 不决定边往哪里走。由你或你的智能体决定，并根据图片判断结果。
- `comb` 无法修复错误的布线，例如线中间的极点。请先改面。
- 对称在你打开之前是关闭的，镜像修改器不会被读取。用 `mesh mirror` 把半个部件补全。
- 新的面和点可能没有 UV、权重或形态键。`save` 会说明哪些缺失。

## 许可

[MIT](LICENSE)
