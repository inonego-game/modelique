---
name: modelique
description: Work on a mesh (.blend, .glb, .obj or .npz, with a .blend, .glb, .gltf, .obj, .ply or .npz as the original model) from the command line in steps that can be looked at and taken back - draw it with readable point numbers, compare before and after, name and lock parts, check for bad faces, tidy the edge flow of a quad mesh (comb), change its proportions by named points or put its faces on another model of the same kind (mold), make quads on a sculpt or scan from a written plan of lines and areas or add and remove rows of faces (knit), undo and save. Use when a retopology looks lumpy, kinked or uneven, when a finished model should change a little (one part further to the front, a larger opening) with its faces kept, when a finished topology should be reused on another model of the same kind, when a sculpt or scan needs a retopology from scratch, when a hole has to be closed with quads, when a part needs more or fewer rows or rings, when point numbers of a visible place are needed, or when a mesh has to be checked or changed from the command line. Where lines go is not found by itself.
---

# modelique

One program for the work around modelling. A file is opened into a work folder, every command works on that folder,
and the files it came from are never written over: `save` and `export` write new ones.

```
<this folder>/target/release/modelique <command> --work <folder> [options]
<this folder>/target/release/modelique <section> <command> --work <folder> [options]
```

It is written in Rust. If the executable is missing, or older than the sources, run `cargo build --release` in this
folder (on Windows run `modelique daemon stop` first, as a running daemon holds the executable). Blender is needed for
.blend files alone; the commands that read or write one start it in the background. It is found through the environment
variable `MODELIQUE_BLENDER`, `[tools] blender` of the user's `config.toml`, `PATH` or the default install folder.
Looking is fast, so look often.

`modelique --help` lists the commands, `modelique mesh --help` those of the mesh section, and every command takes
`--help` and `--json`. Exit codes: 0 done, 1 the request or a file is wrong, 2 the tool failed.

The sections are `make`, `mesh`, `weathering` and `texture`. Only `mesh` has commands now.

## Commands

| To | Command |
|---|---|
| begin | `open <file> [--source <model>]`; `mesh new <name> --source <file>` for an empty part on a model |
| bring in material | `import <file>` |
| look | `render`, `status`, `mesh list`, `check`, `mesh check` |
| set the model points are kept on | `mesh source <file or part>` |
| name parts | `mesh select <name> ...` |
| keep parts as they are | `mesh lock <names>`, `mesh unlock <names>` |
| keep left and right alike | `symmetry x\|y\|z\|none [part...]` |
| say which side is the front | `mesh front <-y\|+y\|-x\|+x>` |
| make a half part whole | `mesh mirror [part...]` |
| put one point on an edge | `mesh cut <part> --edge a,b` |
| make faces on a model, or close a gap | `mesh knit load`, `knit plan`, `knit mark`, `knit fill` - read [references/mesh-knit.md](references/mesh-knit.md) first |
| give a part more or fewer rows | `mesh knit set`, after a plan with a line across them - read the same first |
| put a row around one place only | `mesh knit add`, after a plan with a line where it shall be - read the same first |
| tidy the edge flow | `mesh comb check`, `comb keep`, `comb tidy` - read [references/mesh-comb.md](references/mesh-comb.md) first |
| measure or change the shape | `mesh mold mark`, `mold measure`, `mold move` - read [references/mesh-mold.md](references/mesh-mold.md) first |
| put the mesh on another model | `mesh mold fit`, after `mold mark` on both - read the same first |
| take back | `undo [--steps n]` |
| finish | `save --out <new file>`, or `export --out <new file>` for another format |

[references/mesh.md](references/mesh.md) tells what all mesh commands share: parts, sources, selections, locks,
checking and what `save` writes.

## Order of work

1. `open` the file, then `render` it. When there is a model that the mesh was made from, give it with `--source`, or later with `mesh source`.
2. `render` close up to read point numbers.
3. `mesh select` the places to work on, and `mesh lock` what must not change.
4. Change one place at a time.
5. After each change `render --compare`, **from the front and from the side**. Not right: `undo`, change what you asked
   for, and try again.
6. `check`, then `save`.

Judge from the pictures. Counts only point at places to look at.

```
modelique open head.blend --source scan.glb --into w
modelique render --work w
modelique symmetry x Head --work w --state 2
modelique mesh select all --around 0 --rings 999 --part Head --work w --state 3
modelique mesh comb tidy --region all --work w --state 4
modelique render --region all --compare --views front,side --work w
modelique check --work w
modelique save --out head_tidy.blend --work w
```

## The state number

Every answer about a work folder ends with `state <n>`. A command that changes the folder needs `--state <n>`, the
number of the answer it was made from. When the folder was changed since, by you or by someone else, the command is
refused and names the number there is now: look again (`modelique status`, `render`), then repeat. Never just put the
new number in without looking.

A changing command also needs the work folder: `--work <folder>`, or run it inside that folder, as the folder is found
from the current one upward by its `project.toml`.

## Parts and point numbers

- A file opens as a whole. Every mesh object in it is a part with its own name.
- With one part nothing has to be said. With several, a mesh command takes `--part <name,...>` or a selection says
  which; `render` and `check` take part names as words (`render Head --ids all`, `check Head`).
- A point keeps its number as long as it is there, so numbers read from a picture stay usable after changes. New
  points get new numbers. Where a command works on several parts, a point is told and asked for as `<part>:<number>`,
  such as `skirt:12`. `render --ids` needs one part.

## Symmetry

Symmetry is **off** until you turn it on, also for a mesh whose halves are alike; `open` prints which parts look
symmetric and the command that turns it on.

```
modelique symmetry x Head --work w --state 1            the plane across x, at 0
modelique symmetry x Head --at 0.01 --work w --state 1  the plane elsewhere
modelique symmetry none --work w --state 2              off for all parts
```

- On, a change of one side is carried over to the other and points on the plane stay on it. `--one-side` on a command
  changes one side only.
- It works on an empty part too. Turn it on before `knit fill`, and both halves are made, as real points.
- A selection holds only the side that was picked; its lock counts for both.
- Mirror modifiers are not read. A file that holds one half comes in as that half, and a note says so;
  `mesh mirror` makes it whole.

## Opening

| File | `open` (to save it back) | `import`, or as a source |
|---|---|---|
| `.blend`, with Blender | yes | yes |
| `.glb` | yes | yes |
| `.obj` | yes | yes |
| `.npz` (arrays made by code) | yes | yes |
| `.gltf`, `.ply` | no | yes |

Other formats, such as `.fbx`, have to be exported as one of these first. Compressed `.glb` files (Draco, meshopt)
are refused.

| Option | Meaning |
|---|---|
| `--into <folder>` | the work folder; else one named after the file, in the current folder |
| `--up y\|z` | which axis is up in an `.obj`, `.ply` or `.npz`. A model that lies on its back in `render` needs the other one |
| `--scale <n>` | what one unit of the file is in metres (1) |

In the folder z is up and the front is `-y`, as in Blender. Points of a vertex group named `pin` come in as a locked
selection named `pin`, or `pin.<part>` where several parts have one.

## Looking

`render` draws a PNG under `work/views` and prints its path.

```
render                                        front, side and back
render Head --views front                     one part
render --region opening --compare             as opened beside now
render --region opening --last                before the last change beside now
render --views front --at 412,300 --zoom 5 --ids all    close up on what is at that pixel
render --region opening --marks comb          the places that comb found
render --yaw 90 --plain --outline last        only the shape, and where it ended before, in red
```

| Option | Meaning |
|---|---|
| `--views` | `front`, `side`, `back`, `right`, `left`, `top`, `bottom` or degrees, several with commas |
| `--yaw`, `--pitch` | one view: around the model from the front, and looking down |
| `--at x,y`, `--center <point>` | put in the middle what is at a pixel of the same view unzoomed, or a point |
| `--zoom <n>` | closer |
| `--region <name>` | aim at a selection |
| `--ids all\|region\|rim\|<numbers>` | point numbers. They do not cover each other; when some find no place it says so: zoom in or raise `--size` |
| `--on mesh\|source\|both` | what is drawn; with `both` the source is on the left |
| `--compare`, `--last` | the state the folder began with, or that before the last change, beside this one |
| `--outline opened\|last\|source` | draw over it where that shape ends |
| `--plain` | without the lines of the faces |
| `--shading` | `wire`, `solid`, `textured`, `rendered` or `raytraced` |
| `--marks comb\|mold\|knit\|check` | paint what `comb` or `check` found, the points of `mold`, or the plan of `knit` |
| `--size <pixels>` | side of each view, 64 to 8192 (1024) |
| `--name <name>`, `--out <file>` | name of the picture (`view`, or that of the region), or a file elsewhere |

To find a point number, render the whole mesh, read the pixel of the place, and render that one view again with `--at`,
`--zoom` and `--ids all`.

## Undo and saving

Every command that changes something is one step: a change of the mesh, a name, a lock, a source, symmetry. `undo`
takes the last step back and tells which it was.

`save` writes the kind of file that was opened, so `--out` has to end like it; `export` writes `.glb`, `.obj` or
`.blend` from what the folder holds. Neither writes over the file that was opened or a source, and another file that
exists only with `--overwrite`. See [references/mesh.md](references/mesh.md#saving) for what each file gets.

## The daemon

A background process keeps the graphics card open between commands. It starts by itself; nothing has to be done for
it, and commands give the same results without it. `modelique daemon status` tells whether it is on,
`modelique daemon stop` ends it once it has finished. It ends by itself after an hour without commands.
