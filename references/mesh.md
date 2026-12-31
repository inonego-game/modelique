# mesh: what all its commands share

The mesh section changes a mesh by hand. This page tells what `comb`, `mold` and `knit` have in common; each has its own
page: [mesh-comb.md](mesh-comb.md), [mesh-mold.md](mesh-mold.md), [mesh-knit.md](mesh-knit.md).

```
modelique mesh cut <part> --edge <point,point> [--at <0..1>]
modelique mesh select <name> (--loop | --around | --material | --whole | --points) ...
modelique mesh list
modelique mesh lock <names>
modelique mesh unlock <names>
modelique mesh check [--region <name>] [--against source] [--top <n>]
modelique mesh source <file|file:objects|part,...>
modelique mesh new <name> --source <file|part,...>
modelique mesh front <-y|+y|-x|+x>
modelique mesh mirror [part...] [--axis x|y|z]
```

Commands that change something take `--state <n>` (see [SKILL.md](../SKILL.md#the-state-number)).

## Parts

A file opens as a whole, and every mesh object in it is a part. A command takes the parts from `--part <name,...>`, or
from the selections it is given. Where the model has several parts and nothing says which, it is refused and lists their
names.

## The source

The source is the model that points are kept on, such as the sculpt or scan that a retopology was made from, or the
model that `mold fit` shall take the shape of.

- Without one set, the model as it was opened is there to look at, to compare with and to pick places on. Points are
  **not** held on it: `comb` then keeps the mesh's own shape.
- `mesh source` sets the one that points are kept on:

  ```
  modelique mesh source scan.glb --work w --state 1              a file
  modelique mesh source model.blend:Sculpt --work w --state 1    objects of a file, several with commas
  modelique mesh source Body,Head --work w --state 1             parts of the model
  ```

  A file does not become a part. Parts named here are only the source from then on and are not worked on.
- `open` takes the same with `--source`, and then both files are read at once, so that Blender starts only once:

  ```
  modelique open retopo.blend --source sculpt.blend:Sculpt --into w
  ```

  `--up` and `--scale` are then for both files.
- Only the largest connected piece of each object counts, so loose pieces attract nothing.
- A source from another file has to lie where the mesh does. The command prints how far both reach; where these do not
  fit, move one of them in a 3D program and export it again, or give `--up` and `--scale`.
- `mold fit` needs a source set this way, or given to `mesh new`.

## A part to begin from nothing

`mesh new <name> --source <file|part>` makes an empty part on a source, for `knit` to fill. In a folder that exists it
takes `--state`; without one a folder is made, named after the part or by `--into`. `save` adds such a part to the opened
file as a new object; in a folder where nothing was opened, `export` writes it.

Turn on symmetry before filling where both halves shall be alike (`symmetry x <part>`); it works on the empty part.

## The front

Views, and the words front, back, side and out, are counted from the front, which is `-y` as in Blender. For a model
that looks another way, `mesh front +x` and so on.

## A half made whole

`mesh mirror` makes the other side of a half as a mirror of the one there is, as real points and faces:

```
modelique mesh mirror Head --work w --state 1
```

- The plane goes through the origin of the part, across `--axis` (x) of its own coordinates, as that of a mirror
  modifier does. Without parts, every part whose points are on one side only is made whole.
- Points on the plane stay one point for both sides. A face that lies in the plane would be inside the whole, so it
  goes, and the command says how many did.
- UVs, normals, weights, shape keys, seams and selections come along; groups named for a side (`.L`, `_R`, `Left`) go
  over to the group of the other side, and points on the plane take half of each. Where a mirror modifier moved the UVs
  of its side or left the groups as they are, so does the command.
- Where the surface runs smooth across the plane, the normals of its two sides are joined, so no crease shows in the
  middle of an exported file. At a sharp edge, and on faces that a file shades flat, they stay apart.
- `save` turns off the mirror modifier that made the other side before, so that it is not there twice. A modifier that
  mirrors across another plane is left, and `save` says so. A shape key that a group of one side masked is written
  without its mask, moving what it showed.
- Afterwards both sides are edited on their own; turn on `symmetry` where they shall stay alike.

## Selecting

| Place | How |
|---|---|
| An opening | `mesh select opening --loop a,b`: one edge of its rim, where the surface turns inside |
| An opening whose rim stops at corners | `mesh select slot --loop "a,b;c,d"`: one edge of each piece of the rim |
| An area around points | `mesh select spot --around <points> --rings 3` |
| A material | `mesh select inside --material <name>` |
| Whole parts | `mesh select all --whole` |
| Single points | `mesh select dots --points <points>` |

`--rings` is how many rows of faces come with a rim or with `--around` (4). With `--loop` the rim points are printed in
order, and the faces on both sides of the rim are selected.

A name belongs to one part. `--whole` or `--material` over several parts gives each the name `<name>.<part>`. A name is
up to 60 characters in any language, without `, / \ : * ? " < > |` and with no `.` or `-` at the beginning. Selecting a
name again, or dropping it with `--remove`, also drops its lock and the settings kept for it.

`mesh list` tells the selections, which of them are locked, and the settings kept for them. `render --region <name>`
shows one.

## Locking

A lock belongs to a selection. No command moves its points or changes the faces between them; one that would have to
changes nothing and tells the names of the locks. Unlock only what the user agrees to have changed.

- A point in two locked selections stays until both are unlocked.
- On a symmetric part a selection holds only the side that was picked, but its lock counts for both.
- Open borders are not locked, but `comb` leaves them where they are.
- Points of a vertex group named `pin` come in locked.

## Cutting an edge

`mesh cut <part> --edge <point,point>` puts a new point on an edge, half way or at `--at`; the faces beside it get one
corner more. It prints the number of the new point.

## Checking

`check [part...]` counts, for all parts or those named, bad faces (pressed flat, folded, turned over, running through
each other) and bad joins (more than two faces at an edge, faces that look opposite ways, faces that are not quads, open
borders, and on a symmetric part points and faces without a twin). In brackets is what there was when the parts came in. `mesh check` does the same for the parts of `--part` or
a `--region`. How smoothly lines run is not looked at here; `comb check` does that.

Edges that run through their own piece are a fault. Those through another piece, one that is not joined to it, are
counted apart: often pieces were put into one another, as a button into cloth.

`mesh check --against source` also tells where the mesh and its source are apart:

| Told as | What it is |
|---|---|
| `bare 1`, `bare 2`, ... | parts of the source that no face covers, the widest first |
| `off 1`, `off 2`, ... | parts of the mesh that are off the source, the furthest first |

`render --on both --marks check` shows them. They are places to look at and not faults: a part may be left out on
purpose, such as the inside of an opening.

## Saving

`save --out <file>` writes the file that was opened, of the same kind, with the changes. `export --out <file>` writes
what the folder holds as a new `.glb`, `.obj` or `.blend`. Use `export` for another format, and for a folder in which
nothing was opened. Neither writes over the file that was opened or a source; another file that exists needs
`--overwrite`.

`save` builds on the file as it was opened, so what modelique does not take in stays in it. When the file on disk was
changed since, the copy taken at `open` is used and a note says so. What could not go along is printed, such as
`lost: ... on <n> faces`.

| File | What `save` writes |
|---|---|
| `.blend` | only points moved: those points and the shape keys. Faces changed: the same mesh with other faces; a note tells of faces that had to be made anew and of modifiers that have to be bound again. New parts of `mesh new` as new objects. Selections as the color attribute `modelique_regions`, which is not read back |
| `.glb` | the file with the changed meshes; new parts of `mesh new` added. A `.glb` holds triangles, not quads |
| `.obj` | untouched parts keep their text; where only points moved, points and normals are rewritten; changed faces are written with their materials, groups, smoothing and UVs. The `.mtl` is put beside the saved file when none is there; textures are not copied, and those that will not be found are named |

- Parts that were brought in with `import` are not written by `save`; `export` writes all parts.
- After `mold fit` the fitted part is written where the source stood, in its size and turned like it.
- New faces and points may have no UV, weights or shape keys; the lines `lost:` and the notes say what and how many.
- Materials in an exported file carry their names only, not their looks.
