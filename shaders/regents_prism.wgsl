// Cloak Living Shaders — Regents Command Optical Prism & 13-Block Crown Lattice
// Single-source WGSL compiled to Apple Silicon Metal via Rust `naga` + `xcrun metal`,
// and directly runnable in WebGPU / `vgpu` on Windows, Linux, and web.

struct Uniforms {
    res: vec2<f32>,
    pointer: vec2<f32>,
    time: f32,
    hover: f32,
    posture: f32,
    mode: f32,
    rate: f32,
    progress: f32,
    maskPulse: f32,
    blockPulse: f32,
    clickAge: f32,
    activeLane: f32,
    blockLane: f32,
    activeCount: f32,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn regents_prism_vs(@builtin(vertex_index) vid: u32) -> VOut {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    var out: VOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x, y) * 0.5 + vec2<f32>(0.5, 0.5);
    return out;
}

fn rp_h21(p_in: vec2<f32>) -> f32 {
    var p = fract(p_in * vec2<f32>(123.34, 456.21));
    p += vec2<f32>(dot(p, p + vec2<f32>(45.32, 45.32)));
    return fract(p.x * p.y);
}

fn rp_rbox(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn spectrum(s: f32, posture: f32, intent: f32) -> vec3<f32> {
    var c0 = vec3<f32>(0.95, 0.22, 0.18);
    var c1 = vec3<f32>(0.98, 0.66, 0.14);
    let c2 = vec3<f32>(0.98, 0.96, 0.92);
    var c3 = vec3<f32>(0.55, 0.36, 0.98);
    if (posture > 1.5 && posture < 2.5) {
        c0 = vec3<f32>(0.06, 0.68, 0.52);
        c1 = vec3<f32>(0.14, 0.85, 0.72);
        c3 = vec3<f32>(0.24, 0.58, 0.98);
    } else if (posture > 0.5 && posture < 1.5) {
        c0 = vec3<f32>(0.46, 0.24, 0.92);
        c1 = vec3<f32>(0.86, 0.56, 0.98);
        c3 = vec3<f32>(0.24, 0.72, 0.96);
    } else if (posture > 2.5) {
        c0 = vec3<f32>(0.35, 0.38, 0.44);
        c1 = vec3<f32>(0.62, 0.66, 0.74);
        c3 = vec3<f32>(0.45, 0.48, 0.56);
    }
    if (intent > 0.5 && intent < 1.5) {
        c0 = mix(c0, vec3<f32>(0.16, 0.78, 0.96), 0.55);
    }
    if (intent > 1.5) {
        c3 = mix(c3, vec3<f32>(0.98, 0.54, 0.14), 0.55);
    }
    if (s < 0.35) {
        return mix(c0, c1, s / 0.35);
    }
    if (s < 0.68) {
        return mix(c1, c2, (s - 0.35) / 0.33);
    }
    return mix(c2, c3, (s - 0.68) / 0.32);
}

@fragment
fn regents_prism_fs(in: VOut) -> @location(0) vec4<f32> {
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let asp = u.res.x / max(1.0, u.res.y);
    let p = vec2<f32>((uv.x - 0.5) * asp, uv.y - 0.5);
    let mp = vec2<f32>((u.pointer.x - 0.5) * asp, u.pointer.y - 0.5);
    let dp = p - mp;
    let mDist = length(dp);
    let bend = exp(-mDist * 2.2) * u.hover * 0.11;

    let spine = 0.28 * asp - 0.52 * exp(-(1.0 - uv.y) * 3.1)
        + sin(uv.y * 5.0 - u.time * 0.8) * 0.025 + bend * sign(dp.x);
    let dSpine = p.x - spine;
    let bandW = mix(0.24, 0.52, pow(1.0 - uv.y, 1.15));
    let nx = clamp((dSpine + bandW * 0.42) / bandW, 0.0, 1.0);
    let env = smoothstep(-0.08, 0.06, dSpine + bandW * 0.42) * exp(-max(0.0, dSpine - bandW * 0.18) * 3.4);

    let glow = spectrum(nx, u.posture, u.mode);
    var col = vec3<f32>(0.043, 0.046, 0.062) + glow * env * 0.28 * smoothstep(0.08, 0.55, uv.x);

    for (var l: i32 = 0; l < 3; l = l + 1) {
        let lf = f32(l);
        let sc = select(select(112.0, 74.0, l == 1), 44.0, l == 0);
        let spd = select(select(1.35, 0.92, l == 1), 0.55, l == 0);
        let q = vec2<f32>(dSpine * sc, (uv.y - u.time * spd * 0.22) * sc * 0.55);
        let cell = floor(q);
        let f = fract(q) - vec2<f32>(0.5, 0.5);
        let rnd = rp_h21(cell + vec2<f32>(lf * 17.0, 3.1));
        let scat = smoothstep(0.55, 1.1, nx);
        if (rnd > mix(0.24, 0.86, scat) + lf * 0.08 && env > 0.02) {
            let sz = mix(0.38, 0.22, lf * 0.4) * (0.65 + 0.5 * fract(rnd * 13.7));
            let mask = smoothstep(sz, sz - 0.14, max(abs(f.x), abs(f.y)));
            let tw = 0.72 + 0.28 * sin(u.time * (3.0 + rnd * 5.0) + rnd * 40.0);
            col += mix(glow, vec3<f32>(1.0, 1.0, 1.0), scat * 0.65) * mask * env * tw * (0.55 - lf * 0.11);
        }
    }

    // Authentic 13-block 5x3 Regents Crown SDF lattice
    let cOrg = vec2<f32>(0.27 * asp, 0.0) + (mp - vec2<f32>(0.27 * asp, 0.0)) * (0.04 * u.hover);
    let cp = (p - cOrg) / 0.115;
    var cLit = 0.0;
    var cRim = 0.0;
    for (var r: i32 = 0; r < 3; r = r + 1) {
        for (var c: i32 = 0; c < 5; c = c + 1) {
            if (r == 0 && (c == 1 || c == 3)) { continue; }
            let bc = vec2<f32>((f32(c) - 2.0) * 1.28, (f32(r) - 1.0) * 1.28);
            let d = rp_rbox(cp - bc, vec2<f32>(0.50, 0.50), 0.10);
            let ph = sin(u.time * 1.8 - f32(c) * 0.55 - f32(r) * 0.7);
            let px = exp(-length((cOrg + bc * 0.115) - mp) * 4.0) * u.hover;
            cLit += smoothstep(0.05, -0.04, d) * (0.34 + 0.20 * ph + 0.45 * px);
            cRim += smoothstep(0.11, 0.0, abs(d)) * (0.42 + 0.26 * ph + 0.38 * px);
        }
    }
    let cTint = mix(spectrum(0.52 + 0.25 * sin(u.time * 0.6), u.posture, u.mode), vec3<f32>(1.0, 1.0, 1.0), 0.42);
    col += cTint * cLit * 0.48 + vec3<f32>(1.0, 1.0, 1.0) * cRim * 0.38;
    col += spectrum(0.45, u.posture, u.mode) * exp(-mDist * 4.5) * u.hover * 0.22;

    if (u.clickAge < 1.6) {
        let ring = exp(-abs(mDist - u.clickAge * 1.15) * 16.0) * (1.0 - u.clickAge / 1.6);
        col += vec3<f32>(1.0, 0.92, 0.80) * ring * 0.55;
    }
    let dither = (rp_h21(uv * u.res + vec2<f32>(u.time, u.time)) - 0.5) / 255.0;
    return vec4<f32>(clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
