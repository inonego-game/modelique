// The surfaces of a model: the picture itself, the depth the sun sees, and how near each pixel is.
// Z is up. Places are relative to the middle of what is shown. Colours are computed in light.

const PI: f32 = 3.14159265;
const SOLID: f32 = 0.0;
const TEXTURED: f32 = 1.0;

struct Frame {
    view: mat4x4f,
    sun_view: mat4x4f,
    to_eye: vec4f,      // w: the way of shading
    headlight: vec4f,
    sun: vec4f,         // w: 1 with shadows
    sun_light: vec4f,   // w: how far a place is lifted before its shadow is looked up
    sky: vec4f,
    ground: vec4f,
    middle: vec4f,
};

struct Material {
    base: vec4f,
    emissive: vec4f,    // w: alpha below which there is nothing, or -1
    surface: vec4f,     // metalness, roughness, has a normal map, unlit
    other: vec4f,       // x: blended
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;

@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var base_map: texture_2d<f32>;
@group(1) @binding(2) var orm_map: texture_2d<f32>;
@group(1) @binding(3) var normal_map: texture_2d<f32>;
@group(1) @binding(4) var texture_sampler: sampler;

struct In {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) tangent: vec4f,
    @location(4) tint: vec4f,
    @location(5) face_way: vec3f,
};

struct Out {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
    @location(3) tangent: vec4f,
    @location(4) tint: vec4f,
    @location(5) face_way: vec3f,
};

@vertex
fn vs(v: In) -> Out {
    return Out(frame.view * vec4f(v.position, 1.0), v.position, v.normal, v.uv, v.tangent, v.tint, v.face_way);
}

@vertex
fn vs_sun(v: In) -> Out {
    return Out(frame.sun_view * vec4f(v.position, 1.0), v.position, v.normal, v.uv, v.tangent, v.tint, v.face_way);
}

fn cut_out(uv: vec2f) {
    let alpha = textureSample(base_map, texture_sampler, uv).a * material.base.a;
    if alpha < material.emissive.w {
        discard;
    }
}

@fragment
fn fs_sun(v: Out) {
    cut_out(v.uv);
}

@fragment
fn fs_near(v: Out) -> @location(0) f32 {
    cut_out(v.uv);
    return dot(v.world - frame.middle.xyz, frame.to_eye.xyz);
}

fn lit_by_sun(world: vec3f, n: vec3f) -> f32 {
    if frame.sun.w < 0.5 {
        return 1.0;
    }

    let p = frame.sun_view * vec4f(world + n * frame.sun_light.w, 1.0);
    let uv = p.xy * vec2f(0.5, -0.5) + 0.5;
    let texel = 1.0 / f32(textureDimensions(shadow_map).x);
    var lit = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let at = uv + vec2f(f32(x), f32(y)) * texel;
            lit += textureSampleCompareLevel(shadow_map, shadow_sampler, at, p.z - 0.0005);
        }
    }
    return lit / 9.0;
}

fn environment(direction: vec3f) -> vec3f {
    return mix(frame.ground.rgb, frame.sky.rgb, clamp(direction.z * 0.5 + 0.5, 0.0, 1.0));
}

fn to_light(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

@fragment
fn fs(v: Out, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let base = textureSample(base_map, texture_sampler, v.uv) * material.base;
    let orm = textureSample(orm_map, texture_sampler, v.uv).rgb;
    let bump = textureSample(normal_map, texture_sampler, v.uv).xyz * 2.0 - 1.0;
    // The way the face itself looks, from how the place changes across the picture.
    var flat_way = normalize(cross(dpdx(v.world), dpdy(v.world)));

    if base.a < material.emissive.w {
        discard;
    }

    let alpha = select(1.0, base.a, material.other.x > 0.5);
    let side = select(-1.0, 1.0, front);
    let mode = frame.to_eye.w;

    if mode == SOLID {
        // One way for the whole face: the two triangles of a bent one would show as two faces.
        if dot(v.face_way, v.face_way) > 0.0 {
            flat_way = normalize(v.face_way);
        }
        if dot(flat_way, frame.to_eye.xyz) < 0.0 {
            flat_way = -flat_way;
        }
        // Seen from behind, a face is dark, so that turned ones show.
        let shade = 0.45 + 0.55 * max(dot(flat_way * side, frame.headlight.xyz), 0.0);
        return vec4f(to_light(v.tint.rgb * shade), 1.0);
    }

    if material.surface.w > 0.5 {
        return vec4f((base.rgb + material.emissive.rgb) * alpha, alpha);
    }

    var n = normalize(v.normal) * side;
    if material.surface.z > 0.5 && v.tangent.w != 0.0 {
        let t = normalize(v.tangent.xyz - n * dot(n, v.tangent.xyz));
        let b = cross(n, t) * v.tangent.w * side;
        n = normalize(t * bump.x + b * bump.y + n * bump.z);
    }

    if mode == TEXTURED {
        let shade = pow(0.45 + 0.55 * max(dot(n, frame.headlight.xyz), 0.0), 2.2);
        return vec4f((base.rgb * shade + material.emissive.rgb) * alpha, alpha);
    }

    let metallic = orm.b * material.surface.x;
    let roughness = clamp(orm.g * material.surface.y, 0.05, 1.0);
    let diffuse = base.rgb * (1.0 - metallic);
    let f0 = mix(vec3f(0.04), base.rgb, metallic);

    let view = frame.to_eye.xyz;
    let light = frame.sun.xyz;
    let half_way = normalize(view + light);
    let nl = max(dot(n, light), 0.0);
    let nv = max(dot(n, view), 1e-4);
    let nh = max(dot(n, half_way), 0.0);
    let vh = max(dot(view, half_way), 0.0);
    let a2 = pow(roughness, 4.0);
    let d = a2 / (PI * pow(nh * nh * (a2 - 1.0) + 1.0, 2.0));
    let vis = 0.5 / (nl * sqrt(nv * nv * (1.0 - a2) + a2) + nv * sqrt(nl * nl * (1.0 - a2) + a2) + 1e-5);
    let f = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
    let lit = lit_by_sun(v.world, n);
    var colour = (diffuse / PI * (1.0 - f) + d * vis * f) * frame.sun_light.rgb * nl * lit;

    // Light from all around: an analytic fit of the environment BRDF (Lazarov).
    let r = vec4f(-1.0, -0.0275, -0.572, 0.022) * roughness + vec4f(1.0, 0.0425, 1.04, -0.04);
    let a004 = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let ab = vec2f(-1.04, 1.04) * a004 + r.zw;
    let reflected = normalize(mix(reflect(-view, n), n, roughness * roughness));
    colour += (diffuse * environment(n) + (f0 * ab.x + ab.y) * environment(reflected)) * orm.r;

    return vec4f((colour + material.emissive.rgb) * alpha, alpha);
}
