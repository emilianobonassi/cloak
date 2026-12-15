#!/usr/bin/env python3
"""Promote a published Stable Sparkle appcast item into app/beta-appcast.xml.

Installed macOS Beta builds fetch `app/beta-appcast.xml` and require
`<sparkle:channel>beta</sparkle:channel>` on older pre-0.11.2 clients.
Syncing each Stable release's newest `<item>` (with its existing EdDSA DMG and
delta signatures intact, plus `<sparkle:channel>beta</sparkle:channel>`) into
`app/beta-appcast.xml` guarantees Beta users always receive newer Stable
releases automatically instead of staying stranded on an older Beta build.

Usage:
  python3 scripts/sync_beta_appcast.py <stable-appcast.xml> <beta-appcast.xml>
"""
from __future__ import annotations

import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

SPARKLE_NS = "http://www.andymatuschak.org/xml-namespaces/sparkle"
ITEM_RE = re.compile(r"<item\b[^>]*>.*?</item>", re.DOTALL)
VERSION_RE = re.compile(r"<sparkle:version>([^<]+)</sparkle:version>")
CHANNEL_RE = re.compile(r"<sparkle:channel>[^<]*</sparkle:channel>")
LINK_RE = re.compile(r"([ \t]*)<sparkle:fullReleaseNotesLink>[^<]*</sparkle:fullReleaseNotesLink>")
VERSION_LINE_RE = re.compile(r"([ \t]*)<sparkle:version>")


def promote_stable_item_into_beta(stable_xml: str, beta_xml: str) -> tuple[str, str]:
    """Return `(updated_beta_xml, promoted_build_version)`.

    Preserves exact CDATA / formatting / EdDSA signatures from `stable_xml`,
    ensures `<sparkle:channel>beta</sparkle:channel>` is present for pre-0.11.2
    Beta clients, and replaces any existing beta item with the same build number.
    """
    # Validate both XML documents strictly first.
    stable_root = ET.fromstring(stable_xml)
    ET.fromstring(beta_xml)

    ns = {"sparkle": SPARKLE_NS}
    stable_items = stable_root.findall("./channel/item")
    if not stable_items:
        raise ValueError("Stable appcast contains no <item> entries.")

    top_elem = stable_items[0]
    build_ver = (top_elem.findtext("sparkle:version", namespaces=ns) or "").strip()
    if not build_ver or not build_ver.isdigit():
        raise ValueError(f"Invalid <sparkle:version> on top stable item: {build_ver!r}")
    enclosure = top_elem.find("enclosure")
    if enclosure is None or not enclosure.attrib.get(f"{{{SPARKLE_NS}}}edSignature"):
        raise ValueError("Top stable item is missing an EdDSA-signed <enclosure>.")

    raw_items = ITEM_RE.findall(stable_xml)
    if not raw_items:
        raise ValueError("Could not extract raw <item> block from stable appcast.")
    raw_top = raw_items[0]
    m_ver = VERSION_RE.search(raw_top)
    if not m_ver or m_ver.group(1).strip() != build_ver:
        raise ValueError("Raw top <item> version did not match parsed XML top item.")

    if CHANNEL_RE.search(raw_top):
        beta_item = CHANNEL_RE.sub("<sparkle:channel>beta</sparkle:channel>", raw_top, count=1)
    elif LINK_RE.search(raw_top):
        beta_item = LINK_RE.sub(
            lambda m: f"{m.group(0)}\n{m.group(1)}<sparkle:channel>beta</sparkle:channel>",
            raw_top,
            count=1,
        )
    elif VERSION_LINE_RE.search(raw_top):
        beta_item = VERSION_LINE_RE.sub(
            lambda m: f"{m.group(1)}<sparkle:channel>beta</sparkle:channel>\n{m.group(0)}",
            raw_top,
            count=1,
        )
    else:
        raise ValueError("Could not locate insertion point for <sparkle:channel>beta</sparkle:channel>.")

    # Remove any existing item with the same sparkle:version so sync is idempotent.
    def _drop_matching(match: re.Match[str]) -> str:
        vm = VERSION_RE.search(match.group(0))
        if vm and vm.group(1).strip() == build_ver:
            return ""
        return match.group(0)

    cleaned_beta = re.sub(r"[ \t]*<item\b[^>]*>.*?</item>\r?\n?", _drop_matching, beta_xml, flags=re.DOTALL)

    first_item = re.search(r"([ \t]*)<item\b", cleaned_beta)
    if first_item:
        indent = first_item.group(1)
        pos = first_item.start()
        updated = cleaned_beta[:pos] + indent + beta_item + "\n" + cleaned_beta[pos:]
    else:
        close_channel = cleaned_beta.rfind("</channel>")
        if close_channel == -1:
            raise ValueError("Beta appcast is missing </channel>.")
        updated = cleaned_beta[:close_channel] + "        " + beta_item + "\n    " + cleaned_beta[close_channel:]

    # Final XML & invariant verification on the merged output.
    merged_root = ET.fromstring(updated)
    merged_items = merged_root.findall("./channel/item")
    if not merged_items:
        raise ValueError("Merged beta appcast has no items.")
    first = merged_items[0]
    if (first.findtext("sparkle:version", namespaces=ns) or "").strip() != build_ver:
        raise ValueError("Promoted item is not first in merged beta appcast.")
    if (first.findtext("sparkle:channel", namespaces=ns) or "").strip() != "beta":
        raise ValueError("Promoted item is missing <sparkle:channel>beta</sparkle:channel>.")
    seen = [((i.findtext("sparkle:version", namespaces=ns) or "").strip()) for i in merged_items]
    if seen.count(build_ver) != 1:
        raise ValueError(f"Duplicate sparkle:version {build_ver} in merged beta appcast.")

    return updated, build_ver


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 2:
        print("usage: scripts/sync_beta_appcast.py <stable-appcast.xml> <beta-appcast.xml>", file=sys.stderr)
        return 2
    stable_path = Path(args[0])
    beta_path = Path(args[1])
    updated, ver = promote_stable_item_into_beta(
        stable_path.read_text(encoding="utf-8"),
        beta_path.read_text(encoding="utf-8"),
    )
    beta_path.write_text(updated, encoding="utf-8")
    print(f"BETA_APPCAST_SYNCED: promoted build {ver} into {beta_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
