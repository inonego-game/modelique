// Value noise: numbers from a hash at the corners of a lattice, blended in between, in octaves.

struct Piece {
    first: u32, rows: u32, width: u32, height: u32,
    seed: u32, frequency: f32, octaves: u32, has_points: u32,
}

@group(0) @binding(0) var<storage, read> piece: Piece;
@group(0) @binding(1) var<storage, read> points: array<f32>;
@group(0) @binding(2) var<storage, read_write> noise: array<f32>;

fn hash(cell: vec3<u32>, seed: u32) -> u32 {
    var h = seed ^ (cell.x * 0x8da6b343u) ^ (cell.y * 0xd8163841u) ^ (cell.z * 0xcb1ab31fu);
    h = (h ^ (h >> 16u)) * 0x85ebca6bu;
    h = (h ^ (h >> 13u)) * 0xc2b2ae35u;
    return h ^ (h >> 16u);
}

fn corner(cell: vec3<i32>, seed: u32) -> f32 {
    return f32(hash(bitcast<vec3<u32>>(cell), seed) >> 8u) / 16777216.0;
}

fn blend(a: f32, b: f32, t: f32) -> f32 {
    return a + (b - a) * t;
}

fn value(at: vec3<f32>, seed: u32) -> f32 {
    let base = floor(at);
    let cell = vec3<i32>(base);
    let part = at - base;
    let t = part * part * (3.0 - 2.0 * part);

    let front = blend(
        blend(corner(cell, seed), corner(cell + vec3<i32>(1, 0, 0), seed), t.x),
        blend(corner(cell + vec3<i32>(0, 1, 0), seed), corner(cell + vec3<i32>(1, 1, 0), seed), t.x),
        t.y,
    );
    let back = blend(
        blend(corner(cell + vec3<i32>(0, 0, 1), seed), corner(cell + vec3<i32>(1, 0, 1), seed), t.x),
        blend(corner(cell + vec3<i32>(0, 1, 1), seed), corner(cell + vec3<i32>(1, 1, 1), seed), t.x),
        t.y,
    );
    return blend(front, back, t.z);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) at: vec3<u32>) {
    if at.x >= piece.width || at.y >= piece.rows {
        return;
    }

    let y = piece.first + at.y;
    let index = y * piece.width + at.x;
    var point = vec3<f32>(f32(at.x) + 0.5, f32(y) + 0.5, 0.0);
    if piece.has_points != 0u {
        point = vec3<f32>(points[index * 3u], points[index * 3u + 1u], points[index * 3u + 2u]);
    }

    let first = point * piece.frequency;
    var sum = 0.0;
    var whole = 0.0;
    var weight = 1.0;
    for (var octave = 0u; octave < piece.octaves; octave++) {
        sum += weight * value(first * f32(1u << octave), piece.seed + octave * 0x9e3779b9u);
        whole += weight;
        weight *= 0.5;
    }

    noise[index] = sum / whole;
}
