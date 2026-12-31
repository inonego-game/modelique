// One direction of a Gaussian blur. Where there is alpha the colour is weighted by it, so that what is transparent
// lends no colour to what is not.

struct Piece { first: u32, rows: u32, width: u32, height: u32, channels: u32, radius: u32, along_x: u32, along_y: u32 }

@group(0) @binding(0) var<storage, read> piece: Piece;
@group(0) @binding(1) var<storage, read> source: array<f32>;
@group(0) @binding(2) var<storage, read> weights: array<f32>;
@group(0) @binding(3) var<storage, read_write> blurred: array<f32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) at: vec3<u32>) {
    if at.x >= piece.width || at.y >= piece.rows {
        return;
    }

    let here = vec2<i32>(i32(at.x), i32(piece.first + at.y));
    let last = vec2<i32>(i32(piece.width) - 1, i32(piece.height) - 1);
    let along = vec2<i32>(i32(piece.along_x), i32(piece.along_y));
    let radius = i32(piece.radius);
    let texel = (u32(here.y) * piece.width + at.x) * piece.channels;

    // Grey and alpha, or colour and alpha: the last channel is alpha.
    if piece.channels == 2u || piece.channels == 4u {
        let colours = piece.channels - 1u;
        var colour = vec3<f32>(0.0);
        var coverage = 0.0;
        for (var k = -radius; k <= radius; k++) {
            let there = clamp(here + along * k, vec2<i32>(0), last);
            let index = (u32(there.y) * piece.width + u32(there.x)) * piece.channels;
            let weight = weights[abs(k)] * source[index + colours];
            coverage += weight;
            // Taken as a whole vector: the DX12 compiler refuses writing one by a loop index in here.
            var there_colour = vec3<f32>(source[index], 0.0, 0.0);
            if colours == 3u {
                there_colour = vec3<f32>(source[index], source[index + 1u], source[index + 2u]);
            }
            colour += weight * there_colour;
        }
        for (var channel = 0u; channel < colours; channel++) {
            // With nothing covering anywhere near, the texel keeps the colour it has.
            var value = source[texel + channel];
            if coverage > 0.0 {
                value = colour[channel] / coverage;
            }
            blurred[texel + channel] = value;
        }
        blurred[texel + colours] = coverage;
        return;
    }

    for (var channel = 0u; channel < piece.channels; channel++) {
        var sum = 0.0;
        for (var k = -radius; k <= radius; k++) {
            let there = clamp(here + along * k, vec2<i32>(0), last);
            let index = (u32(there.y) * piece.width + u32(there.x)) * piece.channels + channel;
            sum += weights[abs(k)] * source[index];
        }
        blurred[texel + channel] = sum;
    }
}
