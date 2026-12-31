// One round of the way to the aim, on the graphics card, with the limits of `limits.rs` and `aim.rs`: what changes in
// one has to change in the other. `card.rs` puts the numbers that both share in front: NONE, KNOWN, BOXED, SUMMED,
// WIDE, FOLDED and PUSH.
//
// All points go at once, each to where the pushes on it are even, over and over (`step`), and go on a little further
// that way each time (`finish`). A limit pushes the harder the more it is missed, and what it pushed with adds up
// (`..._dual`), as for the forces in `balance.rs`.

struct Set {
  // How much further the points go on in this step.
  on: f32,
  // Which part of the way to where it belongs a point goes in a step.
  part: f32,
  // How much a cell off its place counts for a point, and how much more a limit counts that is missed by one: one of a
  // face, and one between two parts.
  hold: f32,
  stiff: f32,
  stiff_near: f32,
  // Cells: how near two parts may come.
  gap: f32,
  // How far apart they may be to join the limits, as part of how far their points may go.
  far: f32,
  // How many times edges may run through faces of their own piece.
  most: u32,
  points: u32,
  rows: u32,
  faces: u32,
  among: u32,
  // Of all that can meet: how many faces, how many edges, and how many edges with the diagonals of the quads.
  met_faces: u32,
  edges: u32,
  met_edges: u32,
  // How many pairs there is room for.
  room: u32,
  // Where in `uses` it begins what turns each face.
  turned: u32,
}
// How the place of a point follows from its row, or -1; how far it may go, with what is near; the way it goes; whether
// it lies where its piece runs through itself, and where through another; and its piece.
struct Seat { row: i32, reach: f32, tx: f32, ty: f32, tz: f32, own: u32, others: u32, piece: u32 }
// For each corner of a quad how long an arc it goes and its cell, 0 where it is not to open; for its fold (arc, cell).
struct Face { v: vec4u, arc: vec4f, cell: vec4f, fold: vec4f }
// A face with those beside it: how far it may look away from them, and whether it does already.
struct Among { face: u32, count: u32, cell: f32, allowed: f32, beside: vec4u, held: u32, a: u32, b: u32, c: u32 }
// The point of a row and its image; where its blocks, the corners it is and the pieces of its line begin and end; what
// it is pulled with, and how much it is held on its line; and an axis it cannot go along, with 1 where there is one.
struct Row {
  v: u32, twin: u32, first: u32, end: u32, use_first: u32, use_end: u32, line_first: u32, line_end: u32,
  right: vec4f, shut: vec4f,
}
// Two parts near each other: their points, with the share of each in the way between the two; the way they are apart
// and the least they have to be; what this pushes with; and its name, with how many of the points are of the first.
struct Pair { v: vec4u, share: vec4f, way: vec4f, force: f32, key: u32, a: u32, b: u32 }

@group(0) @binding(0) var<uniform> given: Set;
@group(0) @binding(1) var<storage, read> start_at: array<vec4f>; // per point as opened, with its cell
@group(0) @binding(2) var<storage, read> seat: array<Seat>;
@group(0) @binding(3) var<storage, read> face: array<Face>;
@group(0) @binding(4) var<storage, read> among: array<Among>;
@group(0) @binding(5) var<storage, read> row: array<Row>;
@group(0) @binding(6) var<storage, read> blocks: array<vec4f>; // 3 per block; the first with its column
// Per row the corners it is, as (face * 4 + corner) * 2 + (1 for the image); then per face where the next begin and
// end; and those: which among turn it, as among * 2 + (1 for one beside).
@group(0) @binding(7) var<storage, read> uses: array<u32>;
@group(0) @binding(8) var<storage, read> line: array<vec4f>; // per piece where it begins and the way it goes
@group(0) @binding(9) var<storage, read> can_meet: array<u32>; // faces, then two points for each edge
@group(0) @binding(10) var<storage, read_write> x: array<vec4f>; // the ways of the rows
@group(0) @binding(11) var<storage, read_write> began: array<vec4f>; // the same when the round began
@group(0) @binding(12) var<storage, read_write> ahead: array<vec4f>; // the same a little further on
@group(0) @binding(13) var<storage, read_write> co: array<vec4f>;
@group(0) @binding(14) var<storage, read_write> area: array<vec4f>;
@group(0) @binding(15) var<storage, read_write> push: array<vec4f>; // 3 per corner; then the next way of each row
@group(0) @binding(16) var<storage, read_write> force: array<vec4f>; // 3 per face; then per among, with its angle
@group(0) @binding(17) var<storage, read_write> turn: array<vec4f>; // 2 per among, then 1 per face
@group(0) @binding(18) var<storage, read_write> count: array<atomic<u32>>; // pairs per point; of all; then groups
@group(0) @binding(19) var<storage, read_write> pair: array<Pair>;
@group(0) @binding(20) var<storage, read_write> has: array<u32>; // the pairs of the points, as pair * 4 + which point
@group(0) @binding(21) var<storage, read_write> pair_push: array<vec4f>; // with how stiff it is
@group(0) @binding(22) var<storage, read_write> known: array<atomic<u32>>; // (name, force) from round to round
// Per point whether something is wrong there, 2 where it went back a part of its way and 3 where it stays; then whether
// anything is, how many times edges run through faces of their own piece, and whether no others may.
@group(0) @binding(23) var<storage, read_write> wrong: array<atomic<u32>>;
@group(0) @binding(24) var<storage, read_write> co_began: array<vec4f>;
// Of 32 faces each, then of 32 edges each: the least corner, with how far one of its points may go, and the greatest.
@group(0) @binding(25) var<storage, read_write> box: array<vec4f>;
@group(0) @binding(26) var<storage, read_write> has_first: array<u32>; // per point; then sums on the way there

const PI = 3.14159265358979;

fn direction(a: vec3f) -> vec3f { return a / max(length(a), 1e-20); }
fn turn_of(v: u32) -> vec3f { return vec3f(seat[v].tx, seat[v].ty, seat[v].tz); }
fn moves(v: u32) -> f32 { return select(0.0, seat[v].reach * 0.5, seat[v].row >= 0); }
fn corners(f: u32) -> u32 { return select(4u, 3u, face[f].v.w == NONE); }

// Whether these points of two parts are where such parts run through each other already.
fn tangled(v: vec4u) -> bool {
  var one = true; var own = true; var others = true;
  for (var i = 0u; i < 4u; i++) {
    if (v[i] == NONE) { continue; }
    let s = seat[v[i]];
    one = one && s.piece == seat[v.x].piece; own = own && s.own == 1u; others = others && s.others == 1u;
  }
  return select(others, own, one);
}

@compute @workgroup_size(64) fn begin(@builtin(global_invocation_id) id: vec3u) {
  let r = id.x; if (r >= given.rows) { return; }
  began[r] = x[r]; ahead[r] = x[r];
}
@compute @workgroup_size(64) fn place(@builtin(global_invocation_id) id: vec3u) {
  let v = id.x; if (v >= given.points) { return; }
  var at = start_at[v].xyz;
  if (seat[v].row >= 0) { at += turn_of(v) * ahead[seat[v].row].xyz; }
  co[v] = vec4f(at, 0.0);
}
@compute @workgroup_size(64) fn remember(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.points) { co_began[id.x] = co[id.x]; }
}
fn area_of(f: u32) -> vec3f {
  let v = face[f].v; let a = co[v.x].xyz; let b = co[v.y].xyz; let c = co[v.z].xyz;
  if (v.w == NONE) { return cross(b - a, c - a); }
  return cross(c - a, co[v.w].xyz - b);
}
@compute @workgroup_size(64) fn areas(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.faces) { area[id.x] = vec4f(area_of(id.x), 0.0); }
}

// What a limit pushes with where it is missed by `short`, and how stiff it is then.
fn pushed(so_far: f32, short: f32, stiff: f32, most: f32) -> vec2f {
  let now = so_far + stiff * short;
  return vec2f(clamp(now, 0.0, most), select(0.0, stiff, now > 0.0));
}

// The limits of a quad: no corner too wide or turned over, and not folded.
struct Pushes { force: array<vec3f, 4>, own: array<vec3f, 4>, across: array<vec3f, 4> } // xx yy zz, xy xz yz
fn add(to: ptr<function, Pushes>, ways: array<vec3f, 4>, force: f32, stiff: f32) {
  for (var j = 0u; j < 4u; j++) {
    let w = ways[j];
    (*to).force[j] += force * w; (*to).own[j] += stiff * w * w; (*to).across[j] += stiff * w.xxy * w.yzz;
  }
}
fn quad(f: u32, dual: bool) {
  let me = face[f]; let v = me.v;
  var all: Pushes;
  if (v.w != NONE) {
    let c = array<vec3f, 4>(co[v.x].xyz, co[v.y].xyz, co[v.z].xyz, co[v.w].xyz);
    let one = c[2] - c[0]; let two = c[3] - c[1];
    let whole = cross(one, two); let normal = direction(whole);
    var wide = force[f * 3u]; var over = force[f * 3u + 1u]; var fold = force[f * 3u + 2u];
    for (var i = 0u; i < 4u; i++) {
      let after = (i + 1u) % 4u; let before = (i + 3u) % 4u;
      let to_after = c[after] - c[i]; let to_before = c[before] - c[i];
      let turned = cross(to_after, to_before); let sine = dot(normal, turned); let cosine = dot(to_after, to_before);
      var angle = atan2(sine, cosine); if (angle < -PI * 0.5) { angle += 2.0 * PI; }
      let arc = me.arc[i]; let cell = me.cell[i];
      let stiff = given.stiff * given.hold / (cell * cell); let most = PUSH * given.hold / cell;
      let a = pushed(wide[i], (angle - WIDE) * arc, stiff, most);
      let b = pushed(over[i], -angle * arc, stiff, most);
      if (dual) { wide[i] = a.x; over[i] = b.x; continue; }
      if (a.y == 0.0 && b.y == 0.0) { continue; }
      let by = arc / max(sine * sine + cosine * cosine, 1e-12 * cell * cell * cell * cell);
      let at_after = by * (cosine * cross(to_before, normal) - sine * to_before);
      let at_before = by * (cosine * cross(normal, to_after) - sine * to_after);
      let lean = (turned - normal * sine) * (cosine * by / max(length(whole), 1e-6 * cell * cell));
      let first = cross(two, lean); let second = cross(lean, one);
      var ways = array<vec3f, 4>(first, second, -first, -second);
      ways[after] -= at_after; ways[before] -= at_before; ways[i] += at_after + at_before;
      add(&all, ways, a.x - b.x, a.y + b.y);
    }
    if (me.fold.x > 0.0) {
      // Over the diagonal that it is folded less over.
      var angles: array<f32, 2>; var alongs: array<vec3f, 2>; var ones: array<vec3f, 2>; var twos: array<vec3f, 2>;
      for (var k = 0u; k < 2u; k++) {
        alongs[k] = c[k + 2u] - c[k];
        ones[k] = cross(c[k + 1u] - c[k], alongs[k]); twos[k] = cross(alongs[k], c[(k + 3u) % 4u] - c[k]);
        angles[k] = atan2(dot(cross(ones[k], twos[k]), direction(alongs[k])), dot(ones[k], twos[k]));
      }
      let k = select(1u, 0u, abs(angles[0]) <= abs(angles[1]));
      let along = alongs[k]; let half_one = ones[k]; let half_two = twos[k];
      let arc = me.fold.x; let cell = me.fold.y;
      let a = pushed(fold.x, (abs(angles[k]) - FOLDED) * arc, given.stiff * given.hold / (cell * cell),
                     PUSH * given.hold / cell);
      if (dual) { fold.x = a.x; }
      else if (a.y > 0.0) {
        let least = 1e-12 * cell * cell * cell * cell;
        let long = max(length(along), 1e-6 * cell); let open = -sign(angles[k]) * arc * long;
        let at_one = half_one * (open / max(dot(half_one, half_one), least));
        let at_two = half_two * (open / max(dot(half_two, half_two), least));
        let share_one = dot(c[(k + 1u) % 4u] - c[k], along) / (long * long);
        let share_two = dot(c[(k + 3u) % 4u] - c[k], along) / (long * long);
        var ways: array<vec3f, 4>;
        ways[k] = at_one * (share_one - 1.0) + at_two * (share_two - 1.0); ways[(k + 1u) % 4u] = at_one;
        ways[(k + 2u) % 4u] = -share_one * at_one - share_two * at_two; ways[(k + 3u) % 4u] = at_two;
        add(&all, ways, a.x, a.y);
      }
    }
    if (dual) { force[f * 3u] = wide; force[f * 3u + 1u] = over; force[f * 3u + 2u] = fold; }
  }
  if (dual) { return; }
  for (var i = 0u; i < 4u; i++) {
    let at = (f * 4u + i) * 3u;
    push[at] = vec4f(all.force[i], 0.0); push[at + 1u] = vec4f(all.own[i], 0.0);
    push[at + 2u] = vec4f(all.across[i], 0.0);
  }
}
@compute @workgroup_size(64) fn quads(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.faces) { quad(id.x, false); }
}
@compute @workgroup_size(64) fn quads_dual(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.faces) { quad(id.x, true); }
}

// The limit of a face among others: not to turn over.
fn turned(k: u32, dual: bool) {
  let me = among[k]; let own = area[me.face].xyz;
  var around = vec3f(0.0);
  for (var i = 0u; i < me.count; i++) { around += direction(area[me.beside[i]].xyz); }
  let look = direction(own); let there = direction(around);
  let sine = length(cross(look, there)); let cosine = dot(look, there);
  let arc = me.cell * 0.5; let at = given.faces * 3u + k;
  let a = pushed(force[at].x, (atan2(sine, cosine) - me.allowed) * arc,
                 given.stiff * given.hold / (me.cell * me.cell),
                 select(PUSH * given.hold / me.cell, 1e30, me.held == 0u));
  if (dual) { force[at].x = a.x; return; }
  let by = arc / max(sine, 1e-3); let long = max(length(around), 1e-3); let stiff = a.y * arc * arc;
  turn[k * 2u] = vec4f((there - look * cosine) * by * a.x, stiff);
  turn[k * 2u + 1u] = vec4f((look - there * cosine) * by / long * a.x, stiff / (long * long));
}
@compute @workgroup_size(64) fn turns(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.among) { turned(id.x, false); }
}
@compute @workgroup_size(64) fn turns_dual(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.among) { turned(id.x, true); }
}
// All that turns a face: its own limit and those of the faces beside it.
@compute @workgroup_size(64) fn turn_faces(@builtin(global_invocation_id) id: vec3u) {
  let f = id.x; if (f >= given.faces) { return; }
  var all = vec4f(0.0);
  for (var i = uses[given.turned + f]; i < uses[given.turned + f + 1u]; i++) { all += turn[uses[i]]; }
  let a = area[f].xyz; let normal = direction(a); let cells = face[f].cell;
  let cell = max(min(min(cells.x, cells.y), min(cells.z, cells.w)), 1e-9);
  let size = max(length(a), 1e-2 * cell * cell);
  turn[given.among * 2u + f] = vec4f((all.xyz - normal * dot(normal, all.xyz)) / size, all.w / (size * size));
}

fn pair_pushed(i: u32) -> vec2f {
  let me = pair[i]; if (me.way.w < 0.0) { return vec2f(0.0); }
  var now = 0.0; var cell = 1e30;
  for (var j = 0u; j < 4u; j++) {
    now += me.share[j] * dot(me.way.xyz, co[me.v[j]].xyz);
    if (me.share[j] != 0.0) { cell = min(cell, start_at[me.v[j]].w); }
  }
  return pushed(me.force, me.way.w - now, given.stiff_near * given.hold / (cell * cell), 1e30);
}
fn pairs_kept() -> u32 { return min(atomicLoad(&count[given.points]), given.room); }
@compute @workgroup_size(64) fn pairs(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= pairs_kept()) { return; }
  let a = pair_pushed(id.x); pair_push[id.x] = vec4f(pair[id.x].way.xyz * a.x, a.y);
}
@compute @workgroup_size(64) fn pairs_dual(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < pairs_kept()) { pair[id.x].force = pair_pushed(id.x).x; }
}

// Each row goes towards where all that pushes on it is even, while the others stay.
@compute @workgroup_size(64) fn step(@builtin(global_invocation_id) id: vec3u) {
  let r = id.x; if (r >= given.rows) { return; }
  let me = row[r]; let here = ahead[r].xyz;
  var f = me.right.xyz; var own = vec3f(0.0); var off = vec3f(0.0); // xx yy zz, xy xz yz
  for (var i = me.first; i < me.end; i++) {
    let a = blocks[i * 3u]; let b = blocks[i * 3u + 1u]; let c = blocks[i * 3u + 2u];
    let column = bitcast<u32>(a.w); let there = ahead[column].xyz;
    f -= vec3f(dot(a.xyz, there), dot(b.xyz, there), dot(c.xyz, there));
    if (column == r) { own = vec3f(a.x, b.y, c.z); off = vec3f(a.y, a.z, b.z); }
  }
  for (var i = me.use_first; i < me.use_end; i++) {
    let image = (uses[i] & 1u) == 1u; let corner = uses[i] >> 1u; let g = corner / 4u; let k = corner % 4u;
    let way = select(vec3f(1.0), turn_of(me.twin), image);
    f += way * push[corner * 3u].xyz; own += push[corner * 3u + 1u].xyz;
    off += push[corner * 3u + 2u].xyz * way.xxy * way.yzz;
    let t = turn[given.among * 2u + g];
    if (t.w > 0.0) {
      let n = corners(g); let v = face[g].v;
      let across = co[v[(k + 1u) % n]].xyz - co[v[(k + n - 1u) % n]].xyz;
      f += way * cross(across, t.xyz); own += vec3f(4.0 * t.w * dot(across, across));
    }
  }
  for (var side = 0u; side < 2u; side++) {
    let v = select(me.v, me.twin, side == 1u); if (v == NONE) { break; }
    let way = select(vec3f(1.0), turn_of(v), side == 1u);
    for (var i = has_first[v]; i < has_first[v + 1u]; i++) {
      let at = has[i] >> 2u; let a = pair_push[at]; if (a.w == 0.0) { continue; }
      let share = pair[at].share[has[i] & 3u]; let along = way * pair[at].way.xyz * share;
      f += way * a.xyz * share; own += a.w * along * along; off += a.w * along.xxy * along.yzz;
    }
  }
  if (me.line_first != NONE) {
    let at = start_at[me.v].xyz + here; var least = 1e30; var nearest = at; var along = vec3f(0.0);
    for (var i = me.line_first; i < me.line_end; i++) {
      let start = line[i * 2u].xyz; let way = line[i * 2u + 1u].xyz;
      let on = start + way * clamp(dot(at - start, way) / max(dot(way, way), 1e-30), 0.0, 1.0);
      if (distance(on, at) < least) { least = distance(on, at); nearest = on; along = direction(way); }
    }
    let weight = me.right.w; let way = nearest - at;
    f += weight * (way - along * dot(along, way));
    own += weight * (1.0 - along * along); off -= weight * along.xxy * along.yzz;
  }
  if (me.shut.w > 0.0) {
    let open = 1.0 - me.shut.xyz; f *= open; off *= open.xxy * open.yzz;
    own = own * open + me.shut.xyz * max(own.x, max(own.y, own.z));
  }
  // What the row's own block makes of the push.
  let by = 1.0 / max(own.x + own.y + own.z, 1e-30); own = own * by + vec3f(1e-6); off *= by; f *= by;
  let one = vec3f(own.y * own.z - off.z * off.z, off.y * off.z - off.x * own.z, off.x * off.z - off.y * own.y);
  let two = vec3f(one.y, own.x * own.z - off.y * off.y, off.x * off.y - own.x * off.z);
  let three = vec3f(one.z, two.z, own.x * own.y - off.x * off.x);
  let whole = own.x * one.x + off.x * one.y + off.y * one.z;
  var go = given.part * vec3f(dot(one, f), dot(two, f), dot(three, f)) / whole;
  if (!(dot(go, go) < 1e10)) { go = vec3f(0.0); }
  // No further than where it was looked for what is near.
  let far = seat[me.v].reach * 0.5; let way = here + go - began[r].xyz; let long = length(way);
  push[given.faces * 12u + r] = vec4f(began[r].xyz + way * min(1.0, far / max(long, 1e-30)), 0.0);
}
@compute @workgroup_size(64) fn finish(@builtin(global_invocation_id) id: vec3u) {
  let r = id.x; if (r >= given.rows) { return; }
  let to = push[given.faces * 12u + r].xyz;
  ahead[r] = vec4f(to + given.on * (to - x[r].xyz), 0.0); x[r] = vec4f(to, 0.0);
}

// What is near what.
@compute @workgroup_size(64) fn clear(@builtin(global_invocation_id) id: vec3u) {
  if (id.x <= given.points) { atomicStore(&count[id.x], 0u); }
}
fn face_boxes() -> u32 { return (given.met_faces + BOXED - 1u) / BOXED; }
fn edge_boxes() -> u32 { return (given.met_edges + BOXED - 1u) / BOXED; }
fn edge_at(e: u32) -> vec2u {
  let at = given.met_faces + e * 2u; return vec2u(can_meet[at], can_meet[at + 1u]);
}
@compute @workgroup_size(64) fn boxes(@builtin(global_invocation_id) id: vec3u) {
  let b = id.x; if (b >= face_boxes() + edge_boxes()) { return; }
  var low = vec3f(1e30); var high = vec3f(-1e30); var far = 0.0;
  for (var i = 0u; i < BOXED; i++) {
    var v = vec4u(NONE);
    if (b < face_boxes()) {
      if (b * BOXED + i < given.met_faces) { v = face[can_meet[b * BOXED + i]].v; }
    } else {
      let e = (b - face_boxes()) * BOXED + i;
      if (e < given.met_edges) { v = vec4u(edge_at(e), NONE, NONE); }
    }
    for (var k = 0u; k < 4u; k++) {
      if (v[k] == NONE) { continue; }
      low = min(low, co[v[k]].xyz); high = max(high, co[v[k]].xyz); far = max(far, moves(v[k]));
    }
  }
  box[b * 2u] = vec4f(low, far); box[b * 2u + 1u] = vec4f(high, 0.0);
}
fn apart(low: vec3f, high: vec3f, other_low: vec3f, other_high: vec3f, by: f32) -> bool {
  return any(high < other_low - by) || any(low > other_high + by);
}
fn mixed(name: vec4u, kind: u32) -> u32 {
  var h = 2166136261u ^ kind;
  h = (h ^ name.x) * 16777619u; h = (h ^ (h >> 15u) ^ name.y) * 2246822519u;
  h = (h ^ (h >> 13u) ^ name.z) * 3266489917u; h = (h ^ (h >> 16u) ^ name.w) * 16777619u;
  return h ^ (h >> 15u);
}
// The shares of the corners in the place on a triangle nearest to a point.
fn on_triangle(a: vec3f, b: vec3f, c: vec3f, q: vec3f) -> vec3f {
  let ab = b - a; let ac = c - a; let aq = q - a;
  let aa = dot(ab, ab); let bb = dot(ac, ac); let m = dot(ab, ac); let u = dot(ab, aq); let v = dot(ac, aq);
  let whole = aa * bb - m * m;
  if (whole > 1e-9 * aa * bb) {
    let s = (u * bb - v * m) / whole; let t = (v * aa - u * m) / whole;
    if (s >= 0.0 && t >= 0.0 && s + t <= 1.0) { return vec3f(1.0 - s - t, s, t); }
  }
  let bc = c - b;
  let s = clamp(u / max(aa, 1e-30), 0.0, 1.0); let t = clamp(v / max(bb, 1e-30), 0.0, 1.0);
  let w = clamp(dot(q - b, bc) / max(dot(bc, bc), 1e-30), 0.0, 1.0);
  let to_ab = distance(q, a + ab * s); let to_ac = distance(q, a + ac * t); let to_bc = distance(q, b + bc * w);
  if (to_ab <= to_ac && to_ab <= to_bc) { return vec3f(1.0 - s, s, 0.0); }
  if (to_ac <= to_bc) { return vec3f(1.0 - t, 0.0, t); }
  return vec3f(0.0, 1.0 - w, w);
}
// How far along each of two edges the places are where they are nearest.
fn on_edges(a: vec3f, b: vec3f, c: vec3f, d: vec3f) -> vec2f {
  let one = b - a; let two = d - c; let start = a - c;
  let aa = max(dot(one, one), 1e-24); let bb = max(dot(two, two), 1e-24);
  let m = dot(one, two); let g = dot(one, start); let h = dot(two, start); let whole = aa * bb - m * m;
  var t = 0.5; if (whole > 1e-9 * aa * bb) { t = clamp((m * h - g * bb) / whole, 0.0, 1.0); }
  var u = (m * t + h) / bb;
  if (u < 0.0 || u > 1.0) { u = clamp(u, 0.0, 1.0); t = clamp((m * u - g) / aa, 0.0, 1.0); }
  return vec2f(t, u);
}
// How far from each other two parts were at first.
fn before(v: vec4u, own: u32) -> f32 {
  let a = start_at[v.x].xyz; let b = start_at[v.y].xyz; let c = start_at[v.z].xyz; let d = start_at[v.w].xyz;
  if (own == 1u) { let s = on_triangle(b, c, d, a); return distance(a, b * s.x + c * s.y + d * s.z); }
  let on = on_edges(a, b, c, d); return distance(mix(a, b, on.x), mix(c, d, on.y));
}
// A pair of parts that are nearest at `one` and `two`; the first `own` of its points are of the first part.
fn near(v: vec4u, own: u32, share: vec4f, one: vec3f, two: vec3f) {
  let way = one - two; let long = length(way);
  var far_one = 0.0; var far_two = 0.0; var cell = 1e30;
  for (var i = 0u; i < 4u; i++) {
    if (i < own) { far_one = max(far_one, moves(v[i])); } else { far_two = max(far_two, moves(v[i])); }
    if (share[i] != 0.0) { cell = min(cell, start_at[v[i]].w); }
  }
  let far = far_one + far_two;
  if (far == 0.0 || long < 1e-5 * cell || long > far || tangled(v)) { return; }
  let least = min(given.gap * cell, min(0.5 * before(v, own), long));
  if (long > least + given.far * far) { return; }
  let at = atomicAdd(&count[given.points], 1u); if (at >= given.room) { return; }
  let key = (mixed(v, own) & 0xfffffff8u) | 4u;
  var force = 0.0; var slot = (key >> 3u) % KNOWN;
  for (var i = 0u; i < 32u; i++) {
    let there = atomicLoad(&known[slot * 2u]);
    if (there == key) { force = bitcast<f32>(atomicLoad(&known[slot * 2u + 1u])); }
    if (there == key || there == 0u) { break; }
    slot = (slot + 1u) % KNOWN;
  }
  pair[at] = Pair(v, share, vec4f(way / long, least), force, key, 0u, 0u);
  for (var i = 0u; i < 4u; i++) {
    if (seat[v[i]].row >= 0 && share[i] != 0.0) { atomicAdd(&count[v[i]], 1u); }
  }
}
fn near_triangle(v: u32, i: vec3u) {
  let a = co[i.x].xyz; let b = co[i.y].xyz; let c = co[i.z].xyz; let q = co[v].xyz;
  let s = on_triangle(a, b, c, q);
  near(vec4u(v, i), 1u, vec4f(1.0, -s), q, a * s.x + b * s.y + c * s.z);
}
// A quad has two triangles with either diagonal.
fn triangle(k: u32) -> vec3u {
  if (k == 0u) { return vec3u(0u, 1u, 2u); } if (k == 1u) { return vec3u(0u, 2u, 3u); }
  if (k == 2u) { return vec3u(0u, 1u, 3u); } return vec3u(1u, 2u, 3u);
}
fn triangles(f: u32) -> u32 { return select(4u, 1u, face[f].v.w == NONE); }
fn span(v: vec4u, low: ptr<function, vec3f>, high: ptr<function, vec3f>) -> f32 {
  var far = 0.0; *low = vec3f(1e30); *high = vec3f(-1e30);
  for (var i = 0u; i < 4u; i++) {
    if (v[i] == NONE) { continue; }
    let c = co[v[i]].xyz; *low = min(*low, c); *high = max(*high, c); far = max(far, moves(v[i]));
  }
  return far;
}
@compute @workgroup_size(16) fn near_faces(@builtin(global_invocation_id) id: vec3u) {
  let v = id.x; if (v >= given.points || seat[v].reach == 0.0) { return; }
  let q = co[v].xyz; let own = moves(v); var low: vec3f; var high: vec3f;
  for (var b = 0u; b < face_boxes(); b++) {
    if (apart(q, q, box[b * 2u].xyz, box[b * 2u + 1u].xyz, own + box[b * 2u].w)) { continue; }
    for (var i = b * BOXED; i < min(b * BOXED + BOXED, given.met_faces); i++) {
      let f = can_meet[i]; let w = face[f].v; let far = own + span(w, &low, &high);
      if (far == 0.0 || any(w == vec4u(v)) || apart(q, q, low, high, far)) { continue; }
      for (var k = 0u; k < triangles(f); k++) {
        let t = triangle(k); near_triangle(v, vec3u(w[t.x], w[t.y], w[t.z]));
      }
    }
  }
}
@compute @workgroup_size(16) fn near_edges(@builtin(global_invocation_id) id: vec3u) {
  let e = id.x; if (e >= given.edges) { return; }
  let v = edge_at(e); let a = co[v.x].xyz; let b = co[v.y].xyz;
  var low: vec3f; var high: vec3f; let own = span(vec4u(v, NONE, NONE), &low, &high);
  var other_low: vec3f; var other_high: vec3f;
  for (var k = (e + 1u) / BOXED; k < edge_boxes(); k++) {
    let at = (face_boxes() + k) * 2u;
    if (apart(low, high, box[at].xyz, box[at + 1u].xyz, own + box[at].w)) { continue; }
    for (var i = max(k * BOXED, e + 1u); i < min(k * BOXED + BOXED, given.met_edges); i++) {
      let w = edge_at(i); let far = own + span(vec4u(w, NONE, NONE), &other_low, &other_high);
      if (far == 0.0 || any(w == v.xx) || any(w == v.yy) || apart(low, high, other_low, other_high, far)) { continue; }
      let c = co[w.x].xyz; let d = co[w.y].xyz; let on = on_edges(a, b, c, d); let t = on.x; let u = on.y;
      near(vec4u(v, w), 2u, vec4f(1.0 - t, t, u - 1.0, -u), a + (b - a) * t, c + (d - c) * u);
    }
  }
}
// How many groups go through all pairs.
@compute @workgroup_size(1) fn pair_groups() {
  atomicStore(&count[given.points + 1u], (pairs_kept() + 63u) / 64u);
  atomicStore(&count[given.points + 2u], 1u); atomicStore(&count[given.points + 3u], 1u);
}

// Room for the pairs of each point, one after another.
@compute @workgroup_size(16) fn sum_some(@builtin(global_invocation_id) id: vec3u) {
  let start = id.x * SUMMED; if (start >= given.points) { return; }
  var sum = 0u; for (var v = start; v < min(start + SUMMED, given.points); v++) { sum += atomicLoad(&count[v]); }
  has_first[given.points + 1u + id.x] = sum;
}
@compute @workgroup_size(1) fn sum_all() {
  var sum = 0u;
  for (var k = 0u; k * SUMMED < given.points; k++) {
    let own = has_first[given.points + 1u + k]; has_first[given.points + 1u + k] = sum; sum += own;
  }
  has_first[given.points] = sum;
}
@compute @workgroup_size(16) fn firsts(@builtin(global_invocation_id) id: vec3u) {
  let start = id.x * SUMMED; if (start >= given.points) { return; }
  var sum = has_first[given.points + 1u + id.x];
  for (var v = start; v < min(start + SUMMED, given.points); v++) { has_first[v] = sum; sum += atomicLoad(&count[v]); }
}
@compute @workgroup_size(64) fn fill(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= pairs_kept()) { return; }
  let me = pair[id.x];
  for (var i = 0u; i < 4u; i++) {
    let v = me.v[i];
    if (seat[v].row >= 0 && me.share[i] != 0.0) { has[has_first[v] + atomicAdd(&wrong[v], 1u)] = id.x * 4u + i; }
  }
}
// The same order every time, whichever was found first: sums of rounded numbers depend on it.
fn after(a: vec2u, b: vec2u) -> bool {
  if (a.x != b.x) { return a.x > b.x; }
  let c = pair[a.y >> 2u].v; let d = pair[b.y >> 2u].v;
  for (var i = 0u; i < 4u; i++) { if (c[i] != d[i]) { return c[i] > d[i]; } }
  return false;
}
fn keyed(e: u32) -> vec2u { return vec2u(pair[e >> 2u].key, e); }
@compute @workgroup_size(16) fn ordered(@builtin(global_invocation_id) id: vec3u) {
  let v = id.x; if (v >= given.points) { return; }
  let at = has_first[v]; let n = has_first[v + 1u] - at;
  for (var gap = select(1u, select(10u, 57u, n > 200u), n > 20u); gap > 0u;
       gap = select(select(0u, 1u, gap > 1u), 10u, gap > 10u)) {
    for (var i = gap; i < n; i++) {
      let own = keyed(has[at + i]); var j = i;
      while (j >= gap) {
        let other = has[at + j - gap]; if (!after(keyed(other), own)) { break; }
        has[at + j] = other; j -= gap;
      }
      has[at + j] = own.y;
    }
  }
}

// What the pairs pushed with, for the next round.
@compute @workgroup_size(64) fn forget(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < KNOWN) { atomicStore(&known[id.x * 2u], 0u); atomicStore(&known[id.x * 2u + 1u], 0u); }
}
@compute @workgroup_size(64) fn know(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= pairs_kept() || pair[id.x].force <= 0.0) { return; }
  let key = pair[id.x].key; var slot = (key >> 3u) % KNOWN;
  for (var i = 0u; i < 40u; i++) {
    let was = atomicCompareExchangeWeak(&known[slot * 2u], 0u, key);
    if (was.exchanged || was.old_value == key) {
      atomicMax(&known[slot * 2u + 1u], bitcast<u32>(pair[id.x].force)); return;
    }
    if (was.old_value != 0u) { slot = (slot + 1u) % KNOWN; }
  }
}

// What went wrong: edges that run through a face that they did not run through before, and faces turned over.
@compute @workgroup_size(64) fn right(@builtin(global_invocation_id) id: vec3u) {
  if (id.x <= given.points + 1u) { atomicStore(&wrong[id.x], 0u); }
}
@compute @workgroup_size(1) fn calm() {
  atomicStore(&wrong[given.points], 0u); atomicStore(&wrong[given.points + 1u], 0u);
}
fn mark(v: u32) { atomicStore(&wrong[v], 1u); atomicStore(&wrong[given.points], 1u); }
fn mark_all(v: vec4u) { for (var i = 0u; i < 4u; i++) { if (v[i] != NONE) { mark(v[i]); } } }
fn pierces(p: vec3f, q: vec3f, a: vec3f, b: vec3f, c: vec3f) -> bool {
  let way = q - p; let one = b - a; let two = c - a; let side = cross(way, two); let whole = dot(one, side);
  if (abs(whole) <= 1e-7 * length(way) * length(one) * length(two)) { return false; }
  let start = p - a; let turned = cross(start, one);
  let u = dot(start, side) / whole; let v = dot(way, turned) / whole; let t = dot(two, turned) / whole;
  return t > 0.0 && t < 1.0 && u >= 0.0 && v >= 0.0 && u + v <= 1.0;
}
@compute @workgroup_size(16) fn through(@builtin(global_invocation_id) id: vec3u) {
  let e = id.x; if (e >= given.edges) { return; }
  let v = edge_at(e); let p = co[v.x].xyz; let q = co[v.y].xyz; let low = min(p, q); let high = max(p, q);
  let goes = seat[v.x].row >= 0 || seat[v.y].row >= 0;
  var other_low: vec3f; var other_high: vec3f;
  for (var b = 0u; b < face_boxes(); b++) {
    if (apart(low, high, box[b * 2u].xyz, box[b * 2u + 1u].xyz, 0.0)) { continue; }
    for (var i = b * BOXED; i < min(b * BOXED + BOXED, given.met_faces); i++) {
      let f = can_meet[i]; let w = face[f].v; let far = span(w, &other_low, &other_high);
      if (apart(low, high, other_low, other_high, 0.0) || (any(w == v.xxxx) && any(w == v.yyyy))) { continue; }
      if (!goes && far == 0.0) { continue; }
      var now = false; var was = false;
      for (var k = 0u; k < triangles(f); k++) {
        let t = triangle(k); let c = vec3u(w[t.x], w[t.y], w[t.z]);
        if (any(c == v.xxx) || any(c == v.yyy)) { continue; }
        now = now || pierces(p, q, co[c.x].xyz, co[c.y].xyz, co[c.z].xyz);
        was = was || pierces(co_began[v.x].xyz, co_began[v.y].xyz, co_began[c.x].xyz, co_began[c.y].xyz,
                             co_began[c.z].xyz);
      }
      if (!now) { continue; }
      // In a tangle others may meet instead, as long as a piece does not run through itself more for it.
      let own = seat[v.x].piece == seat[w.x].piece;
      if (own) { atomicAdd(&wrong[given.points + 1u], 1u); }
      let may = tangled(vec4u(v, w.xy)) && tangled(vec4u(v, w.zw))
        && !(own && atomicLoad(&wrong[given.points + 2u]) == 1u);
      if (!was && !may) { mark(v.x); mark(v.y); mark_all(w); }
    }
  }
}
@compute @workgroup_size(1) fn judge() {
  if (atomicLoad(&wrong[given.points + 1u]) > given.most) {
    atomicStore(&wrong[given.points + 2u], 1u); atomicStore(&wrong[given.points], 1u);
  }
}
fn turned_by(k: u32) -> f32 {
  let me = among[k]; let own = area_of(me.face); var around = vec3f(0.0);
  for (var i = 0u; i < me.count; i++) { around += direction(area_of(me.beside[i])); }
  return atan2(length(cross(own, around)), dot(own, around));
}
@compute @workgroup_size(64) fn look(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.among) { force[given.faces * 3u + id.x].y = turned_by(id.x); }
}
@compute @workgroup_size(64) fn over(@builtin(global_invocation_id) id: vec3u) {
  let k = id.x; if (k >= given.among) { return; }
  let me = among[k];
  if (turned_by(k) <= max(me.allowed + 0.015, force[given.faces * 3u + k].y + 1e-3)) { return; }
  mark_all(face[me.face].v);
  for (var i = 0u; i < me.count; i++) { mark_all(face[me.beside[i]].v); }
}
// The points of what is wrong go back: half of their way, or all of it.
fn go_back(r: u32, share: f32, now: u32) {
  let v = row[r].v; let twin = row[r].twin;
  var is_wrong = atomicLoad(&wrong[v]) == 1u;
  if (twin != NONE) { is_wrong = is_wrong || atomicLoad(&wrong[twin]) == 1u; }
  if (is_wrong) {
    x[r] = vec4f(mix(x[r].xyz, began[r].xyz, share), 0.0);
    atomicStore(&wrong[v], now); if (twin != NONE) { atomicStore(&wrong[twin], now); }
  }
  ahead[r] = x[r];
}
@compute @workgroup_size(64) fn halve(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.rows) { go_back(id.x, 0.5, 2u); }
}
@compute @workgroup_size(64) fn stay(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.rows) { go_back(id.x, 1.0, 3u); }
}
// Where something is still wrong at the end, all go back.
@compute @workgroup_size(64) fn stay_all(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.rows && atomicLoad(&wrong[given.points]) == 1u) { x[id.x] = began[id.x]; }
}
@compute @workgroup_size(1) fn allow() { atomicStore(&wrong[given.points + 2u], 0u); }
@compute @workgroup_size(64) fn settle(@builtin(global_invocation_id) id: vec3u) {
  if (id.x < given.rows) { ahead[id.x] = x[id.x]; }
}
// Pairs whose points met keep twice as far from each other, up to where they were when the round began.
@compute @workgroup_size(64) fn firmer(@builtin(global_invocation_id) id: vec3u) {
  if (id.x >= pairs_kept()) { return; }
  let me = pair[id.x]; var met = false; var far = 0.0;
  for (var i = 0u; i < 4u; i++) {
    met = met || (me.share[i] != 0.0 && atomicLoad(&wrong[me.v[i]]) != 0u);
    far += me.share[i] * dot(me.way.xyz, co_began[me.v[i]].xyz);
  }
  if (met) { pair[id.x].way.w = max(me.way.w, min(2.0 * me.way.w, 0.9 * far)); }
}
