//! Interactive pure-Rust GPUI `canvas` 3D molecule structure viewer for `Work -> Bio & Molecule`.
//!
//! Runs natively at GPU speed on macOS, Windows, and Linux with zero webview or extra crates:
//! - Strictly off-UI-thread, bounded (`16 MiB`), symlink-rejected offline parser for
//!   PDB (`.pdb`), mmCIF (`.cif` / `.mmcif`), and XYZ (`.xyz`).
//! - Bounded atom rendering cap (`12_000` atoms per model) with automatic `CA`/`P` backbone
//!   fallback and explicit badges when structures exceed the detail cap.
//! - Multi-model / conformation trajectory switcher with radius of gyration (Rg) and
//!   unaligned, translation-centered `CA`/`P` RMSD relative to model 1 (no Kabsch rotation).
//! - Depth-sorted painter's algorithm with SDF-rounded GPU quads (diffuse + specular dot),
//!   depth fog, Light/Dark mode palettes, drag-to-orbit, scroll/pinch-to-zoom, and accessible
//!   toolbar controls.
//! - Strict honesty & isolation: zero fabricated files in `BreakUiMode::Normal`, zero disk
//!   reads in `BreakUiMode != Normal`, and immediate wipe of loaded paths/atoms on lock or drop.

use super::pick;
use super::state::{Cx, WorkWorkbenchView};
use crate::state::AppSession;
use cloak_core::storage::{read_bounded_regular_file_if_present, reject_symlink_path};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, banner, btn, card_box, choice_strip, end_truncate,
    format_thousands, human_plural, metrics_rows, middle_truncate, quiet_value, row_wrap,
    section_heading_sm, selectable_mono, status_pill, wrap_bar,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
#[cfg(windows)]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) const MAX_STRUCTURE_FILE_BYTES: u64 = 16 * 1024 * 1024;
pub(crate) const MAX_RENDER_ATOMS: usize = 12_000;
const MAX_MODELS: usize = 120;
const MAX_TOTAL_STORED_ATOMS: usize = 240_000;
const MAX_RENDER_BONDS: usize = 24_000;
const MAX_XYZ_ATOMS_PER_FRAME: usize = 500_000;
const MAX_TITLE_CHARS: usize = 220;
const DEFAULT_YAW: f32 = 0.48;
const DEFAULT_PITCH: f32 = 0.28;
const DEFAULT_ZOOM: f32 = 1.0;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 4.5;
const MAX_PITCH: f32 = 1.48;
const VIEWPORT_HEIGHT_PX: f32 = 300.0;
const SPATIAL_CELL_ANGSTROM: f32 = 2.8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RenderStyle {
    #[default]
    BallAndStick,
    Backbone,
    Spacefill,
}

impl RenderStyle {
    pub(crate) const ITEMS: &'static [(Self, &'static str)] = &[
        (Self::BallAndStick, "Ball & Stick"),
        (Self::Backbone, "Backbone"),
        (Self::Spacefill, "Spacefill"),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum BackboneColorMode {
    #[default]
    Spectrum,
    Chain,
}

impl BackboneColorMode {
    pub(crate) const ITEMS: &'static [(Self, &'static str)] =
        &[(Self::Spectrum, "N→C Spectrum"), (Self::Chain, "By Chain")];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StructureSource {
    File,
    BuiltInSample,
    BreakUiPreview,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Atom {
    pub pos: [f32; 3],
    pub element: [u8; 2],
    pub chain: u8,
}

#[derive(Debug, Clone)]
pub(crate) struct MoleculeModel {
    pub atoms: Vec<Atom>,
    pub bonds: Vec<(u32, u32)>,
    pub backbone_links: Vec<(u32, u32)>,
    pub total_atoms_in_file: usize,
    pub backbone_only: bool,
    pub truncated_atoms: bool,
    pub rg_angstrom: f32,
    pub rmsd_vs_first: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedMolecule {
    pub file_name: String,
    pub source_path: Option<PathBuf>,
    pub source: StructureSource,
    pub format_label: &'static str,
    pub header: Option<String>,
    pub title: Option<String>,
    pub models: Vec<MoleculeModel>,
    pub total_models_seen: usize,
    pub models_truncated: bool,
    pub chain_count: usize,
    pub residue_count: usize,
    pub formula: Option<String>,
    pub span_angstrom: [f32; 3],
    pub bounding_radius_angstrom: f32,
}

pub(crate) struct BioViewerState {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub drag_anchor: Option<Point<Pixels>>,
    pub style: RenderStyle,
    pub backbone_color: BackboneColorMode,
    pub model_index: usize,
    pub molecule: Option<Arc<ParsedMolecule>>,
    pub loading: bool,
    pub loading_name: Option<String>,
    pub error: Option<String>,
    pub load_gen: u64,
    pub load_cancel: Option<Arc<AtomicBool>>,
    pub load_task: Option<Task<()>>,
}

impl Default for BioViewerState {
    fn default() -> Self {
        Self {
            yaw: DEFAULT_YAW,
            pitch: DEFAULT_PITCH,
            zoom: DEFAULT_ZOOM,
            drag_anchor: None,
            style: RenderStyle::BallAndStick,
            backbone_color: BackboneColorMode::Spectrum,
            model_index: 0,
            molecule: None,
            loading: false,
            loading_name: None,
            error: None,
            load_gen: 1,
            load_cancel: None,
            load_task: None,
        }
    }
}

impl Drop for BioViewerState {
    fn drop(&mut self) {
        self.clear_and_cancel();
    }
}

impl BioViewerState {
    pub(crate) fn reset_camera(&mut self) {
        self.yaw = DEFAULT_YAW;
        self.pitch = DEFAULT_PITCH;
        self.zoom = DEFAULT_ZOOM;
        self.drag_anchor = None;
    }

    pub(crate) fn cancel_in_flight(&mut self) -> u64 {
        if let Some(flag) = self.load_cancel.take() {
            flag.store(true, Ordering::Release);
        }
        self.load_task = None;
        self.loading = false;
        self.loading_name = None;
        self.drag_anchor = None;
        self.load_gen = self.load_gen.saturating_add(1);
        self.load_gen
    }

    pub(crate) fn clear_and_cancel(&mut self) {
        self.cancel_in_flight();
        self.molecule = None;
        self.error = None;
        self.model_index = 0;
        self.reset_camera();
    }

    pub(crate) fn on_lock(&mut self) {
        self.clear_and_cancel();
    }

    pub(crate) fn has_active_data(&self) -> bool {
        self.molecule.is_some() || self.loading || self.error.is_some()
    }

    pub(crate) fn on_break_ui_change(&mut self, mode: BreakUiMode) {
        self.cancel_in_flight();
        self.error = None;
        self.model_index = 0;
        self.reset_camera();
        match mode {
            BreakUiMode::Normal | BreakUiMode::Empty => {
                self.molecule = None;
            }
            other => {
                let mol = build_break_ui_preview(other);
                self.install_molecule(mol);
            }
        }
    }

    pub(crate) fn install_molecule(&mut self, mol: ParsedMolecule) {
        let prefer_backbone = mol.models.first().is_some_and(|m| {
            m.backbone_only || (m.bonds.is_empty() && !m.backbone_links.is_empty())
        });
        self.style = if prefer_backbone {
            RenderStyle::Backbone
        } else {
            RenderStyle::BallAndStick
        };
        self.model_index = 0;
        self.error = None;
        self.molecule = Some(Arc::new(mol));
        self.reset_camera();
    }
}

#[cfg(windows)]
fn reject_windows_reparse_points(path: &Path, err_msg: &str) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt as _;
    let mut acc = PathBuf::new();
    for comp in path.components() {
        acc.push(comp.as_os_str());
        if matches!(comp, std::path::Component::Normal(_))
            && fs::symlink_metadata(&acc).is_ok_and(|m| m.file_attributes() & 0x400 != 0)
        {
            return Err(err_msg.to_owned());
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn reject_windows_reparse_points(_path: &Path, _err_msg: &str) -> Result<(), String> {
    Ok(())
}

fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    end_truncate(&collapsed, max_chars)
}

fn format_for_ext(ext: &str) -> Option<&'static str> {
    match ext {
        "pdb" => Some("PDB"),
        "cif" | "mmcif" => Some("mmCIF"),
        "xyz" => Some("XYZ"),
        _ => None,
    }
}

/// Strictly bounded, symlink-rejected offline structure reader safe for background threads.
pub(crate) fn load_structure_file_blocking(
    path: &Path,
    cancel: &AtomicBool,
) -> Result<ParsedMolecule, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Structure load cancelled.".into());
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| sanitize_single_line(s, 120))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "structure".into());
    if !path.is_absolute() {
        return Err(format!(
            "Refused {file_name}: choose an absolute local file path."
        ));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if format_for_ext(&ext).is_none() {
        return Err(format!(
            "Unsupported format for {file_name}. Choose a .pdb, .cif, .mmcif, or .xyz file."
        ));
    }
    reject_windows_reparse_points(
        path,
        &format!("Refused {file_name}: reparse points are not allowed."),
    )?;
    reject_symlink_path(path).map_err(|_| {
        format!("Refused {file_name}: symbolic links and parent traversal paths are not allowed.")
    })?;
    let bytes = read_bounded_regular_file_if_present(
        path,
        MAX_STRUCTURE_FILE_BYTES,
        "molecular structure",
    )
    .map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            let msg = e.to_string();
            if msg.contains("symlink") || msg.contains("parent traversal") {
                format!(
                    "Refused {file_name}: symbolic links and parent traversal paths are not allowed."
                )
            } else {
                format!("Refused {file_name}: permission denied while reading file.")
            }
        }
        std::io::ErrorKind::InvalidInput => format!(
            "Refused {file_name}: only regular local files (no pipes, sockets, or devices) are allowed."
        ),
        std::io::ErrorKind::InvalidData => format!(
            "Refused {file_name}: exceeds the 16 MiB local structure viewer limit."
        ),
        _ => format!("Could not read {file_name}: {e}"),
    })?
    .ok_or_else(|| format!("Structure file not found ({file_name})."))?;
    if cancel.load(Ordering::Acquire) {
        return Err("Structure load cancelled.".into());
    }
    if bytes.is_empty() {
        return Err(format!("Refused {file_name}: file is empty."));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("Could not read {file_name} as valid UTF-8 text."))?;
    parse_structure_text(
        &text,
        &file_name,
        &ext,
        Some(path.to_path_buf()),
        StructureSource::File,
        cancel,
    )
}

#[derive(Clone, Copy)]
struct RawAtom {
    pos: [f32; 3],
    serial: u32,
    element: [u8; 2],
    chain: u8,
    is_backbone: bool,
    is_phosphorus: bool,
    break_before: bool,
}

#[derive(Default)]
struct RawModelBuilder {
    atoms: Vec<RawAtom>,
    total_atoms: usize,
    has_backbone: bool,
    backbone_only: bool,
    truncated_atoms: bool,
    chains: BTreeSet<u8>,
    residues: BTreeSet<(u8, i32, [u8; 4])>,
    element_counts: BTreeMap<[u8; 2], usize>,
    pending_break: bool,
}

struct AtomInput {
    serial: u32,
    pos: [f32; 3],
    element: [u8; 2],
    chain: u8,
    res_seq: i32,
    res_key: [u8; 4],
    is_backbone: bool,
    is_phosphorus: bool,
}

fn valid_coord(v: f32) -> bool {
    v.is_finite() && v.abs() <= 1.0e7
}

fn retain_backbone_preserving_breaks(atoms: &mut Vec<RawAtom>) -> bool {
    let mut carry_break = false;
    let mut write = 0usize;
    for read in 0..atoms.len() {
        let mut a = atoms[read];
        carry_break |= a.break_before;
        if a.is_backbone {
            a.break_before = carry_break;
            carry_break = false;
            atoms[write] = a;
            write += 1;
        }
    }
    atoms.truncate(write);
    carry_break
}

impl RawModelBuilder {
    fn push(&mut self, item: AtomInput, track_meta: bool) {
        self.total_atoms = self.total_atoms.saturating_add(1);
        if track_meta {
            self.chains.insert(item.chain);
            self.residues
                .insert((item.chain, item.res_seq, item.res_key));
            if self.total_atoms <= 500 {
                *self.element_counts.entry(item.element).or_insert(0) += 1;
            } else if !self.element_counts.is_empty() {
                self.element_counts.clear();
            }
        }
        if !self.backbone_only && self.atoms.len() >= MAX_RENDER_ATOMS {
            if self.has_backbone || item.is_backbone {
                self.backbone_only = true;
                self.truncated_atoms = false;
                if self.has_backbone {
                    self.pending_break |= retain_backbone_preserving_breaks(&mut self.atoms);
                } else {
                    self.pending_break |= self.atoms.iter().any(|a| a.break_before);
                    self.atoms.clear();
                }
            } else {
                self.truncated_atoms = true;
                return;
            }
        }
        if self.backbone_only && !item.is_backbone {
            return;
        }
        if self.atoms.len() >= MAX_RENDER_ATOMS {
            self.truncated_atoms = true;
            return;
        }
        self.has_backbone |= item.is_backbone;
        self.atoms.push(RawAtom {
            pos: item.pos,
            serial: item.serial,
            element: item.element,
            chain: item.chain,
            is_backbone: item.is_backbone,
            is_phosphorus: item.is_phosphorus,
            break_before: self.pending_break,
        });
        self.pending_break = false;
    }
}

fn res_key_bytes(res_name: &str) -> [u8; 4] {
    let mut out = [b' '; 4];
    for (slot, b) in out.iter_mut().zip(res_name.bytes().take(4)) {
        *slot = b.to_ascii_uppercase();
    }
    out
}

fn normalize_element(raw: &str) -> Option<[u8; 2]> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return match trimmed.parse::<u8>().ok()? {
            1 => Some(*b"H "),
            5 => Some(*b"B "),
            6 => Some(*b"C "),
            7 => Some(*b"N "),
            8 => Some(*b"O "),
            9 => Some(*b"F "),
            11 => Some(*b"Na"),
            12 => Some(*b"Mg"),
            14 => Some(*b"Si"),
            15 => Some(*b"P "),
            16 => Some(*b"S "),
            17 => Some(*b"Cl"),
            19 => Some(*b"K "),
            20 => Some(*b"Ca"),
            26 => Some(*b"Fe"),
            29 => Some(*b"Cu"),
            30 => Some(*b"Zn"),
            34 => Some(*b"Se"),
            35 => Some(*b"Br"),
            53 => Some(*b"I "),
            _ => Some(*b"X "),
        };
    }
    let mut letters = trimmed.bytes().filter(|b| b.is_ascii_alphabetic());
    let first = letters.next()?.to_ascii_uppercase();
    let second = letters.next().map_or(b' ', |b| b.to_ascii_lowercase());
    Some([first, second])
}

fn infer_pdb_element(col_elem: &str, atom_name: &str, res_name: &str, is_het: bool) -> [u8; 2] {
    if let Some(el) = normalize_element(col_elem) {
        return el;
    }
    let up = atom_name.trim().to_ascii_uppercase();
    let two: String = up
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .take(2)
        .collect();
    if (is_het || res_name.eq_ignore_ascii_case("CA")) && two == "CA" {
        return *b"Ca";
    }
    match two.as_str() {
        "FE" => *b"Fe",
        "MG" => *b"Mg",
        "ZN" => *b"Zn",
        "NA" => *b"Na",
        "CL" => *b"Cl",
        "BR" => *b"Br",
        "SI" => *b"Si",
        "SE" => *b"Se",
        "MN" => *b"Mn",
        "CU" => *b"Cu",
        "CO" if is_het => *b"Co",
        "NI" => *b"Ni",
        "PT" => *b"Pt",
        "AU" => *b"Au",
        "AG" => *b"Ag",
        "HG" => *b"Hg",
        "LI" => *b"Li",
        _ => match two.bytes().next() {
            Some(b) => [b, b' '],
            None => *b"C ",
        },
    }
}

fn pdb_col_ascii(line: &str, start: usize, end: usize) -> &str {
    if start >= line.len() {
        return "";
    }
    line[start..end.min(line.len())].trim()
}

fn pdb_col(chars: &[char], start: usize, end: usize) -> String {
    if start >= chars.len() {
        return String::new();
    }
    chars[start..end.min(chars.len())]
        .iter()
        .collect::<String>()
        .trim()
        .to_owned()
}

fn format_hill_formula(counts: &BTreeMap<[u8; 2], usize>) -> Option<String> {
    if counts.is_empty() {
        return None;
    }
    let sym = |el: [u8; 2]| -> String {
        if el[1] == b' ' {
            (el[0] as char).to_string()
        } else {
            format!("{}{}", el[0] as char, el[1] as char)
        }
    };
    let mut out = String::new();
    let mut push = |el: [u8; 2], n: usize| {
        out.push_str(&sym(el));
        if n > 1 {
            out.push_str(&n.to_string());
        }
    };
    if let Some(&c) = counts.get(b"C ") {
        push(*b"C ", c);
        if let Some(&h) = counts.get(b"H ") {
            push(*b"H ", h);
        }
        for (&el, &n) in counts {
            if el != *b"C " && el != *b"H " {
                push(el, n);
            }
        }
    } else {
        for (&el, &n) in counts {
            push(el, n);
        }
    }
    Some(out)
}

fn covalent_radius(el: [u8; 2]) -> f32 {
    match &el {
        b"H " => 0.31,
        b"B " => 0.84,
        b"C " => 0.76,
        b"N " => 0.71,
        b"O " => 0.66,
        b"F " => 0.57,
        b"Si" => 1.11,
        b"P " => 1.07,
        b"S " => 1.05,
        b"Cl" => 1.02,
        b"Se" => 1.20,
        b"Br" => 1.20,
        b"I " => 1.39,
        b"Na" => 1.66,
        b"Mg" => 1.41,
        b"K " => 2.03,
        b"Ca" => 1.76,
        b"Fe" => 1.32,
        b"Cu" => 1.32,
        b"Zn" => 1.22,
        _ => 1.10,
    }
}

fn vdw_radius(el: [u8; 2]) -> f32 {
    match &el {
        b"H " => 1.20,
        b"C " => 1.70,
        b"N " => 1.55,
        b"O " => 1.52,
        b"F " => 1.47,
        b"P " => 1.80,
        b"S " => 1.80,
        b"Cl" => 1.75,
        b"Br" => 1.85,
        b"I " => 1.98,
        b"Na" => 2.27,
        b"Mg" => 1.73,
        b"K " => 2.75,
        b"Ca" => 2.31,
        b"Fe" => 1.94,
        b"Cu" => 1.40,
        b"Zn" => 1.39,
        b"Se" => 1.90,
        b"Si" => 2.10,
        b"B " => 1.92,
        _ => 1.70,
    }
}

fn cpk_rgb(el: [u8; 2], is_dark: bool) -> u32 {
    match &el {
        b"C " => pick(is_dark, 0x9CA3AF, 0x4B5563),
        b"H " => pick(is_dark, 0xF3F4F6, 0xCBD5E1),
        b"N " => pick(is_dark, 0x60A5FA, 0x2563EB),
        b"O " => 0xEF4444,
        b"S " => pick(is_dark, 0xFACC15, 0xCA8A04),
        b"P " => 0xF97316,
        b"F " => 0x22C55E,
        b"Cl" => 0x16A34A,
        b"Br" => 0xB91C1C,
        b"I " => 0x9333EA,
        b"Fe" => 0xEA580C,
        b"Mg" => 0x65A30D,
        b"Zn" => 0x818CF8,
        b"Ca" => 0x4ADE80,
        b"Na" => 0xA855F7,
        b"K " => 0x7E22CE,
        b"Cu" => 0xD97706,
        b"Se" => 0xF59E0B,
        b"Si" => 0xD6B48E,
        b"B " => 0xFB7185,
        _ => 0xE879F9,
    }
}

fn chain_rgb(chain: u8, is_dark: bool) -> u32 {
    const DARK: [u32; 8] = [
        0x38BDF8, 0x34D399, 0xFBBF24, 0xF472B6, 0xA78BFA, 0xFB923C, 0x2DD4BF, 0xF87171,
    ];
    const LIGHT: [u32; 8] = [
        0x0284C7, 0x059669, 0xD97706, 0xDB2777, 0x7C3AED, 0xEA580C, 0x0D9488, 0xDC2626,
    ];
    let idx = (chain.wrapping_sub(b'A') as usize) % 8;
    pick(is_dark, DARK[idx], LIGHT[idx])
}

fn spectrum_rgb(t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let (r, g, b) = if t < 0.25 {
        let u = t / 0.25;
        (0.15, 0.35 + 0.55 * u, 0.95)
    } else if t < 0.5 {
        let u = (t - 0.25) / 0.25;
        (0.15 + 0.10 * u, 0.90, 0.95 - 0.55 * u)
    } else if t < 0.75 {
        let u = (t - 0.5) / 0.25;
        (0.25 + 0.70 * u, 0.90 - 0.10 * u, 0.40 - 0.28 * u)
    } else {
        let u = (t - 0.75) / 0.25;
        (0.95, 0.80 - 0.56 * u, 0.12 + 0.08 * u)
    };
    (((r * 255.0) as u32) << 16) | (((g * 255.0) as u32) << 8) | ((b * 255.0) as u32)
}

fn dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    dx * dx + dy * dy + dz * dz
}

fn compute_bonds(
    atoms: &[RawAtom],
    conect: &[(u32, u32)],
    backbone_only: bool,
    cancel: &AtomicBool,
) -> Result<Vec<(u32, u32)>, String> {
    if backbone_only || atoms.len() < 2 {
        return Ok(Vec::new());
    }
    let mut seen: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut degree = vec![0u8; atoms.len()];
    if !conect.is_empty() {
        let mut by_serial: HashMap<u32, u32> = HashMap::with_capacity(atoms.len());
        for (i, a) in atoms.iter().enumerate() {
            by_serial.entry(a.serial).or_insert(i as u32);
        }
        for &(sa, sb) in conect {
            if seen.len() >= MAX_RENDER_BONDS {
                break;
            }
            if let (Some(&ia), Some(&ib)) = (by_serial.get(&sa), by_serial.get(&sb))
                && ia != ib
            {
                let pair = (ia.min(ib), ia.max(ib));
                if seen.insert(pair) {
                    degree[pair.0 as usize] = degree[pair.0 as usize].saturating_add(1);
                    degree[pair.1 as usize] = degree[pair.1 as usize].saturating_add(1);
                }
            }
        }
    }
    let max_deg = |el: [u8; 2]| -> u8 {
        if el == *b"H " {
            1
        } else if el == *b"F " || el == *b"Cl" || el == *b"Br" || el == *b"I " {
            2
        } else {
            6
        }
    };
    let inv_cell = 1.0 / SPATIAL_CELL_ANGSTROM;
    let cell_of = |p: [f32; 3]| -> (i32, i32, i32) {
        (
            (p[0] * inv_cell).floor() as i32,
            (p[1] * inv_cell).floor() as i32,
            (p[2] * inv_cell).floor() as i32,
        )
    };
    const MAX_BUCKET_ATOMS: usize = 48;
    let mut grid: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::with_capacity(atoms.len());
    for (i, a) in atoms.iter().enumerate() {
        let bucket = grid.entry(cell_of(a.pos)).or_default();
        if bucket.len() < MAX_BUCKET_ATOMS {
            bucket.push(i as u32);
        }
    }
    'outer: for (i, a) in atoms.iter().enumerate() {
        if i & 511 == 0 && cancel.load(Ordering::Acquire) {
            return Err("Structure load cancelled.".into());
        }
        if seen.len() >= MAX_RENDER_BONDS {
            break;
        }
        let max_i = max_deg(a.element);
        if degree[i] >= max_i {
            continue;
        }
        let ra = covalent_radius(a.element);
        let (cx, cy, cz) = cell_of(a.pos);
        for dx in -1..=1 {
            let Some(nx) = cx.checked_add(dx) else {
                continue;
            };
            for dy in -1..=1 {
                let Some(ny) = cy.checked_add(dy) else {
                    continue;
                };
                for dz in -1..=1 {
                    let Some(nz) = cz.checked_add(dz) else {
                        continue;
                    };
                    let Some(bucket) = grid.get(&(nx, ny, nz)) else {
                        continue;
                    };
                    for &j_u32 in bucket {
                        let j = j_u32 as usize;
                        if j <= i || degree[j] >= max_deg(atoms[j].element) {
                            continue;
                        }
                        let b = &atoms[j];
                        if a.element == *b"H " && b.element == *b"H " {
                            continue;
                        }
                        let max_d = (ra + covalent_radius(b.element) + 0.42).min(2.75);
                        let d2 = dist_sq(a.pos, b.pos);
                        if (0.16..=max_d * max_d).contains(&d2) && seen.insert((i as u32, j_u32)) {
                            degree[i] = degree[i].saturating_add(1);
                            degree[j] = degree[j].saturating_add(1);
                            if seen.len() >= MAX_RENDER_BONDS {
                                break 'outer;
                            }
                            if degree[i] >= max_i {
                                continue 'outer;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(seen.into_iter().collect())
}

fn compute_backbone_links(atoms: &[RawAtom]) -> Vec<(u32, u32)> {
    let mut links = Vec::new();
    let mut prev: Option<(u32, u8, bool, [f32; 3])> = None;
    for (i, a) in atoms.iter().enumerate() {
        if a.break_before {
            prev = None;
        }
        if !a.is_backbone {
            continue;
        }
        if let Some((pi, p_chain, p_phos, p_pos)) = prev
            && p_chain == a.chain
            && p_phos == a.is_phosphorus
        {
            let max_d: f32 = if a.is_phosphorus { 8.0 } else { 4.6 };
            if dist_sq(p_pos, a.pos) <= max_d * max_d {
                links.push((pi, i as u32));
            }
        }
        prev = Some((i as u32, a.chain, a.is_phosphorus, a.pos));
    }
    links
}

struct ParsedRaw {
    header: Option<String>,
    title: Option<String>,
    models: Vec<RawModelBuilder>,
    total_models_seen: usize,
    models_truncated: bool,
    conect: Vec<(u32, u32)>,
}

fn push_model(
    raw_models: &mut Vec<RawModelBuilder>,
    stored_atoms: &mut usize,
    total_seen: &mut usize,
    truncated: &mut bool,
    current: &mut RawModelBuilder,
) {
    if current.total_atoms == 0 {
        *current = RawModelBuilder::default();
        return;
    }
    *total_seen = total_seen.saturating_add(1);
    let next_total = stored_atoms.saturating_add(current.atoms.len());
    if !*truncated
        && raw_models.len() < MAX_MODELS
        && (raw_models.is_empty() || next_total <= MAX_TOTAL_STORED_ATOMS)
    {
        *stored_atoms = next_total;
        raw_models.push(std::mem::take(current));
    } else {
        *truncated = true;
        *current = RawModelBuilder::default();
    }
}

fn parse_pdb(text: &str, cancel: &AtomicBool) -> Result<ParsedRaw, String> {
    let mut header: Option<String> = None;
    let mut title_parts: Vec<String> = Vec::new();
    let mut conect: Vec<(u32, u32)> = Vec::new();
    let mut models: Vec<RawModelBuilder> = Vec::new();
    let mut cur = RawModelBuilder::default();
    let mut stored_atoms = 0usize;
    let mut total_seen = 0usize;
    let mut models_truncated = false;
    let mut fallback_serial = 1u32;
    let mut chars_buf: Vec<char> = Vec::new();

    for (line_ix, line) in text.lines().enumerate() {
        if line_ix & 2047 == 0 && cancel.load(Ordering::Acquire) {
            return Err("Structure load cancelled.".into());
        }
        if line.starts_with("HEADER") && header.is_none() {
            chars_buf.clear();
            chars_buf.extend(line.chars().take(80));
            let cls = pdb_col(&chars_buf, 10, 50);
            let pdb_id = pdb_col(&chars_buf, 62, 66);
            let combined = match (pdb_id.is_empty(), cls.is_empty()) {
                (false, false) => format!("{pdb_id} · {cls}"),
                (false, true) => pdb_id,
                (true, false) => cls,
                (true, true) => String::new(),
            };
            if !combined.is_empty() {
                header = Some(sanitize_single_line(&combined, 120));
            }
        } else if line.starts_with("TITLE ") {
            chars_buf.clear();
            chars_buf.extend(line.chars().take(80));
            let part = pdb_col(&chars_buf, 10, 80);
            if !part.is_empty() && title_parts.len() < 8 {
                title_parts.push(part);
            }
        } else if line.starts_with("MODEL") || line.starts_with("ENDMDL") {
            push_model(
                &mut models,
                &mut stored_atoms,
                &mut total_seen,
                &mut models_truncated,
                &mut cur,
            );
        } else if line.starts_with("TER") {
            cur.pending_break = true;
        } else if line.starts_with("CONECT") && conect.len() < MAX_RENDER_BONDS * 2 {
            chars_buf.clear();
            chars_buf.extend(line.chars().take(80));
            if let Ok(src) = pdb_col(&chars_buf, 6, 11).parse::<u32>() {
                for start in [11, 16, 21, 26] {
                    if let Ok(dst) = pdb_col(&chars_buf, start, start + 5).parse::<u32>()
                        && dst != src
                    {
                        conect.push((src, dst));
                    }
                }
            }
        } else if line.starts_with("ATOM  ") || line.starts_with("HETATM") {
            if models_truncated
                || models.len() >= MAX_MODELS
                || stored_atoms >= MAX_TOTAL_STORED_ATOMS
            {
                cur.total_atoms = cur.total_atoms.saturating_add(1);
                continue;
            }
            let is_het = line.starts_with("HETATM");
            let parsed_atom = if line.is_ascii() {
                if line.len() < 54 {
                    continue;
                }
                let alt = line.as_bytes()[16];
                if !matches!(alt, b' ' | b'A' | b'1') {
                    continue;
                }
                let (Ok(x), Ok(y), Ok(z)) = (
                    pdb_col_ascii(line, 30, 38).parse::<f32>(),
                    pdb_col_ascii(line, 38, 46).parse::<f32>(),
                    pdb_col_ascii(line, 46, 54).parse::<f32>(),
                ) else {
                    continue;
                };
                if !valid_coord(x) || !valid_coord(y) || !valid_coord(z) {
                    continue;
                }
                let serial = pdb_col_ascii(line, 6, 11)
                    .parse::<u32>()
                    .unwrap_or(fallback_serial);
                let atom_name = pdb_col_ascii(line, 12, 16).to_ascii_uppercase();
                let res_name = pdb_col_ascii(line, 17, 20).to_ascii_uppercase();
                let ch = line.as_bytes()[21];
                let chain = if ch.is_ascii_alphanumeric() { ch } else { b'A' };
                let res_seq = pdb_col_ascii(line, 22, 26).parse::<i32>().unwrap_or(0);
                let element =
                    infer_pdb_element(pdb_col_ascii(line, 76, 78), &atom_name, &res_name, is_het);
                (
                    [x, y, z],
                    serial,
                    atom_name,
                    res_name,
                    chain,
                    res_seq,
                    element,
                )
            } else {
                chars_buf.clear();
                chars_buf.extend(line.chars().take(80));
                if chars_buf.len() < 54 {
                    continue;
                }
                let alt = chars_buf.get(16).copied().unwrap_or(' ');
                if !matches!(alt, ' ' | 'A' | '1') {
                    continue;
                }
                let (Ok(x), Ok(y), Ok(z)) = (
                    pdb_col(&chars_buf, 30, 38).parse::<f32>(),
                    pdb_col(&chars_buf, 38, 46).parse::<f32>(),
                    pdb_col(&chars_buf, 46, 54).parse::<f32>(),
                ) else {
                    continue;
                };
                if !valid_coord(x) || !valid_coord(y) || !valid_coord(z) {
                    continue;
                }
                let serial = pdb_col(&chars_buf, 6, 11)
                    .parse::<u32>()
                    .unwrap_or(fallback_serial);
                let atom_name = pdb_col(&chars_buf, 12, 16).to_ascii_uppercase();
                let res_name = pdb_col(&chars_buf, 17, 20).to_ascii_uppercase();
                let chain_ch = chars_buf.get(21).copied().unwrap_or('A');
                let chain = if chain_ch.is_ascii_alphanumeric() {
                    chain_ch as u8
                } else {
                    b'A'
                };
                let res_seq = pdb_col(&chars_buf, 22, 26).parse::<i32>().unwrap_or(0);
                let col_elem = pdb_col(&chars_buf, 76, 78);
                let element = infer_pdb_element(&col_elem, &atom_name, &res_name, is_het);
                (
                    [x, y, z],
                    serial,
                    atom_name,
                    res_name,
                    chain,
                    res_seq,
                    element,
                )
            };
            fallback_serial = fallback_serial.saturating_add(1);
            let (pos, serial, atom_name, res_name, chain, res_seq, element) = parsed_atom;
            let is_ca = !is_het && atom_name == "CA" && element != *b"Ca";
            let is_p = !is_het && atom_name == "P";
            cur.push(
                AtomInput {
                    serial,
                    pos,
                    element,
                    chain,
                    res_seq,
                    res_key: res_key_bytes(&res_name),
                    is_backbone: is_ca || is_p,
                    is_phosphorus: is_p,
                },
                models.is_empty(),
            );
        }
    }
    push_model(
        &mut models,
        &mut stored_atoms,
        &mut total_seen,
        &mut models_truncated,
        &mut cur,
    );
    let title = if title_parts.is_empty() {
        None
    } else {
        Some(sanitize_single_line(
            &title_parts.join(" "),
            MAX_TITLE_CHARS,
        ))
    };
    Ok(ParsedRaw {
        header,
        title,
        models,
        total_models_seen: total_seen,
        models_truncated,
        conect,
    })
}

fn parse_xyz(text: &str, cancel: &AtomicBool) -> Result<ParsedRaw, String> {
    let mut lines = text.lines();
    let mut models: Vec<RawModelBuilder> = Vec::new();
    let mut stored_atoms = 0usize;
    let mut total_seen = 0usize;
    let mut models_truncated = false;
    let mut first_title: Option<String> = None;

    while let Some(count_line) = lines.next() {
        let trimmed = count_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Structure load cancelled.".into());
        }
        let n = trimmed.parse::<usize>().map_err(|_| {
            "Invalid XYZ header: expected an integer atom count on line 1.".to_owned()
        })?;
        if n == 0 || n > MAX_XYZ_ATOMS_PER_FRAME {
            return Err(format!(
                "Invalid XYZ atom count ({n}): must be between 1 and {}.",
                format_thousands(MAX_XYZ_ATOMS_PER_FRAME as u64)
            ));
        }
        let comment = lines
            .next()
            .ok_or_else(|| "Invalid XYZ file: missing comment line after atom count.".to_owned())?;
        if first_title.is_none() {
            let clean = sanitize_single_line(comment, MAX_TITLE_CHARS);
            if !clean.is_empty() {
                first_title = Some(clean);
            }
        }
        let mut cur = RawModelBuilder::default();
        let skip_store = models_truncated
            || models.len() >= MAX_MODELS
            || stored_atoms >= MAX_TOTAL_STORED_ATOMS;
        for i in 0..n {
            if i & 2047 == 0 && cancel.load(Ordering::Acquire) {
                return Err("Structure load cancelled.".into());
            }
            let atom_line = lines.next().ok_or_else(|| {
                format!("Truncated XYZ frame: expected {n} atom lines, found {i}.")
            })?;
            if skip_store {
                cur.total_atoms = cur.total_atoms.saturating_add(1);
                continue;
            }
            let mut parts = atom_line.split_whitespace();
            let (Some(el_raw), Some(xs), Some(ys), Some(zs)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(format!(
                    "Malformed XYZ atom line {} (expected elem x y z).",
                    i + 3
                ));
            };
            let (Ok(x), Ok(y), Ok(z)) = (xs.parse::<f32>(), ys.parse::<f32>(), zs.parse::<f32>())
            else {
                return Err(format!("Non-numeric XYZ coordinates on atom {}.", i + 1));
            };
            if !valid_coord(x) || !valid_coord(y) || !valid_coord(z) {
                return Err(format!(
                    "Non-finite or out-of-range XYZ coordinates on atom {}.",
                    i + 1
                ));
            }
            let el = normalize_element(el_raw).unwrap_or(*b"C ");
            cur.push(
                AtomInput {
                    serial: (i + 1) as u32,
                    pos: [x, y, z],
                    element: el,
                    chain: b'A',
                    res_seq: 1,
                    res_key: *b"LIG ",
                    is_backbone: false,
                    is_phosphorus: false,
                },
                models.is_empty(),
            );
        }
        push_model(
            &mut models,
            &mut stored_atoms,
            &mut total_seen,
            &mut models_truncated,
            &mut cur,
        );
    }
    Ok(ParsedRaw {
        header: None,
        title: first_title,
        models,
        total_models_seen: total_seen,
        models_truncated,
        conect: Vec::new(),
    })
}

fn tokenize_cif_line(
    line: &str,
    out: &mut Vec<(String, bool)>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut next_check = 4_096usize;
    let check_cancel = |pos: usize, next: &mut usize| -> Result<(), String> {
        if pos >= *next {
            if cancel.load(Ordering::Relaxed) {
                return Err("Structure load cancelled.".into());
            }
            *next = pos.saturating_add(4_096);
        }
        Ok(())
    };
    while i < len {
        check_cancel(i, &mut next_check)?;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
            check_cancel(i, &mut next_check)?;
        }
        if i >= len || bytes[i] == b'#' {
            break;
        }
        if bytes[i] == b'\'' || bytes[i] == b'"' {
            let q = bytes[i];
            i += 1;
            let start = i;
            while i < len {
                if bytes[i] == q && (i + 1 == len || bytes[i + 1].is_ascii_whitespace()) {
                    break;
                }
                i += 1;
                check_cancel(i, &mut next_check)?;
            }
            out.push((line[start..i].to_owned(), true));
            if i < len && bytes[i] == q {
                i += 1;
            }
        } else {
            let start = i;
            while i < len && !bytes[i].is_ascii_whitespace() {
                i += 1;
                check_cancel(i, &mut next_check)?;
            }
            out.push((line[start..i].to_owned(), false));
        }
    }
    Ok(())
}

fn is_cif_keyword(tok: &str, quoted: bool) -> bool {
    if quoted {
        return false;
    }
    if tok.starts_with('_') {
        return true;
    }
    let low = tok.to_ascii_lowercase();
    low == "loop_"
        || low == "stop_"
        || low == "global_"
        || low.starts_with("data_")
        || low.starts_with("save_")
}

#[derive(Default)]
struct CifAtomCols {
    x: Option<usize>,
    y: Option<usize>,
    z: Option<usize>,
    type_sym: Option<usize>,
    label_atom: Option<usize>,
    auth_atom: Option<usize>,
    label_asym: Option<usize>,
    auth_asym: Option<usize>,
    label_seq: Option<usize>,
    auth_seq: Option<usize>,
    label_comp: Option<usize>,
    auth_comp: Option<usize>,
    alt_id: Option<usize>,
    group_pdb: Option<usize>,
    model_num: Option<usize>,
    id: Option<usize>,
    width: usize,
}

impl CifAtomCols {
    fn from_headers(headers: &[String]) -> Option<Self> {
        if headers.is_empty()
            || !headers.iter().all(|h| {
                h.get(..11)
                    .is_some_and(|p| p.eq_ignore_ascii_case("_atom_site."))
            })
        {
            return None;
        }
        let mut c = Self {
            width: headers.len(),
            ..Self::default()
        };
        for (i, h) in headers.iter().enumerate() {
            match h.to_ascii_lowercase().as_str() {
                "_atom_site.cartn_x" => c.x = Some(i),
                "_atom_site.cartn_y" => c.y = Some(i),
                "_atom_site.cartn_z" => c.z = Some(i),
                "_atom_site.type_symbol" => c.type_sym = Some(i),
                "_atom_site.label_atom_id" => c.label_atom = Some(i),
                "_atom_site.auth_atom_id" => c.auth_atom = Some(i),
                "_atom_site.label_asym_id" => c.label_asym = Some(i),
                "_atom_site.auth_asym_id" => c.auth_asym = Some(i),
                "_atom_site.label_seq_id" => c.label_seq = Some(i),
                "_atom_site.auth_seq_id" => c.auth_seq = Some(i),
                "_atom_site.label_comp_id" => c.label_comp = Some(i),
                "_atom_site.auth_comp_id" => c.auth_comp = Some(i),
                "_atom_site.label_alt_id" => c.alt_id = Some(i),
                "_atom_site.group_pdb" => c.group_pdb = Some(i),
                "_atom_site.pdbx_pdb_model_num" => c.model_num = Some(i),
                "_atom_site.id" => c.id = Some(i),
                _ => {}
            }
        }
        (c.x.is_some() && c.y.is_some() && c.z.is_some()).then_some(c)
    }
}

fn parse_cif_f32(raw: &str) -> Option<f32> {
    if let Ok(v) = raw.parse::<f32>() {
        return Some(v);
    }
    let (num, tail) = raw.split_once('(')?;
    let esd = tail.strip_suffix(')')?;
    if !esd.is_empty() && esd.bytes().all(|b| b.is_ascii_digit()) {
        num.parse::<f32>().ok()
    } else {
        None
    }
}

fn cif_val(row: &[String], col: Option<usize>) -> &str {
    col.and_then(|i| row.get(i)).map_or("", String::as_str)
}

fn cif_non_null(v: &str) -> bool {
    !v.is_empty() && v != "." && v != "?"
}

fn parse_mmcif(text: &str, cancel: &AtomicBool) -> Result<ParsedRaw, String> {
    enum Mode {
        Top,
        LoopHeaders,
        AtomRows(Box<CifAtomCols>),
        SkipLoop,
    }
    let mut mode = Mode::Top;
    let mut headers: Vec<String> = Vec::new();
    let mut row_buf: Vec<String> = Vec::new();
    let mut line_tokens: Vec<(String, bool)> = Vec::new();
    let mut header: Option<String> = None;
    let mut title: Option<String> = None;
    let mut pending_tag: Option<String> = None;
    let mut in_semicolon = false;
    let mut semi_buf = String::new();

    let mut models: Vec<RawModelBuilder> = Vec::new();
    let mut cur = RawModelBuilder::default();
    let mut stored_atoms = 0usize;
    let mut total_seen = 0usize;
    let mut models_truncated = false;
    let mut active_model_num: Option<String> = None;
    let mut fallback_serial = 1u32;

    for (line_ix, line) in text.lines().enumerate() {
        if line_ix & 2047 == 0 && cancel.load(Ordering::Acquire) {
            return Err("Structure load cancelled.".into());
        }
        line_tokens.clear();
        if in_semicolon {
            if let Some(rest) = line.strip_prefix(';') {
                in_semicolon = false;
                line_tokens.push((std::mem::take(&mut semi_buf), true));
                if !rest.is_empty() {
                    tokenize_cif_line(rest, &mut line_tokens, cancel)?;
                }
            } else if semi_buf.len() < 1024 {
                let rem = 1024 - semi_buf.len();
                let trimmed = line.trim();
                let take = trimmed.floor_char_boundary(rem.min(trimmed.len()));
                if take > 0 {
                    semi_buf.push(' ');
                    semi_buf.push_str(&trimmed[..take]);
                }
                continue;
            } else {
                continue;
            }
        } else if let Some(rest) = line.strip_prefix(';') {
            in_semicolon = true;
            semi_buf.clear();
            let trimmed = rest.trim();
            let take = trimmed.floor_char_boundary(1024.min(trimmed.len()));
            semi_buf.push_str(&trimmed[..take]);
            continue;
        } else {
            tokenize_cif_line(line, &mut line_tokens, cancel)?;
        }

        for (tok_ix, (tok, quoted)) in line_tokens.drain(..).enumerate() {
            if tok_ix & 4095 == 0 && tok_ix > 0 && cancel.load(Ordering::Relaxed) {
                return Err("Structure load cancelled.".into());
            }
            if let Mode::LoopHeaders = mode {
                if !quoted && tok.starts_with('_') {
                    headers.push(tok);
                    continue;
                }
                if let Some(cols) = CifAtomCols::from_headers(&headers) {
                    row_buf.clear();
                    mode = Mode::AtomRows(Box::new(cols));
                } else {
                    mode = Mode::SkipLoop;
                }
                headers.clear();
            }
            if is_cif_keyword(&tok, quoted) {
                row_buf.clear();
                pending_tag = None;
                if tok.eq_ignore_ascii_case("loop_") {
                    headers.clear();
                    mode = Mode::LoopHeaders;
                } else {
                    if tok.eq_ignore_ascii_case("_entry.id")
                        || tok.eq_ignore_ascii_case("_struct.title")
                    {
                        pending_tag = Some(tok.to_ascii_lowercase());
                    }
                    mode = Mode::Top;
                }
                continue;
            }
            match &mut mode {
                Mode::Top => {
                    if let Some(tag) = pending_tag.take()
                        && cif_non_null(&tok)
                    {
                        let clean = sanitize_single_line(&tok, MAX_TITLE_CHARS);
                        if tag == "_entry.id" && header.is_none() {
                            header = Some(clean);
                        } else if tag == "_struct.title" && title.is_none() {
                            title = Some(clean);
                        }
                    }
                }
                Mode::AtomRows(cols) => {
                    row_buf.push(tok);
                    if row_buf.len() < cols.width {
                        continue;
                    }
                    let mnum = cif_val(&row_buf, cols.model_num);
                    if cif_non_null(mnum) {
                        if active_model_num.as_deref().is_some_and(|p| p != mnum) {
                            push_model(
                                &mut models,
                                &mut stored_atoms,
                                &mut total_seen,
                                &mut models_truncated,
                                &mut cur,
                            );
                        }
                        if active_model_num.as_deref() != Some(mnum) {
                            active_model_num = Some(mnum.to_owned());
                        }
                    }
                    let skip_store = models_truncated
                        || models.len() >= MAX_MODELS
                        || stored_atoms >= MAX_TOTAL_STORED_ATOMS;
                    if skip_store {
                        cur.total_atoms = cur.total_atoms.saturating_add(1);
                        row_buf.clear();
                        continue;
                    }
                    let alt = cif_val(&row_buf, cols.alt_id);
                    if cif_non_null(alt) && alt != "A" && alt != "1" {
                        row_buf.clear();
                        continue;
                    }
                    let (Some(x), Some(y), Some(z)) = (
                        parse_cif_f32(cif_val(&row_buf, cols.x)),
                        parse_cif_f32(cif_val(&row_buf, cols.y)),
                        parse_cif_f32(cif_val(&row_buf, cols.z)),
                    ) else {
                        row_buf.clear();
                        continue;
                    };
                    if !valid_coord(x) || !valid_coord(y) || !valid_coord(z) {
                        row_buf.clear();
                        continue;
                    }
                    let grp = cif_val(&row_buf, cols.group_pdb);
                    let is_het = grp.eq_ignore_ascii_case("HETATM");
                    let atom_id = {
                        let a = cif_val(&row_buf, cols.label_atom);
                        if cif_non_null(a) {
                            a
                        } else {
                            cif_val(&row_buf, cols.auth_atom)
                        }
                    }
                    .to_ascii_uppercase();
                    let comp = {
                        let c = cif_val(&row_buf, cols.label_comp);
                        if cif_non_null(c) {
                            c
                        } else {
                            cif_val(&row_buf, cols.auth_comp)
                        }
                    };
                    let asym = {
                        let c = cif_val(&row_buf, cols.auth_asym);
                        if cif_non_null(c) {
                            c
                        } else {
                            cif_val(&row_buf, cols.label_asym)
                        }
                    };
                    let chain = asym
                        .bytes()
                        .find(|b| b.is_ascii_alphanumeric())
                        .unwrap_or(b'A');
                    let seq = cif_val(&row_buf, cols.auth_seq)
                        .parse::<i32>()
                        .or_else(|_| cif_val(&row_buf, cols.label_seq).parse::<i32>())
                        .unwrap_or(0);
                    let sym = cif_val(&row_buf, cols.type_sym);
                    let element = infer_pdb_element(
                        if cif_non_null(sym) { sym } else { "" },
                        &atom_id,
                        comp,
                        is_het,
                    );
                    let serial = cif_val(&row_buf, cols.id)
                        .parse::<u32>()
                        .unwrap_or(fallback_serial);
                    fallback_serial = fallback_serial.saturating_add(1);
                    let is_ca = !is_het && atom_id == "CA" && element != *b"Ca";
                    let is_p = !is_het && atom_id == "P";
                    cur.push(
                        AtomInput {
                            serial,
                            pos: [x, y, z],
                            element,
                            chain,
                            res_seq: seq,
                            res_key: res_key_bytes(comp),
                            is_backbone: is_ca || is_p,
                            is_phosphorus: is_p,
                        },
                        models.is_empty(),
                    );
                    row_buf.clear();
                }
                Mode::SkipLoop | Mode::LoopHeaders => {}
            }
        }
    }
    push_model(
        &mut models,
        &mut stored_atoms,
        &mut total_seen,
        &mut models_truncated,
        &mut cur,
    );
    Ok(ParsedRaw {
        header,
        title,
        models,
        total_models_seen: total_seen,
        models_truncated,
        conect: Vec::new(),
    })
}

pub(crate) fn parse_structure_text(
    text: &str,
    file_name: &str,
    ext: &str,
    source_path: Option<PathBuf>,
    source: StructureSource,
    cancel: &AtomicBool,
) -> Result<ParsedMolecule, String> {
    let format_label = format_for_ext(ext).ok_or_else(|| {
        format!("Unsupported format for {file_name}. Choose a .pdb, .cif, .mmcif, or .xyz file.")
    })?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let parsed = match ext {
        "pdb" => parse_pdb(text, cancel)?,
        "xyz" => parse_xyz(text, cancel)?,
        "cif" | "mmcif" => parse_mmcif(text, cancel)?,
        _ => return Err("Unsupported structure format.".into()),
    };
    if parsed.models.is_empty() || parsed.models[0].atoms.is_empty() {
        return Err(format!(
            "Could not parse any valid atomic coordinates from {file_name}."
        ));
    }
    finalize_molecule(parsed, file_name, format_label, source_path, source, cancel)
}

fn finalize_molecule(
    parsed: ParsedRaw,
    file_name: &str,
    format_label: &'static str,
    source_path: Option<PathBuf>,
    source: StructureSource,
    cancel: &AtomicBool,
) -> Result<ParsedMolecule, String> {
    let chain_count = parsed.models[0].chains.len().max(1);
    let residue_count = parsed.models[0].residues.len();
    let formula = if parsed.models[0].total_atoms <= 500 {
        format_hill_formula(&parsed.models[0].element_counts)
    } else {
        None
    };

    let mut min_p = [f32::INFINITY; 3];
    let mut max_p = [f32::NEG_INFINITY; 3];
    for a in &parsed.models[0].atoms {
        for k in 0..3 {
            min_p[k] = min_p[k].min(a.pos[k]);
            max_p[k] = max_p[k].max(a.pos[k]);
        }
    }
    let span_angstrom = [
        (max_p[0] - min_p[0]).max(0.0),
        (max_p[1] - min_p[1]).max(0.0),
        (max_p[2] - min_p[2]).max(0.0),
    ];

    let mut centered_coords: Vec<Vec<[f32; 3]>> = Vec::with_capacity(parsed.models.len());
    let mut rgs: Vec<f32> = Vec::with_capacity(parsed.models.len());
    let mut max_radius: f32 = 0.5;
    for m in &parsed.models {
        if cancel.load(Ordering::Acquire) {
            return Err("Structure load cancelled.".into());
        }
        let n = m.atoms.len().max(1) as f64;
        let (mut sx, mut sy, mut sz) = (0.0f64, 0.0f64, 0.0f64);
        for a in &m.atoms {
            sx += f64::from(a.pos[0]);
            sy += f64::from(a.pos[1]);
            sz += f64::from(a.pos[2]);
        }
        let (cx, cy, cz) = ((sx / n) as f32, (sy / n) as f32, (sz / n) as f32);
        let mut pts = Vec::with_capacity(m.atoms.len());
        let mut sum_sq = 0.0f64;
        for a in &m.atoms {
            let p = [a.pos[0] - cx, a.pos[1] - cy, a.pos[2] - cz];
            let d2 = p[0] * p[0] + p[1] * p[1] + p[2] * p[2];
            max_radius = max_radius.max(d2.sqrt());
            sum_sq += f64::from(d2);
            pts.push(p);
        }
        rgs.push((sum_sq / n).sqrt() as f32);
        centered_coords.push(pts);
    }

    let ref_bb: Vec<[f32; 3]> = parsed.models[0]
        .atoms
        .iter()
        .zip(&centered_coords[0])
        .filter(|(a, _)| a.is_backbone)
        .map(|(_, &p)| p)
        .collect();
    let inv_scale = 1.0 / max_radius.max(0.5);
    let mut models = Vec::with_capacity(parsed.models.len());
    for (mi, (raw, pts)) in parsed.models.into_iter().zip(centered_coords).enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err("Structure load cancelled.".into());
        }
        let rmsd = if mi == 0 || ref_bb.is_empty() {
            0.0
        } else {
            let cur_bb: Vec<[f32; 3]> = raw
                .atoms
                .iter()
                .zip(&pts)
                .filter(|(a, _)| a.is_backbone)
                .map(|(_, &p)| p)
                .collect();
            let count = ref_bb.len().min(cur_bb.len());
            if count == 0 {
                0.0
            } else {
                let sq: f64 = (0..count)
                    .map(|k| f64::from(dist_sq(ref_bb[k], cur_bb[k])))
                    .sum();
                (sq / count as f64).sqrt() as f32
            }
        };
        let bonds = compute_bonds(&raw.atoms, &parsed.conect, raw.backbone_only, cancel)?;
        let backbone_links = compute_backbone_links(&raw.atoms);
        let atoms: Vec<Atom> = raw
            .atoms
            .into_iter()
            .zip(pts)
            .map(|(a, p)| Atom {
                pos: [p[0] * inv_scale, p[1] * inv_scale, p[2] * inv_scale],
                element: a.element,
                chain: a.chain,
            })
            .collect();
        models.push(MoleculeModel {
            atoms,
            bonds,
            backbone_links,
            total_atoms_in_file: raw.total_atoms,
            backbone_only: raw.backbone_only,
            truncated_atoms: raw.truncated_atoms,
            rg_angstrom: rgs[mi],
            rmsd_vs_first: rmsd,
        });
    }

    Ok(ParsedMolecule {
        file_name: sanitize_single_line(file_name, 120),
        source_path,
        source,
        format_label,
        header: parsed.header,
        title: parsed.title,
        models,
        total_models_seen: parsed.total_models_seen,
        models_truncated: parsed.models_truncated,
        chain_count,
        residue_count,
        formula,
        span_angstrom,
        bounding_radius_angstrom: max_radius,
    })
}

const CAFFEINE_XYZ: &str = "\
24
Caffeine (1,3,7-trimethylxanthine) — built-in offline sample
N  -1.318   0.871   0.000
C  -1.462  -0.517   0.000
O  -2.596  -1.002   0.000
N  -0.339  -1.309   0.000
C   0.888  -0.692   0.000
C   1.023   0.688   0.000
C  -0.088   1.563   0.000
O  -0.044   2.790   0.000
N   2.357   1.005   0.000
C   2.999  -0.158   0.000
N   2.138  -1.219   0.000
C  -2.529   1.693   0.000
H  -3.402   1.045   0.000
H  -2.541   2.317   0.893
H  -2.541   2.317  -0.893
C  -0.464  -2.765   0.000
H  -1.524  -3.005   0.000
H  -0.005  -3.186   0.893
H  -0.005  -3.186  -0.893
C   2.999   2.318   0.000
H   4.080   2.201   0.000
H   2.707   2.865   0.893
H   2.707   2.865  -0.893
H   4.078  -0.240   0.000
";

pub(crate) fn build_caffeine_sample() -> ParsedMolecule {
    let cancel = AtomicBool::new(false);
    parse_structure_text(
        CAFFEINE_XYZ,
        "caffeine.xyz",
        "xyz",
        None,
        StructureSource::BuiltInSample,
        &cancel,
    )
    .expect("built-in caffeine XYZ is valid")
}

fn build_break_ui_preview(mode: BreakUiMode) -> ParsedMolecule {
    if mode == BreakUiMode::One {
        let mut mol = build_caffeine_sample();
        mol.source = StructureSource::BreakUiPreview;
        return mol;
    }
    let mut pdb = String::from(
        "HEADER    SYNTHETIC HELIX PREVIEW                         0000\n\
         TITLE     BREAKUI DETERMINISTIC TWO-CONFORMATION ALPHA-HELIX PREVIEW\n",
    );
    let residues = if mode == BreakUiMode::Huge { 48 } else { 24 };
    for m in 1..=2 {
        pdb.push_str(&format!("MODEL     {m:>4}\n"));
        let phase = if m == 1 { 0.0f32 } else { 0.45f32 };
        for i in 0..residues {
            let t = i as f32;
            let ang = t * 1.7453 + phase;
            let bend = if m == 1 {
                0.0
            } else {
                (t / residues as f32) * 2.2
            };
            let x = ang.cos() * 2.3 + bend;
            let y = t * 1.5;
            let z = ang.sin() * 2.3;
            let chain = if i < residues / 2 { 'A' } else { 'B' };
            pdb.push_str(&format!(
                "ATOM  {:>5}  CA  ALA {chain}{:>4}    {:>8.3}{:>8.3}{:>8.3}  1.00 20.00           C\n",
                i + 1,
                i + 1,
                x,
                y,
                z
            ));
        }
        pdb.push_str("ENDMDL\n");
    }
    let cancel = AtomicBool::new(false);
    let name = if mode == BreakUiMode::WorstCase {
        "synthetic_alpha_helix_conformation_ensemble_worst_case_long_filename_01.pdb"
    } else {
        "preview-helix.pdb"
    };
    parse_structure_text(
        &pdb,
        name,
        "pdb",
        None,
        StructureSource::BreakUiPreview,
        &cancel,
    )
    .expect("built-in preview PDB is valid")
}

#[derive(Clone, Copy)]
struct Projected {
    sx: f32,
    sy: f32,
    rz: f32,
    persp: f32,
    visible: bool,
}

#[derive(Clone, Copy)]
enum DrawItem {
    Bond { z: f32, a: u32, b: u32 },
    Atom { z: f32, idx: u32 },
}

impl DrawItem {
    fn z(self) -> f32 {
        match self {
            Self::Bond { z, .. } | Self::Atom { z, .. } => z,
        }
    }
}

fn blend_hex(fg: u32, bg: u32, fog: f32, alpha: f32) -> Hsla {
    let f = fog.clamp(0.0, 1.0);
    let mix = |shift: u32| -> u32 {
        let a = ((fg >> shift) & 0xFF) as f32;
        let b = ((bg >> shift) & 0xFF) as f32;
        (a * (1.0 - f) + b * f).clamp(0.0, 255.0) as u32
    };
    let a = (alpha.clamp(0.0, 1.0) * 255.0) as u32;
    rgba((mix(16) << 24) | (mix(8) << 16) | (mix(0) << 8) | a).into()
}

fn lighten_hex(hex: u32, amount: f32) -> u32 {
    let t = amount.clamp(0.0, 1.0);
    let lift = |shift: u32| -> u32 {
        let v = ((hex >> shift) & 0xFF) as f32;
        (v + (255.0 - v) * t).clamp(0.0, 255.0) as u32
    };
    (lift(16) << 16) | (lift(8) << 8) | lift(0)
}

fn darken_hex(hex: u32, amount: f32) -> u32 {
    let t = (1.0 - amount.clamp(0.0, 1.0)).max(0.0);
    let dim = |shift: u32| -> u32 { (((hex >> shift) & 0xFF) as f32 * t) as u32 };
    (dim(16) << 16) | (dim(8) << 8) | dim(0)
}

fn paint_segment(window: &mut Window, ax: f32, ay: f32, bx: f32, by: f32, width: f32, color: Hsla) {
    let mut pb = PathBuilder::stroke(px(width.max(0.75)));
    pb.move_to(point(px(ax), px(ay)));
    pb.line_to(point(px(bx), px(by)));
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

struct PaintView {
    model_index: usize,
    camera: (f32, f32, f32),
    style: RenderStyle,
    backbone_color: BackboneColorMode,
    is_dark: bool,
}

fn paint_sphere_quads(window: &mut Window, geom: (f32, f32, f32), shade: (u32, u32, f32, bool)) {
    let (sx, sy, radius) = geom;
    let (base_hex, bg_hex, fog, is_dark) = shade;
    let r = radius.max(1.2);
    let rim_col = blend_hex(
        darken_hex(base_hex, if is_dark { 0.35 } else { 0.28 }),
        bg_hex,
        fog,
        1.0,
    );
    let base_col = blend_hex(base_hex, bg_hex, fog, 1.0);
    let border_w = if r >= 4.0 { 0.9 } else { 0.0 };
    window.paint_quad(quad(
        Bounds::new(
            point(px(sx - r), px(sy - r)),
            size(px(r * 2.0), px(r * 2.0)),
        ),
        Corners::all(px(r)),
        base_col,
        Edges::all(px(border_w)),
        rim_col,
        BorderStyle::Solid,
    ));
    if r >= 4.0 {
        let mr = r * 0.66;
        let ox = sx - r * 0.16;
        let oy = sy - r * 0.16;
        let mid_col = blend_hex(lighten_hex(base_hex, 0.28), bg_hex, fog * 0.85, 0.78);
        window.paint_quad(quad(
            Bounds::new(
                point(px(ox - mr), px(oy - mr)),
                size(px(mr * 2.0), px(mr * 2.0)),
            ),
            Corners::all(px(mr)),
            mid_col,
            Edges::all(px(0.0)),
            transparent_black(),
            BorderStyle::Solid,
        ));
    }
    if r >= 5.0 {
        let sr = (r * 0.25).max(1.2);
        let ox = sx - r * 0.33;
        let oy = sy - r * 0.33;
        let spec_alpha = (0.62 * (1.0 - fog * 0.75)).clamp(0.12, 0.65);
        window.paint_quad(quad(
            Bounds::new(
                point(px(ox - sr), px(oy - sr)),
                size(px(sr * 2.0), px(sr * 2.0)),
            ),
            Corners::all(px(sr)),
            rgba(0xFFFFFF00 | ((spec_alpha * 255.0) as u32)),
            Edges::all(px(0.0)),
            transparent_black(),
            BorderStyle::Solid,
        ));
    }
}

fn paint_molecule(
    bounds: Bounds<Pixels>,
    window: &mut Window,
    mol: &ParsedMolecule,
    view: &PaintView,
) {
    let PaintView {
        model_index,
        camera,
        style,
        backbone_color,
        is_dark,
    } = *view;
    let bg_hex: u32 = pick(is_dark, 0x0F131A, 0xF3F5F9);
    window.paint_quad(fill(bounds, rgb(bg_hex)));
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 8.0 || h < 8.0 {
        return;
    }
    let Some(model) = mol
        .models
        .get(model_index.min(mol.models.len().saturating_sub(1)))
    else {
        return;
    };
    let (yaw, pitch, zoom) = camera;
    let (cy_a, sy_a) = (yaw.cos(), yaw.sin());
    let (cp_a, sp_a) = (pitch.cos(), pitch.sin());
    let cx = f32::from(bounds.origin.x) + w * 0.5;
    let cy = f32::from(bounds.origin.y) + h * 0.5;
    let base_scale = w.min(h) * 0.37 * zoom;
    let cam_dist = 3.6f32;
    let ang_to_px = base_scale / mol.bounding_radius_angstrom.max(0.5);

    let mut proj = Vec::with_capacity(model.atoms.len());
    for a in &model.atoms {
        let [x, y, z] = a.pos;
        let x1 = x * cy_a + z * sy_a;
        let z1 = -x * sy_a + z * cy_a;
        let y2 = y * cp_a - z1 * sp_a;
        let z2 = y * sp_a + z1 * cp_a;
        let denom = cam_dist - z2;
        if denom < 0.35 {
            proj.push(Projected {
                sx: 0.0,
                sy: 0.0,
                rz: z2,
                persp: 0.0,
                visible: false,
            });
            continue;
        }
        let persp = cam_dist / denom;
        proj.push(Projected {
            sx: cx + x1 * base_scale * persp,
            sy: cy - y2 * base_scale * persp,
            rz: z2,
            persp,
            visible: true,
        });
    }

    let fog_of = |rz: f32| -> f32 {
        let near = ((rz + 1.2) / 2.4).clamp(0.0, 1.0);
        (1.0 - near) * 0.52
    };

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        if style == RenderStyle::Backbone {
            let links: &[(u32, u32)] = if !model.backbone_links.is_empty() {
                &model.backbone_links
            } else {
                &model.bonds
            };
            let mut order: Vec<(f32, u32, u32)> = Vec::with_capacity(links.len());
            for &(a, b) in links {
                let (pa, pb) = (proj[a as usize], proj[b as usize]);
                if pa.visible && pb.visible {
                    order.push(((pa.rz + pb.rz) * 0.5, a, b));
                }
            }
            order.sort_by(|x, y| x.0.total_cmp(&y.0));
            let denom = model.atoms.len().saturating_sub(1).max(1) as f32;
            let thick_base = (if links.len() > 2_000 { 1.8 } else { 3.2 }) * zoom.sqrt();
            if order.len() <= 4_000 {
                for (zm, a, b) in order {
                    let (pa, pb) = (proj[a as usize], proj[b as usize]);
                    let hex = match backbone_color {
                        BackboneColorMode::Spectrum => spectrum_rgb(a as f32 / denom),
                        BackboneColorMode::Chain => {
                            chain_rgb(model.atoms[a as usize].chain, is_dark)
                        }
                    };
                    let width = (thick_base * ((pa.persp + pb.persp) * 0.5)).clamp(1.0, 7.0);
                    paint_segment(
                        window,
                        pa.sx,
                        pa.sy,
                        pb.sx,
                        pb.sy,
                        width,
                        blend_hex(hex, bg_hex, fog_of(zm), 0.96),
                    );
                }
            } else {
                const DEPTH_BANDS: usize = 8;
                const COLOR_BANDS: usize = 8;
                let total_b = DEPTH_BANDS * COLOR_BANDS;
                let mut paths: Vec<PathBuilder> =
                    (0..total_b).map(|_| PathBuilder::stroke(px(1.6))).collect();
                let mut used = vec![false; total_b];
                let atom_len = model.atoms.len().max(1);
                for (zm, a, b) in order {
                    let (pa, pb) = (proj[a as usize], proj[b as usize]);
                    let db = (((zm + 1.1) / 2.2) * DEPTH_BANDS as f32)
                        .clamp(0.0, (DEPTH_BANDS - 1) as f32) as usize;
                    let cb = match backbone_color {
                        BackboneColorMode::Spectrum => {
                            ((a as usize * COLOR_BANDS) / atom_len).min(COLOR_BANDS - 1)
                        }
                        BackboneColorMode::Chain => {
                            (model.atoms[a as usize].chain.wrapping_sub(b'A') as usize)
                                % COLOR_BANDS
                        }
                    };
                    let bi = db * COLOR_BANDS + cb;
                    paths[bi].move_to(point(px(pa.sx), px(pa.sy)));
                    paths[bi].line_to(point(px(pb.sx), px(pb.sy)));
                    used[bi] = true;
                }
                for (bi, pb) in paths.into_iter().enumerate() {
                    if !used[bi] {
                        continue;
                    }
                    if let Ok(path) = pb.build() {
                        let db = bi / COLOR_BANDS;
                        let cb = bi % COLOR_BANDS;
                        let zm_band = -1.1 + ((db as f32 + 0.5) / DEPTH_BANDS as f32) * 2.2;
                        let hex = match backbone_color {
                            BackboneColorMode::Spectrum => {
                                spectrum_rgb(cb as f32 / (COLOR_BANDS - 1) as f32)
                            }
                            BackboneColorMode::Chain => chain_rgb(b'A' + cb as u8, is_dark),
                        };
                        window.paint_path(path, blend_hex(hex, bg_hex, fog_of(zm_band), 0.95));
                    }
                }
            }
            return;
        }

        let bond_hex: u32 = pick(is_dark, 0x94A3B8, 0x64748B);
        let draw_bonds_inline = style == RenderStyle::BallAndStick && model.bonds.len() <= 4_000;
        if style == RenderStyle::BallAndStick && !draw_bonds_inline {
            let mut pb = PathBuilder::stroke(px(1.1));
            let mut any_bond = false;
            for &(a, b) in &model.bonds {
                let (pa, pb_pt) = (proj[a as usize], proj[b as usize]);
                if pa.visible && pb_pt.visible {
                    pb.move_to(point(px(pa.sx), px(pa.sy)));
                    pb.line_to(point(px(pb_pt.sx), px(pb_pt.sy)));
                    any_bond = true;
                }
            }
            if any_bond && let Ok(path) = pb.build() {
                window.paint_path(path, blend_hex(bond_hex, bg_hex, 0.25, 0.72));
            }
        }

        let mut items = Vec::with_capacity(
            model.atoms.len()
                + if draw_bonds_inline {
                    model.bonds.len()
                } else {
                    0
                },
        );
        if draw_bonds_inline {
            for &(a, b) in &model.bonds {
                let (pa, pb) = (proj[a as usize], proj[b as usize]);
                if pa.visible && pb.visible {
                    items.push(DrawItem::Bond {
                        z: (pa.rz + pb.rz) * 0.5,
                        a,
                        b,
                    });
                }
            }
        }
        for (i, p) in proj.iter().enumerate() {
            if p.visible {
                items.push(DrawItem::Atom {
                    z: p.rz,
                    idx: i as u32,
                });
            }
        }
        items.sort_by(|x, y| x.z().total_cmp(&y.z()));

        let (r_mult, r_min, r_max) = if style == RenderStyle::Spacefill {
            (0.88f32, 2.0f32, 56.0f32)
        } else {
            (0.28f32, 1.8f32, 22.0f32)
        };
        let bond_w_base = (0.14 * ang_to_px).clamp(1.2, 4.2);
        for item in items {
            match item {
                DrawItem::Bond { z, a, b } => {
                    let (pa, pb) = (proj[a as usize], proj[b as usize]);
                    let w_px = (bond_w_base * ((pa.persp + pb.persp) * 0.5)).clamp(1.0, 5.5);
                    paint_segment(
                        window,
                        pa.sx,
                        pa.sy,
                        pb.sx,
                        pb.sy,
                        w_px,
                        blend_hex(bond_hex, bg_hex, fog_of(z), 0.9),
                    );
                }
                DrawItem::Atom { z, idx } => {
                    let atom = &model.atoms[idx as usize];
                    let p = proj[idx as usize];
                    let radius = (vdw_radius(atom.element) * r_mult * ang_to_px * p.persp)
                        .clamp(r_min, r_max);
                    paint_sphere_quads(
                        window,
                        (p.sx, p.sy, radius),
                        (cpk_rgb(atom.element, is_dark), bg_hex, fog_of(z), is_dark),
                    );
                }
            }
        }
    });
}

impl WorkWorkbenchView {
    pub(crate) fn browse_bio_structure(&mut self, cx: &mut Cx) {
        let sess = self.session.read(cx);
        if sess.locked || self.break_ui_mode != BreakUiMode::Normal {
            return;
        }
        let expected_svc_gen = sess.service_generation;
        let expected_gen = self.local.bio_viewer.cancel_in_flight();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select a local molecular structure (.pdb, .cif, .mmcif, .xyz)".into()),
        });
        let cancel = Arc::new(AtomicBool::new(false));
        self.local.bio_viewer.load_cancel = Some(Arc::clone(&cancel));
        let task = cx.spawn(async move |weak, cx| {
            let picked = rx
                .await
                .ok()
                .and_then(|r| r.ok())
                .flatten()
                .and_then(|mut v| v.pop());
            let Some(path) = picked else {
                let _ = weak.update(cx, |this, cx| {
                    if this.local.bio_viewer.load_gen == expected_gen {
                        this.local.bio_viewer.load_cancel = None;
                        this.local.bio_viewer.load_task = None;
                        cx.notify();
                    }
                });
                return;
            };
            let display_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| sanitize_single_line(s, 80))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "structure".into());
            let proceed = weak
                .update(cx, |this, cx| {
                    let live = this.session.read(cx);
                    if live.locked
                        || live.service_generation != expected_svc_gen
                        || this.break_ui_mode != BreakUiMode::Normal
                        || this.local.bio_viewer.load_gen != expected_gen
                        || cancel.load(Ordering::Acquire)
                    {
                        return false;
                    }
                    this.local.bio_viewer.loading = true;
                    this.local.bio_viewer.loading_name = Some(display_name);
                    this.local.bio_viewer.error = None;
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !proceed {
                return;
            }
            let cancel_bg = Arc::clone(&cancel);
            let parsed = cx
                .background_executor()
                .spawn(async move { load_structure_file_blocking(&path, &cancel_bg) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let live = this.session.read(cx);
                if live.locked
                    || live.service_generation != expected_svc_gen
                    || this.break_ui_mode != BreakUiMode::Normal
                    || this.local.bio_viewer.load_gen != expected_gen
                    || cancel.load(Ordering::Acquire)
                {
                    return;
                }
                this.local.bio_viewer.loading = false;
                this.local.bio_viewer.loading_name = None;
                this.local.bio_viewer.load_cancel = None;
                this.local.bio_viewer.load_task = None;
                match parsed {
                    Ok(mol) => this.local.bio_viewer.install_molecule(mol),
                    Err(err) => this.local.bio_viewer.error = Some(err),
                }
                cx.notify();
            });
        });
        self.local.bio_viewer.load_task = Some(task);
        cx.notify();
    }

    pub(crate) fn load_bio_sample_caffeine(&mut self, cx: &mut Cx) {
        if self.session.read(cx).locked || self.break_ui_mode != BreakUiMode::Normal {
            return;
        }
        self.local.bio_viewer.cancel_in_flight();
        self.local
            .bio_viewer
            .install_molecule(build_caffeine_sample());
        cx.notify();
    }

    pub(crate) fn clear_bio_structure(&mut self, cx: &mut Cx) {
        if self.break_ui_mode != BreakUiMode::Normal {
            return;
        }
        self.local.bio_viewer.clear_and_cancel();
        cx.notify();
    }

    fn step_bio_model(&mut self, delta: isize, cx: &mut Cx) {
        let Some(mol) = &self.local.bio_viewer.molecule else {
            return;
        };
        let count = mol.models.len();
        if count <= 1 {
            return;
        }
        let next = (self.local.bio_viewer.model_index as isize + delta)
            .clamp(0, (count - 1) as isize) as usize;
        if next != self.local.bio_viewer.model_index {
            self.local.bio_viewer.model_index = next;
            cx.notify();
        }
    }

    pub(crate) fn render_bio_molecule_viewer(
        &self,
        s: &AppSession,
        cx: &mut Cx,
    ) -> impl IntoElement {
        let v = &self.local.bio_viewer;
        let is_normal = self.break_ui_mode == BreakUiMode::Normal;
        let actions_disabled = s.locked || v.loading || !is_normal;
        let has_mol = v.molecule.is_some();
        let can_clear = is_normal && (has_mol || v.error.is_some() || v.loading);

        let header_btns = row_wrap()
            .child(btn(
                "bio-viewer-browse-btn",
                "Browse Structure (.pdb / .cif / .xyz)…",
                Btn::Primary,
                actions_disabled,
                cx.listener(|this, _, _, cx| this.browse_bio_structure(cx)),
            ))
            .child(btn(
                "bio-viewer-sample-caffeine-btn",
                "Load Built-In Sample (Caffeine)",
                Btn::Ghost,
                actions_disabled,
                cx.listener(|this, _, _, cx| this.load_bio_sample_caffeine(cx)),
            ))
            .when(can_clear, |bar| {
                bar.child(btn(
                    "bio-viewer-clear-btn",
                    "Clear",
                    Btn::Ghost,
                    s.locked,
                    cx.listener(|this, _, _, cx| this.clear_bio_structure(cx)),
                ))
            });

        let header = wrap_bar()
            .justify_between()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(180.))
                    .gap_0p5()
                    .child(section_heading_sm("3D Molecule Structure Viewer"))
                    .child(quiet_value(
                        "Pure-Rust GPUI canvas · offline parser (.pdb / .cif / .xyz, max 16 MiB) · \
                         zero outbound traffic",
                        cx,
                    )),
            )
            .child(header_btns);

        let mut card = card_box("bio-3d-viewer-card", cx).child(header);
        if let Some(err) = &v.error {
            card = card.child(banner(
                NoticeTone::ErrorRed,
                "Could not load molecular structure",
                err.clone(),
                cx,
            ));
        }

        if let Some(mol) = &v.molecule {
            let model_ix = v.model_index.min(mol.models.len().saturating_sub(1));
            let model = &mol.models[model_ix];
            let style = v.style;
            let bb_color = v.backbone_color;
            let is_dark = cx.theme().is_dark();

            let weak_style = cx.weak_entity();
            let style_strip = choice_strip(
                "bio-viewer-style",
                RenderStyle::ITEMS,
                style,
                move |next, _, cx| {
                    let _ = weak_style.update(cx, |this, cx| {
                        this.local.bio_viewer.style = next;
                        cx.notify();
                    });
                },
            );
            let weak_bb = cx.weak_entity();
            let bb_strip = choice_strip(
                "bio-viewer-bb-color",
                BackboneColorMode::ITEMS,
                bb_color,
                move |next, _, cx| {
                    let _ = weak_bb.update(cx, |this, cx| {
                        this.local.bio_viewer.backbone_color = next;
                        cx.notify();
                    });
                },
            );

            let (src_lbl, src_tone) = match mol.source {
                StructureSource::File => ("Local File", NoticeTone::InfoBlue),
                StructureSource::BuiltInSample => ("Built-In Sample", NoticeTone::Neutral),
                StructureSource::BreakUiPreview => ("BreakUI Preview", NoticeTone::Neutral),
            };

            let zoom_controls = h_flex()
                .gap_1()
                .items_center()
                .child(btn(
                    "bio-viewer-zoom-out",
                    "−",
                    Btn::Ghost,
                    false,
                    cx.listener(|this, _, _, cx| {
                        let z = (this.local.bio_viewer.zoom * 0.8).clamp(MIN_ZOOM, MAX_ZOOM);
                        this.local.bio_viewer.zoom = z;
                        cx.notify();
                    }),
                ))
                .child(btn(
                    "bio-viewer-zoom-in",
                    "+",
                    Btn::Ghost,
                    false,
                    cx.listener(|this, _, _, cx| {
                        let z = (this.local.bio_viewer.zoom * 1.25).clamp(MIN_ZOOM, MAX_ZOOM);
                        this.local.bio_viewer.zoom = z;
                        cx.notify();
                    }),
                ))
                .child(btn(
                    "bio-viewer-reset-view",
                    "Reset View",
                    Btn::Ghost,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.local.bio_viewer.reset_camera();
                        cx.notify();
                    }),
                ));

            let controls = wrap_bar()
                .justify_between()
                .child(
                    row_wrap()
                        .child(style_strip)
                        .when(style == RenderStyle::Backbone, |r| r.child(bb_strip))
                        .when(mol.models.len() > 1, |r| {
                            let plus = pick(mol.models_truncated, "+", "");
                            let lbl = format!("Model {}/{}{plus}", model_ix + 1, mol.models.len());
                            r.child(btn(
                                "bio-viewer-model-prev",
                                "Prev",
                                Btn::Ghost,
                                model_ix == 0,
                                cx.listener(|this, _, _, cx| this.step_bio_model(-1, cx)),
                            ))
                            .child(quiet_value(lbl, cx))
                            .child(btn(
                                "bio-viewer-model-next",
                                "Next",
                                Btn::Ghost,
                                model_ix + 1 >= mol.models.len(),
                                cx.listener(|this, _, _, cx| this.step_bio_model(1, cx)),
                            ))
                        }),
                )
                .child(
                    row_wrap()
                        .child(status_pill(src_lbl, src_tone, cx))
                        .when(model.backbone_only, |r| {
                            r.child(status_pill(
                                "Cα/P Backbone Fallback",
                                NoticeTone::SecurityOrange,
                                cx,
                            ))
                        })
                        .when(model.truncated_atoms, |r| {
                            r.child(status_pill(
                                "Capped at 12,000 atoms",
                                NoticeTone::SecurityOrange,
                                cx,
                            ))
                        })
                        .child(zoom_controls),
                );
            card = card.child(controls);

            let mol_paint = Arc::clone(mol);
            let camera = (v.yaw, v.pitch, v.zoom);
            let dragging = v.drag_anchor.is_some();
            let mol_canvas = canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let pv = PaintView {
                        model_index: model_ix,
                        camera,
                        style,
                        backbone_color: bb_color,
                        is_dark,
                    };
                    paint_molecule(bounds, window, &mol_paint, &pv);
                },
            )
            .size_full();

            let caption = if style == RenderStyle::Backbone && model.backbone_links.is_empty() {
                "Drag to orbit · Scroll/pinch to zoom · No Cα/P backbone (showing bond wireframe)"
            } else {
                "Drag to orbit · Scroll/pinch to zoom"
            };
            let stage = div()
                .id("bio-3d-viewport")
                .relative()
                .w_full()
                .h(px(VIEWPORT_HEIGHT_PX))
                .rounded(px(9.))
                .border_1()
                .border_color(cx.theme().border)
                .overflow_hidden()
                .when(dragging, |d| d.cursor_grabbing())
                .when(!dragging, |d| d.cursor_grab())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        this.local.bio_viewer.drag_anchor = Some(ev.position);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if ev.pressed_button != Some(MouseButton::Left) {
                        if this.local.bio_viewer.drag_anchor.take().is_some() {
                            cx.notify();
                        }
                        return;
                    }
                    if let Some(prev) = this.local.bio_viewer.drag_anchor {
                        let dx = f32::from(ev.position.x - prev.x);
                        let dy = f32::from(ev.position.y - prev.y);
                        this.local.bio_viewer.yaw = (this.local.bio_viewer.yaw + dx * 0.01)
                            .rem_euclid(std::f32::consts::TAU);
                        this.local.bio_viewer.pitch =
                            (this.local.bio_viewer.pitch + dy * 0.01).clamp(-MAX_PITCH, MAX_PITCH);
                        this.local.bio_viewer.drag_anchor = Some(ev.position);
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.local.bio_viewer.drag_anchor.take().is_some() {
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.local.bio_viewer.drag_anchor.take().is_some() {
                            cx.notify();
                        }
                    }),
                )
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                    let dy: f32 = match ev.delta {
                        ScrollDelta::Pixels(p) => f32::from(p.y) * 0.004,
                        ScrollDelta::Lines(l) => l.y * 0.10,
                    };
                    if dy.abs() > f32::EPSILON {
                        let factor = (1.0 + dy).clamp(0.5, 1.5);
                        this.local.bio_viewer.zoom =
                            (this.local.bio_viewer.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                    if ev.delta.abs() > f32::EPSILON {
                        let factor = (1.0 + ev.delta).clamp(0.5, 1.5);
                        this.local.bio_viewer.zoom =
                            (this.local.bio_viewer.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(mol_canvas)
                .child(
                    div()
                        .absolute()
                        .top_2()
                        .left_2()
                        .px_2()
                        .py_0p5()
                        .rounded(px(6.))
                        .bg(rgba(pick(is_dark, 0x00000088, 0xFFFFFFCC)))
                        .text_size(px(11.))
                        .text_color(cx.theme().foreground)
                        .child(caption),
                );
            card = card.child(stage);

            let atoms_val = if model.atoms.len() == model.total_atoms_in_file {
                format_thousands(model.atoms.len() as u64)
            } else {
                format!(
                    "{} / {}",
                    format_thousands(model.atoms.len() as u64),
                    format_thousands(model.total_atoms_in_file as u64)
                )
            };
            let span_val = format!(
                "{:.1} × {:.1} × {:.1} Å",
                mol.span_angstrom[0], mol.span_angstrom[1], mol.span_angstrom[2]
            );
            let conf_val = if mol.models_truncated {
                format!("{} / {}", mol.models.len(), mol.total_models_seen)
            } else {
                mol.models.len().to_string()
            };
            let conf_sub = if mol.models.len() > 1 && model_ix > 0 {
                format!(
                    "Rg {:.2} Å · Unaligned RMSD {:.2} Å vs M1 (centered, no rotation)",
                    model.rg_angstrom, model.rmsd_vs_first
                )
            } else {
                format!("Rg {:.2} Å · {}", model.rg_angstrom, mol.format_label)
            };
            let links_sub = if model.bonds.is_empty() && !model.backbone_links.is_empty() {
                human_plural(
                    model.backbone_links.len(),
                    "backbone link",
                    "backbone links",
                )
            } else {
                human_plural(model.bonds.len(), "bond", "bonds")
            };
            let mut tiles = vec![
                (
                    "Displayed / Total Atoms",
                    atoms_val,
                    format!("{links_sub} · {}", mol.format_label),
                ),
                (
                    "Chains / Residues",
                    format!(
                        "{} / {}",
                        mol.chain_count,
                        format_thousands(mol.residue_count as u64)
                    ),
                    mol.formula
                        .as_ref()
                        .map(|f| format!("Est. formula: {f}"))
                        .unwrap_or_else(|| "Macromolecule (>500 atoms)".into()),
                ),
                ("Conformations", conf_val, conf_sub),
                (
                    "Bounding Span",
                    span_val,
                    format!("Radius {:.1} Å", mol.bounding_radius_angstrom),
                ),
            ];
            if mol.models.len() == 1 && mol.source == StructureSource::BuiltInSample {
                tiles[2].2 = format!("Rg {:.2} Å · sample (not a disk file)", model.rg_angstrom);
            }
            card = card.child(metrics_rows(tiles, cx));

            let mut meta_lines = vec![format!("File: {} ({})", mol.file_name, mol.format_label)];
            if let Some(h) = &mol.header {
                meta_lines.push(format!("Header: {h}"));
            }
            if let Some(t) = &mol.title {
                meta_lines.push(format!("Title: {t}"));
            }
            if let Some(p) = &mol.source_path {
                meta_lines.push(format!(
                    "Path: {}",
                    middle_truncate(&p.display().to_string(), 96)
                ));
            }
            card = card.child(selectable_mono(
                "bio-viewer-metadata-text",
                meta_lines.join("\n"),
                cx,
            ));
        } else {
            let empty_msg = if s.locked {
                "Cloak is locked. Unlock to open local molecular structures.".to_owned()
            } else if v.loading {
                format!(
                    "Parsing {} off the UI thread…",
                    v.loading_name.as_deref().unwrap_or("structure")
                )
            } else if !is_normal {
                "Empty BreakUI preview state (no disk read performed).".to_owned()
            } else {
                "No structure loaded from disk. Click Browse Structure (.pdb / .cif / .xyz)… to \
                 inspect a local file offline, or load the built-in Caffeine sample to test 3D \
                 orbit and zoom."
                    .to_owned()
            };
            card = card.child(
                v_flex()
                    .id("bio-3d-viewport-empty")
                    .w_full()
                    .h(px(150.))
                    .px_4()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.))
                    .bg(cx.theme().background)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(quiet_value(empty_msg, cx)),
            );
        }

        card
    }
}
