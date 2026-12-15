// Cloak Living Shaders — Deterministic 13-Block Regents Crown Stage Loader
// Each of the 13 crown blocks illuminates sequentially with real startup,
// Tor 4-step bootstrap, VM boot, model mmap, or ZK proving progress (`u.progress`).

struct Uniforms {
    res: vec2<f32>,
    pointer: vec2<f32>,
    time: f32,
    hover: f32,
    posture: f32,      // 0=Gold/Cloud, 1=Tor Violet, 2=Local Emerald, 3=Offline Silver
    mode: f32,
    rate: f32,
    progress: f32,     // 0..1 deterministic completion across 13 blocks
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
fn crown_loader_vs(@builtin(vertex_index) vid: u32) -> VOut {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    var out: VOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x, y) * 0.5 + vec2<f32>(0.5, 0.5);
    return out;
}

fn cl_rbox(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn crown_loader_fs(in: VOut) -> @location(0) vec4<f32> {
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let asp = u.res.x / max(1.0, u.res.y);
    let p = vec2<f32>((uv.x - 0.5) * asp, uv.y - 0.5);

    var tint = vec3<f32>(0.98, 0.68, 0.18);
    if (u.posture > 0.5 && u.posture < 1.5) { tint = vec3<f32>(0.64, 0.40, 0.99); }
    else if (u.posture > 1.5 && u.posture < 2.5) { tint = vec3<f32>(0.08, 0.80, 0.62); }
    else if (u.posture > 2.5) { tint = vec3<f32>(0.62, 0.66, 0.74); }

    var col = vec3<f32>(0.045, 0.048, 0.062) + tint * exp(-length(p) * 3.0) * 0.14;
    let cp = p / 0.19;
    let progBlocks = clamp(u.progress, 0.0, 1.0) * 13.0;
    var idx = 0.0;

    // Order bottom-to-top so loading fills the crown base and culminates in the 3 peaks
    for (var ri: i32 = 2; ri >= 0; ri = ri - 1) {
        for (var c: i32 = 0; c < 5; c = c + 1) {
            if (ri == 0 && (c == 1 || c == 3)) { continue; }
            let bc = vec2<f32>((f32(c) - 2.0) * 1.30, (f32(ri) - 1.0) * 1.30);
            let d = cl_rbox(cp - bc, vec2<f32>(0.50, 0.50), 0.12);
            let fill = smoothstep(0.06, -0.05, d);
            let rim = smoothstep(0.14, 0.0, abs(d));
            let activeWave = 0.5 + 0.5 * sin(u.time * 4.2 - idx * 0.5);
            let stateLit = select(
                select(0.14 + 0.10 * activeWave, 0.55 + 0.45 * activeWave, idx < progBlocks + 1.2),
                1.0,
                idx < progBlocks
            );
            let bCol = mix(vec3<f32>(0.36, 0.39, 0.46), mix(tint, vec3<f32>(1.0, 1.0, 1.0), 0.35), stateLit);
            col += bCol * fill * (0.28 + 0.72 * stateLit) + tint * rim * stateLit * 0.35;
            idx = idx + 1.0;
        }
    }
    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
