// Surfaces by following rays back from the viewer: the materials, the sun and the sky of raster.wgsl,
// with shadows, light from surface to surface and reflections found by rays.
// Z is up. Places are relative to the middle of what is shown. Colours are computed in light.

enable wgpu_ray_query;
enable wgpu_binding_array;

const PI: f32 = 3.14159265;
const TAU: f32 = 6.2831853;
const EMPTY: f32 = -1e30;
// See-through or turned-away faces a ray goes through, at most.
const THROUGH: u32 = 16u;
// The brightest a path may bring back from further than the first surface, against specks.
const BRIGHTEST: f32 = 4.0;

struct Frame {
    corner: vec4f,      // top left of the picture; w: metres of a pixel
    right: vec4f,       // w: how far the eye is from the middle of the picture
    up: vec4f,          // w: how far a ray starts off a surface
    to_eye: vec4f,      // w: cosine of the half width of the sun
    sun: vec4f,         // w: 1 with shadows
    sun_light: vec4f,
    sky: vec4f,
    ground: vec4f,
    background: vec4f,
    middle: vec4f,
    counts: vec4u,      // pixels across, first triangle of the second geometry, samples, bounces
};

struct Corner {
    position: vec3f,
    u: f32,
    normal: vec3f,
    v: f32,
    tangent: vec4f,
};

struct Triangle {
    material: u32,
    uv_per_metre: f32,
};

struct Material {
    base: vec4f,
    emissive: vec4f,    // w: alpha below which there is nothing, or -1
    surface: vec4f,     // metalness, roughness, has a normal map, unlit
    other: vec4f,       // blended, seen from both sides
    maps: vec4u,        // base, orm, normal
};

@group(0) @binding(0) var scene: acceleration_structure;
// Not a uniform: a group with an array of pictures may hold none.
@group(0) @binding(1) var<storage, read> frame: Frame;
@group(0) @binding(2) var<storage, read> corners: array<Corner>;
@group(0) @binding(3) var<storage, read> indices: array<u32>;
@group(0) @binding(4) var<storage, read> triangles: array<Triangle>;
@group(0) @binding(5) var<storage, read> materials: array<Material>;
@group(0) @binding(6) var maps: binding_array<texture_2d<f32>>;
@group(0) @binding(7) var map_sampler: sampler;
@group(0) @binding(8) var<storage, read_write> sums: array<vec4f>;    // light and the number of samples
@group(0) @binding(9) var<storage, read_write> nearness: array<f32>;
@group(1) @binding(0) var<uniform> tile: vec4u;

var<private> seed: u32;

fn mixed(value: u32) -> u32 {
    let s = value * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

fn unit(value: u32) -> f32 {
    return f32(value >> 8u) / 16777216.0;
}

fn roll() -> f32 {
    seed = mixed(seed);
    return unit(seed);
}

// Numbers that spread evenly over the samples of a pixel, from starts of its own.
struct Spread {
    within: vec2f,      // place in the pixel
    lobe: f32,          // these three: the first way onwards
    u: f32,
    turn: f32,
};

fn spread(slot: u32, sample: u32) -> Spread {
    let start = mixed(slot);
    let n = f32(sample);
    let a = fract(unit(start) + n * 0.7548776662);
    let b = fract(unit(mixed(start + 1u)) + n * 0.5698402909);
    let c = fract(unit(mixed(start + 2u)) + n * 0.6180339887);
    // A net of as many points as there are samples (Hammersley).
    let d = fract(unit(mixed(start + 3u)) + n / f32(frame.counts.z));
    let e = fract(unit(mixed(start + 4u)) + unit(reverseBits(sample)));
    return Spread(vec2f(a, b), c, d, e);
}

fn environment(direction: vec3f) -> vec3f {
    return mix(frame.ground.rgb, frame.sky.rgb, clamp(direction.z * 0.5 + 0.5, 0.0, 1.0));
}

// The same sky for a ray. Rays spread from a face lean to its front by two thirds, so the slope is
// steeper by as much: a face that nothing stands before comes out as in raster.wgsl.
fn sky_along(direction: vec3f, slope: f32) -> vec3f {
    return mix(frame.ground.rgb, frame.sky.rgb, direction.z * slope + 0.5);
}

fn read_map(at: u32, uv: vec2f, uv_per_pixel: f32) -> vec4f {
    let size = vec2f(textureDimensions(maps[at]));
    let level = log2(max(uv_per_pixel * max(size.x, size.y), 1.0));
    return textureSampleLevel(maps[at], map_sampler, uv, level);
}

struct Hit {
    t: f32,             // less than zero where nothing was met
    triangle: u32,
    weights: vec2f,
};

fn number(geometry: u32, primitive: u32) -> u32 {
    return select(0u, frame.counts.y, geometry == 1u) + primitive;
}

fn uv_at(triangle: u32, weights: vec2f) -> vec2f {
    let a = corners[indices[triangle * 3u]];
    let b = corners[indices[triangle * 3u + 1u]];
    let c = corners[indices[triangle * 3u + 2u]];
    let w = 1.0 - weights.x - weights.y;
    return vec2f(a.u, a.v) * w + vec2f(b.u, b.v) * weights.x + vec2f(c.u, c.v) * weights.y;
}

fn alpha_at(triangle: u32, weights: vec2f, footprint: f32) -> f32 {
    let held = triangles[triangle];
    let material = materials[held.material];
    return read_map(material.maps.x, uv_at(triangle, weights), footprint * held.uv_per_metre).a * material.base.a;
}

// The nearest surface along the ray; holes of cut-out materials are passed through.
fn closest(origin: vec3f, direction: vec3f, far: f32, footprint: f32) -> Hit {
    var query: ray_query;
    rayQueryInitialize(&query, scene, RayDesc(RAY_FLAG_NONE, 0xffu, 0.0, far, origin, direction));

    while rayQueryProceed(&query) {
        let found = rayQueryGetCandidateIntersection(&query);
        let triangle = number(found.geometry_index, found.primitive_index);
        let cutoff = materials[triangles[triangle].material].emissive.w;

        if cutoff < 0.0 || alpha_at(triangle, found.barycentrics, footprint) >= cutoff {
            rayQueryConfirmIntersection(&query);
        }
    }

    let hit = rayQueryGetCommittedIntersection(&query);

    if hit.kind == RAY_QUERY_INTERSECTION_NONE {
        return Hit(-1.0, 0u, vec2f(0.0));
    }

    return Hit(hit.t, number(hit.geometry_index, hit.primitive_index), hit.barycentrics);
}

// How much of the sun gets through along the ray.
fn let_through(origin: vec3f, direction: vec3f, far: f32, footprint: f32) -> f32 {
    var query: ray_query;
    let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT;
    rayQueryInitialize(&query, scene, RayDesc(flags, 0xffu, 0.0, far, origin, direction));
    var through = 1.0;

    while rayQueryProceed(&query) {
        let found = rayQueryGetCandidateIntersection(&query);
        let triangle = number(found.geometry_index, found.primitive_index);
        let material = materials[triangles[triangle].material];

        if material.other.x > 0.5 {
            through *= 1.0 - clamp(alpha_at(triangle, found.barycentrics, footprint), 0.0, 1.0);
        } else if alpha_at(triangle, found.barycentrics, footprint) >= material.emissive.w {
            rayQueryConfirmIntersection(&query);
        }
    }

    if rayQueryGetCommittedIntersection(&query).kind != RAY_QUERY_INTERSECTION_NONE {
        return 0.0;
    }

    return through;
}

// A way towards the disc of the sun.
fn towards_sun() -> vec3f {
    let sun = frame.sun.xyz;
    let aside = normalize(cross(sun, select(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 0.0, 1.0), abs(sun.x) > 0.7)));
    let other = cross(sun, aside);
    let z = 1.0 - roll() * (1.0 - frame.to_eye.w);
    let r = sqrt(max(0.0, 1.0 - z * z));
    let turn = roll() * TAU;
    return sun * z + (aside * cos(turn) + other * sin(turn)) * r;
}

struct Surface {
    n: vec3f,
    diffuse: vec3f,
    f0: vec3f,
    roughness: f32,
    occlusion: f32,
};

fn fresnel(f0: vec3f, cosine: f32) -> vec3f {
    return f0 + (1.0 - f0) * pow(1.0 - clamp(cosine, 0.0, 1.0), 5.0);
}

// The sun on a surface, as raster.wgsl has it, without its shadow.
fn sunlight(s: Surface, view: vec3f) -> vec3f {
    let light = frame.sun.xyz;
    let half_way = normalize(view + light);
    let nl = max(dot(s.n, light), 0.0);
    let nv = max(dot(s.n, view), 1e-4);
    let nh = max(dot(s.n, half_way), 0.0);
    let vh = max(dot(view, half_way), 0.0);
    let a2 = pow(s.roughness, 4.0);
    let d = a2 / (PI * pow(nh * nh * (a2 - 1.0) + 1.0, 2.0));
    let vis = 0.5 / (nl * sqrt(nv * nv * (1.0 - a2) + a2) + nv * sqrt(nl * nl * (1.0 - a2) + a2) + 1e-5);
    let f = fresnel(s.f0, vh);
    return (s.diffuse / PI * (1.0 - f) + d * vis * f) * frame.sun_light.rgb * nl;
}

// The light of all around on a surface without rays, as raster.wgsl has it; for see-through surfaces.
fn surrounding(s: Surface, view: vec3f) -> vec3f {
    let nv = max(dot(s.n, view), 1e-4);
    let r = vec4f(-1.0, -0.0275, -0.572, 0.022) * s.roughness + vec4f(1.0, 0.0425, 1.04, -0.04);
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let ab = vec2f(-1.04, 1.04) * a004 + r.zw;
    let reflected = normalize(mix(reflect(-view, s.n), s.n, s.roughness * s.roughness));
    return (s.diffuse * environment(s.n) + (s.f0 * ab.x + ab.y) * environment(reflected)) * s.occlusion;
}

fn frame_of(n: vec3f) -> mat3x3f {
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    return mat3x3f(vec3f(1.0 + s * n.x * n.x * a, s * b, -s * n.x), vec3f(b, s + n.y * n.y * a, -n.y), n);
}

struct Bounce {
    direction: vec3f,
    weight: vec3f,      // zero where the path ends
    blur: f32,          // how rough surfaces count from here on, against specks
    slope: f32,         // of the sky along this way
};

// One way onwards from a surface: a soft one or a reflection, by how much each gives.
// The numbers from 0 to 1 pick which, and where.
fn onwards(s: Surface, view: vec3f, numbers: vec3f) -> Bounce {
    let nv = max(dot(s.n, view), 1e-4);
    let gloss = fresnel(s.f0, nv);
    let shine = dot(gloss, vec3f(0.2126, 0.7152, 0.0722));
    let soft = dot(s.diffuse, vec3f(0.2126, 0.7152, 0.0722));
    var share = clamp(shine / max(shine + soft, 1e-4), 0.1, 0.9);

    if soft <= 0.0 {
        share = 1.0;
    }

    let basis = frame_of(s.n);
    let u = numbers.y;
    let turn = numbers.z * TAU;

    if numbers.x >= share {
        let r = sqrt(u);
        let way = basis * vec3f(r * cos(turn), r * sin(turn), sqrt(max(0.0, 1.0 - u)));
        return Bounce(way, s.diffuse * (1.0 - gloss) / (1.0 - share), 0.5, 0.75);
    }

    // Half ways as the viewer sees them (Heitz).
    let a = s.roughness * s.roughness;
    let local = view * basis;
    let stretched = normalize(vec3f(a * local.x, a * local.y, max(local.z, 1e-4)));
    let length2 = stretched.x * stretched.x + stretched.y * stretched.y;
    var t1 = vec3f(1.0, 0.0, 0.0);

    if length2 > 1e-9 {
        t1 = vec3f(-stretched.y, stretched.x, 0.0) / sqrt(length2);
    }

    let t2 = cross(stretched, t1);
    let r = sqrt(u);
    let x = r * cos(turn);
    let lean = 0.5 * (1.0 + stretched.z);
    let y = (1.0 - lean) * sqrt(max(0.0, 1.0 - x * x)) + lean * r * sin(turn);
    let m = t1 * x + t2 * y + stretched * sqrt(max(0.0, 1.0 - x * x - y * y));
    let half_way = basis * normalize(vec3f(a * m.x, a * m.y, max(m.z, 1e-6)));
    let way = reflect(-view, half_way);
    let nl = dot(s.n, way);

    if nl <= 0.0 {
        return Bounce(way, vec3f(0.0), s.roughness, 0.5);
    }

    // What is left of the weight is the hiding towards the light (Smith).
    let a2 = a * a;
    let lv = nl * sqrt(nv * nv * (1.0 - a2) + a2);
    let ll = nv * sqrt(nl * nl * (1.0 - a2) + a2);
    let g1_v = 2.0 * nv / (nv + sqrt(nv * nv * (1.0 - a2) + a2));
    let g2 = 2.0 * nv * nl / max(lv + ll, 1e-6);
    let weight = fresnel(s.f0, dot(view, half_way)) * g2 / max(g1_v, 1e-6);
    return Bounce(way, weight / share, s.roughness, mix(0.5, 0.75, a));
}

// The light that reaches the viewer along one ray.
fn gathered(start: vec3f, way: vec3f, first: vec3f) -> vec3f {
    var origin = start;
    var direction = way;
    var sum = vec3f(0.0);
    var keep = vec3f(1.0);
    var bounces = 0u;
    var through = 0u;
    var blur = 0.0;
    var slope = 0.5;
    var far = frame.right.w * 2.0;
    let pixel = frame.corner.w;
    let lift = frame.up.w;

    loop {
        // Further on, a smaller copy of a picture is good enough.
        let footprint = pixel * select(1.0, 4.0, bounces > 0u);
        let hit = closest(origin, direction, far, footprint);

        if hit.t < 0.0 {
            var around = sky_along(direction, slope);

            if bounces == 0u {
                around = frame.background.rgb;
            }

            sum += min(keep * around, vec3f(BRIGHTEST));
            break;
        }

        let held = triangles[hit.triangle];
        let material = materials[held.material];
        let a = corners[indices[hit.triangle * 3u]];
        let b = corners[indices[hit.triangle * 3u + 1u]];
        let c = corners[indices[hit.triangle * 3u + 2u]];
        let w = vec3f(1.0 - hit.weights.x - hit.weights.y, hit.weights);
        let place = a.position * w.x + b.position * w.y + c.position * w.z;
        var flat_way = normalize(cross(b.position - a.position, c.position - a.position));
        let front = dot(flat_way, direction) < 0.0;

        // The viewer sees no back of a one-sided face.
        if bounces == 0u && !front && material.other.y < 0.5 {
            through += 1u;
            // Behind very many faces nothing more is looked for.
            far = select(far - hit.t - lift, 0.0, through > THROUGH);
            origin = origin + direction * (hit.t + lift);
            continue;
        }

        let side = select(-1.0, 1.0, front);
        flat_way *= side;
        let uv = vec2f(a.u, a.v) * w.x + vec2f(b.u, b.v) * w.y + vec2f(c.u, c.v) * w.z;
        let uv_per_pixel = footprint * held.uv_per_metre;
        let base = read_map(material.maps.x, uv, uv_per_pixel) * material.base;
        let blended = material.other.x > 0.5;
        let alpha = select(1.0, clamp(base.a, 0.0, 1.0), blended);
        let view = -direction;
        var light = vec3f(0.0);
        var s: Surface;

        if material.surface.w > 0.5 {
            light = base.rgb + material.emissive.rgb;
        } else {
            var n = normalize(a.normal * w.x + b.normal * w.y + c.normal * w.z) * side;

            if material.surface.z > 0.5 && a.tangent.w != 0.0 {
                let bump = read_map(material.maps.z, uv, uv_per_pixel).xyz * 2.0 - 1.0;
                let tangent = a.tangent.xyz * w.x + b.tangent.xyz * w.y + c.tangent.xyz * w.z;
                let t = normalize(tangent - n * dot(n, tangent));
                let other = cross(n, t) * a.tangent.w * side;
                n = normalize(t * bump.x + other * bump.y + n * bump.z);
            }

            // A bumpy normal may mirror the viewer into the face itself, which would show black.
            // It is bent until the mirrored way leaves the face.
            var mirrored = reflect(-view, n);
            let clear = 0.9 * min(max(dot(flat_way, view), 0.0), 0.1);
            let above = dot(mirrored, flat_way);

            if above < clear {
                mirrored = normalize(mirrored + flat_way * (clear - above));
                n = normalize(mirrored + view);
            }

            let orm = read_map(material.maps.y, uv, uv_per_pixel).rgb;
            let metallic = orm.b * material.surface.x;
            s.n = n;
            s.diffuse = base.rgb * (1.0 - metallic);
            s.f0 = mix(vec3f(0.04), base.rgb, metallic);
            s.roughness = max(clamp(orm.g * material.surface.y, 0.05, 1.0), blur);
            s.occlusion = orm.r;

            light = material.emissive.rgb;

            if dot(n, frame.sun.xyz) > 0.0 {
                var lit = 1.0;

                if frame.sun.w > 0.5 {
                    lit = let_through(place + flat_way * lift, towards_sun(), frame.right.w * 2.0, footprint);
                }

                light += sunlight(s, view) * lit;
            }

            if blended {
                light += surrounding(s, view);
            }
        }

        var brought = keep * light * alpha;

        if bounces > 0u {
            brought = min(brought, vec3f(BRIGHTEST));
        }

        sum += brought;

        if blended {
            through += 1u;
            keep *= 1.0 - alpha;
            far = select(far - hit.t - lift, 0.0, through > THROUGH);
            origin = origin + direction * (hit.t + lift);
            continue;
        }

        if material.surface.w > 0.5 || bounces >= frame.counts.w {
            break;
        }

        var numbers = first;

        if bounces > 0u {
            numbers = vec3f(roll(), roll(), roll());
        }

        var next = onwards(s, view, numbers);

        if all(next.weight <= vec3f(0.0)) {
            break;
        }

        // A bumpy normal can point a way into the face: it is turned back out.
        let out = dot(next.direction, flat_way);

        if out < 0.0 {
            next.direction -= flat_way * (2.0 * out);
        }

        blur = max(blur, next.blur);
        slope = next.slope;
        keep *= next.weight * s.occlusion;
        bounces += 1u;

        if bounces > 1u {
            let stay = clamp(max(keep.x, max(keep.y, keep.z)), 0.05, 0.95);

            if roll() >= stay {
                break;
            }

            keep /= stay;
        }

        origin = place + flat_way * lift;
        direction = next.direction;
        far = frame.right.w * 4.0;
    }

    return sum;
}

// How near the surface in the middle of a pixel is, see-through ones left out.
fn near_along(start: vec3f, way: vec3f) -> f32 {
    var origin = start;
    var far = frame.right.w * 2.0;

    for (var through = 0u; through <= THROUGH; through++) {
        let hit = closest(origin, way, far, frame.corner.w);

        if hit.t < 0.0 {
            break;
        }

        let material = materials[triangles[hit.triangle].material];
        let a = corners[indices[hit.triangle * 3u]].position;
        let b = corners[indices[hit.triangle * 3u + 1u]].position;
        let c = corners[indices[hit.triangle * 3u + 2u]].position;
        let front = dot(cross(b - a, c - a), way) < 0.0;

        if material.other.x < 0.5 && (front || material.other.y > 0.5) {
            return dot(origin + way * hit.t - frame.middle.xyz, frame.to_eye.xyz);
        }

        far -= hit.t + frame.up.w;
        origin = origin + way * (hit.t + frame.up.w);
    }

    return EMPTY;
}

fn eye(at: vec2f) -> vec3f {
    let across = frame.right.xyz * at.x - frame.up.xyz * at.y;
    return frame.corner.xyz + across * frame.corner.w + frame.to_eye.xyz * frame.right.w;
}

// One more sample for each pixel of a tile.
@compute @workgroup_size(8, 8)
fn trace(@builtin(global_invocation_id) id: vec3u) {
    let pixel = tile.xy + id.xy;
    let res = frame.counts.x;

    if pixel.x >= res || pixel.y >= res {
        return;
    }

    let slot = pixel.y * res + pixel.x;
    let done = sums[slot];
    let sample = u32(done.w);
    let way = -frame.to_eye.xyz;

    if sample == 0u {
        nearness[slot] = near_along(eye(vec2f(pixel) + 0.5), way);
    }

    seed = mixed(slot ^ mixed(sample));
    let even = spread(slot, sample);
    var light = gathered(eye(vec2f(pixel) + even.within), way, vec3f(even.lobe, even.u, even.turn));

    // A number that is none would stay in the sum for good.
    if !all(light == light) {
        light = vec3f(0.0);
    }

    sums[slot] = done + vec4f(light, 1.0);
}
