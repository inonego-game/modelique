// sRGB bytes, four to a word, to linear values. The grid is values in a row by rows.

struct Piece { first: u32, rows: u32, width: u32, height: u32, channels: u32 }

@group(0) @binding(0) var<storage, read> piece: Piece;
@group(0) @binding(1) var<storage, read> packed: array<u32>;
@group(0) @binding(2) var<storage, read_write> linear: array<f32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) at: vec3<u32>) {
    if at.x >= piece.width || at.y >= piece.rows {
        return;
    }

    let index = (piece.first + at.y) * piece.width + at.x;
    let byte = (packed[index / 4u] >> (8u * (index % 4u))) & 0xffu;
    var value = f32(byte) / 255.0;

    // The last of two or four channels is alpha, which is stored as it is.
    let alpha = (piece.channels == 2u || piece.channels == 4u) && index % piece.channels == piece.channels - 1u;
    if !alpha {
        if value <= 0.04045 {
            value = value / 12.92;
        } else {
            value = pow((value + 0.055) / 1.055, 2.4);
        }
    }

    linear[index] = value;
}
