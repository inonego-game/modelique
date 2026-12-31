// Linear values to sRGB bytes, four to a word. The grid is words; one invocation writes one whole word.

struct Piece { first: u32, rows: u32, width: u32, height: u32, channels: u32, count: u32 }

@group(0) @binding(0) var<storage, read> piece: Piece;
@group(0) @binding(1) var<storage, read> linear: array<f32>;
@group(0) @binding(2) var<storage, read_write> packed: array<u32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) at: vec3<u32>) {
    if at.x >= piece.width || at.y >= piece.rows {
        return;
    }

    let word = (piece.first + at.y) * piece.width + at.x;
    if word >= (piece.count + 3u) / 4u {
        return;
    }

    var bytes = 0u;
    for (var k = 0u; k < 4u; k++) {
        let index = word * 4u + k;
        if index >= piece.count {
            break;
        }

        var value = clamp(linear[index], 0.0, 1.0);
        // The last of two or four channels is alpha, which is stored as it is.
        let alpha = (piece.channels == 2u || piece.channels == 4u) && index % piece.channels == piece.channels - 1u;
        if !alpha {
            if value <= 0.0031308 {
                value = value * 12.92;
            } else {
                value = 1.055 * pow(value, 1.0 / 2.4) - 0.055;
            }
        }

        bytes |= u32(floor(value * 255.0 + 0.5)) << (8u * k);
    }

    packed[word] = bytes;
}
