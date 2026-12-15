// Cloak Living Shaders — Local vs. Cloud LLM Thinking & Token-Cadence Strip
// Distinct silicon emerald-teal signature for on-device Local models vs.
// warm gold-to-violet attested optical beam for Cloud / Tor inference.

struct Uniforms {
    res: vec2<f32>,
    pointer: vec2<f32>,
    time: f32,
    hover: f32,
    posture: f32,
    mode: f32,         // 0 = Local (emerald), 1 = Cloud (gold->violet), 2 = Rewriting (amber->violet)
    rate: f32,         // 0..1 token cadence / streaming velocity
    progress: f32,     // 0 = starting/prefill, 0.5 = thinking, 1.0 = streaming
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
fn llm_thinking_vs(@builtin(vertex_index) vid: u32) -> VOut {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    var out: VOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x, y) * 0.5 + vec2<f32>(0.5, 0.5);
    return out;
}

fn lt_h21(p_in: vec2<f32>) -> f32 {
    var p = fract(p_in * vec2<f32>(123.34, 456.21));
    p += vec2<f32>(dot(p, p + vec2<f32>(45.32, 45.32)));
    return fract(p.x * p.y);
}

fn lt_rbox(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn llm_thinking_fs(in: VOut) -> @location(0) vec4<f32> {
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let asp = u.res.x / max(1.0, u.res.y);
    let p = vec2<f32>((uv.x - 0.5) * asp, uv.y - 0.5);
    let isCloud = u.mode > 0.5;
    let isRewrite = u.mode > 1.5;

    let cA = select(vec3<f32>(0.05, 0.72, 0.55), select(vec3<f32>(0.98, 0.68, 0.16), vec3<f32>(0.98, 0.52, 0.14), isRewrite), isCloud);
    let cB = select(vec3<f32>(0.18, 0.88, 0.82), vec3<f32>(0.62, 0.38, 0.99), isCloud);
    var col = vec3<f32>(0.045, 0.048, 0.062);

    // Flowing laminar token beam across the strip
    let spd = 1.1 + u.rate * 2.8;
    let waveY = sin(uv.x * 9.0 - u.time * spd * 1.4) * (0.09 + 0.07 * u.progress);
    let dy = abs((uv.y - 0.5) - waveY);
    let beam = exp(-dy * 7.5);
    let grad = mix(cA, cB, clamp(uv.x, 0.0, 1.0));
    col += grad * beam * (0.28 + 0.16 * sin(uv.x * 14.0 - u.time * spd * 2.0));

    // Quantized token stream voxels
    let q = vec2<f32>((uv.x - u.time * spd * 0.18) * 48.0, (uv.y - 0.5 - waveY) * 14.0);
    let cell = floor(q);
    let f = fract(q) - vec2<f32>(0.5, 0.5);
    let rnd = lt_h21(cell + vec2<f32>(5.3, 19.7));
    if (rnd > mix(0.62, 0.34, clamp(u.rate + u.progress * 0.4, 0.0, 1.0))) {
        let m = smoothstep(0.38, 0.20, max(abs(f.x), abs(f.y))) * beam;
        col += mix(grad, vec3<f32>(1.0, 1.0, 1.0), 0.45) * m * 0.65;
    }

    // Miniature 13-block Crown resonance mark anchored on the left
    let crownX = -0.5 * asp + 0.62;
    let cp = (p - vec2<f32>(crownX, 0.0)) / 0.145;
    var cLit = 0.0;
    for (var r: i32 = 0; r < 3; r = r + 1) {
        for (var c: i32 = 0; c < 5; c = c + 1) {
            if (r == 0 && (c == 1 || c == 3)) { continue; }
            let bc = vec2<f32>((f32(c) - 2.0) * 1.32, (f32(r) - 1.0) * 1.32);
            let d = lt_rbox(cp - bc, vec2<f32>(0.50, 0.50), 0.12);
            let ph = 0.5 + 0.5 * sin(u.time * (2.6 + u.rate * 3.0) - f32(c) * 0.65 - f32(r) * 0.8);
            cLit += smoothstep(0.08, -0.05, d) * (0.45 + 0.55 * ph);
        }
    }
    col += mix(cA, vec3<f32>(1.0, 1.0, 1.0), 0.55) * clamp(cLit, 0.0, 1.2) * 0.85;

    let dither = (lt_h21(uv * u.res + vec2<f32>(u.time, u.time)) - 0.5) / 255.0;
    return vec4<f32>(clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
