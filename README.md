<p align="right">
  <b>English</b> · <a href="README.ko.md">한국어</a> · <a href="README.ja.md">日本語</a> · <a href="README.zh-CN.md">简体中文</a>
</p>

<h1 align="center">modelique</h1>

<p align="center">
  <b>One program for the work around modelling, run from the command line, one step at a time.</b><br>
  Every change can be looked at, compared and undone, so it fits scripts and AI agents.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/version-0.1.0-6366f1.svg" alt="Version 0.1.0">
  <img src="https://img.shields.io/badge/rust-2024_edition-orange.svg?logo=rust" alt="Rust 2024 edition">
  <img src="https://img.shields.io/badge/files-.blend_%7C_GLB_%7C_OBJ-0f766e.svg" alt="Files: .blend, GLB and OBJ">
  <a href="#use-it-with-an-ai-agent"><img src="https://img.shields.io/badge/agent-skill-8A2BE2.svg" alt="Agent skill"></a>
</p>

## What is modelique?

modelique opens a `.blend`, `.glb` or `.obj` into a work folder. Every command works on that folder, and your files stay
as they are: `save` and `export` write new ones. It is a single program without a window.

- **See what you do**: `render` draws the model with readable point numbers, and before and after side by side.
- **Take anything back**: each change is one step for `undo`.
- **No stale changes**: a changing command names the state it was made from, and is refused when the folder has changed
  since.
- **Protect what is done**: name a place with `mesh select`, and `mesh lock` it so that no command moves it.
- **Find bad faces**: `check` counts faces that are pressed flat, folded, turned over or running through each other.
- **Both halves alike**: turn `symmetry` on and a change of one side goes to the other.

## Sections

| Section | What it is for | Now |
|---|---|---|
| `mesh` | change a mesh by hand: tidy the edge flow, reshape by named points, make quads from a plan | works |
| `make` | make something new | no commands yet |
| `weathering` | let years of use and weather pass | no commands yet |
| `texture` | put a surface on a model | no commands yet |

## The mesh section

### comb: tidy the edge flow

Moves the points of a quad mesh so that its lines run smoothly, and keeps them on the surface of the source. It never
adds or removes a face. It calculates on the graphics card if there is one, otherwise on the processor.

<p align="center">
  <img src="docs/images/comb.png" alt="A jug with uneven quads on the left, the same quads tidied on the right" width="80%">
</p>

### mold: reshape by named points

Moves a named point, and the surface around it follows. It also fits a finished topology onto another model of the same
kind.

<p align="center">
  <img src="docs/images/mold.png" alt="A jug, and the same jug with its spout pulled forward and up" width="80%">
</p>

### knit: make quads from a plan

You write down which points, lines and areas there shall be, and mark the points in pictures of the source. knit fills
the areas with quads. It also closes gaps, and adds or removes rows of faces.

<p align="center">
  <img src="docs/images/knit.png" alt="A plan marked on a scan of a jug, and the 1,008 quads made from it" width="80%">
</p>

## Installation

You need [Rust](https://rustup.rs/), a current stable version, and a C compiler (on Windows that of the MSVC build tools,
which Rust asks for anyway).

```bash
cargo install --git https://github.com/inonego-game/modelique
```

modelique is developed and used on Windows; other systems are untested. The graphics card is used through Vulkan,
Direct3D 12 or Metal.

[Blender](https://www.blender.org/download/) 5.2 is optional. Only `.blend` files need it: the commands that read or
write one run it in the background. It is found through the environment variable `MODELIQUE_BLENDER`, `[tools] blender`
of your `config.toml`, the `PATH`, or its default install folder.

## Quick start

Tidy `retopo.obj`, a retopology made from the model `scan.glb`:

```bash
modelique open retopo.obj --source scan.glb --into w
modelique render --work w

modelique mesh select all --around 0 --rings 999 --work w --state 2
modelique mesh comb tidy --region all --work w --state 3
modelique render --region all --compare --work w

modelique check --work w
modelique save --out retopo_tidy.obj --work w
```

`render` prints the path of the picture it drew. Every answer ends with `state <n>`, and a command that changes
something takes that number with `--state`. If you do not like what you see, run `modelique undo` with the last number.

`all` selects everything connected to point 0. On a mesh with openings, tidy these first and name the points where lines
are meant to turn, as [mesh-comb.md](references/mesh-comb.md) explains. A file with several mesh objects opens as
several parts; then say which with `--part`.

## Files

| File | `open` and `save` | `import`, or as a source |
|---|---|---|
| `.blend`, with Blender | yes | yes |
| `.glb` | yes | yes |
| `.obj` | yes | yes |
| `.npz` | yes | yes |
| `.gltf`, `.ply` | | yes |

- A file opens as a whole, each mesh object as a part.
- `save` writes the kind of file that was opened and builds on it, so what modelique does not take in stays. `export`
  writes a new `.glb`, `.obj` or `.blend`.
- An `.obj` has no shape keys and weights, and a `.glb` holds triangles; use a `.blend` where these matter.
- Without a mesh to begin with, `mesh new <name> --source scan.glb` starts from an empty part, for `knit` to fill.
- Export other formats, such as `.fbx`, as one of the above first.

## Use it with an AI agent

The repository is also a skill: [SKILL.md](SKILL.md) tells an agent when and how to use each command. Clone it into the
skills folder of your agent and build it there. For Claude Code:

```bash
git clone https://github.com/inonego-game/modelique "$HOME/.claude/skills/modelique"
cd "$HOME/.claude/skills/modelique"
cargo build --release
```

For Codex, use `$HOME/.agents/skills/modelique` instead.

## Commands

| Command | What it does |
|---|---|
| `open` | open a file in a new work folder, to change it and save it back |
| `import` | bring a model in as material |
| `save`, `export` | write the opened file with the changes, or a new file |
| `status`, `undo` | what is in the folder; take back the last steps |
| `symmetry` | keep the left and right of parts alike |
| `render` | draw the model into a PNG |
| `check` | count bad faces and edges |
| `daemon status`, `daemon stop` | the process that keeps the graphics card open |
| `mesh select`, `list`, `lock`, `unlock` | name places, list them, keep them as they are, free them again |
| `mesh source`, `new`, `front` | the model points are kept on, an empty part, the side that is the front |
| `mesh mirror` | make a half part whole |
| `mesh cut`, `check` | put a point on an edge; check, also against the source |
| `mesh comb check`, `keep`, `tidy` | find and even out uneven edge flow |
| `mesh mold mark`, `measure`, `move`, `fit` | name points, measure, reshape, fit onto another model |
| `mesh knit load`, `plan`, `mark`, `fill` | make faces from a plan |
| `mesh knit set`, `add` | give a part more or fewer rows, or add a row along a line |

`modelique --help` lists the commands, `modelique mesh --help` those of the section, and every command takes `--help`
and `--json`.

## Documentation

| Document | About |
|---|---|
| [SKILL.md](SKILL.md) | order of work, state numbers, symmetry, opening, looking |
| [mesh.md](references/mesh.md) | parts, sources, selecting, locking, checking, saving |
| [mesh-comb.md](references/mesh-comb.md) | tidying the edge flow |
| [mesh-mold.md](references/mesh-mold.md) | reshaping, and fitting onto another model |
| [mesh-knit.md](references/mesh-knit.md) | making faces, and changing rows |

## Good to know

- modelique does not decide where edges go. You or your agent do, and judge the result from the pictures.
- `comb` cannot repair a broken layout, such as a pole in the middle of a line. Change the faces first.
- Symmetry is off until you turn it on, and mirror modifiers are not read. `mesh mirror` makes a half whole.
- New faces and points may have no UV, weights or shape keys. `save` says what is left without them.

## License

[MIT](LICENSE)
