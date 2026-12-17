#!/usr/bin/env python3
"""Exports the pinned 51-page Regents Cloak public guide + Desktop Supplements into `docs/offline/`.

Usage:
  python3 scripts/gpui/export_offline_docs.py \
    --regents-root /Users/sean/Documents/regent/worktrees/regents/docs-cloak-stable-0113-1474
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[2]
OFFLINE_DIR = ROOT / "docs/offline"
PAGES_DIR = OFFLINE_DIR / "pages"
SEED_PATH = ROOT / "reference/gpui/source-inventory.v1.json"

# Pinned release substitution values (detached checksums only — never embeds final installer hash).
TOKEN_VALUES = {
    "{{origin}}": "https://regents.sh",
    "{{cloak_docs_release}}": "0.11.4",
    "{{cloak_version}}": "0.11.4",
    "{{cloak_tag}}": "v0.11.4",
    "{{cloak_dmg_filename}}": "Regents-Cloak-0.11.4.dmg",
    "{{cloak_release_url}}": "https://github.com/regents-ai/cloak/releases/tag/v0.11.4",
    "{{cloak_sums_url}}": "https://github.com/regents-ai/cloak/releases/download/v0.11.4/SHA256SUMS.txt",
}

DESKTOP_SUPPLEMENT_MD = """# Desktop Workspace, Project Agent & Offline Recovery Guide

This desktop supplement ships inside every Regents Cloak install so you can set up a project, review file changes, troubleshoot isolated Linux checks, manage saved chats, or turn off cloud routing completely offline.

## Turn off cloud and work strictly offline {#turn-off-cloud}

To keep every chat, project read, and tool call strictly on your computer:

1. Open [Settings → General](cloak://settings/preferences) (`⌘,` on macOS, `Ctrl+,` on Windows and Linux).
2. Set **Allowed connections** to **Local only**, or toggle **Offline Session** to pause all cloud routes and update checks immediately.
3. Verify the top status bar displays **[L] On this device** or **[L] Strict Offline**.

In **Local only** or **Offline Session**, cloud providers, remote MCP sync, and automatic update checks are paused. Local models, your library, AI Profile, and this Cloak Guide continue working offline.

## First local project, Ask vs Agent & folder access {#ask-vs-agent}

- **Ask** answers questions using your message, attachments, and already permitted sources. It cannot edit project files or run commands. If you ask for an edit, Cloak offers **Switch to Agent** with the exact proposed scope.
- **Agent** works inside a single folder you pick via the native OS picker. Cloak displays the project name, where the model runs, and whether isolated checks are available before starting.
- **Cloud disclosure:** A folder read grant never authorizes sending files to a cloud provider. Before any cloud request involving a folder, Cloak shows the provider, eligible files, and cost limit so you can inspect, exclude, or switch to a local thread.

## Where did my files go? Review, Apply & Undo {#where-did-my-files-go}

If you are wondering *"where did my files go?"* or *"my changes disappeared"*:

1. **Before you click Apply changes:** Cloak never modifies your project files on disk during a run. Proposed edits stay in the review preview until you explicitly approve **Apply changes**.
2. **If you clicked Discard or closed an unsaved session:** Your original files were intentionally left untouched. Nothing was written or deleted.
3. **If another editor saved the file mid-review:** Cloak stops before writing, preserves your external edit, and offers **Review again** against the latest disk bytes.
4. **Undo a saved change:** While the saved files still match what Cloak wrote, click **Undo** to review and apply the reverse patch.
5. Open [Local → Memory & Projects](cloak://local/projects) to inspect active folder grants, project paths, and revocation controls.

## Isolated Linux checks unavailable {#linux-checks-unavailable}

Cloak runs project build and test commands inside an **execution-only networkless Linux guest** separate from the Sealed `zkAPI` guest. It never falls back to your host shell.

If Cloak reports **Linux checks unavailable**:

- **macOS (Apple Silicon):** Confirm macOS 26+ and install the signed **Execution-Only Linux Guest Pack** in [Local → Offline Packs](cloak://local/offline), or click **Rescan Disk** to detect already-placed files (runtime packs appear as **Installed (Unverified)**) and then click **Verify Disk** on the pack to check its SHA-256 checksums offline with zero network requests.
- **Linux (`x86_64`/`aarch64`):** Uses the KVM (`/dev/kvm`) + pinned Firecracker backend, available once a matching-architecture pinned guest pack and staged Firecracker/check-service binaries are published and installed.
- **Windows 11 (`x64`):** Uses the Hyper-V HCS backend (`computecore.dll` + `AF_HYPERV` `cloak-check-host.exe` helper, leaving WSL2 untouched), available once a matching-architecture pinned guest pack and helper binary are published and installed.
- **Intel macOS / unsupported architectures:** Isolated Linux checks are not supported.
- **Continue without checks:** Reading project files, reviewing exact diffs, and applying reviewed edits stay fully available on every OS even while isolated checks are unavailable.

## Delete a conversation & saved history {#delete-a-conversation}

To delete a conversation:

1. Open the conversation list in [Chat](cloak://chat), select the thread, and choose **Delete conversation**.
2. Deleting a conversation immediately stops any active turn, invalidates pending approvals, removes saved messages, drafts, and derived search entries, and prevents late events from restoring it.
3. Deleting a conversation does **not** undo file changes you already applied to a project folder, and cannot erase prompts previously sent to an external cloud provider.
4. To avoid saving new threads to disk, turn off **Save chat history** in [Settings → General](cloak://settings/preferences).

## Onefold guides, revocation & offline pack transfer {#onefold-and-offline-packs}

- Manage standing preferences and optional writing/coding guides in [Local → AI Profile](cloak://local/profile). Cloak imports selected Onefold folders read-only and never modifies external dotfiles unless you explicitly approve a share plan in [Connected Apps](cloak://apps).
- Turning off or revoking preferences immediately cancels affected runs and invalidates stale patch approvals; changes apply to new conversations.
- On an air-gapped machine, import local `.gguf` or MLX model weights offline in Chat or [Local → Models](cloak://local/local-models). For offline knowledge packs and optional runtime packs, copy the verified source files into Cloak's local `offline-data/` folder (knowledge datasets), `runtimes/guest/` folder (the **Execution-Only Linux Guest Pack**: `vmlinux` or manifest-pinned `Image` + `initrd.gz` on Linux `x86_64`; `Image` + `initrd.gz` on Apple Silicon macOS, Linux `aarch64`, and Windows `x64`), or `runtime-packs/` folder (directory runtime packs), then open [Local → Offline Packs](cloak://local/offline): click **Rescan Disk** to detect already-placed files (runtime packs appear as **Installed (Unverified)**), then click **Verify Disk** on the pack to check its SHA-256 checksums offline with zero network requests.
- If startup fails or memory is tight, unload unused models in [Local → Models](cloak://local/local-models) and check [Settings → Status & Proofs](cloak://settings/status).
"""


def slugify_heading(text: str) -> str:
    explicit = re.search(r"\{#([a-z0-9-]+)\}\s*$", text)
    if explicit:
        return explicit.group(1)
    cleaned = re.sub(r"[^a-z0-9\s-]", "", text.lower()).strip()
    return re.sub(r"[\s-]+", "-", cleaned) or "section"


def parse_pages_ex(pages_ex_path: Path) -> list[dict[str, str]]:
    txt = pages_ex_path.read_text(encoding="utf-8")
    m_start = re.search(r'id:\s*"cloak",', txt)
    if not m_start:
        raise RuntimeError("Could not locate Cloak product entry in pages.ex")
    m_end = re.search(r'id:\s*"techtree",', txt[m_start.start() :])
    block = txt[m_start.start() : m_start.start() + m_end.start()] if m_end else txt[m_start.start() :]

    entries: list[dict[str, str]] = []
    current_group = "Start"
    group_iter = list(re.finditer(r'\{"([^"]+)",\s*\[', block))
    entry_pat = re.compile(
        r'%\{\s*key:\s*"([^"]+)",\s*name:\s*"([^"]+)",(?:.*?description:\s*(?:"([^"]+)"|\n\s*"([^"]+)"))?.*?source:\s*\{:cloak_file,\s*"([^"]+)"\}',
        re.DOTALL,
    )
    for m in entry_pat.finditer(block):
        pos = m.start()
        for gm in group_iter:
            if gm.start() < pos:
                current_group = gm.group(1)
            else:
                break
        key, name, d1, d2, file_rel = m.groups()
        desc = (d1 or d2 or "").strip()
        entries.append(
            {
                "key": key,
                "group": current_group,
                "name": name,
                "description": desc,
                "file": file_rel,
                "path": f"/docs/{key}",
            }
        )
    return entries


def fill_tokens(markdown: str) -> str:
    out = markdown
    for tok, val in TOKEN_VALUES.items():
        out = out.replace(tok, val)
    # Remove any accidental public-facing jargon if ever present
    out = re.sub(r"\bfail[- ]closed\b", "automatic blocking", out, flags=re.IGNORECASE)
    return out


def extract_headings(markdown: str) -> list[dict[str, str]]:
    headings: list[dict[str, str]] = []
    in_fence = False
    for line in markdown.splitlines():
        if line.strip().startswith("```"):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        m = re.match(r"^(#{1,3})\s+(.+)$", line)
        if m:
            raw = m.group(2).strip()
            anchor = slugify_heading(raw)
            title = re.sub(r"\s*\{#[a-z0-9-]+\}\s*$", "", raw).strip()
            headings.append({"anchor": anchor, "title": title})
    return headings


def plain_excerpt(markdown: str, limit: int = 1200) -> str:
    lines: list[str] = []
    in_fence = False
    for line in markdown.splitlines():
        if line.strip().startswith("```"):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        clean = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", line)
        clean = re.sub(r"[#>*`_|]", " ", clean)
        clean = re.sub(r"\s+", " ", clean).strip()
        if clean:
            lines.append(clean)
    joined = " ".join(lines)
    return joined[:limit]


def build_supplement_records() -> tuple[str, str, dict[str, Any], dict[str, Any]]:
    supp_rel = "pages/desktop-workflow.md"
    supp_md = DESKTOP_SUPPLEMENT_MD.strip() + "\n"
    supp_digest = hashlib.sha256(supp_md.encode("utf-8")).hexdigest()
    supp_headings = extract_headings(supp_md)
    supp_aliases = [
        "/docs/cloak/desktop-workflow",
        "cloak/desktop-workflow",
        "turn off cloud",
        "where did my files go",
        "my changes disappeared",
        "linux checks unavailable",
        "delete a conversation",
        "ask vs agent",
        "onefold",
        "offline pack transfer",
    ]
    manifest_entry = {
        "key": "cloak/desktop-workflow",
        "group": "Start",
        "title": "Desktop Workspace, Project Agent & Offline Recovery",
        "description": "Offline guide for Ask vs Agent, folder access, review/undo, isolated Linux checks, turning off cloud, deleting conversations, and Onefold preferences.",
        "path": "/docs/cloak/desktop-workflow",
        "canonicalUrl": "https://regents.sh/docs/cloak/desktop-workflow",
        "relativeFile": supp_rel,
        "sha256": supp_digest,
        "sourceCommit": "desktop-supplement-rev1",
        "language": "en",
        "applicableVersion": "0.11.4+",
        "supplement": True,
        "aliases": supp_aliases,
        "headings": supp_headings,
    }
    search_entry = {
        "key": "cloak/desktop-workflow",
        "group": "Start",
        "title": "Desktop Workspace, Project Agent & Offline Recovery",
        "path": "/docs/cloak/desktop-workflow",
        "aliases": supp_aliases,
        "headings": [h["title"] for h in supp_headings],
        "bodyExcerpt": plain_excerpt(supp_md, limit=3000),
    }
    return supp_rel, supp_md, manifest_entry, search_entry


def main() -> int:
    parser = argparse.ArgumentParser(description="Export bundled offline Cloak Guide snapshot.")
    parser.add_argument("--regents-root", type=Path, help="Pinned regents checkout root")
    parser.add_argument(
        "--supplement-only",
        action="store_true",
        help="Regenerate only the desktop supplement page and its manifest/search-index entry.",
    )
    args = parser.parse_args()

    if args.supplement_only:
        if args.regents_root is not None:
            parser.error("--supplement-only cannot be combined with --regents-root")
        supp_rel, supp_md, supp_manifest, supp_search = build_supplement_records()
        manifest_path = OFFLINE_DIR / "manifest.json"
        index_path = OFFLINE_DIR / "search-index.json"
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        index = json.loads(index_path.read_text(encoding="utf-8"))
        PAGES_DIR.mkdir(parents=True, exist_ok=True)
        (OFFLINE_DIR / supp_rel).write_text(supp_md, encoding="utf-8")
        manifest["pages"] = [p for p in manifest["pages"] if p.get("key") != supp_manifest["key"]] + [supp_manifest]
        manifest["pageCount"] = len(manifest["pages"])
        index["entries"] = [e for e in index["entries"] if e.get("key") != supp_search["key"]] + [supp_search]
        index["pageCount"] = len(index["entries"])
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        index_path.write_text(json.dumps(index, indent=2) + "\n", encoding="utf-8")
        print(f"EXPORT_OFFLINE_DOCS_OK: updated desktop supplement ({supp_manifest['sha256'][:12]})")
        return 0

    if args.regents_root is None:
        parser.error("one of --regents-root or --supplement-only is required")

    regents_root = args.regents_root
    regents_sha = subprocess.check_output(
        ["git", "-C", str(regents_root), "rev-parse", "HEAD"], text=True
    ).strip()
    pages_ex = regents_root / "platform/lib/regents_web/docs/pages.ex"
    cloak_docs_dir = regents_root / "platform/priv/public/docs/cloak"

    entries = parse_pages_ex(pages_ex)
    if len(entries) != 51:
        raise RuntimeError(f"Expected 51 Cloak pages in pages.ex, parsed {len(entries)}")

    PAGES_DIR.mkdir(parents=True, exist_ok=True)
    manifest_pages: list[dict[str, Any]] = []
    search_entries: list[dict[str, Any]] = []

    for entry in entries:
        src_file = cloak_docs_dir / f"{entry['file']}.md"
        raw = src_file.read_text(encoding="utf-8")
        rendered = f"# {entry['name']}\n\n{entry['description']}\n\n" + fill_tokens(raw).lstrip()
        dest_rel = f"pages/{entry['file']}.md"
        dest_path = OFFLINE_DIR / dest_rel
        dest_path.parent.mkdir(parents=True, exist_ok=True)
        dest_path.write_text(rendered, encoding="utf-8")
        digest = hashlib.sha256(rendered.encode("utf-8")).hexdigest()
        headings = extract_headings(rendered)
        aliases = [entry["path"], entry["key"], entry["file"]]
        if entry["key"] == "cloak/settings/security":
            aliases.extend(["turn off cloud", "local only", "offline mode", "strict offline"])
        elif entry["key"] == "cloak/chat":
            aliases.extend(["delete a conversation", "saved chats", "history"])

        manifest_pages.append(
            {
                "key": entry["key"],
                "group": entry["group"],
                "title": entry["name"],
                "description": entry["description"],
                "path": entry["path"],
                "canonicalUrl": f"https://regents.sh{entry['path']}",
                "relativeFile": dest_rel,
                "sha256": digest,
                "sourceCommit": regents_sha,
                "language": "en",
                "applicableVersion": "0.11.4+",
                "supplement": False,
                "aliases": aliases,
                "headings": headings,
            }
        )
        search_entries.append(
            {
                "key": entry["key"],
                "group": entry["group"],
                "title": entry["name"],
                "path": entry["path"],
                "aliases": aliases,
                "headings": [h["title"] for h in headings],
                "bodyExcerpt": plain_excerpt(rendered),
            }
        )

    # Add Desktop Supplements page (PRD Rev 1 §12.1)
    supp_rel, supp_md, supp_manifest, supp_search = build_supplement_records()
    (OFFLINE_DIR / supp_rel).write_text(supp_md, encoding="utf-8")
    manifest_pages.append(supp_manifest)
    search_entries.append(supp_search)

    manifest = {
        "schema": "cloak.offline-guide.manifest.v1",
        "sourceRepo": "regents-ai/regents",
        "sourceCommit": regents_sha,
        "pageCount": len(manifest_pages),
        "canonicalPageCount": len(entries),
        "supplementPageCount": 1,
        "pages": manifest_pages,
    }
    (OFFLINE_DIR / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    (OFFLINE_DIR / "search-index.json").write_text(
        json.dumps(
            {
                "schema": "cloak.offline-guide.search-index.v1",
                "pageCount": len(search_entries),
                "entries": search_entries,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    print(f"EXPORT_OFFLINE_DOCS_OK: {len(manifest_pages)} pages (51 canonical @ {regents_sha[:10]} + 1 desktop supplement)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
