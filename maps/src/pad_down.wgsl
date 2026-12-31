// Looks through the rows above and below for the nearest texel inside, and copies its values.

struct Piece { first: u32, rows: u32, width: u32, height: u32, padding: u32, channels: u32 }

@group(0) @binding(0) var<storage, read> piece: Piece;
@group(0) @binding(1) var<storage, read> source: array<f32>;
@group(0) @binding(2) var<storage, read> coverage: array<f32>;
@group(0) @binding(3) var<storage, read> near: array<i32>;
@group(0) @binding(4) var<storage, read_write> spread: array<f32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) at: vec3<u32>) {
    if at.x >= piece.width || at.y >= piece.rows {
        return;
    }

    let x = i32(at.x);
    let y = i32(piece.first + at.y);
    let texel = u32(y) * piece.width + at.x;
    var taken = texel;

    if coverage[texel] <= 0.0 {
        let padding = i32(piece.padding);
        var best = padding * padding + 1;
        // Upper rows first and only a strictly nearer one takes over, so that the earlier row wins a tie.
        for (var dy = -padding; dy <= padding; dy++) {
            let row = y + dy;
            if row < 0 || row >= i32(piece.height) {
                continue;
            }

            let column = near[u32(row) * piece.width + at.x];
            if column < 0 {
                continue;
            }

            let dx = column - x;
            let distance = dx * dx + dy * dy;
            if distance < best {
                best = distance;
                taken = u32(row) * piece.width + u32(column);
            }
        }
    }

    for (var channel = 0u; channel < piece.channels; channel++) {
        spread[texel * piece.channels + channel] = source[taken * piece.channels + channel];
    }
}
