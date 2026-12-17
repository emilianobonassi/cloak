//! Compare optional component files without loading or running them. Paths are
//! defined by the app's pack layout. A selected manifest supplies digests only.
use super::*;
use cloak_core::storage;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read as _, path::PathBuf, sync::Weak};

#[derive(Clone, Copy)]
pub(super) struct Group {
    page: &'static str,
    title: &'static str,
    folder: &'static str,
    required: usize,
    // Manifest id, label, path inside pack, in required-first order.
    parts: &'static [(&'static str, &'static str, &'static str)],
}

// app/manifest.py and CloakSupervisor/Manifest.swift
const GROUPS: [Group; 4] = [
    Group {
        page: "privacy-pools",
        title: "Privacy Pools v2",
        folder: "anon_funds_ppv2",
        required: 2,
        parts: &[("ppv2_node", "Node", "node"), ("ppv2_worker", "Worker", "worker/src/worker.mjs")],
    },
    Group {
        page: "zcash",
        title: "Zcash",
        folder: "anon_funds_zcash",
        required: 1,
        parts: &[
            ("zcash_wallet", "Wallet program", "cloak-zcash-wallet"),
            ("zcash_sapling_spend", "Sapling spend parameters", "params/sapling-spend.params"),
            ("zcash_sapling_output", "Sapling output parameters", "params/sapling-output.params"),
        ],
    },
    Group {
        page: "aztec",
        title: "Aztec",
        folder: "anon_funds_aztec",
        required: 1,
        parts: &[
            ("aztec_helper", "Helper", "cloak-aztec-helper"),
            ("aztec_prover", "Prover", "bb"),
            ("aztec_crs", "Reference data", "crs/bn254_g1_compressed.dat"),
        ],
    },
    Group {
        page: "zama",
        title: "Zama",
        folder: "anon_funds_zama",
        required: 2,
        parts: &[("zama_node", "Node", "node"), ("zama_worker", "Worker", "worker/src/worker.mjs")],
    },
];

pub(super) fn group(page: &str) -> Option<Group> {
    GROUPS.into_iter().find(|g| g.page == page)
}

#[derive(Deserialize, Default)]
struct Manifest {
    pins: Vec<Pin>,
    #[serde(default)]
    runtime_packs: Vec<Description>,
}
#[derive(Deserialize)]
struct Pin {
    #[serde(default)]
    part: String,
    path: String,
    sha256: String,
}
#[derive(Deserialize)]
struct Description {
    id: String,
    archive_size: u64,
    archive_sha256: String,
    parts: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Pack {
    page: String,
    size: u64,
    sha256: String,
}

impl Workspace {
    pub(super) fn pack_panel(&self, only: Option<Group>, cx: &Context<Self>) -> Div {
        let mut controls = view::controls(cx);
        for (id, label, bundled) in
            [("funds-runtime", "Check files", true), ("funds-manifest", "Open manifest…", false)]
        {
            controls = controls.child(button(id, label).on_click(cx.listener(move |s, _, w, cx| {
                let installed = s.desk.read(cx).host.root.join("runtime-packs");
                s.inspect_funds(
                    (!bundled).then_some("Open public pack manifest"),
                    "Checking component files…",
                    w,
                    cx,
                    move |path, active| scan(path, installed, only, active),
                );
            })));
        }
        panel(cx)
            .p_4()
            .gap_2()
            .child(section(if only.is_some() { "Optional software" } else { "Private Funds packs" }))
            .child(caption(
                "Check files against this build or a public release manifest without installing or running the pack.",
                cx,
            ))
            .child(controls)
    }

    pub(super) fn compare_pack(&mut self, pack: Pack, w: &mut Window, cx: &mut Context<Self>) {
        self.inspect_funds(
            Some("Choose a runtime pack archive"),
            "Comparing the archive…",
            w,
            cx,
            move |path, active| {
                let path = path.ok_or("Choose a pack archive.")?;
                let name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default().to_lowercase();
                if name.starts_with('.')
                    || name.contains(".env.")
                    || cloak_core::is_refused_secret_file(&path)
                    || !(name.ends_with(".tar.gz") || name.ends_with(".tgz"))
                {
                    return Err("Choose the original .tar.gz or .tgz runtime pack.");
                }
                let (file, meta) = storage::open_regular_file_no_follow(&path, "runtime pack")
                    .ok()
                    .flatten()
                    .ok_or("Couldn’t open the archive. Check the file and try again.")?;
                let g = group(&pack.page).ok_or("This pack is no longer listed.")?;
                let mut r = Review::new(g.page, format!("{} archive", g.title), "Local comparison");
                let size = meta.len();
                r.line("Expected bytes", read::grouped(&pack.size.to_string()));
                r.line("File bytes", read::grouped(&size.to_string()));
                r.line("Manifest SHA-256", &pack.sha256);
                if size != pack.size {
                    return Err("The archive size differs from the selected manifest.");
                }
                let digest = checksum(file, size, &active)?;
                r.line("Archive SHA-256", &digest);
                r.outcome = if digest.eq_ignore_ascii_case(&pack.sha256) {
                    r.note("The size and SHA-256 match. The publisher is unverified.");
                    Outcome::Snapshot
                } else {
                    r.note("The archive differs from the selected manifest.");
                    Outcome::Attention
                };
                r.note("No files were extracted or installed.");
                Ok(vec![Entry::prepare(r, Some(digest))])
            },
        );
    }
}

fn checksum(mut file: File, size: u64, active: &Weak<()>) -> Read<String> {
    let mut state = Sha256::new();
    let mut buf = [0; 65536];
    let mut bytes = 0;
    while active.strong_count() != 0 {
        let n = file.read(&mut buf).map_err(|_| "Couldn’t read this component.")?;
        if n == 0 || bytes > size {
            break;
        }
        bytes += n as u64;
        state.update(&buf[..n]);
    }
    if bytes != size {
        return Err("The file changed during the check. Try again.");
    }
    Ok(hex::encode(state.finalize()))
}

fn valid_hash(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

fn scan(path: Option<PathBuf>, installed: PathBuf, only: Option<Group>, active: Weak<()>) -> Read<Items> {
    let bundle = crate::resources().map_err(|_| "Couldn’t locate the app bundle.")?;
    let bytes = if let Some(path) = &path {
        Some(
            crate::library::source_file(path, 8 << 20, &["json"])
                .map_err(|_| "Choose a public release manifest up to 8 MB.")?,
        )
    } else {
        storage::read_bounded_regular_file_if_present(&bundle.join("manifest.json"), 8 << 20, "pack manifest")
            .map_err(|_| "Couldn’t read this build’s pack manifest.")?
    };
    let manifest: Manifest = match bytes.as_deref() {
        Some(raw) => serde_json::from_slice(raw)
            .map_err(|_| "Choose a Cloak release manifest with a list of component hashes.")?,
        None => Manifest::default(),
    };
    let source = path.is_some().then(|| digest(bytes.as_deref().unwrap_or_default()));
    let mut rows = vec![];
    for g in GROUPS {
        if only.is_some_and(|selected| selected.page != g.page) {
            continue;
        }
        let pins = manifest.pins.iter().filter(|p| g.parts.iter().any(|part| part.0 == p.part)).collect::<Vec<_>>();
        let descriptors = manifest.runtime_packs.iter().filter(|d| d.id == g.folder).collect::<Vec<_>>();
        if path.is_some() && pins.is_empty() && descriptors.is_empty() {
            continue;
        }
        let mut r = Review::new(g.page, format!("{} components", g.title), "Local software");
        r.observed = Some(Utc::now().timestamp());
        r.outcome = Outcome::Snapshot;
        r.line(
            "Manifest",
            if path.is_some() {
                "Selected file"
            } else if bytes.is_some() {
                "This build"
            } else {
                "None in this build"
            },
        );
        if g.page == "zcash" && pins.iter().filter(|p| p.part.starts_with("zcash_sapling_")).count() == 1 {
            return Err("The Zcash manifest lists only one Sapling parameter file. Choose the complete set.");
        }
        let mut listed = 0;
        let mut present = 0;
        let mut matched = 0;
        for (i, &(name, label, relative)) in g.parts.iter().enumerate() {
            let expected = format!("{}/{relative}", g.folder);
            let mut matches = pins.iter().filter(|p| p.part == name);
            let pin = matches.next();
            if i >= g.required && pin.is_none() {
                continue;
            }
            listed += 1;
            if matches.next().is_some() || pin.is_some_and(|p| p.path != expected || !valid_hash(&p.sha256)) {
                return Err("A component occurs twice or has an unexpected path or hash in the manifest.");
            }
            let mut status = "Missing".to_owned();
            for (root, location) in [(&bundle, "Bundled"), (&installed, "Installed")] {
                let file = storage::open_regular_file_no_follow(&root.join(&expected), "component")
                    .map_err(|_| "Couldn’t inspect a component file. Check its type and location.")?;
                if let Some((file, meta)) = file {
                    present += 1;
                    let size = meta.len();
                    let state = if let Some(pin) = pin {
                        if checksum(file, size, &active)?.eq_ignore_ascii_case(&pin.sha256) {
                            matched += 1;
                            "Hash matched"
                        } else {
                            "Different hash"
                        }
                    } else {
                        "No reference hash"
                    };
                    status = format!("{location} · {} · {state}", crate::catalog::size(size));
                    break;
                }
            }
            r.line(label, status);
        }
        if let Some(d) = descriptors.first() {
            if descriptors.len() != 1
                || d.archive_size == 0
                || !valid_hash(&d.archive_sha256)
                || d.parts.len() != listed
                || pins.len() != listed
                || pins.iter().any(|pin| !d.parts.contains(&pin.part))
            {
                return Err("The pack listing and component hashes disagree. Check the original release manifest.");
            }
            r.line("Archive size", crate::catalog::size(d.archive_size));
            r.line("Archive SHA-256", &d.archive_sha256);
            r.pack = Some(Pack { page: g.page.into(), size: d.archive_size, sha256: d.archive_sha256.clone() });
        }
        if present == 0 {
            r.context = "No local files".into();
            r.note("The local review tools work without this optional software.");
        } else if matched != listed {
            r.context = "Incomplete or unverified".into();
            r.outcome = Outcome::Attention;
        } else {
            r.context = count(matched, "matching file", "matching files");
        }
        if present > 0 {
            r.line("Matching hashes", format!("{matched} of {listed}"));
        }
        r.note("Only the listed files are checked. This does not verify the publisher or enable wallet activity.");
        rows.push(Entry::prepare(r, source.clone()));
    }
    if rows.is_empty() {
        return Err("This release manifest doesn’t list the requested Private Funds software.");
    }
    Ok(rows)
}
