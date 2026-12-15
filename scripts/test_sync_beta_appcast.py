#!/usr/bin/env python3
"""Unit tests for scripts/sync_beta_appcast.py."""
from __future__ import annotations

import sys
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import sync_beta_appcast as sba  # noqa: E402

STABLE_SAMPLE = """<?xml version="1.0" standalone="yes"?>
<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
    <channel>
        <title>Cloak</title>
        <item>
            <title>0.11.1</title>
            <pubDate>Mon, 14 Dec 2026 21:06:16 -0500</pubDate>
            <link>https://regents.sh/cloak</link>
            <sparkle:fullReleaseNotesLink>https://github.com/regents-ai/cloak/releases</sparkle:fullReleaseNotesLink>
            <sparkle:version>1277</sparkle:version>
            <sparkle:shortVersionString>0.11.1</sparkle:shortVersionString>
            <description sparkle:format="plain-text"><![CDATA[Cloak 0.11.1 Stable]]></description>
            <enclosure url="https://github.com/regents-ai/cloak/releases/download/0.11.1-1277/Regents-Cloak-0.11.1-1277.dmg" length="89802205" type="application/octet-stream" sparkle:edSignature="SIG1277=="/>
        </item>
    </channel>
</rss>
"""

BETA_SAMPLE = """<?xml version="1.0" standalone="yes"?>
<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
    <channel>
        <title>Cloak</title>
        <item>
            <title>0.11.0</title>
            <pubDate>Mon, 14 Dec 2026 06:53:26 -0500</pubDate>
            <link>https://regents.sh/cloak</link>
            <sparkle:fullReleaseNotesLink>https://github.com/regents-ai/cloak/releases</sparkle:fullReleaseNotesLink>
            <sparkle:channel>beta</sparkle:channel>
            <sparkle:version>1188</sparkle:version>
            <sparkle:shortVersionString>0.11.0</sparkle:shortVersionString>
            <enclosure url="https://github.com/regents-ai/cloak/releases/download/0.11.0-1188/Regents-Cloak-0.11.0-1188.dmg" length="87883229" type="application/octet-stream" sparkle:edSignature="SIG1188=="/>
        </item>
    </channel>
</rss>
"""


class SyncBetaAppcastTests(unittest.TestCase):
    def test_promotes_stable_item_with_beta_channel_and_is_idempotent(self) -> None:
        merged, ver = sba.promote_stable_item_into_beta(STABLE_SAMPLE, BETA_SAMPLE)
        self.assertEqual(ver, "1277")
        root = ET.fromstring(merged)
        ns = {"sparkle": sba.SPARKLE_NS}
        items = root.findall("./channel/item")
        self.assertEqual([i.findtext("sparkle:version", namespaces=ns) for i in items], ["1277", "1188"])
        self.assertEqual(items[0].findtext("sparkle:channel", namespaces=ns), "beta")
        self.assertIn("<![CDATA[Cloak 0.11.1 Stable]]>", merged)

        # Running a second time produces identical item list with zero duplicates.
        merged2, ver2 = sba.promote_stable_item_into_beta(STABLE_SAMPLE, merged)
        self.assertEqual(ver2, "1277")
        root2 = ET.fromstring(merged2)
        items2 = root2.findall("./channel/item")
        self.assertEqual([i.findtext("sparkle:version", namespaces=ns) for i in items2], ["1277", "1188"])

    def test_rejects_unsigned_stable_enclosure(self) -> None:
        unsigned = STABLE_SAMPLE.replace(' sparkle:edSignature="SIG1277=="', "")
        with self.assertRaises(ValueError):
            sba.promote_stable_item_into_beta(unsigned, BETA_SAMPLE)


if __name__ == "__main__":
    unittest.main()
