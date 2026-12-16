//! Zero-dependency pure-Rust ISO/IEC 18004 QR Code matrix encoder (Byte mode,
//! Error Correction Level M, Versions 1–16, payloads up to 450 bytes).
//!
//! Used by the Regents Phone Companion (`cloak-handoff` pairing invites),
//! `aztec-zktls` Revolut handoff links, and PKCE device links to render crisp,
//! camera-scannable monochrome QR matrices with a 4-module white quiet zone.

/// Monochrome QR symbol matrix (`size × size` modules, row-major, `true` = dark).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    #[inline]
    pub fn get(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }
}

/// ISO/IEC 18004 Table 9 parameters for Error Correction Level M (Versions 1..=16).
struct VersionSpec {
    version: usize,
    total_data_cw: usize,
    ec_cw_per_block: usize,
    g1_blocks: usize,
    g1_data_cw: usize,
    g2_blocks: usize,
    g2_data_cw: usize,
}

impl VersionSpec {
    const fn new(
        version: usize,
        total_data_cw: usize,
        ec_cw_per_block: usize,
        g1_blocks: usize,
        g1_data_cw: usize,
        g2_blocks: usize,
        g2_data_cw: usize,
    ) -> Self {
        Self {
            version,
            total_data_cw,
            ec_cw_per_block,
            g1_blocks,
            g1_data_cw,
            g2_blocks,
            g2_data_cw,
        }
    }
}

const VERSIONS_M: [VersionSpec; 16] = [
    VersionSpec::new(1, 16, 10, 1, 16, 0, 0),
    VersionSpec::new(2, 28, 16, 1, 28, 0, 0),
    VersionSpec::new(3, 44, 26, 1, 44, 0, 0),
    VersionSpec::new(4, 64, 18, 2, 32, 0, 0),
    VersionSpec::new(5, 86, 24, 2, 43, 0, 0),
    VersionSpec::new(6, 108, 16, 4, 27, 0, 0),
    VersionSpec::new(7, 124, 18, 4, 31, 0, 0),
    VersionSpec::new(8, 154, 22, 2, 38, 2, 39),
    VersionSpec::new(9, 182, 22, 3, 36, 2, 37),
    VersionSpec::new(10, 216, 26, 4, 43, 1, 44),
    VersionSpec::new(11, 254, 30, 1, 50, 4, 51),
    VersionSpec::new(12, 290, 22, 6, 36, 2, 37),
    VersionSpec::new(13, 334, 22, 8, 37, 1, 38),
    VersionSpec::new(14, 365, 24, 4, 40, 5, 41),
    VersionSpec::new(15, 415, 24, 5, 41, 5, 42),
    VersionSpec::new(16, 453, 28, 7, 45, 3, 46),
];

/// Encodes `payload` into a Byte-mode, Error-Correction-Level-M QR code matrix.
/// Returns `None` if `payload` is empty or exceeds Version 16-M capacity (450 bytes).
pub fn encode_qr(payload: &[u8]) -> Option<QrMatrix> {
    if payload.is_empty() {
        return None;
    }
    let spec = VERSIONS_M.iter().find(|s| {
        let count_bits = if s.version <= 9 { 8 } else { 16 };
        let needed_bits = 4 + count_bits + payload.len().saturating_mul(8);
        needed_bits <= s.total_data_cw * 8
    })?;

    let data_codewords = encode_byte_mode_data(payload, spec);
    let interleaved = add_reed_solomon_and_interleave(&data_codewords, spec);

    let size = spec.version * 4 + 17;
    let mut base_modules = vec![false; size * size];
    let mut is_function = vec![false; size * size];

    draw_function_patterns(spec.version, size, &mut base_modules, &mut is_function);
    place_data_bits(size, &interleaved, &mut base_modules, &is_function);

    let mut best_modules = Vec::new();
    let mut best_penalty = u32::MAX;
    for mask in 0u8..8 {
        let mut candidate = base_modules.clone();
        apply_mask(size, mask, &mut candidate, &is_function);
        draw_format_bits(size, mask, &mut candidate);
        let score = penalty_score(size, &candidate);
        if score < best_penalty {
            best_penalty = score;
            best_modules = candidate;
        }
    }

    Some(QrMatrix {
        size,
        modules: best_modules,
    })
}

fn push_bits(buf: &mut Vec<bool>, value: u32, width: usize) {
    for shift in (0..width).rev() {
        buf.push(((value >> shift) & 1) != 0);
    }
}

fn encode_byte_mode_data(payload: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let cap_bits = spec.total_data_cw * 8;
    let mut bits = Vec::with_capacity(cap_bits);
    push_bits(&mut bits, 0b0100, 4);
    let count_width = if spec.version <= 9 { 8 } else { 16 };
    push_bits(&mut bits, payload.len() as u32, count_width);
    for &b in payload {
        push_bits(&mut bits, u32::from(b), 8);
    }
    let term_len = (cap_bits - bits.len()).min(4);
    bits.extend(std::iter::repeat_n(false, term_len));
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut out = Vec::with_capacity(spec.total_data_cw);
    for chunk in bits.as_chunks::<8>().0 {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | u8::from(bit);
        }
        out.push(byte);
    }
    let mut pad_toggle = false;
    while out.len() < spec.total_data_cw {
        out.push(if pad_toggle { 0x11 } else { 0xEC });
        pad_toggle = !pad_toggle;
    }
    out
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut res = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            res ^= a;
        }
        let carry = (a & 0x80) != 0;
        a <<= 1;
        if carry {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    res
}

fn rs_generator_poly(degree: usize) -> Vec<u8> {
    let mut poly = vec![0u8; degree];
    poly[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            let next = if j + 1 < degree { poly[j + 1] } else { 0 };
            poly[j] = gf_mul(poly[j], root) ^ next;
        }
        root = gf_mul(root, 2);
    }
    poly
}

fn rs_remainder(data: &[u8], gen_poly: &[u8]) -> Vec<u8> {
    let deg = gen_poly.len();
    let mut rem = vec![0u8; deg];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.copy_within(1..deg, 0);
        rem[deg - 1] = 0;
        for j in 0..deg {
            rem[j] ^= gf_mul(gen_poly[j], factor);
        }
    }
    rem
}

fn add_reed_solomon_and_interleave(data: &[u8], spec: &VersionSpec) -> Vec<u8> {
    let gen_poly = rs_generator_poly(spec.ec_cw_per_block);
    let total_blocks = spec.g1_blocks + spec.g2_blocks;
    let mut data_blocks: Vec<&[u8]> = Vec::with_capacity(total_blocks);
    let mut ec_blocks: Vec<Vec<u8>> = Vec::with_capacity(total_blocks);
    let mut offset = 0usize;
    for _ in 0..spec.g1_blocks {
        let blk = &data[offset..offset + spec.g1_data_cw];
        offset += spec.g1_data_cw;
        ec_blocks.push(rs_remainder(blk, &gen_poly));
        data_blocks.push(blk);
    }
    for _ in 0..spec.g2_blocks {
        let blk = &data[offset..offset + spec.g2_data_cw];
        offset += spec.g2_data_cw;
        ec_blocks.push(rs_remainder(blk, &gen_poly));
        data_blocks.push(blk);
    }

    let max_data_len = spec.g1_data_cw.max(spec.g2_data_cw);
    let total_out = spec.total_data_cw + total_blocks * spec.ec_cw_per_block;
    let mut out = Vec::with_capacity(total_out);
    for i in 0..max_data_len {
        for blk in &data_blocks {
            if let Some(&b) = blk.get(i) {
                out.push(b);
            }
        }
    }
    for i in 0..spec.ec_cw_per_block {
        for ec in &ec_blocks {
            out.push(ec[i]);
        }
    }
    out
}

fn set_fn(size: usize, x: usize, y: usize, dark: bool, mods: &mut [bool], is_fn: &mut [bool]) {
    let idx = y * size + x;
    mods[idx] = dark;
    is_fn[idx] = true;
}

fn draw_finder(size: usize, ox: isize, oy: isize, mods: &mut [bool], is_fn: &mut [bool]) {
    for dy in -1isize..=7 {
        for dx in -1isize..=7 {
            let x = ox + dx;
            let y = oy + dy;
            if x < 0 || y < 0 || x >= size as isize || y >= size as isize {
                continue;
            }
            let dark = (0..=6).contains(&dx)
                && (0..=6).contains(&dy)
                && (dx == 0
                    || dx == 6
                    || dy == 0
                    || dy == 6
                    || ((2..=4).contains(&dx) && (2..=4).contains(&dy)));
            set_fn(size, x as usize, y as usize, dark, mods, is_fn);
        }
    }
}

fn alignment_positions(version: usize, size: usize) -> Vec<usize> {
    if version == 1 {
        return Vec::new();
    }
    let num = version / 7 + 2;
    let step = ((version * 4 + num * 2 + 1) / (num * 2 - 2)) * 2;
    let mut pos = Vec::with_capacity(num);
    pos.push(6);
    let mut tail = Vec::with_capacity(num - 1);
    let mut cur = size - 7;
    for _ in 1..num {
        tail.push(cur);
        cur = cur.saturating_sub(step);
    }
    tail.reverse();
    pos.extend(tail);
    pos
}

fn draw_alignment(size: usize, cx: usize, cy: usize, mods: &mut [bool], is_fn: &mut [bool]) {
    for dy in -2isize..=2 {
        for dx in -2isize..=2 {
            let dark = dx.abs().max(dy.abs()) != 1;
            set_fn(
                size,
                (cx as isize + dx) as usize,
                (cy as isize + dy) as usize,
                dark,
                mods,
                is_fn,
            );
        }
    }
}

fn draw_version_bits(version: usize, size: usize, mods: &mut [bool], is_fn: &mut [bool]) {
    if version < 7 {
        return;
    }
    let mut rem = version as u32;
    for _ in 0..12 {
        rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
    }
    let bits = ((version as u32) << 12) | rem;
    for i in 0..18usize {
        let dark = ((bits >> i) & 1) != 0;
        let a = size - 11 + (i % 3);
        let b = i / 3;
        set_fn(size, a, b, dark, mods, is_fn);
        set_fn(size, b, a, dark, mods, is_fn);
    }
}

fn draw_function_patterns(version: usize, size: usize, mods: &mut [bool], is_fn: &mut [bool]) {
    for i in 0..size {
        set_fn(size, 6, i, i.is_multiple_of(2), mods, is_fn);
        set_fn(size, i, 6, i.is_multiple_of(2), mods, is_fn);
    }
    draw_finder(size, 0, 0, mods, is_fn);
    draw_finder(size, (size - 7) as isize, 0, mods, is_fn);
    draw_finder(size, 0, (size - 7) as isize, mods, is_fn);

    let coords = alignment_positions(version, size);
    for &cy in &coords {
        for &cx in &coords {
            let overlaps_finder =
                (cx <= 8 && cy <= 8) || (cx <= 8 && cy >= size - 9) || (cx >= size - 9 && cy <= 8);
            if !overlaps_finder {
                draw_alignment(size, cx, cy, mods, is_fn);
            }
        }
    }

    // Reserve format info cells and set the fixed dark module at (8, size - 8).
    for i in 0..=8 {
        if i != 6 {
            set_fn(size, 8, i, false, mods, is_fn);
            set_fn(size, i, 8, false, mods, is_fn);
        }
    }
    for i in 0..8 {
        set_fn(size, size - 8 + i, 8, false, mods, is_fn);
    }
    for i in 0..7 {
        set_fn(size, 8, size - 7 + i, false, mods, is_fn);
    }
    set_fn(size, 8, size - 8, true, mods, is_fn);

    draw_version_bits(version, size, mods, is_fn);
}

fn place_data_bits(size: usize, codewords: &[u8], mods: &mut [bool], is_fn: &[bool]) {
    let total_bits = codewords.len() * 8;
    let mut bit_idx = 0usize;
    let mut upward = true;
    let mut right = size as isize - 1;
    while right >= 1 {
        if right == 6 {
            right -= 1;
        }
        for step in 0..size {
            let y = if upward { size - 1 - step } else { step };
            for dx in 0..2isize {
                let x = (right - dx) as usize;
                let idx = y * size + x;
                if !is_fn[idx] {
                    let dark = if bit_idx < total_bits {
                        let byte = codewords[bit_idx / 8];
                        ((byte >> (7 - (bit_idx % 8))) & 1) != 0
                    } else {
                        false
                    };
                    mods[idx] = dark;
                    bit_idx += 1;
                }
            }
        }
        upward = !upward;
        right -= 2;
    }
}

fn apply_mask(size: usize, mask: u8, mods: &mut [bool], is_fn: &[bool]) {
    for y in 0..size {
        for x in 0..size {
            let idx = y * size + x;
            if is_fn[idx] {
                continue;
            }
            let invert = match mask {
                0 => (y + x).is_multiple_of(2),
                1 => y.is_multiple_of(2),
                2 => x.is_multiple_of(3),
                3 => (y + x).is_multiple_of(3),
                4 => ((y / 2) + (x / 3)).is_multiple_of(2),
                5 => (y * x) % 2 + (y * x) % 3 == 0,
                6 => ((y * x) % 2 + (y * x) % 3).is_multiple_of(2),
                _ => ((y + x) % 2 + (y * x) % 3).is_multiple_of(2),
            };
            if invert {
                mods[idx] = !mods[idx];
            }
        }
    }
}

fn draw_format_bits(size: usize, mask: u8, mods: &mut [bool]) {
    // Error correction level M indicator is 0b00.
    let data = u32::from(mask & 0b111);
    let mut rem = data;
    for _ in 0..10 {
        rem = (rem << 1) ^ ((rem >> 9) * 0x537);
    }
    let bits = ((data << 10) | rem) ^ 0x5412;

    let bit = |i: usize| ((bits >> i) & 1) != 0;
    for i in 0..=5 {
        mods[i * size + 8] = bit(i);
    }
    mods[7 * size + 8] = bit(6);
    mods[8 * size + 8] = bit(7);
    mods[8 * size + 7] = bit(8);
    for i in 9..15 {
        mods[8 * size + (14 - i)] = bit(i);
    }
    for i in 0..8 {
        mods[8 * size + (size - 1 - i)] = bit(i);
    }
    for i in 8..15 {
        mods[(size - 15 + i) * size + 8] = bit(i);
    }
}

fn finder_like_penalty(line: &[bool]) -> u32 {
    const P1: [bool; 11] = [
        true, false, true, true, true, false, true, false, false, false, false,
    ];
    const P2: [bool; 11] = [
        false, false, false, false, true, false, true, true, true, false, true,
    ];
    let mut score = 0u32;
    for win in line.windows(11) {
        if win == P1 || win == P2 {
            score += 40;
        }
    }
    score
}

fn line_run_penalty(line: &[bool]) -> u32 {
    let mut score = 0u32;
    let mut run = 1u32;
    for pair in line.windows(2) {
        if pair[0] == pair[1] {
            run += 1;
        } else {
            if run >= 5 {
                score += 3 + (run - 5);
            }
            run = 1;
        }
    }
    if run >= 5 {
        score += 3 + (run - 5);
    }
    score
}

fn penalty_score(size: usize, mods: &[bool]) -> u32 {
    let mut score = 0u32;
    let mut col_buf = vec![false; size];
    for y in 0..size {
        let row = &mods[y * size..(y + 1) * size];
        score += line_run_penalty(row);
        score += finder_like_penalty(row);
    }
    for x in 0..size {
        for y in 0..size {
            col_buf[y] = mods[y * size + x];
        }
        score += line_run_penalty(&col_buf);
        score += finder_like_penalty(&col_buf);
    }
    for y in 0..(size - 1) {
        for x in 0..(size - 1) {
            let c = mods[y * size + x];
            if c == mods[y * size + x + 1]
                && c == mods[(y + 1) * size + x]
                && c == mods[(y + 1) * size + x + 1]
            {
                score += 3;
            }
        }
    }
    let dark = mods.iter().filter(|&&m| m).count() as i32;
    let total = (size * size) as i32;
    let pct = (dark * 100) / total;
    let dev = (pct - 50).unsigned_abs() / 5;
    score + dev * 10
}
