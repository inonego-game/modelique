# BLOCK_HEADER_BEGIN =======================================================================
# File    : blend.py
# Updated : 2026-12-31
#
# # Description
# The part that runs inside Blender: it reads the mesh objects of a .blend as arrays, writes changed
# meshes back into such a file, and makes a new file of a model.
#
# # Notes and constraints
# blend.rs starts it once for a command, with a folder. It then takes one request after another: a line
# on its input names a folder inside that one, where the request is in request.json and the arrays of
# part <i> in part_<i>.npz; the answer, or the reason for refusing, goes to reply.json there, and a
# line of its own says when it is done. It ends when its input does. Z is up and lengths are
# Blender's units times the scale of the request. A shape key moves each point by what it adds to the
# key it is relative to, times its weight in the vertex group that masks the key; its value is where
# Blender shows it, 0 for a muted one. A transform with shear, which a part cannot say, is read as
# two parts, one above the other, so that the mesh keeps its own numbers. Constraints are not applied.
# ========================================================================= BLOCK_HEADER_END

import json
import os
import sys
import traceback

import bmesh
import bpy
import numpy as np
from mathutils import Matrix, Vector

# The color attribute that save writes the selections into, and the color of a face in none. It is not read back.
COLORS = "modelique_regions"
BARE = (170, 160, 152)

# The property that holds the values of each kind of attribute, how many numbers one has and their type.
KINDS = {
    "FLOAT": ("value", 1, np.float32),
    "INT": ("value", 1, np.int32),
    "INT8": ("value", 1, np.int32),
    "BOOLEAN": ("value", 1, bool),
    "FLOAT2": ("vector", 2, np.float32),
    "INT32_2D": ("value", 2, np.int32),
    "FLOAT_VECTOR": ("vector", 3, np.float32),
    "FLOAT_COLOR": ("color", 4, np.float32),
    "BYTE_COLOR": ("color_srgb", 4, np.float32),
    "QUATERNION": ("value", 4, np.float32),
}
IDS = {f"{kind}_{what}" for kind in ("point", "face") for what in ("id", "check", "origin")}
# The line that says that reply.json is written, among all that Blender prints.
DONE = "modelique: done"
# Attributes that are read as something of their own.
OWN = {"position", "material_index", "sharp_face", "uv_seam", "custom_normal"} | IDS
# The kinds of object that have a shape and are no mesh.
SHAPED = {"CURVE", "CURVES", "SURFACE", "FONT", "META", "POINTCLOUD", "VOLUME", "GREASEPENCIL"}
# How far a column of a matrix may be from what a move, a turn and a size make of it, as a part of its length.
SHEARED = 1e-5


class Refused(Exception):
    pass


def get(items, prop, width, kind):
    out = np.empty(len(items) * width, kind)
    items.foreach_get(prop, out)
    return out.reshape(-1, width) if width > 1 else out


def put(items, prop, values, kind):
    items.foreach_set(prop, np.ascontiguousarray(values, dtype=kind).ravel())


# region: UV

# Between the programs (0, 0) is the top left of a picture and V runs down; Blender has V up.
ONE = np.float32(1)


def flipped(uv):
    out = np.array(uv, np.float32).reshape(-1, 2)
    out[:, 1] = ONE - out[:, 1]
    return out


# endregion: UV


# region: ids

def check_of(ids):
    """Goes with each id. Blender copies or mixes both, and a mixed pair no longer fits."""
    return ((np.asarray(ids, dtype=np.uint64) * 2654435761 >> 8) & 0x7FFFFF).astype(np.int32)


def positions(me, kind):
    if kind == "point":
        return get(me.vertices, "co", 3, np.float32)
    return get(me.polygons, "center", 3, np.float32)


def read_ids(me, kind):
    """The number of each element. Copied, mixed and new elements get new ones; of several copies, the one that moved
    least from where it was written keeps the number."""
    where = positions(me, kind).reshape(-1, 3)
    kept = np.full(len(where), -1, dtype=np.int64)
    names = [f"{kind}_{what}" for what in ("id", "check", "origin")]
    if all(name in me.attributes for name in names):
        ids = get(me.attributes[names[0]].data, "value", 1, np.int32)
        checks = get(me.attributes[names[1]].data, "value", 1, np.int32)
        written = get(me.attributes[names[2]].data, "vector", 3, np.float32)
        valid = np.nonzero((ids > 0) & (check_of(ids) == checks))[0]
        moved = np.linalg.norm(where - written, axis=1)
        first = {}
        for i in valid[np.argsort(moved[valid], kind="stable")]:
            first.setdefault(int(ids[i]), i)
        for value, i in first.items():
            kept[i] = value - 1
    fresh = np.nonzero(kept < 0)[0]
    start = int(kept.max(initial=-1)) + 1
    kept[fresh] = np.arange(start, start + len(fresh))
    return kept


def write_ids(me, g):
    for kind, domain in (("point", "POINT"), ("face", "FACE")):
        ids = g[f"{kind}_id"].astype(np.int64) + 1
        values = {"id": (ids, "INT"), "check": (check_of(ids), "INT"), "origin": (positions(me, kind), "FLOAT_VECTOR")}
        for what, (data, data_type) in values.items():
            name = f"{kind}_{what}"
            layer = me.attributes.get(name) or me.attributes.new(name, data_type, domain)
            put(layer.data, KINDS[data_type][0], data, KINDS[data_type][2])

# endregion: ids


# region: files

def open_file(request):
    """Open the file the work folder keeps. While the original is still the same, that one is opened instead, so that
    the paths it has beside itself still fit."""
    path = request["file"]
    try:
        # Scripts inside the file are not run, whatever was opened before in this run.
        bpy.ops.wm.open_mainfile(filepath=path, use_scripts=False)
    except RuntimeError as error:
        raise Refused(str(error).strip().removeprefix("Error: ")) from error
    # A file saved in edit mode keeps the mesh in the edit buffer; read and write the real data.
    active = bpy.context.view_layer.objects.active
    if active and active.mode != "OBJECT":
        bpy.ops.object.mode_set(mode="OBJECT")


def save_file(out, remap=True):
    try:
        bpy.ops.wm.save_as_mainfile(filepath=out, copy=True, relative_remap=remap)
    except RuntimeError as error:
        raise Refused(str(error).strip().removeprefix("Error: ")) from error

def lead_from(home, out):
    """For a copy that stands elsewhere than the file did: the paths that led from beside the file lead there still."""
    there = os.path.dirname(out)
    kinds = ("images", "libraries", "sounds", "movieclips", "fonts", "cache_files", "volumes", "texts")
    for data in (data for kind in kinds for data in getattr(bpy.data, kind)):
        path = data.filepath
        if not path.startswith("//"):
            continue
        full = os.path.normpath(os.path.join(home, path[2:]))
        try:
            data.filepath = bpy.path.relpath(full, start=there)
        except ValueError:
            # On another drive no relative path leads there.
            data.filepath = full

# endregion: files


# region: reading

def depth(obj):
    return 0 if obj.parent is None else 1 + depth(obj.parent)


def local(obj):
    if obj.parent is None:
        return obj.matrix_basis
    if obj.parent_type == "OBJECT":
        return obj.matrix_parent_inverse @ obj.matrix_basis
    # Held by a bone or by points: only where it stands says where it is under its parent.
    return obj.parent.matrix_world.inverted_safe() @ obj.matrix_world


def apart(matrix):
    """A matrix as a move, a turn and a size. Where it is sheared, which those cannot say, it is two of them, the
    first above the second: a turn, a size along the turned axes and a turn again."""
    location, rotation, size = matrix.decompose()
    wanted = np.array(matrix.to_3x3(), np.float64)
    made = np.array(Matrix.LocRotScale(location, rotation, size).to_3x3(), np.float64)
    near = SHEARED * np.linalg.norm(wanted, axis=0) + 1e-12
    if np.all(np.linalg.norm(wanted - made, axis=0) <= near):
        return [(location, rotation, size)]
    first, sizes, second = np.linalg.svd(wanted)
    # A turn mirrors nothing: what does goes into the size.
    for side, axis in ((first, (slice(None), 2)), (second, (2, slice(None)))):
        if np.linalg.det(side) < 0:
            side[axis] *= -1
            sizes[2] *= -1
    turn = lambda rows: Matrix(rows.tolist()).to_quaternion()
    return [(location, turn(first), Vector(sizes.tolist())), (Vector(), turn(second), Vector((1, 1, 1)))]


def place(move, scale):
    location, rotation, size = move
    return {"translation": [location.x * scale, location.y * scale, location.z * scale],
            "rotation": [rotation.x, rotation.y, rotation.z, rotation.w], "scale": [size.x, size.y, size.z]}


def above_name(name, taken):
    """A name for the part above a sheared object that no object has, short enough for any Blender."""
    stem = name.encode()[:52].decode(errors="ignore") + ".shear"
    names = (stem if not number else f"{stem}.{number:03}" for number in range(len(taken) + 1000))
    return next(found for found in names if found not in taken)


def relative_of(shape_keys, key):
    """The key that `key` is an addition to."""
    return key.relative_key if shape_keys.use_relative else shape_keys.key_blocks[0]


def value_of(shape_keys, key):
    """How much of `key` Blender shows: none of a muted one, and absolute keys do not go by their values."""
    return key.value if shape_keys.use_relative and not key.mute else 0.0


def weighted(me):
    """Whether the mesh holds weights, which may all be empty. Ask before asking a point for its groups, which makes a
    mesh hold them."""
    edit = bmesh.new()
    edit.from_mesh(me)
    out = edit.verts.layers.deform.active is not None
    edit.free()
    return out


def masks(obj):
    """By the name of each shape key that a vertex group masks, the share of it that each point gets. A key that is not
    listed moves every point in full, which Blender also does where it does not find the group and in a mesh without
    weights."""
    me = obj.data
    keys = me.shape_keys
    if not keys or not keys.use_relative:
        return {}
    named = {key.name: obj.vertex_groups[key.vertex_group].index
             for key in keys.key_blocks if key.vertex_group in obj.vertex_groups}
    if not named or not weighted(me):
        return {}
    weights = {group: np.zeros(len(me.vertices), np.float32) for group in named.values()}
    for vertex in me.vertices:
        for element in vertex.groups:
            if element.group in weights:
                weights[element.group][vertex.index] = element.weight
    return {name: weights[group] for name, group in named.items()}


def shown(offset, mask):
    """What of the offset of a key Blender shows."""
    return offset if mask is None else offset * mask[:, None]


def show_held():
    """Blender works out where a bone or a vertex holds an object only for what the view layer shows, so those are
    shown in the file as it is open, which reading does not save."""
    held = [obj for obj in bpy.data.objects if obj.parent and obj.parent_type != "OBJECT"]
    if held:
        shown = bpy.data.collections.new("modelique shown")
        bpy.context.scene.collection.children.link(shown)
        for obj in held:
            while obj is not None:
                if obj not in set(shown.objects):
                    shown.objects.link(obj)
                    obj.hide_viewport = False
                obj = obj.parent
    bpy.context.view_layer.update()


def as_read(values, data_type):
    """Values of an attribute as the model holds them."""
    if data_type == "BYTE_COLOR":
        return np.round(values * 255).astype(np.uint8)
    if KINDS[data_type][2] == np.int32:
        return values.astype(np.int64)
    return values


def read_mesh(obj, scale, spec):
    me = obj.data
    out = {}
    out["co"] = get(me.vertices, "co", 3, np.float32).astype(np.float64).reshape(-1, 3) * scale
    out["corners"] = get(me.loops, "vertex_index", 1, np.int64)
    out["ends"] = np.cumsum(get(me.polygons, "loop_total", 1, np.int64))
    out["edges"] = get(me.edges, "vertices", 2, np.int64).reshape(-1, 2)
    out["seam"] = get(me.edges, "use_seam", 1, bool)
    out["slot"] = get(me.polygons, "material_index", 1, np.int64)
    out["smooth"] = get(me.polygons, "use_smooth", 1, bool)
    out["point_id"] = read_ids(me, "point")
    out["face_id"] = read_ids(me, "face")

    spec["uvs"] = [layer.name for layer in me.uv_layers]
    for i, layer in enumerate(me.uv_layers):
        out[f"uv_{i}"] = flipped(get(layer.data, "uv", 2, np.float32))

    spec["custom"] = me.has_custom_normals
    out["normal"] = get(me.corner_normals, "vector", 3, np.float32).reshape(-1, 3)

    spec["attributes"] = []
    skip = OWN | {COLORS} | {layer.name for layer in me.uv_layers}
    for attribute in me.attributes:
        if attribute.name in skip or attribute.name.startswith(".") or attribute.data_type not in KINDS:
            continue
        prop, width, kind = KINDS[attribute.data_type]
        out[f"attr_{len(spec['attributes'])}"] = as_read(get(attribute.data, prop, width, kind), attribute.data_type)
        spec["attributes"].append(
            {"name": attribute.name, "domain": attribute.domain, "width": width, "kind": attribute.data_type})

    spec["groups"] = [group.name for group in obj.vertex_groups]
    if spec["groups"]:
        holds = weighted(me)
        rows = [[(g.group, g.weight) for g in v.groups if g.group < len(spec["groups"])] if holds else []
                for v in me.vertices]
        width = max([len(row) for row in rows] + [1])
        joints = np.full((len(rows), width), -1, dtype=np.int64)
        weights = np.zeros((len(rows), width), dtype=np.float32)
        for i, row in enumerate(rows):
            for k, (group, weight) in enumerate(row):
                joints[i, k], weights[i, k] = group, weight
        out["joints"], out["weights"] = joints, weights

    spec["shapes"], spec["values"], masked = [], [], masks(obj)
    spec["masked"] = list(masked)
    if me.shape_keys:
        for key in me.shape_keys.key_blocks[1:]:
            base = relative_of(me.shape_keys, key)
            offset = (get(key.data, "co", 3, np.float32) - get(base.data, "co", 3, np.float32)).reshape(-1, 3)
            out[f"shape_{len(spec['shapes'])}"] = shown(offset, masked.get(key.name)) * np.float32(scale)
            spec["shapes"].append(key.name)
            spec["values"].append(value_of(me.shape_keys, key))
    return out


def read(request, folder):
    open_file(request)
    show_held()
    scale = request["scale"]
    meshes, linked = [], []
    for obj in bpy.data.objects:
        if obj.type == "MESH":
            (linked if obj.data.library or obj.library else meshes).append(obj)
    wanted = set()
    for obj in meshes:
        while obj is not None:
            wanted.add(obj)
            obj = obj.parent
    order = sorted(wanted, key=lambda o: (depth(o), o.name))

    # `left_out` is what a new file of the model does not have as this one does; it is said again when one is written.
    parts, notes, left_out, at = [], [], [], {}
    for obj in order:
        moves = apart(local(obj))
        parent = at.get(obj.parent, -1)
        if len(moves) > 1:
            above = above_name(obj.name, bpy.data.objects)
            parts.append({"name": above, "parent": parent, "materials": [], "mesh": False, **place(moves[0], scale)})
            parent = len(parts) - 1
            left_out.append(f"{obj.name}: its transform is sheared, which one part cannot hold; the part {above} "
                            "above it holds the rest, and every point stands where it did")
        number = at[obj] = len(parts)
        spec = {"name": obj.name, "parent": parent, "materials": [], "mesh": obj in meshes,
                **place(moves[-1], scale)}
        if obj in meshes:
            spec["materials"] = [slot.material.name if slot.material else "" for slot in obj.material_slots]
            np.savez(os.path.join(folder, f"part_{number}.npz"), **read_mesh(obj, scale, spec))
            spec["mirror"] = mirror_settings(obj)
            if obj.modifiers:
                notes.append(f"{obj.name}: modifiers are not applied, the base mesh is read: "
                             + ", ".join(m.name for m in obj.modifiers))
            keys = obj.data.shape_keys
            blocks = keys.key_blocks[1:] if keys else []
            relative = [key.name for key in blocks if relative_of(keys, key) != keys.key_blocks[0]]
            if relative:
                left_out.append(f"{obj.name}: shape keys relative to another key than the basis are taken as what "
                                "they add to it, and a new file has them relative to the basis: " + ", ".join(relative))
            if spec["masked"]:
                left_out.append(f"{obj.name}: shape keys masked by a vertex group are taken as what they move under "
                                "it, and a new file has them without the mask: " + ", ".join(spec["masked"]))
            muted = [key.name for key in blocks if key.mute and key.value]
            if muted:
                left_out.append(f"{obj.name}: muted shape keys are taken at 0, and a new file does not have them "
                                "muted: " + ", ".join(muted))
            if keys and not keys.use_relative and keys.eval_time > keys.key_blocks[0].frame:
                left_out.append(f"{obj.name}: its absolute shape keys stand where their time puts them; a new file has "
                                "them relative to the basis, all at 0")
        parts.append(spec)
    constrained = sorted(o.name for o in order if any(not c.mute and c.influence > 0 for c in o.constraints))
    if constrained:
        left_out.append("constraints are not applied and stay only in this file, so these may stand elsewhere than "
                        "Blender shows them: " + ", ".join(constrained))
    others = (
        ("meshes linked from other files", linked),
        ("curves, texts and other objects that are not meshes", [o for o in bpy.data.objects if o.type in SHAPED]),
        ("copies made by instancing", [o for o in bpy.data.objects if o.instance_type != "NONE"
                                       and (o.instance_collection if o.type == "EMPTY" else o.children)]),
    )
    for what, found in others:
        if found:
            names = ", ".join(sorted(o.name for o in found))
            left_out.append(f"{what} are not taken, so a new file of the model does not have them: {names}")
    return {"parts": parts, "notes": notes, "left_out": left_out}

# endregion: reading


# region: writing

def faces_of(g):
    ends = g["ends"].tolist()
    corners = g["corners"].tolist()
    return [corners[a:b] for a, b in zip([0] + ends[:-1], ends)]


def build(me, g, scale):
    me.from_pydata((g["co"] / scale).astype(np.float32), g["edges"].tolist(), faces_of(g), shade_flat=False)
    if len(me.polygons) != len(g["ends"]) or len(me.loops) != len(g["corners"]):
        raise Refused("Blender did not take all faces of a mesh")
    put(me.polygons, "material_index", g["slot"], np.int32)
    put(me.polygons, "use_smooth", g["smooth"], bool)


def differs(a, b):
    """Which elements of two arrays of them are not the same."""
    return np.any((a != b).reshape(len(a), -1 if len(a) else 1), axis=1)


def write_where(items, prop, kind, have, want, changed):
    """Write `want` for the elements of `changed` and leave the others exactly as they are."""
    if changed.any():
        have = have.copy()
        have[changed] = want[changed]
        put(items, prop, have, kind)


# region: faces

def same_ring(a, b):
    """Whether two lists of points make one face: the same ones in the same turn, from any start."""
    if len(a) != len(b) or a[0] not in b:
        return False
    at = b.index(a[0])
    return b[at:] + b[:at] == a


def chain_between(a, b, near, old):
    """The new points that lead from `a` to `b`, each with no other neighbours, in order."""
    for first in near.get(a, []):
        chain, before, point = [], a, first
        while point not in old:
            chain.append(point)
            beyond = [other for other in near[point] if other != before]
            if len(beyond) != 1:
                break
            before, point = point, beyond[0]
        if chain and point == b:
            return chain
    return None


def take_numbers(edit, new, end):
    """Blender mixes whole numbers as reals, which large ones do not survive: a new point and its corners take those
    of the nearer end."""
    for layer in edit.verts.layers.int.values():
        new[layer] = end[layer]
    for layer in edit.loops.layers.int.values():
        for loop in new.link_loops:
            for other in (loop.link_loop_prev, loop.link_loop_next):
                if other.vert == end:
                    loop[layer] = other[layer]


def remade(edit, old, corners, target):
    """A face of the points `target` with all that `old` holds; `corners` are the points that the corners of `old`
    stand for, in their order."""
    new = edit.faces.new(target, old)
    held = dict(zip(corners, old.loops))
    for loop in new.loops:
        if loop.vert in held:
            loop.copy_from(held[loop.vert])
    return new


def split_edges(edit, vert, edges, where):
    """Where an edge now goes by way of new points, split it with Blender's own split, which keeps what the faces at
    it hold, multires detail too."""
    near = {}
    for a, b in edges:
        near.setdefault(a, []).append(b)
        near.setdefault(b, []).append(a)
    number = {v: point for point, v in vert.items()}
    for edge in edit.edges[:]:
        a, b = (number[v] for v in edge.verts)
        if a not in where or b not in where or (min(a, b), max(a, b)) in edges:
            continue
        chain = chain_between(a, b, near, vert)
        if chain is None:
            continue
        lengths = np.linalg.norm(np.diff([where[point] for point in [a, *chain, b]], axis=0), axis=1)
        before, end = vert[a], vert[b]
        for k, point in enumerate(chain):
            rest = lengths[k:].sum()
            share = float(lengths[k] / rest) if rest > 0 else 0.5
            _, new = bmesh.utils.edge_split(edit.edges.get((before, end)), before, share)
            take_numbers(edit, new, before if share <= 0.5 else end)
            vert[point] = before = new


def change_faces(me, g, scale):
    """Make the faces of `me` those of the model with as few changes as can be: what is not changed is not touched,
    so that all that Blender holds for it stays, also what the model does not carry. Returns the numbers of the points
    and of the faces in the order in which they then stand, and how many faces had to be made anew."""
    points, numbers = g["point_id"].tolist(), g["face_id"].tolist()
    wanted = {number: [points[c] for c in corners] for number, corners in zip(numbers, faces_of(g))}
    pairs = [(points[a], points[b]) for a, b in g["edges"].tolist()]
    pairs += [pair for ring in wanted.values() for pair in zip(ring, ring[1:] + ring[:1])]
    edges = dict.fromkeys((min(a, b), max(a, b)) for a, b in pairs)
    where = dict(zip(points, (g["co"] / scale).astype(np.float32)))

    old_points, old_faces = read_ids(me, "point").tolist(), read_ids(me, "face").tolist()
    edit = bmesh.new()
    edit.from_mesh(me)
    vert = dict(zip(old_points, edit.verts))
    face = dict(zip(old_faces, edit.faces))
    number_of = {f: number for number, f in face.items()}

    split_edges(edit, vert, edges, where)
    for point in points:
        if point not in vert:
            vert[point] = edit.verts.new(where[point])
    point_of = {v: point for point, v in vert.items()}

    stale, anew = [f for number, f in face.items() if number not in wanted], 0
    for number, ring in wanted.items():
        old = face.get(number)
        have = None if old is None else [point_of[v] for v in old.verts]
        if have == ring:
            continue
        target = [vert[point] for point in ring]
        if old is None:
            number_of[edit.faces.new(target)] = number
            continue
        try:
            number_of[remade(edit, old, old.verts, target)] = number
            stale.append(old)
        except ValueError:
            # The same points from another start or the other way round: Blender holds one face of them at a time, so
            # what the corners hold waits on a copy.
            copy = bmesh.ops.duplicate(edit, geom=[old])
            twin = next(f for f in copy["geom"] if isinstance(f, bmesh.types.BMFace))
            corners = list(old.verts)
            edit.faces.remove(old)
            number_of[remade(edit, twin, corners, target)] = number
            bmesh.ops.delete(edit, geom=list(twin.verts), context="VERTS")
        # Another start loses nothing; other points or the other way round may not fit what was held.
        anew += not same_ring(have, ring)

    bmesh.ops.delete(edit, geom=stale, context="FACES_ONLY")
    bmesh.ops.delete(edit, geom=[v for point, v in vert.items() if point not in where], context="VERTS")
    for edge in edit.edges[:]:
        a, b = (point_of[v] for v in edge.verts)
        if not edge.link_faces and (min(a, b), max(a, b)) not in edges:
            edit.edges.remove(edge)
    for a, b in edges:
        if edit.edges.get((vert[a], vert[b])) is None:
            edit.edges.new((vert[a], vert[b]))

    place = {number: i for i, number in enumerate(numbers)}
    edit.faces.sort(key=lambda f: place[number_of[f]])
    order = [point_of[v] for v in edit.verts], numbers
    edit.to_mesh(me)
    edit.free()
    me.update()
    if (len(me.vertices), len(me.polygons), len(me.loops)) != (len(points), len(numbers), len(g["corners"])):
        raise Refused("Blender did not take all faces of a mesh")
    return (*order, anew)


def in_order(me, spec, g, points, faces):
    """The arrays of the model in the order in which Blender holds the elements, whose numbers `points` and `faces`
    are, and which edges of Blender the model has."""
    place = {number: i for i, number in enumerate(g["point_id"].tolist())}
    at_point = np.array([place[number] for number in points], dtype=np.int64)
    place = {number: i for i, number in enumerate(g["face_id"].tolist())}
    at_face = np.array([place[number] for number in faces], dtype=np.int64)

    ends = g["ends"].tolist()
    starts = [0] + ends[:-1]
    model = g["corners"].tolist()
    loops = at_point[get(me.loops, "vertex_index", 1, np.int64)].tolist()
    at_corner, k = [], 0
    for face, total in zip(at_face.tolist(), get(me.polygons, "loop_total", 1, np.int64).tolist()):
        corner = {model[c]: c for c in range(starts[face], ends[face])}
        at_corner.extend(corner[point] for point in loops[k:k + total])
        k += total
    at_corner = np.array(at_corner, dtype=np.int64)

    place = {(min(a, b), max(a, b)): i for i, (a, b) in enumerate(g["edges"].tolist())}
    pairs = at_point[get(me.edges, "vertices", 2, np.int64).reshape(-1, 2)].tolist()
    at_edge = np.array([place.get((min(a, b), max(a, b)), -1) for a, b in pairs], dtype=np.int64)
    known = at_edge >= 0

    maps = {"POINT": at_point, "FACE": at_face, "CORNER": at_corner, "EDGE": np.maximum(at_edge, 0)}
    domains = {"co": "POINT", "point_id": "POINT", "joints": "POINT", "weights": "POINT", "face_id": "FACE",
               "slot": "FACE", "smooth": "FACE", "normal": "CORNER", "seam": "EDGE"}
    domains |= {f"shape_{i}": "POINT" for i in range(len(spec["shapes"]))}
    domains |= {f"uv_{i}": "CORNER" for i in range(len(spec["uvs"]))}
    domains |= {f"attr_{i}": attribute["domain"] for i, attribute in enumerate(spec["attributes"])}
    out = {name: values[maps[domains[name]]] if len(values) else values
           for name, values in g.items() if name in domains}
    return out, known

# endregion: faces


# region: values

def whole(want, have):
    """Whole numbers below zero come as reals, which large ones do not survive: each gets back the number of the file
    that it stands for."""
    if want.dtype.kind != "f":
        return want
    exact = dict(zip(have.ravel().astype(np.float32).tolist(), have.ravel().tolist()))
    return np.array([exact.get(x, round(x)) for x in want.ravel().tolist()], np.int32).reshape(want.shape)


def write_keys(obj, spec, g, scale, new, moved, added):
    """Each key goes where the key it is relative to goes, with what it adds on top, so that one is written after the
    other. `new` and `moved` are where the points are to be and which of them moved."""
    shape_keys = obj.data.shape_keys
    keys = shape_keys.key_blocks
    had = {key.name: get(key.data, "co", 3, np.float32).reshape(-1, 3) for key in keys}
    basis, masked = had[keys[0].name], masks(obj)
    written = {keys[0].name: np.where(moved[:, None], new, basis)}
    deltas = {name: g[f"shape_{i}"].astype(np.float32).reshape(-1, 3) for i, name in enumerate(spec["shapes"])}

    def settle(name, waiting):
        if name not in written:
            base = relative_of(shape_keys, keys[name]).name
            # Keys that are relative to each other, or to themselves, go along with the basis.
            to = had[base] + (new - basis) * moved[:, None] if base in waiting | {name} else settle(base, waiting | {name})
            have = had[name]
            offset, mask = have - had[base], masked.get(name)
            other = differs(shown(offset, mask) * np.float32(scale), deltas[name])
            changed = differs(to, had[base]) | other
            changed |= name in added
            adds = deltas[name] / np.float32(scale)
            if mask is not None:
                # Only a part of what a masked key holds is seen. Where the model says no other move than that, or the
                # mask hides the key altogether, it goes on holding what it did.
                anew = other & (mask > 0)
                adds = np.where(anew[:, None], adds / np.where(mask > 0, mask, 1)[:, None], offset)
            written[name] = np.where(changed[:, None], to + adds, have)
        return written[name]

    for name in spec["shapes"]:
        settle(name, set())
    for name, co in written.items():
        write_where(keys[name].data, "co", np.float32, had[name], co, differs(had[name], co))


def write_places(obj, spec, g, scale):
    """Where the points are, and the shape keys: the basis and each delta. Keys that the mesh has stay, with their
    settings, and only what differs from what would be read is written."""
    me = obj.data
    co = get(me.vertices, "co", 3, np.float32).reshape(-1, 3)
    want = (g["co"] / scale).astype(np.float32).reshape(-1, 3)
    # The way to metres and back does not end at the very same numbers.
    moved = ~np.all(np.abs(co - want) <= np.spacing(np.abs(co)) * 2, axis=1)
    new = np.where(moved[:, None], want, co)
    if me.shape_keys or spec["shapes"]:
        if not me.shape_keys:
            obj.shape_key_add(name="Basis", from_mix=False)
        keys = me.shape_keys.key_blocks
        for key in [key for key in keys[1:] if key.name not in spec["shapes"]]:
            obj.shape_key_remove(key)
        # The basis has a name too. Where a shape of the model is called the same, the shape keeps the name.
        if keys[0].name in spec["shapes"]:
            used = {key.name for key in keys} | set(spec["shapes"])
            spare = (f"Basis.{number:03}" for number in range(1, len(used) + 2))
            keys[0].name = next(name for name in spare if name not in used)
        added = [name for name in spec["shapes"] if keys.find(name) <= 0]
        for name in added:
            obj.shape_key_add(name=name, from_mix=False)
        # Blender makes a key at 1; one that the file has keeps its own value.
        for name, value in zip(spec["shapes"], spec["values"]):
            if name in added:
                key = keys[name]
                key.slider_min, key.slider_max = min(value, 0.0), max(value, 1.0)
                key.value = value
        write_keys(obj, spec, g, scale, new, moved, added)
    write_where(me.vertices, "co", np.float32, co, new, moved)
    me.update()


def write_groups(obj, spec, g):
    """Vertex groups that stay keep their locks, and a point whose weights are the same is not touched."""
    for group in [group for group in obj.vertex_groups if group.name not in spec["groups"]]:
        obj.vertex_groups.remove(group)
    for name in spec["groups"]:
        if name not in obj.vertex_groups:
            obj.vertex_groups.new(name=name)
    # A mesh without weights that is to get none is left without: with empty ones, a key that a group masks would
    # move nothing.
    if "joints" not in g or not (g["joints"] >= 0).any() and not weighted(obj.data):
        return
    groups = [obj.vertex_groups[name] for name in spec["groups"]]
    number = {group.index: i for i, group in enumerate(groups)}
    added, removed = {}, {}
    rows = zip(obj.data.vertices, g["joints"].tolist(), g["weights"].tolist())
    for i, (vertex, joints, weights) in enumerate(rows):
        have = {number[e.group]: e.weight for e in vertex.groups if e.group in number}
        want = {joint: weight for joint, weight in zip(joints, weights) if joint >= 0}
        for joint in have.keys() - want.keys():
            removed.setdefault(joint, []).append(i)
        for joint, weight in want.items():
            if have.get(joint) != weight:
                added.setdefault((joint, weight), []).append(i)
    for joint, points in removed.items():
        groups[joint].remove(points)
    for (joint, weight), points in added.items():
        groups[joint].add(points, weight, "REPLACE")


def write_values(obj, spec, g, known):
    """Everything that hangs on the points and faces, in Blender's order; `known` are the edges that the model has.
    Only what differs from what would be read is written."""
    me = obj.data
    if "seam" in g:
        have = get(me.edges, "use_seam", 1, bool)
        write_where(me.edges, "use_seam", bool, have, g["seam"], differs(have, g["seam"]) & known)
    for prop, name, kind in (("material_index", "slot", np.int32), ("use_smooth", "smooth", bool)):
        have = get(me.polygons, prop, 1, kind)
        want = g[name].astype(kind)
        write_where(me.polygons, prop, kind, have, want, differs(have, want))

    for i, name in enumerate(spec["uvs"]):
        layer = me.uv_layers.get(name) or me.uv_layers.new(name=name, do_init=False)
        have = get(layer.data, "uv", 2, np.float32).reshape(-1, 2)
        want = np.asarray(g[f"uv_{i}"], np.float32).reshape(-1, 2)
        write_where(layer.data, "uv", np.float32, have, flipped(want), differs(flipped(have), want))

    for i, attribute in enumerate(spec["attributes"]):
        prop, width, kind = KINDS[attribute["kind"]]
        layer = me.attributes.get(attribute["name"]) or me.attributes.new(
            attribute["name"], attribute["kind"], attribute["domain"])
        have = get(layer.data, prop, width, kind)
        want = g[f"attr_{i}"].reshape(have.shape)
        seen = as_read(have, attribute["kind"])
        if want.dtype.kind == "f":
            seen = seen.astype(want.dtype)
        changed = differs(seen, want)
        if attribute["domain"] == "EDGE":
            changed &= known
        if attribute["kind"] == "BYTE_COLOR" and want.dtype == np.uint8:
            want = want.astype(np.float32) / 255
        elif kind == np.int32:
            want = whole(want, have)
        write_where(layer.data, prop, kind, have, want, changed)

    write_groups(obj, spec, g)


def write_normals(me, spec, g):
    """Normals of its own stay as they are while they still say what the model says."""
    if spec["custom"] and "normal" in g:
        have = get(me.corner_normals, "vector", 3, np.float32).reshape(-1, 3)
        want = g["normal"].astype(np.float32).reshape(-1, 3)
        if len(want) and np.abs(have - want).max() > 2e-3:
            me.normals_split_custom_set(want)

# endregion: values


def same_plane(obj, other, axis):
    """Whether the plane across `axis` of `other` is the plane of `obj` itself."""
    # An object that is flat along an axis has no inverse, and must still open.
    there = obj.matrix_world.inverted_safe() @ other.matrix_world
    return abs(there.translation[axis]) < 1e-4 and abs(there.col[axis].to_3d().normalized()[axis]) > 1 - 1e-6


def mirrors_of(obj, axis):
    return [m for m in obj.modifiers if m.type == "MIRROR" and m.use_axis[axis]]


def mirror_settings(obj):
    """What the mirror modifiers of `obj` do beyond mirroring, by axis: to the UVs of the side they make, and whether
    they leave both sides in the same vertex groups."""
    found = {}
    for axis in range(3):
        for m in mirrors_of(obj, axis):
            if not m.show_viewport or m.mirror_object and not same_plane(obj, m.mirror_object, axis):
                continue
            moves = [m.use_mirror_u, m.use_mirror_v, m.mirror_offset_u, m.mirror_offset_v, m.offset_u, m.offset_v,
                     m.use_mirror_udim, not m.use_mirror_vertex_groups]
            if any(moves[:6]) or moves[7]:
                found["xyz"[axis]] = [float(value) for value in moves]
    return found


def unmirror(obj, axis):
    """Turn off what the mirror modifiers of `obj` do across `axis` of its own coordinates."""
    notes = []
    for mirror in mirrors_of(obj, axis):
        # Across another plane the modifier does something else than what was done here.
        if mirror.mirror_object and not same_plane(obj, mirror.mirror_object, axis):
            flat = min(map(abs, obj.matrix_world.to_scale())) < 1e-8
            why = "may mirror across another plane, as the object is flat," if flat else "mirrors across another plane"
            notes.append(f"{obj.name}: the modifier {mirror.name} {why} and is left as it was")
            continue
        name = mirror.name
        mirror.use_axis[axis] = False
        if not any(mirror.use_axis):
            obj.modifiers.remove(mirror)
        notes.append(f"{obj.name}: the modifier {name} no longer mirrors across {'xyz'[axis]}, "
                     "as the mesh has both sides itself")
    return notes


def unmask(obj, spec, g):
    """A shape key that a group of one side masks moves nothing on the other, whose points are in the group of that
    side. The model holds what each key showed, so where the mask would hide that, the key is written without it."""
    notes = []
    keys = obj.data.shape_keys
    for key in keys.key_blocks if keys else []:
        if key.vertex_group not in spec["groups"] or key.name not in spec["shapes"] or "joints" not in g:
            continue
        moves = g[f"shape_{spec['shapes'].index(key.name)}"].reshape(-1, 3).any(axis=1)
        inside = (g["joints"] == spec["groups"].index(key.vertex_group)) & (g["weights"] > 0)
        if (moves & ~inside.reshape(len(moves), -1).any(axis=1)).any():
            notes.append(f"{obj.name}: the shape key {key.name} was masked by {key.vertex_group}, which holds one "
                         "side; it is not masked any more and moves what it showed, on both sides")
            key.vertex_group = ""
    return notes


def bound_to(obj):
    """The modifiers that hold on to the faces of `obj` as they were."""
    return [f"{other.name}: {m.name}" for other in bpy.data.objects for m in other.modifiers
            if (getattr(m, "is_bound", False) or getattr(m, "is_bind", False))
            and obj in (other, getattr(m, "target", None), getattr(m, "object", None))]


def rebuild(obj, spec, g, scale):
    """Other faces in the same mesh. Returns what could not be kept."""
    me = obj.data
    points, faces, anew = change_faces(me, g, scale)
    g, known = in_order(me, spec, g, points, faces)
    # The weights go first: a masked shape key is written by those that the points are to have.
    write_values(obj, spec, g, known)
    write_places(obj, spec, g, scale)
    write_normals(me, spec, g)
    write_ids(me, g)
    notes = []
    if anew:
        notes.append(f"{obj.name}: {anew} faces had to be made anew; what Blender held for them beyond the model, "
                     "such as multires detail, may not fit them")
    for bound in bound_to(obj):
        notes.append(f"{bound} was bound to the faces as they were and has to be bound again")
    return notes


def move(obj, spec, g, scale):
    write_places(obj, spec, g, scale)
    # Normals kept against the faces only nearly follow points that were turned in an object of uneven scale.
    if spec.get("turned"):
        write_normals(obj.data, spec, g)
    write_ids(obj.data, g)


def arrays(folder, number):
    with np.load(os.path.join(folder, f"part_{number}.npz")) as found:
        return {name: found[name] for name in found.files}


def save(request, folder):
    open_file(request)
    scale = request["scale"]
    # For each mesh of the file, what its objects are to become: those that become the same stand together.
    meshes = {}
    added = []
    for number, spec in enumerate(request["parts"]):
        if spec["mode"] == "same":
            continue
        if spec["mode"] == "add":
            added.append((spec, arrays(folder, number)))
            continue
        obj = bpy.data.objects.get(spec["name"])
        if obj is None or obj.type != "MESH":
            raise Refused(f"the file has no mesh object {spec['name']}")
        g = arrays(folder, number)
        print_of = b"".join(g[name].tobytes() for name in sorted(g))
        meshes.setdefault(obj.data, {}).setdefault(print_of, []).append((obj, spec, g))

    notes = []
    for old, kinds in meshes.items():
        groups = list(kinds.values())
        users = sum(1 for other in bpy.data.objects if other.data == old)
        everyone = sum(len(same) for same in groups) == users
        # Where objects of one mesh become different, or some stay as they were, they get copies, made before anything
        # changes. The mesh itself becomes what the first of them become, and what reads from it goes on to.
        targets = [old if everyone and i == 0 else old.copy() for i in range(len(groups))]
        for target, same in zip(targets, groups):
            for obj, _, _ in same:
                obj.data = target
            obj, spec, g = same[0]
            if spec.get("mirrored"):
                notes += unmask(obj, spec, g)
            if spec["mode"] == "points":
                move(obj, spec, g, scale)
            else:
                notes += rebuild(obj, spec, g, scale)

    # A part that was made whole has both sides itself: its mirror would make them a second time.
    for spec in request["parts"]:
        obj = bpy.data.objects.get(spec["name"]) if spec.get("mirrored") else None
        if obj is not None:
            for axis in spec["mirrored"]:
                notes += unmirror(obj, "xyz".index(axis))

    materials = {material.name: material for material in bpy.data.materials if not material.library}
    for spec, g in added:
        if spec["name"] in bpy.data.objects:
            raise Refused(f"the file already has an object {spec['name']}, so the part of that name cannot be added; "
                          "export writes all parts into a new file")
        me = bpy.data.meshes.new(spec["name"])
        obj = bpy.data.objects.new(spec["name"], me)
        bpy.context.scene.collection.objects.link(obj)
        fill(obj, spec, g, scale, materials)
        place_object(obj, spec, scale)

    # Objects of one mesh share its colors.
    painted = {}
    for spec in request["parts"]:
        obj = bpy.data.objects.get(spec["name"])
        if obj is None or obj.type != "MESH" or obj.library or obj.data.library:
            continue
        painted.setdefault(obj.data, {}).update({face: color for face, *color in spec["tints"]})
    for me, tints in painted.items():
        paint(me, tints)

    home = request.get("home")
    if home:
        lead_from(home, request["out"])
    save_file(request["out"], remap=not home)
    return {"notes": notes}


def paint(me, tints):
    """Color the faces of the selections, or take the colors of a save before away where there are none."""
    layer = me.color_attributes.get(COLORS)
    if not tints:
        if layer is not None:
            me.color_attributes.remove(layer)
        return
    if layer is None:
        me.color_attributes.new(COLORS, "BYTE_COLOR", "CORNER")
    colors = np.array([(*tints.get(face, BARE), 255) for face in read_ids(me, "face").tolist()], np.float32) / 255
    corners = np.repeat(colors, get(me.polygons, "loop_total", 1, np.int64), axis=0)
    me.color_attributes[COLORS].data.foreach_set("color_srgb", corners.ravel())
    me.color_attributes.active_color = me.color_attributes[COLORS]


def fill(obj, spec, g, scale, materials):
    """Make the empty mesh of `obj` what the model says. `materials` are those there are, by name."""
    me = obj.data
    for name in spec["materials"]:
        if name not in materials:
            materials[name] = bpy.data.materials.new(name)
        me.materials.append(materials[name])
    build(me, g, scale)
    g, known = in_order(me, spec, g, g["point_id"].tolist(), g["face_id"].tolist())
    write_places(obj, spec, g, scale)
    write_values(obj, spec, g, known)
    # Only normals that Blender would not make by itself are set: set ones stay as they are through later edits.
    if spec["custom"] and "normal" in g:
        made = get(me.corner_normals, "vector", 3, np.float32).reshape(-1, 3)
        if np.abs(made - g["normal"].reshape(-1, 3)).max(initial=0) > 1e-3:
            me.normals_split_custom_set(g["normal"].astype(np.float32))
    write_ids(me, g)


def place_object(obj, spec, scale):
    obj.location = [x / scale for x in spec["translation"]]
    x, y, z, w = spec["rotation"]
    obj.rotation_mode = "QUATERNION"
    obj.rotation_quaternion = (w, x, y, z)
    obj.scale = spec["scale"]


def export(request, folder):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scale = request["scale"]
    materials, objects = {}, []
    for number, spec in enumerate(request["parts"]):
        g = arrays(folder, number) if spec["mesh"] else None
        me = bpy.data.meshes.new(spec["name"]) if g is not None else None
        obj = bpy.data.objects.new(spec["name"], me)
        bpy.context.scene.collection.objects.link(obj)
        objects.append(obj)
        if me is None:
            continue
        fill(obj, spec, g, scale, materials)
    for obj, spec in zip(objects, request["parts"]):
        if spec["parent"] >= 0:
            obj.parent = objects[spec["parent"]]
        place_object(obj, spec, scale)
    save_file(request["out"])
    return {"notes": []}

# endregion: writing


def answer(folder):
    with open(os.path.join(folder, "request.json"), encoding="utf-8") as handle:
        request = json.load(handle)
    try:
        reply = {"read": read, "save": save, "export": export}[request["do"]](request, folder)
    except Refused as refusal:
        reply = {"refused": str(refusal)}
    except Exception:
        reply = {"failed": traceback.format_exc()}
    with open(os.path.join(folder, "reply.json"), "w", encoding="utf-8") as handle:
        json.dump(reply, handle)


def main(root):
    for line in iter(sys.stdin.buffer.readline, b""):
        answer(os.path.join(root, line.decode("ascii").strip()))
        print(f"\n{DONE}", flush=True)


main(sys.argv[-1])
