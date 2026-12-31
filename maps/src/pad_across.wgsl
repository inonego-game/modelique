// For each texel, the column of the nearest texel inside in its own row, or -1.

struct Piece { first: u32, rows: u32, width: u32, height: u32, padding: u32 }

@group(0) @binding(0) var<storage, read> piece: Piece;
@group(0) @binding(1) var<storage, read> coverage: array<f32>;
@group(0) @binding(2) var<storage, read_write> near: array<i32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) at: vec3<u32>) {
    if at.x >= piece.width || at.y >= piece.rows {
        return;
    }

    let row = (piece.first + at.y) * piece.width;
    let x = i32(at.x);
    var found = -1;
    for (var k = 0; k <= i32(piece.padding); k++) {
        // The left one first, so that it wins a tie.
        if x - k >= 0 && coverage[row + u32(x - k)] > 0.0 {
            found = x - k;
            break;
        }
        if x + k < i32(piece.width) && coverage[row + u32(x + k)] > 0.0 {
            found = x + k;
            break;
        }
    }
    near[row + at.x] = found;
}
