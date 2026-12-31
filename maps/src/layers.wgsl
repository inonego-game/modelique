// One layer laid over what is there.

struct Piece {
    first: u32, rows: u32, width: u32, height: u32,
    channels: u32, filled: u32, masked: u32, opacity: f32,
    value: vec4<f32>,
}

@group(0) @binding(0) var<storage, read> piece: Piece;
@group(0) @binding(1) var<storage, read> content: array<f32>;
@group(0) @binding(2) var<storage, read> mask: array<f32>;
@group(0) @binding(3) var<storage, read_write> under: array<f32>;

fn over(index: u32, channel: u32) -> f32 {
    if piece.filled != 0u {
        return piece.value[channel];
    }
    return content[index + channel];
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) at: vec3<u32>) {
    if at.x >= piece.width || at.y >= piece.rows {
        return;
    }

    let texel = (piece.first + at.y) * piece.width + at.x;
    let index = texel * piece.channels;
    var cover = piece.opacity;
    if piece.masked != 0u {
        cover *= clamp(mask[texel], 0.0, 1.0);
    }

    // Grey and alpha, or colour and alpha: the last channel is alpha.
    if piece.channels != 2u && piece.channels != 4u {
        for (var channel = 0u; channel < piece.channels; channel++) {
            let below = under[index + channel];
            under[index + channel] = below + (over(index, channel) - below) * cover;
        }
        return;
    }

    let colours = piece.channels - 1u;
    let top = clamp(over(index, colours), 0.0, 1.0) * cover;
    let bottom = under[index + colours];
    let kept = bottom * (1.0 - top);
    let alpha = top + kept;
    if alpha > 0.0 {
        for (var channel = 0u; channel < colours; channel++) {
            under[index + channel] = (over(index, channel) * top + under[index + channel] * kept) / alpha;
        }
    }
    under[index + colours] = alpha;
}
