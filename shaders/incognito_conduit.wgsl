// Cloak Living Shaders — Incognito Token Conduit (Shrunk-Down Optical Waterfall)
// Models the curved crimson -> gold -> white -> violet voxel particle stream crossing
// Cloak's 13-block Crown Firewall Plane, with physical crimson deflection sparks on blocked secrets.

struct Uniforms {
    res: vec2<f32>,
    pointer: vec2<f32>,
    time: f32,
    hover: f32,
    posture: f32,
    mode: f32,         // 0 = mixed/cloud+local, 1 = mostly local, 2 = paused/stopped
    rate: f32,         // 0..1 live throughput speed
    progress: f32,     // 0..1 cloud ratio (0=all local emerald, 1=all cloud gold->violet)
    maskPulse: f32,    // 0..1 PII mask amber flash at Firewall plane
    blockPulse: f32,   // 0..1 Secret blocked crimson impact & backward deflection
    clickAge: f32,     // seconds since click shockwave
    activeLane: f32,   // -1 = all, 0..5 = hovered app lane
    blockLane: f32,    // 0..5 = lane index where secret was blocked
    activeCount: f32,  // connected app lanes (1..6)
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn incognito_conduit_vs(@builtin(vertex_index) vid: u32) -> VOut {
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    var out: VOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x, y) * 0.5 + vec2<f32>(0.5, 0.5);
    return out;
}

fn ic_h21(p_in: vec2<f32>) -> f32 {
    var p = fract(p_in * vec2<f32>(127.1, 311.7));
    p += vec2<f32>(dot(p, p + vec2<f32>(34.23, 34.23)));
    return fract(p.x * p.y);
}

fn ic_rbox(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn waterfallSpectrum(s: f32, cloudMix: f32, posture: f32) -> vec3<f32> {
    let l0 = vec3<f32>(0.04, 0.66, 0.50);
    let l1 = vec3<f32>(0.12, 0.88, 0.74);
    let l2 = vec3<f32>(0.88, 0.98, 0.96);
    let l3 = vec3<f32>(0.22, 0.62, 0.98);

    var c0 = vec3<f32>(0.96, 0.20, 0.16);
    var c1 = vec3<f32>(0.99, 0.68, 0.12);
    let c2 = vec3<f32>(0.99, 0.97, 0.94);
    var c3 = vec3<f32>(0.58, 0.36, 0.99);
    if (posture > 0.5 && posture < 1.5) {
        c0 = vec3<f32>(0.52, 0.24, 0.96);
        c1 = vec3<f32>(0.88, 0.52, 0.98);
        c3 = vec3<f32>(0.28, 0.74, 0.98);
    }

    let k0 = mix(l0, c0, cloudMix);
    let k1 = mix(l1, c1, cloudMix);
    let k2 = mix(l2, c2, cloudMix);
    let k3 = mix(l3, c3, cloudMix);
    if (s < 0.34) { return mix(k0, k1, s / 0.34); }
    if (s < 0.66) { return mix(k1, k2, (s - 0.34) / 0.32); }
    return mix(k2, k3, (s - 0.66) / 0.34);
}

@fragment
fn incognito_conduit_fs(in: VOut) -> @location(0) vec4<f32> {
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let asp = u.res.x / max(1.0, u.res.y);
    let p = vec2<f32>((uv.x - 0.5) * asp, uv.y - 0.5);
    let mp = vec2<f32>((u.pointer.x - 0.5) * asp, u.pointer.y - 0.5);
    let mDist = length(p - mp);

    let pausedDim = select(1.0, 0.32, u.mode > 1.5);
    let flowSpeed = (0.35 + u.rate * 1.45) * select(1.0, 0.08, u.mode > 1.5);
    let cloudMix = select(clamp(u.progress, 0.0, 1.0), 0.0, u.posture > 1.5);

    var col = vec3<f32>(0.024, 0.026, 0.036);

    // Subtle precision telemetry grid
    let gx = abs(fract(uv.x * 18.0) - 0.5);
    let gy = abs(fract(uv.y * 6.0) - 0.5);
    let grid = smoothstep(0.47, 0.50, max(gx, gy));
    col += vec3<f32>(0.05, 0.06, 0.09) * grid * 0.45;

    // Curved optical funnel sweeping from left ingress lanes up/out into the right spectral waterfall
    let firewallX = 0.48;
    let warpY = uv.y + (u.pointer.y - uv.y) * exp(-mDist * 2.8) * u.hover * 0.10;
    let spineX = 0.54 - 0.44 * exp(-(1.0 - warpY) * 2.85) + sin(warpY * 6.2 - u.time * 0.9) * 0.012;
    let dX = uv.x - spineX;
    let width = mix(0.18, 0.42, pow(1.0 - warpY, 1.1));
    let nx = clamp((dX + width * 0.38) / width, 0.0, 1.0);
    let env = smoothstep(-0.06, 0.05, dX + width * 0.38) * exp(-max(0.0, dX - width * 0.16) * 5.2);

    // Incoming per-app horizontal filaments feeding into the left edge of the curve
    let lanes = max(1.0, min(6.0, u.activeCount));
    var laneEnergy = 0.0;
    for (var i: i32 = 0; i < 6; i = i + 1) {
        let fi = f32(i);
        if (fi >= lanes) { break; }
        let ly = (fi + 0.5) / lanes;
        let isFocused = (u.activeLane < -0.5) || (abs(u.activeLane - fi) < 0.4);
        let focusGain = select(0.28, 1.0, isFocused);
        // Smoothly bend each lane into the funnel curve as x approaches spineX
        let targetY = mix(ly, 0.14 + fi * 0.08, smoothstep(0.05, spineX, uv.x));
        let dy = abs(uv.y - targetY);
        let pulse = 0.55 + 0.45 * sin(uv.x * 26.0 - u.time * (3.2 + fi * 0.7) * flowSpeed + fi * 2.1);
        let fil = exp(-dy * 52.0) * smoothstep(spineX + 0.08, 0.0, uv.x) * pulse * focusGain;
        laneEnergy += fil;
    }

    let ribbonCol = waterfallSpectrum(nx, cloudMix, u.posture);
    col += ribbonCol * env * 0.28 * pausedDim;
    col += mix(vec3<f32>(0.12, 0.84, 0.68), vec3<f32>(0.98, 0.68, 0.24), cloudMix) * laneEnergy * 0.34 * pausedDim;

    // 3 parallax layers of crisp glowing voxel particles (matching video's quantized waterfall)
    for (var l: i32 = 0; l < 3; l = l + 1) {
        let lf = f32(l);
        let scX = select(select(130.0, 86.0, l == 1), 52.0, l == 0);
        let scY = scX * 0.44;
        let spd = (0.55 + lf * 0.42) * flowSpeed;
        let q = vec2<f32>((dX - u.time * spd * 0.06) * scX, (warpY - u.time * spd * 0.24) * scY);
        let cell = floor(q);
        let f = fract(q) - vec2<f32>(0.5, 0.5);
        let rnd = ic_h21(cell + vec2<f32>(lf * 23.0, 7.3));
        let scatter = smoothstep(0.50, 1.05, nx);
        let thresh = mix(0.20, 0.85, scatter) + lf * 0.09;
        if (rnd > thresh && env > 0.015) {
            let sz = mix(0.40, 0.24, lf * 0.38) * (0.65 + 0.5 * fract(rnd * 19.3));
            let pxMask = smoothstep(sz, sz - 0.14, max(abs(f.x), abs(f.y)));
            let tw = 0.72 + 0.28 * sin(u.time * (3.5 + rnd * 6.0) + rnd * 31.0);
            let pCol = mix(ribbonCol, vec3<f32>(1.0, 1.0, 1.0), scatter * 0.72);
            col += pCol * pxMask * env * tw * (0.64 - lf * 0.13) * pausedDim;
        }
    }

    // Center Firewall Plane + 13-Block Regents Crown Prism Seal
    let dWall = abs(uv.x - firewallX);
    let wallTint = mix(
        mix(vec3<f32>(0.36, 0.46, 0.64), vec3<f32>(0.98, 0.66, 0.14), u.maskPulse),
        vec3<f32>(0.98, 0.18, 0.18),
        u.blockPulse
    );
    col += wallTint * exp(-dWall * 110.0) * (0.35 + 0.55 * max(u.maskPulse, u.blockPulse));

    // Crown etched on the Firewall plane
    let cOrg = vec2<f32>((firewallX - 0.5) * asp, 0.0);
    let cp = (p - cOrg) / 0.072;
    var cFill = 0.0;
    var cRim = 0.0;
    for (var r: i32 = 0; r < 3; r = r + 1) {
        for (var c: i32 = 0; c < 5; c = c + 1) {
            if (r == 0 && (c == 1 || c == 3)) { continue; }
            let bc = vec2<f32>((f32(c) - 2.0) * 1.28, (f32(r) - 1.0) * 1.28);
            let d = ic_rbox(cp - bc, vec2<f32>(0.50, 0.50), 0.10);
            cFill += smoothstep(0.06, -0.04, d);
            cRim += smoothstep(0.14, 0.0, abs(d));
        }
    }
    col = mix(col, wallTint * 0.45 + vec3<f32>(0.08, 0.09, 0.12), clamp(cFill, 0.0, 1.0) * 0.72);
    col += mix(vec3<f32>(0.92, 0.95, 1.0), wallTint, 0.55) * clamp(cRim, 0.0, 1.0) * (0.42 + 0.45 * max(u.maskPulse, u.blockPulse));

    // Crimson Secret-Blocked Deflection Burst (0 bytes cross firewallX!)
    if (u.blockPulse > 0.01) {
        let bY = (clamp(u.blockLane, 0.0, lanes - 1.0) + 0.5) / lanes;
        let impact = vec2<f32>((firewallX - 0.5) * asp, bY - 0.5);
        let rel = p - impact;
        let distImp = length(rel);
        // Bright impact beacon on the firewall edge
        let beacon = exp(-distImp * 14.0) + exp(-abs(distImp - 0.09 - 0.04 * sin(u.time * 5.0)) * 55.0) * 0.85;
        col += vec3<f32>(1.0, 0.16, 0.14) * beacon * u.blockPulse * 1.15;
        // Deflected crimson voxel sparks flying strictly BACKWARD (rel.x < 0)
        if (rel.x <= 0.02) {
            let sq = vec2<f32>((rel.x + u.time * 0.85) * 42.0, (rel.y * 1.15 + rel.x * rel.x * 1.8) * 42.0);
            let scell = floor(sq);
            let sf = fract(sq) - vec2<f32>(0.5, 0.5);
            let sr = ic_h21(scell + vec2<f32>(91.7, 13.1));
            let cone = exp(-distImp * 3.4) * smoothstep(0.02, -0.02, rel.x);
            if (sr > 0.58 && cone > 0.03) {
                let sm = smoothstep(0.34, 0.18, max(abs(sf.x), abs(sf.y)));
                col += vec3<f32>(1.0, 0.24, 0.18) * sm * cone * u.blockPulse * 1.35;
            }
        }
    }

    // Hover flare + click inspection ripple
    col += waterfallSpectrum(0.45, cloudMix, u.posture) * exp(-mDist * 5.0) * u.hover * 0.18;
    if (u.clickAge < 1.4) {
        let ring = exp(-abs(mDist - u.clickAge * 1.1) * 20.0) * (1.0 - u.clickAge / 1.4);
        col += vec3<f32>(1.0, 0.92, 0.82) * ring * 0.48;
    }

    let dither = (ic_h21(uv * u.res + vec2<f32>(u.time, u.time)) - 0.5) / 255.0;
    return vec4<f32>(clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
