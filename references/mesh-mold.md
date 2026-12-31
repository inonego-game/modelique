# mesh mold: changing a shape by named points

`mold` knows named points on a shape, such as the end of a spout. You say roughly where they are by pixels of a
picture; a sheet of rules says how each is found exactly and what else moves when it is moved. With them `mold`

- **measures** a shape,
- **moves** a point or a rim, and the surface around it goes along as smoothly as it can, and
- **fits** the mesh on another model of the same kind: the faces stay, the shape becomes that of the other model.

```
modelique mesh mold mark [--rules <file>] [--view <name>] [--at "<point>=<x>,<y> ..."] [--front <way>] [--drop <names>]
modelique mesh mold measure [--against <file>]
modelique mesh mold move <point> (--by <way>=<n>,... | --to <share> | --scale <n>) [--alone]
modelique mesh mold fit
```

All change the folder and take `--state`, except `measure`. All take `--part <name,...>` where the model has several
parts and no selection says which; `move` and `fit` take `--one-side`.

It moves points and never adds or removes a face. Any mesh will do; it need not be made of quads.

## What it has to be told

| What | How | If it is wrong |
|---|---|---|
| **Which points there are** | `--rules`, given once: a sheet for this kind of model, see [The rules](#the-rules). Say in its first lines which points to pick | names that the rules do not have are refused |
| **Roughly where they are** | `--view` with the name of a picture, and `--at` with pixels of it | a point is searched for close to its pixel only, so it lands on the wrong bulge, or nothing is found |
| **What stays in one piece** | the rules name such places and find them by the points. A selection of the same name takes the place of what they find | a place that was not found is bent, or left behind |

## Order of work: changing a shape

1. `open` the file. The front has to be right (`mesh front`), as front, up and side are told from it.
2. `render --views side --name side` and look at the picture. Read the pixels of the points in the middle off it, and
   `mark`.
3. `render --views front --name front`, and `mark` the points beside the middle. Leave out what you do not need.
4. `render --marks mold --views side,front`: **look whether every point is where its name says**. Mark the wrong ones
   again; the others stay.
5. `measure`.
6. `move` one point, then look at it from the side, from the front and from between (`--yaw 35`), with
   `--outline last` (the shape before in red). Not right: `undo`, and move it by less or more.
7. When all is done, `check`, and for a quad mesh `comb tidy` where cells got uneven. Then `save`.

Each changing command takes the state number of the answer before it.

```
modelique open model.obj --into w
modelique render --views side --name side --work w
modelique mesh mold mark --rules points.txt --view side --at "tip=212,404 belly=262,462 foot=300,574 ridge=236,470" --work w --state 1
modelique render --views front --name front --work w
modelique mesh mold mark --view front --at "open_in=500,392 open_out=618,380 open_top=560,350 open_bottom=560,428" --work w --state 2
modelique render --marks mold --views side,front --name marks --work w

modelique mesh mold measure --work w
modelique mesh mold move foot --by front=0.05,up=-0.03 --work w --state 3
modelique render --plain --outline last --views side --name after --work w
modelique save --out model_new.obj --work w
```

A small point is easier to hit in a larger picture (`--size 1800`) or close up (`--center`, `--zoom`); the pixels of
any picture of the folder can be given. The picture has to be drawn after the last change of the shape.

## Order of work: fitting another model

The mesh keeps its faces and takes the shape of the source. Both have to be marked, with the same rules.

1. `open` the file and set the model it shall look like with `mesh source`.
2. Mark the mesh as above, with all points and lines that the sheet asks for to fit.
3. Draw the source with `render --on source`, and mark it in these pictures; `mark` knows from the picture which of the
   two is meant. Where the source looks another way than the mesh, give its front with the first of them:
   `--front +x`. All pictures are turned from the front of the mesh until `fit`, so for such a source find the `--yaw`
   that shows its side and its front.
4. Look at the points of both: `render --marks mold` and `render --on source --marks mold`. **All depends on these.**
   Names are on one side only, so turn it with `--yaw` until you see them.
5. `mesh unlock` what is locked, `pin` included: `fit` moves every point.
6. `fit`, then look with `render --compare`, from the front, the side and close up on each opening. Where the mesh has
   too few faces for a shape of the source, `undo`, put rows in and `fit` again:
   [mesh-knit.md](mesh-knit.md#rows-and-mold-fit).
7. `mesh lock` what `fit` names, and only then `comb tidy`, first around the openings, then the whole. This also opens
   faces that are pressed flat or folded after `fit`. Name with `--loose` what the source has not or what looks another
   way there, such as the inside of an opening, and the locked part that sticks out; give the corners of openings with
   `--breaks`. [mesh-comb.md](mesh-comb.md) tells how to choose them.
8. `check`. Where it still names faces or edges, take a small place around each,
   `mesh select spot --around <point> --rings 4`, and `comb tidy --region spot` with the same `--loose` and `--breaks`:
   in a large region a small fault may stay.
9. `save`. A fitted part is written where the source stood, in its size and turned like it.

Pixels are those of your pictures, and letters stand for point numbers of your mesh:

```
modelique open model.obj --source other.glb --into w
modelique render --views side --name side --work w
modelique mesh mold mark --rules points.txt --view side --at "tip=212,404 belly=262,462 foot=300,574" --work w --state 2
modelique render --on source --views side --name other_side --work w
modelique mesh mold mark --view other_side --at "tip=198,420 belly=247,479 foot=281,590" --work w --state 3
modelique render --views front --name front --work w
modelique mesh mold mark --view front --at "open_in=500,392" --work w --state 4

modelique mesh mold fit --work w --state 5
modelique render --compare --work w
modelique mesh lock handle --work w --state 6

modelique mesh select opening --loop a,b --work w --state 7
modelique mesh select opening_inside --material <name> --work w --state 8
modelique mesh select all --around 0 --rings 999 --work w --state 9
modelique mesh comb tidy --region opening --loose opening_inside,handle --breaks c,d --work w --state 10
modelique mesh comb tidy --region all --loose opening_inside,handle --breaks c,d --work w --state 11
modelique save --out other_mesh.obj --work w
```

(`handle` stands for a selection that `fit` named; where it named none, leave that line and name out.)

- During the work the source stands where the mesh is, so that both can be drawn over each other. `undo` puts it back.
- An opening that is closed on the source, such as a shut lid, is no obstacle: it goes along with the skin around it.
- A piece that sticks out and is much larger or smaller on one of the two may be found with a few faces too many or
  too few. Look at it with `render --region <name>`; if so, `undo`, `mesh select <name>` it on the mesh, and `fit`
  again. A selection you made is taken as it is.

| `fit` says | Meaning |
|---|---|
| `<n> of <m> points met the surface; the faces are <c> cells from it on average` | a cell is an edge of the mesh; a face that is further off than one counts as one. 0.1 is close; at more than 0.3 look where it is off, often at a point that is marked wrong |
| `<name>: <n> points go as one part; its marked places end <u> units off` | the piece was turned and sized as a whole. Over 0.1 its marks on the two do not mean the same places |
| `<name>: <point> is not marked ..., so it is put on like the skin around it` | mark it if the piece should keep its form |
| `<name>: <n> rows at <m> points` | the rows of faces beside these lines were laid out evenly |
| `no row of edges goes around <rim> where its ends are marked` | nothing was changed. An end lies beside the edge of the opening: pick the four again |
| `the mesh was fitted before ...` | fitting starts from the mesh as it is. `undo` the earlier one, change the marks and `fit` once |
| `<name>: closed on the source or not marked there, so it goes along with the skin around it` | right for a shut opening; otherwise mark it on the source |
| `marked on only one of the two, so left out` | these points did nothing |
| `in an opening on one of the two and beside it on the other, so left out` | right where an opening is much larger on one of the two; the rest holds the skin there |
| `selected as <names>; before evening out the mesh keep them` | do so, or `comb tidy` takes their form away |
| `<n> points stopped more than 0.5 cells short of their place` | the rest is in place; look at the named points with `render --compare`. Often the mesh has things there that the source has not room for, or a point near these is marked in the wrong place |
| `worse:` | faces pressed flat or folded. `comb tidy` opens most of them, first in all, then in a small place around what `check` still names |

## Marking

- All lengths are in **units**: the distance between the two points that the rules name for it. Take two that are about
  **a third of the height of the shape** apart, such as the tip of a spout and the belly below it, not two far ends.
  What `mold` looks at by itself is fixed in units: a point is searched for within 0.13 of its picked place, and a move
  reaches about 1.1 along the surface. With a unit as long as the whole shape, a pick slides to a larger bulge nearby
  and one `move` drags most of the shape along. Both points are picked ones that need no other, `far` or `here`. Mark
  them first; until then no other point is taken.
- Points in the middle are best picked from the side, where the outline shows them; those beside it from the front.
- One side is enough. On a symmetric mesh the other side is its mirror image. Otherwise each point is searched for on
  both sides, and `mark` tells how much the two sides differ.
- The plane in the middle is that of the symmetry, or it is found from the shape, also when that is a little tilted.
  Marking one of the two points of the unit again finds it anew.
- A line is picked by several places along it, in order: `edge=450,486/466,484/480,488`. Three to six are enough, more
  where it bends. An end close to the middle is put on it.
- A point of the mesh can be given by its number, without a picture: `foot=#1204`.
- `--drop ridge,opening` forgets what was picked, on the mesh and on the source. The two points of the unit stay
  needed: mark them anew instead of dropping them.
- The picked places are kept, not the points found. So the points are found anew whenever the shape changes, and no
  error adds up.
- A rim is picked by its four ends, right on the edge where the surface turns inside.
- Where the surface goes almost straight back, such as on top of a rim, a pixel more or less is a large step in depth.
  Draw such a place with `--zoom`, pick there, and look at it from the side with `--marks mold`. A line that lies too
  deep makes faces go through each other.

| `mark` says | Meaning |
|---|---|
| `found <n>: ...` | the points that are known now, also those found from others |
| `still to pick, if they are needed` | points that need a pixel; what follows them stays as it is until then |
| `the picked place is <n> units off the surface` | the pixel missed; look at the picture |
| `<a> comes before <b> ...`, `are at the same place` | two picks are mixed up or too close. Pick them again, or leave one out with `--drop`. After a `move` that went too far, `undo` it instead |
| `<name>: picked just past the edge, so it was put on it ...` | the pixel was beside what stands out or in a gap, on what lies behind it. Nothing to do, unless it is the edge of something else |
| `<name>: ..., so it is left out` | there is no such place on that shape. Nothing to do; the other points are used |
| `there is hardly a hollow here` | the point was found, but the shape does not say clearly where |
| `the two sides differ by <n> units` | how well the plane in the middle fits; over 0.02 the shape itself is uneven |

## Measuring

`measure` prints for the points of a `ratio` the share of the way from one end to the other, and how far before the
straight line between them the point is (behind it with a minus); for each rim how wide and high it is; and for every
point how far to the front and up it is from the first point of the unit, and how far out from the middle if there is
one on each side.

`--against <file>` compares the shares with a range for each, from lines `<point> <low> <high>`. Such a file is yours to
make: measure a few models that look right.

A unit is always as long as the two points are apart now. After one of them moved, all other numbers change with it.

## Moving

| Option | Effect |
|---|---|
| `--by front=0.05,up=-0.03` | go that way, in units; `front`, `back`, `up`, `down`, `out` (away from the middle) and `in` |
| `--to 0.51` | lie at this share of its `ratio`, as `measure` prints it |
| `--scale 1.2` | make a rim larger around its center, together with what is in it; `--by` may be given too |
| `--alone` | nothing follows, whatever the rules say: only this point goes |

- 0.02 units are just seen, 0.05 is a clear change, 0.15 another model. For `--scale` 1.05 is just seen, 1.15 clear and
  1.3 another model.
- One point is told at a time. What the rules say follows it goes along, all other points stay where they are, and
  further than about one unit away nothing moves but what hangs on what did.
- So move the ends first and what lies between them after that. What the rules say follows an end goes along with it;
  `--alone` leaves it.
- Points beside the middle move on both sides.
- A thin strip goes along with what it hangs on, all the way to its end. With a named point on it, it bends to where
  that goes. To have the end stay, pick a point there too.
- Pieces that hang on nothing go along with the surface nearest to them. A small one, such as a button, keeps its form.
- Locked points stay. When what is to move is locked, nothing is changed and the locks are named. After `fit` and
  `comb tidy`, `unlock` what goes along, such as the rows around a rim, or what moves folds against them.
- What the mesh lies on goes along, so `comb tidy` keeps the new form. A source that the mesh does not lie on stays as
  it is, and `comb` holds nothing on it. `move` says which it was.
- A piece that goes along with one point keeps its form when that point moves. When another point on it or beside it is
  moved by itself it bends.
- The change is always applied, as far as it goes without the mesh running through itself. Judge it, and use `undo`.

| `move` says | Meaning |
|---|---|
| `the named ones by` | how far each point went, on the first side; what followed is in the list too |
| `not where they were told to go, in units: <point> by <n>` | the point went another way than it was told, or not as far; the lines below it mostly say why |
| `<n> points go with <point> as they are` | a piece that was kept whole |
| `stay, as they are locked` | what lies there cannot go as told. `undo`, `mesh unlock <name>`, and move again |
| `the surface swells` | a named point close by stays where it is, so the surface between the two is pushed out. `undo`, and move the other one or less |
| `<point> stays, as <other>, which it follows, is not known` | mark the other if it should follow |
| `not all points are found any more: ...` | the shape has no such place now, as where two bulges became one. The other points go on as before. Mark it again, `--drop` it, or `undo` |
| `<n> points stopped more than 0.5 cells short of their place` | `move` does not let the mesh run through itself or turn faces over where it did not before. Something is in the way there: move that too, or this one less |
| `<point> is now found <n> units from where it was moved to` | on the new shape something else stands out more there; look at it |
| `worse:` | faces that got bad, with the points to look at |

## The rules

A sheet is a text file with one rule per line; `#` begins a remark. The words mean the same for any kind of model, and
the names are free. `mark --rules` takes a new sheet at any time; places that were picked for names it still has stay.

| Line | Meaning |
|---|---|
| `unit a b` | all lengths are measured by the distance of these two |
| `line middle` | the points after this lie on the outline in the middle, and those after `line none` beside it. Without `line middle` the shape has no middle and every point is there once |
| `point n far <way>` | the furthest that way near the picked place: `front`, `back`, `up`, `down`, `out`, `in`, or several with commas |
| `point n bump a b` | the bulge near the picked place on the outline between a and b. More than one between the same two are listed in the order from a to b |
| `point n hollow a b` | the deepest place between a and b; not picked |
| `point n cross a b` | as far to the side as a, as high as b; not picked |
| `point n outline a [gap n]` | as high as a, where the surface seen from the front ends at the side, or goes back steeply and then levels off; not picked. Gaps up to that wide do not count where they begin less than half a unit out |
| `point n here` | just where it was picked |
| `point n edge` | where it was picked; just past the edge of what stands out there, on that edge instead of on what lies behind it. For places on an outline |
| `center n up a b ... [front c d ...]` | a place inside, in the middle: as high as a, b ... are on average, and as far to the front as c, d ... are, or half way through the shape |
| `point n ray c <side>,<up>` | where one leaves the shape going out from the center c, by degrees from the front to the side and up; not picked |
| `rim n a b c d [seen <way>]` | the edge of an opening, from the end nearest to the middle, the furthest one, the highest and the lowest; seen from the front, or from that way (`seen up`: from above). A rim is there on each side of the middle; one that goes across it needs rules without `line middle` |
| `curve n here` | a line that is picked by places along it |
| `curve n rim r inner` | the edge of the rim r itself |
| `curve n rim r outer` | the edge of the skin around it, where the rim has a thickness. Give it where the source has one, so that both edges come out clean |
| `curve n edge a b` | the line beside a on the side of b, square to it, where the surface bends down into the gap between them, or in the depth of a groove without one; not picked |
| `follow n between a b` | goes along as if fastened to the line from a to b: moved, turned and stretched with it |
| `follow n with a` | goes just as a does |
| `whole n with p` | the piece named n goes with the point or rim p and keeps its form. With a rim, it is what lies in the opening |
| `whole n with p between a b ...` | the same, and it is what lies between these points and hides behind it |
| `whole n fit a b c d ...` | for `fit`: what sticks out between these four or more points around its root is put in place as one piece |
| `rows n from a b k [keep j]` | for `fit`: the k rows of faces beside the lines a and b are laid out evenly, and the first j of them selected as n |
| `ratio a b : c d ...` | `measure` tells at what share of the way from a to b these are, and `move --to` puts them there |

A small sheet, for a shape with one opening on each side:

```
# from the side: tip belly foot ridge.  from the front: open_in open_out open_top open_bottom
unit   tip belly
line   middle
point  tip        far front
point  foot       far front,down
point  belly      here
point  ridge      bump tip foot
point  groove     hollow tip ridge
line   none
rim    opening    open_in open_out open_top open_bottom
point  side_tip   outline tip
follow ridge      between tip foot
follow groove     between tip ridge
curve  open_edge  rim opening inner
whole  inside     with opening
ratio  tip foot : groove ridge
```

A point without `follow` stays when another is moved. In `follow`, `cross`, `ratio` and `whole` a rim stands for its
center; a rim itself follows nothing.

## Limits

- `fit` needs two models of one kind, with the same things at about the same places. It knows no other shapes than what
  the mesh can bend to.
- It moves what is there. A shut slot that is to open wide or a new fold needs new faces.
- Strong moves press cells together on one side and stretch them on the other. `comb tidy` evens that out up to a
  point; from some 0.3 units on the layout itself no longer fits.
- What is found depends on the shape near the pixel. On a rough scan a bump may be found on a grain; mark it again a
  little beside it.
- Edges that were closed by touching, such as a cover that lies on a ball, may gape or cut in a little after a change of
  size. Look close up.
