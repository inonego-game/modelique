# mesh knit: making faces from a plan, and adding and removing rows

`knit` makes quads on the surface of a source. You write down which lines and areas there shall be and pick their
points in pictures; the program works out how many cells everything gets, lays the points on the source and joins them.
It also closes gaps in a mesh that is there already, and changes its rows of faces: see
[More or fewer rows](#more-or-fewer-rows), [A row along a line](#a-row-along-a-line) and, for a mesh that is put on
another model, [Rows and `mold fit`](#rows-and-mold-fit).

```
modelique mesh knit load <file>
modelique mesh knit plan
modelique mesh knit mark --view <name> --at '<name>=<x>,<y> ...'
modelique mesh knit fill [--again <names>]
modelique mesh knit set <line>=<n> ...
modelique mesh knit add <line> ...
```

`plan` only looks; the others change the folder and take `--state`. All take `--part <name,...>` where the model has
several parts and no selection says which, and `--one-side`.

Where there is a finished topology for the same kind of thing, `mold fit` is less work and gives a better flow.

## What it has to be told

The program does not decide where lines go. Three things only you can know:

| What | How | If it is wrong |
|---|---|---|
| **The plan**: which points, lines and areas there are and how they meet | a text file, read with `knit load` | the faces flow the wrong way; this is what decides how good the result is |
| **The places** of its points | `knit mark` in pictures of the source | a line runs beside where it should. Draw the plan on the source before filling |
| **What may not be evened out**: seams, hems, rims, the ridges and valleys of folds | `mesh lock` the line by its name before `comb` | `comb` smooths them away |

## The plan

```
faces  3000
point  neck nape hem_front   middle
line   neckline   neck shoulder nape
line   side       armpit hem_side   count 8
line   hem_line   hem_side hem_front
line   sleeve_end cut
line   cuff_end   cut
line   strap_end  cut
point  s1 s2 s3 s4   on strap_end
region front      neck* shoulder* armpit hem_side* hem_front*
region pocket     c1 c2 c3 c4   finer 2
region strap_cap  s1 s2 s3 s4
band   cuff       sleeve_end cuff_end   rows 2
band   hem        hem_line   rows 1   width 0.02
```

One row for each thing. `#` followed by a space begins a comment. Names have letters, digits and `_`, and mean nothing
to the program.

| Row | Meaning | Options |
|---|---|---|
| `faces n` | how many faces all of the plan shall have, both halves together. Gives the size of a cell | |
| `point a b ...` | needed only for the options; other rows name points as well | `middle`: between the two halves. `on <line>`: somewhere on that line |
| `line name a b c` | a line through these points, rounded; between only two points it goes straight along the surface. It may turn sharply at a point with a `*` | `count n`: how many cells it has. `closed`: back to the first point |
| `line name cut` | all the way around a sleeve, a strap, a finger: where a plane cuts the source | `count n`: all around |
| `region name a b c d` | an area with four sides. With more than four points around it, a `*` marks the four corners | `finer x`: cells smaller by this factor |
| `band name one two` | between two lines, both closed or both open | `rows n`: how many rows of faces |
| `band name line` | from a line so far to one side | `width x` in units of the model, `rows n`, `toward <point>`: the side where that point is |

- A side of a region runs along a line that has both of its points, and straight along the surface where there is
  none. So a line needs a row only for a name, a count, a round course or a cut.
- Two areas that name the same two points share that side, and there is no seam.
- The other side of a band with one line is a line too, `hem.end`, and the point across from `hem_side` there is
  `hem_side.hem`. Both can be used in further rows. Without `toward` it goes to the side that has no faces and no parts.
- A line that is cut has no points, so put some `on` it to use it for a region: a region with four points of a cut
  closes the end of a strap or a finger.
- A line that is round, such as an armhole, takes about eight points. With four it bulges between them.
- Poles are where the points of the plan are: a point where three or five lines meet becomes one. Nowhere else.

On a symmetric mesh write one half. Areas end at the middle, and points there are `middle`; a line between two of them
stays in the middle, and one that ends there goes across it without a kink. A cut around both halves has an even count.

Reading a plan takes the place of the one before. It is kept also when it does not work out yet.

### Beside faces that are there

`#12` is the point 12 of the mesh, wherever a point can stand. This closes a gap, or goes on from a finished part:

```
region gap   #735 #740 #1135 #1130
line   rim   #335 #369
```

A side between two such points follows the open border between them. A line of the mesh has to go straight on between
the points that are named, so name those where it turns. Around a ring there are two ways between two points: the one
that is clearly shorter counts, and where neither is, both are shown and nothing is done. With such points `faces` may
be left out; cells are then as wide as the ones there.

## Order of work

1. `mesh new <name> --source <model>` for an empty part, or `open` the mesh to go on with `--source <model>`. Where both
   halves shall be alike, turn `symmetry` on now. Draw the source from the front, the back and the side.
2. Write the plan and read it with `knit load`. It tells what is to be marked.
3. `knit mark` in one picture after the other, then look at the points and lines on the source. A few are usually off;
   mark these again.
4. `knit plan` tells how many cells everything will get. Change counts or `finer` there, before there are faces.
5. `knit fill`, and look at it from all sides.
6. `mesh lock` the lines that have to stay, then tidy the selection `knit` with `comb`. It holds all faces that were
   made.
7. `mesh check --against source` finds what is still bare.

```
modelique mesh new jacket --source scan.glb --into w
modelique symmetry x jacket --work w --state 2
modelique render --on source --views front --name front --work w
modelique render --on source --views side --name side --work w
modelique mesh knit load jacket.txt --work w --state 3
modelique mesh knit mark --view front --at "neck=512,140 shoulder=640,180 cuff_end=700,560/760,590" --work w --state 4
modelique mesh knit mark --view side --at "armpit=430,300" --work w --state 5
modelique render --on source --marks knit --work w
modelique mesh knit plan --work w
modelique mesh knit fill --work w --state 6
modelique render --on both --work w
modelique mesh lock neckline,hem_line --work w --state 7
modelique mesh comb tidy --region knit --work w --state 8
modelique mesh check --against source --work w
modelique export --out jacket_low.obj --work w
```

A folder that was begun with `mesh new` alone is written with `export`; in a folder where a file was opened, `save`
adds the new part to it.

A part of the plan is filled as soon as all its points are marked, so a large plan can be done piece by piece. Mark the
points of the neighbors first all the same: what is marked is counted together, and then it fits together. The first
`fill` also sets the size of the cells, by what is marked then: `faces` counts for that alone, and later parts come on
top.

## Marking

- `--view` is the name of a picture that `render` drew, `--at` its pixels. Draw it with `--on source`; where the plan
  lies on the mesh itself, `--on mesh` is right.
- For a line that is cut, pick two places with the piece between them, one on each side of it: `cuff_end=700,560/760,590`.
  The plane goes along the line of sight, so look straight at the side of the piece.
- For a point that is `middle` or `on` a line, a place close by is enough. It is put onto it.
- Points of the other half are taken over as their images, and it says so.
- Beside a thin rim, pick a little below its edge and not on it. A line that runs right on the edge gets places on the
  outside, on top and on the inside in turn, and comes out jagged.

## Clothes of several sheets

- Make every sheet of cloth on its own, in a folder of its own, from a source that holds only that sheet. What lies
  below others cannot be marked otherwise. Put them together afterwards.
- Let the rows run along the folds, from where the cloth hangs down to its hem, with a line on each ridge and in each
  valley. Lock these before `comb`.
- Where the cloth has a ledge, let two regions meet at it or make two sheets. Faces that go over it flatten it.
- Look first for places where the source is torn although it is one cloth, and for small loose pieces. Both leave gaps
  later that look like mistakes of the plan.
- `knit` does not know which of two sheets lies outside, and with wide cells they can run through each other. `check`
  counts that only within one folder, and many sources run through themselves as well: compare with the source before
  mending.

## Changing what is made

Marking a point anew does not change faces that are there; the program tells which areas use it. Make them anew then:

```
modelique mesh knit mark --view front --at "shoulder=648,176" --work w --state 8
modelique mesh knit fill --again shoulder --work w --state 9
```

`--again` takes regions, bands, lines and points; for the latter two it means all areas that use them. What `comb` did
to these areas is lost. All others keep their points. A locked one is refused.

## More or fewer rows

`set` gives lines that have faces another number of cells. Use it where a finished topology has too few rows for a
shape, such as rings around a thick rim, or more than are needed; what was filled from a plan can be changed the same
way.

```
line   rim_rings   #335 #369
line   front       #335 #172
```

```
modelique mesh knit load rows.txt --work w --state 1
modelique render --marks knit --work w
modelique mesh knit set rim_rings=6 front=7 --work w --state 2
modelique render --compare --work w
modelique mesh comb tidy --region knit --work w --state 3
```

1. Write a line **across** the rows to be changed. `knit plan` tells how many cells it has now. The lines of a plan
   that was filled can be named as they are; for the rows of a band, write a line across it.
2. Look with `--marks knit` whether it is where you mean it.
3. `set` all lines that belong together at once: then no row is used that spoils the count of another one.
4. Look, and tidy the selection `knit` with `comb`. It holds the faces that were changed.

A row cannot end between quads. So it is split or taken out **all along**: a ring around an opening ends where it
began, but a row beside a small bulge in front can go over the top and down the whole back. `set` tells which other
lines of the plan got another count by it. Look at the whole mesh, not only at the place that was meant. Where a row
shall not go that far, put one [along a line](#a-row-along-a-line) instead.

| | More cells | Fewer cells |
|---|---|---|
| Which row | the one through the widest cell of the line; for several, all that are wider than the halves of those before | the one through the narrowest cell, of those that can go |
| Where its points are | in the middle, then out onto the curve of the points before and after, as far as nothing runs into another | both sides meet in the middle. A point that the plan names stays where it is |
| Flow | no pole comes or goes | the same; a row that would change one is left alone, and the next is taken |
| All other points | stay. Only the two beside a new point give way a little where there is no room | stay |

- All other points keep their numbers. New points get new ones.
- Both halves of a symmetric mesh are changed alike. A line that goes across the middle can change by two cells at
  once.
- A row that would have to split an edge between two locked points, or bring two of them together, is left alone. If
  another row crosses the line, that one is used, and it says so; if none does, nothing is changed and the names of the
  locks are told. Where one of two points is locked, they meet at that one.
- A row that ends at a triangle is left alone as well.
- The plan is kept in step: its counts, its `rows` and its point numbers are changed with the mesh.
- To take it back use `undo`. Setting the old number again gives the same joins, but the points beside it have moved.

A file of such lines can be kept for a topology that is used again. `mold fit` keeps the point numbers, so the lines
hold for all models that the mesh was put on, as long as their faces were not changed. A mesh with the same faces from
another file can have other numbers, also when it has as many points. A line may then go somewhere else without an
error, so look at all of them with `render --marks knit` before you use them.

## A row along a line

`add` puts one row of faces in along a line. The line may turn, so the row can go around a place and come back. Use it
where only one place needs more, and `set` would send the row over all of the mesh.

```
line   loop   #154 #162 #195 #1287 #1279   closed
```

```
modelique mesh knit load rows.txt --work w --state 1
modelique render --marks knit --work w
modelique mesh knit add loop --work w --state 2
modelique render --compare --work w
modelique mesh comb tidy --region knit --work w --state 3
```

Write the line **where the new row shall be**, not across it: down one side of the place, around, and up the other.
Name the points where it turns, and end with `closed`. It can also go from one open border to another. Lines of a plan
that was filled can be named as they are.

| | |
|---|---|
| Where it may end | where it began, or at an open border. A row that ends inside the mesh would need a triangle, so such a line is refused, with the point where it ends |
| Poles | where the line turns: three edges meet inside of the turn, five outside. They can be seen there, so turn where the surface is flat or hidden. Nowhere else |
| Width | the new cells and those on both sides of them share the room that was there |
| All other points | stay. Only those of the line part to both sides |
| Selections, materials | the new faces belong to what those on the **left** of the line belong to, seen from outside in the order it is written. Write the points the other way around for the other side |
| Halves | both are changed alike. A line on one half that ends in the middle goes on across it. A line along the middle is refused, as nothing would be left in the middle; take the one beside it |
| Locks | a line with a locked point is refused, with the name of the lock |

- For two rows name the line twice, `knit add loop loop`. Several lines are taken one after the other.
- A row that turns inside of an area leaves it without straight rows and columns. `knit plan` then tells only its
  number of faces. `fill --again` makes such an area as the plan has it, without the row; where the sides no longer
  fit, it names the areas to make again with it.
- Corners that are pressed flat are common right beside a turn; `comb` opens them.
- Where a row went in, other lines of the plan may turn at points they do not name, and it says which can no longer be
  followed. Read the new points from a picture and write these lines anew. Two loops that turn at the same point leave
  six edges there and a dent; let one of them turn a face further on.

## Rows and `mold fit`

`mold fit` takes every point to the surface of the source. Points that `set` and `add` put in later go onto the curve
of their neighbors, not onto the source, and those beside them are pushed off it a little. So it counts when a row goes
in:

| Where faces are missing | Put the rows in | Why |
|---|---|---|
| a place that the topology has too few faces for, such as a wide bulge | **before** `fit`, with `add` around it | then `fit` lays the new points on the source as well |
| between the rows that the rules of `mold` count from a marked line | **after** `fit`, with `set` | the rules count rows of the mesh. With more of them, others are taken for these, and the shape gets worse |

- First fit without new rows, and look at it beside the source: only that shows where faces are missing. Then `undo`
  back to before `fit`.
- What was marked for `mold` stays marked when rows go in.
- To split the row between two points and no other, write a line of just that one cell. A longer line takes its widest
  cell, which is often the one next to the place that was meant.
- Rows make a shape follow better that is there. An opening that the topology has not, such as a hole, does not come
  from them.

## When the counts do not fit

Quads need as many cells on one side of a region as on the side across. Areas made one after the other can end up with
counts that nothing fits between. Then nothing is changed, and it tells which areas to make again, with the fewest
faces first:

```
error: between needs as many cells on each side as on the one across, which cannot be with the side of front (8 cells), the side of back (9 cells)
any of these lets it fit:
  modelique mesh knit fill --again front
  modelique mesh knit fill --again back
```

Where it is counts of the plan that do not fit, it names these; change one there and read the plan again.

`finer`, and every `count`, goes on along the rows into the areas beside, since a row cannot end in the middle of
quads. `knit plan` lists those that grew by `finer`. To stop it, write regions there that lead the lines back out
again.

## What `fill` keeps

| Kept | How |
|---|---|
| Quads only | each face has four corners, and holes are only where the plan has an open side |
| Counts | those of the plan, of lines that have faces already, and `finer`; what all others have to give way is shared out evenly |
| Points and faces that were there | a line with faces keeps its points, so what comes later joins without a gap, also after `comb` |
| The right side | faces look the way the source does, or the way the faces beside them do |
| Folded cloth | places are only put onto parts of the source that look the same way, so not onto the inside of thin cloth |

Up to 500,000 faces are made at once. What takes more is refused before anything is made, with how many it would be.

The size of a cell is kept from the first `fill` on. With another number after `faces` it is found anew for what is
filled next; faces that are there stay.

Names of areas and lines become selections, for `render --region`, `mesh lock` and `comb`. They follow every change.

Faces that are made where there was none have no UVs, and their points no weights and no shape keys. Where faces take
the place of others, as with `fill --again` and with rows that are put in, they are taken from what was there, as far as
it lies close. `save` says what is left without them.

## Reading the report

| Line | Meaning |
|---|---|
| `n faces are made by now; the plan asks for m` | with few cells across, the number goes in steps and may be some percent off |
| `still to mark` | these points have no place yet; the areas that need them wait |
| `the source is open there, so the line does not close` | a cut met the edge of the source and became an open line |
| `there is room on both sides` | say with `toward <point>` where the band goes |
| `lines go on beyond what is finer` | these areas got more cells as well |
| `the border goes two ways from #a to #b` | name a point between them to choose |
| `some points are gone; those in the plan were changed with them` | after rows were taken out |
| `the same rows cross other lines of the plan` | after `set` and `add`: these lines have another count now too |
| `Poles where it turns` | after `add`: the points there, and how many edges meet at each |
| `a narrower row was not taken out`, `a wider row was not split` | after `set`: another row was used, and why |
| `nothing was changed: ... can have n cells at most` | no more rows can be split or taken out. Below are the reasons |
| `worse: faces pressed flat` | common beside sharp corners of a region; `comb` opens them |
| `worse: faces folded`, `turned over`, `edges through their own piece` | look there. Often a point is off, a band goes back over its neighbor, or the cells are wider than what they shall follow |
| `worse: edges through another piece` | the faces lie in a piece that is not joined to them; no fault where that is meant |

## Limits

- The flow is not smoothed across the sides of regions; `comb` does that. It leaves open borders where they are, so
  fill both sides of a border before tidying.
- What the source does not have cannot be made: the inside of a hem, a hole through it. Cells that are wider than a
  fold cannot show it.
- `width` along a line that turns tightly can press rows together. Pick the outer line by hand there.
- Cells much smaller than the triangles of a coarse source follow its corners, and some faces fold there. `comb` mostly
  opens them.
- Folds that are about as wide as a cell only last with a line along each ridge and each valley, locked before `comb`.
  Give the areas between them two cells or more; with one the fold is a flat facet.
- `finer` beside very wide cells folds some faces as well; tidy it with `comb`, or grade it with a region between.
- Something that is hidden in every picture cannot be marked.
- A hem that is rolled up tighter than a cell is wide gets corners.
- `set` has no way to end a row where you want it to end; `add` has. Rows that are taken out in tight places can leave
  faces that run through each other; `comb` mostly opens them.
