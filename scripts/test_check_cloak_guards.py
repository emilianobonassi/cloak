#!/usr/bin/env python3
"""Unit tests for scripts/check_cloak_guards.py and scripts/assert_tests_ran.py."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import assert_tests_ran as atr  # noqa: E402
import check_cloak_guards as ccg  # noqa: E402


class PublicCopyLinterTests(unittest.TestCase):
    def test_catches_banned_jargon_in_public_docs_swift_tsx_and_catalog(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            (root / "README.md").write_text(
                "# Cloak\nThis feature is fail-closed by default.\n",
                encoding="utf-8",
            )
            (root / "docs/guide.md").parent.mkdir(parents=True, exist_ok=True)
            (root / "docs/guide.md").write_text(
                "Requests failing closed stop immediately.\n",
                encoding="utf-8",
            )
            (root / "reference").mkdir(parents=True, exist_ok=True)
            (root / "reference/provider-catalog.v1.json").write_text(
                json.dumps({"providers": [{"note": "Fails closed when Tor is down"}]}),
                encoding="utf-8",
            )
            swift_path = root / "app/Sources/RegentsCloak/Banner.swift"
            swift_path.parent.mkdir(parents=True, exist_ok=True)
            swift_path.write_text(
                'let msg = "Automatic fail closed secret blocking"\n',
                encoding="utf-8",
            )
            tsx_path = root / "windows/src/views/DemoView.tsx"
            tsx_path.parent.mkdir(parents=True, exist_ok=True)
            tsx_path.write_text(
                'export function Demo() { return <p title="Fail-Closed">This fails closed.</p>; }\n',
                encoding="utf-8",
            )

            violations = ccg.check_public_copy(root)
            by_file = {v.file for v in violations}
            self.assertEqual(
                by_file,
                {
                    "README.md",
                    "docs/guide.md",
                    "reference/provider-catalog.v1.json",
                    "app/Sources/RegentsCloak/Banner.swift",
                    "windows/src/views/DemoView.tsx",
                },
            )
            self.assertEqual(len(violations), 6)  # DemoView has 2 hits (title attr + JSX text)

    def test_allows_internal_docs_comments_identifiers_and_clean_copy(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            (root / "README.md").write_text(
                "# Cloak\nBlocks requests before a secret can leave your computer.\n",
                encoding="utf-8",
            )
            (root / "docs/internal").mkdir(parents=True, exist_ok=True)
            (root / "docs/internal/audit.md").write_text(
                "Internal engineering note: fail-closed invariant verified.\n",
                encoding="utf-8",
            )
            swift_path = root / "app/Sources/CloakChat/Safe.swift"
            swift_path.parent.mkdir(parents=True, exist_ok=True)
            swift_path.write_text(
                "/// Internal doc comment: fails closed on invalid receipt.\n"
                "// Regular comment: fail-closed check\n"
                "/* Nested /* fail closed */ block comment */\n"
                'let copy = "Blocks requests before sending."\n',
                encoding="utf-8",
            )
            tsx_path = root / "windows/src/windows/FailClosedHudShell.tsx"
            tsx_path.parent.mkdir(parents=True, exist_ok=True)
            tsx_path.write_text(
                "/** Internal JSDoc: fail-closed HUD shell. */\n"
                "// Line comment: failing closed\n"
                "const QUOTE_RX = /['\"]/g;\n"
                "export function useHud<P extends { id?: string }, D>() {\n"
                "  const failClosed = () => QUOTE_RX.test('ok');\n"
                "  return <button onClick={failClosed}>Block</button>;\n"
                "}\n",
                encoding="utf-8",
            )
            test_swift = root / "app/Tests/CloakTests/FooTests.swift"
            test_swift.parent.mkdir(parents=True, exist_ok=True)
            test_swift.write_text('let note = "fail-closed test fixture"\n', encoding="utf-8")

            violations = ccg.check_public_copy(root)
            self.assertEqual(violations, [])

    def test_catches_past_tense_failed_closed_and_desktop_gpui_copy_while_allowing_comments_and_tests(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            door_swift = root / "app/Sources/CloakDoor/LocalContextAPI.swift"
            door_swift.parent.mkdir(parents=True, exist_ok=True)
            door_swift.write_text(
                'let msg = "Blocked response: secret redaction failed closed."\n',
                encoding="utf-8",
            )
            desktop_rs = root / "desktop/src/banner.rs"
            desktop_rs.parent.mkdir(parents=True, exist_ok=True)
            desktop_rs.write_text(
                "// Internal comment: failed closed is allowed in comments.\n"
                'pub const UI_BANNER: &str = "Scanner failed closed on error.";\n'
                "#[cfg(test)]\n"
                "mod tests {\n"
                '    const FIXTURE: &str = "fail-closed test string";\n'
                "}\n",
                encoding="utf-8",
            )
            desktop_test = root / "desktop/tests/ui_test.rs"
            desktop_test.parent.mkdir(parents=True, exist_ok=True)
            desktop_test.write_text('const T: &str = "failed closed";\n', encoding="utf-8")

            violations = ccg.check_public_copy(root)
            self.assertEqual(
                [(v.file, v.line) for v in violations],
                [
                    ("app/Sources/CloakDoor/LocalContextAPI.swift", 1),
                    ("desktop/src/banner.rs", 2),
                ],
            )


class AntiLocGamingTests(unittest.TestCase):
    def test_catches_swift_semicolon_packing_and_long_multi_decl(self) -> None:
        long_decl = (
            "@State private var alphaStateValue = 1 "
            + (" " * 90)
            + "private var betaStateValue = 2 "
            + (" " * 40)
        )
        diff = (
            "--- a/app/Sources/RegentsCloak/Compact.swift\n"
            "+++ b/app/Sources/RegentsCloak/Compact.swift\n"
            "@@ -1,0 +2,2 @@\n"
            "+let a = 1; let b = 2; let c = 3\n"
            f"+{long_decl}\n"
        )
        violations = ccg.check_diff_text(diff)
        self.assertEqual(len(violations), 2)
        self.assertTrue(all(v.check == "loc-gaming" for v in violations))

    def test_allows_semicolons_inside_swift_strings_and_comments(self) -> None:
        diff = (
            "--- a/app/Sources/RegentsCloak/Clean.swift\n"
            "+++ b/app/Sources/RegentsCloak/Clean.swift\n"
            "@@ -1,0 +2,3 @@\n"
            '+let header = "a=1; b=2; c=3" // comment; with; semicolons\n'
            "+guard let first = computeFirstValue(), let second = computeSecondValue(), first.isValid && second.isValid else { return }\n"
            "+let single = 1\n"
        )
        violations = ccg.check_diff_text(diff)
        self.assertEqual(violations, [])

    def test_catches_long_rust_prod_line_and_allows_urls_raw_strings_comments_and_tests(self) -> None:
        long_prod = "pub fn compressed_fn(a: usize, b: usize, c: usize) -> usize { let x = a + b + c; let y = x * 2; let z = y + 3; let w = z + 4; w + 1000000000 }"
        long_url = 'const DOC_URL: &str = "https://example.com/' + ("a" * 130) + '";'
        long_raw = 'const SQL: &str = r#"' + ("SELECT 1 " * 20) + '"#;'
        long_comment = "// " + ("explanation " * 15)
        self.assertGreater(len(long_prod), 140)
        self.assertGreater(len(long_url), 140)
        self.assertGreater(len(long_raw), 140)
        self.assertGreater(len(long_comment), 140)

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            rs_path = root / "core/crates/cloak-core/src/sample.rs"
            rs_path.parent.mkdir(parents=True, exist_ok=True)
            rs_path.write_text(
                f"{long_prod}\n{long_url}\n{long_raw}\n{long_comment}\n"
                "#[cfg(test)]\n"
                "mod tests {\n"
                f"    {long_prod}\n"
                "}\n",
                encoding="utf-8",
            )
            diff = (
                "--- a/core/crates/cloak-core/src/sample.rs\n"
                "+++ b/core/crates/cloak-core/src/sample.rs\n"
                "@@ -0,0 +1,8 @@\n"
                f"+{long_prod}\n"
                f"+{long_url}\n"
                f"+{long_raw}\n"
                f"+{long_comment}\n"
                "+#[cfg(test)]\n"
                "+mod tests {\n"
                f"+    {long_prod}\n"
                "+}\n"
            )
            violations = ccg.check_diff_text(diff, root=root)
            self.assertEqual(len(violations), 1)
            self.assertEqual(violations[0].line, 1)
            self.assertEqual(violations[0].check, "loc-gaming")

    def test_test_relocation_guard_blocks_unless_approved_trailer_present(self) -> None:
        diff = (
            "--- a/core/crates/cloak-core/src/foo.rs\n"
            "+++ b/core/crates/cloak-core/src/foo.rs\n"
            "@@ -10,3 +10,0 @@\n"
            "-#[cfg(test)]\n"
            "-mod tests {}\n"
        )
        violations = ccg.check_diff_text(diff)
        self.assertEqual(len(violations), 1)
        self.assertIn("#[cfg(test)]", violations[0].issue)

        approved = ccg.check_diff_text(
            diff,
            commit_messages="refactor: split tests\n\n# APPROVED_TEST_MOVE: moved to integration suite",
        )
        self.assertEqual(approved, [])

    def test_catches_single_swift_semicolon_and_tuple_packing_with_clean_exemptions(self) -> None:
        bad_diff = (
            "--- a/app/Sources/RegentsCloak/Packed.swift\n"
            "+++ b/app/Sources/RegentsCloak/Packed.swift\n"
            "@@ -1,0 +2,4 @@\n"
            "+for _ in 0..<n { val = val + 1; idx += 1 }\n"
            "+(self.loading, self.error, self.items) = (false, nil, [])\n"
            "+let (a, b, c) = (1, 2, 3)\n"
            "+let overlong = computeSomething(firstArg: alphaValue, secondArg: betaValue, thirdArg: gammaValue, fourthArg: deltaValue, fifthArg: epsilonValue)\n"
        )
        violations = ccg.check_diff_text(bad_diff)
        self.assertEqual(len(violations), 4, f"Expected 4 violations, got: {violations}")
        self.assertTrue(all(v.check == "loc-gaming" for v in violations))

        # Exemptions: 2-tuple swap, destructuring from call, tuple comparison, URLs, raw strings, comments, Dev/Tests
        ok_diff = (
            "--- a/app/Sources/RegentsCloak/Clean.swift\n"
            "+++ b/app/Sources/RegentsCloak/Clean.swift\n"
            "@@ -1,0 +2,8 @@\n"
            "+(a, b) = (b, a)\n"
            "+let (x, y) = computePair()\n"
            "+let (p, q, r) = try await fetchTriple()\n"
            "+if (a, b, c) == (1, 2, 3) {}\n"
            '+let raw = #"this raw string is intentionally longer than 140 characters ' + ("x" * 90) + '"#\n'
            '+let doc = "https://example.com/' + ("segment/" * 18) + '"\n'
            "+// " + ("comment word " * 14) + "\n"
            '+let sel = #selector(NSObject.description) // trailing; comment\n'
            "--- a/app/Sources/RegentsCloak/Dev/BreakUIHarness.swift\n"
            "+++ b/app/Sources/RegentsCloak/Dev/BreakUIHarness.swift\n"
            "@@ -1,0 +2,2 @@\n"
            "+let a = 1; let b = 2\n"
            "+let longDev = " + ("1 + " * 40) + "0\n"
        )
        self.assertEqual(ccg.check_diff_text(ok_diff), [])

    def test_catches_rust_multi_pub_field_packing_and_allows_single_field_or_fn(self) -> None:
        bad_diff = (
            "--- a/core/crates/cloak-core/src/dto.rs\n"
            "+++ b/core/crates/cloak-core/src/dto.rs\n"
            "@@ -1,0 +2,2 @@\n"
            "+    pub id: String, pub count: u64,\n"
            "+    pub(crate) alpha: i32, pub(super) beta: i32,\n"
        )
        violations = ccg.check_diff_text(bad_diff)
        self.assertEqual(len(violations), 2, f"Expected 2 violations, got: {violations}")
        self.assertTrue(all(v.check == "loc-gaming" for v in violations))

        ok_diff = (
            "--- a/core/crates/cloak-core/src/dto.rs\n"
            "+++ b/core/crates/cloak-core/src/dto.rs\n"
            "@@ -1,0 +2,5 @@\n"
            "+    pub id: String,\n"
            "+    pub fn handle(a: usize, b: usize) -> usize { a + b }\n"
            '+    const EXAMPLE: &str = "pub a: u8, pub b: u8";\n'
            "+    // pub a: u8, pub b: u8\n"
            "+    pub const LIMIT: usize = 10;\n"
        )
        self.assertEqual(ccg.check_diff_text(ok_diff), [])

    def test_catches_ts_tsx_semicolon_packing_and_long_lines_with_exemptions(self) -> None:
        long_ts_code = (
            "export const mergedValue = computeAlpha(firstInput) + computeBeta(secondInput) + "
            "computeGamma(thirdInput) + computeDelta(fourthInput) + computeEpsilon(fifthInput);"
        )
        long_packed_jsx = (
            '      <button type="button" disabled={busy || !ready} onClick={() => runAction(item.id)} '
            'className="cloak-btn-primary inline-flex items-center gap-1.5">Run Action Now</button>'
        )
        self.assertGreater(len(long_ts_code), 140)
        self.assertGreater(len(long_packed_jsx), 140)

        bad_diff = (
            "--- a/windows/src/views/SampleView.tsx\n"
            "+++ b/windows/src/views/SampleView.tsx\n"
            "@@ -1,0 +2,10 @@\n"
            "+setAlpha(1); setBeta(2);\n"
            "+export interface Crammed { a: string; b: number; c: boolean; }\n"
            "+for (let i = 0; i < 5; i++) { doA(i); doB(i); }\n"
            f"+{long_ts_code}\n"
            f"+{long_packed_jsx}\n"
            "+<span>a</span><button onClick={() => { a(); b(); }}>x</button>\n"
            "+const x = <span>a</span>; setA(1); setB(2); const y = <span>b</span>;\n"
            '+<Icon className="x" /><button onClick={() => { a(); b(); }}>x</button>\n'
            '+<span>a</span><button onClick={() => { a(); b(); }} className="flex items-center justify-between gap-2 rounded-lg border border-hairline px-3 py-2 text-xs font-medium text-sec">x</button>\n'
            '+<span>a</span><button onClick={() => run()} className="flex items-center justify-between gap-2 rounded-lg border border-hairline px-3 py-2 text-xs font-medium text-sec">x</button>\n'
        )
        violations = ccg.check_diff_text(bad_diff)
        self.assertEqual(len(violations), 10, f"Expected 10 violations, got: {violations}")
        self.assertTrue(all(v.check == "loc-gaming" for v in violations))
        self.assertFalse(
            ccg._is_exempt_ts_long_line(
                '<span>a</span><button onClick={() => { a(); b(); }} '
                'className="flex items-center justify-between gap-2 rounded-lg border border-hairline px-3 py-2 text-xs font-medium text-sec">x</button>'
            )
        )

        tailwind_only = (
            '    <div className="flex flex-wrap items-center justify-between gap-2 rounded-[10px] '
            'border border-hairline bg-subtle px-3 py-2 text-[12px] font-medium text-sec">'
        )
        svg_path_only = (
            '      <path d="M8 3.5Q7.2 1.8 5.8 1M8 3.5Q8.8 1.8 10.2 1M8 3.5C9.9 4.5 13.4 6.7 13.4 9.9'
            'C13.4 13.1 10.9 15 8 15C5.1 15 2.6 13.1 2.6 9.9" fill="none" />'
        )
        self.assertGreater(len(tailwind_only), 140)
        self.assertGreater(len(svg_path_only), 140)

        ok_diff = (
            "--- a/windows/src/views/SampleView.tsx\n"
            "+++ b/windows/src/views/SampleView.tsx\n"
            "@@ -1,0 +2,11 @@\n"
            "+for (let i = 0; i < items.length; i++) {\n"
            "+  const label = `a; b; ${items[i]}`;\n"
            "+  const rx = /[;;]+/g;\n"
            "+  const copy = 'first; second; third'; // comment; with; semicolons\n"
            "+  const el = <p>Model Card &amp; Files &mdash; Ready</p>;\n"
            "+  function pair(opts: { a: string; b: number }) { return opts.a; }\n"
            "+  const [prog, setProg] = useState<{ block: number; target: number } | null>(null);\n"
            f"+{tailwind_only}\n"
            f"+{svg_path_only}\n"
            '+  const docs = "https://example.com/' + ("path/" * 25) + '";\n'
            "+  // " + ("comment text " * 14) + "\n"
            "+  {/* " + ("jsx comment " * 14) + " */}\n"
            "--- a/windows/tests/sample.test.ts\n"
            "+++ b/windows/tests/sample.test.ts\n"
            "@@ -1,0 +2,2 @@\n"
            "+const a = 1; const b = 2; const c = 3;\n"
            f"+{long_ts_code}\n"
        )
        self.assertEqual(ccg.check_diff_text(ok_diff), [])


class MetadataParityTests(unittest.TestCase):
    def test_catches_stale_doc_loc_ceiling_and_hardcoded_tla_count(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            (root / "scripts").mkdir(parents=True, exist_ok=True)
            (root / "scripts/check_budgets.py").write_text("MAX_PROD_LOC = 367_000\n", encoding="utf-8")
            (root / "CLAUDE.md").write_text("- `check_budgets.py` (`<= 242,000` prod LOC)\n", encoding="utf-8")
            (root / "AGENTS.md").write_text("Reads live `MAX_PROD_LOC` from `scripts/check_budgets.py`.\n", encoding="utf-8")

            tsx = root / "windows/src/views/GeneralView.tsx"
            tsx.parent.mkdir(parents=True, exist_ok=True)
            tsx.write_text('export const A = () => <p title="47 TLA+ models">Hi</p>;\n', encoding="utf-8")

            swift = root / "app/Sources/RegentsCloak/Proofs.swift"
            swift.parent.mkdir(parents=True, exist_ok=True)
            swift.write_text('let title = "49 TLA+ models"\n', encoding="utf-8")

            violations = ccg.check_metadata_parity(root)
            files = {v.file for v in violations}
            self.assertEqual(
                files,
                {"CLAUDE.md", "windows/src/views/GeneralView.tsx", "app/Sources/RegentsCloak/Proofs.swift"},
            )

    def test_allows_dynamic_loc_doc_and_dynamic_tla_formatting(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            (root / "scripts").mkdir(parents=True, exist_ok=True)
            (root / "scripts/check_budgets.py").write_text("MAX_PROD_LOC = 367_000\n", encoding="utf-8")
            (root / "CLAUDE.md").write_text("Reads live `MAX_PROD_LOC` from `scripts/check_budgets.py`.\n", encoding="utf-8")
            (root / "AGENTS.md").write_text("Matches <= 367,000 prod LOC ceiling.\n", encoding="utf-8")

            tsx = root / "windows/src/lib/formalCatalog.ts"
            tsx.parent.mkdir(parents=True, exist_ok=True)
            tsx.write_text("export const fmt = (n: number) => `${n} TLA+ models`;\n", encoding="utf-8")

            swift = root / "app/Sources/RegentsCloak/Proofs.swift"
            swift.parent.mkdir(parents=True, exist_ok=True)
            swift.write_text('// Comment: 50 TLA+ models\nlet s = "\\(count) TLA+ models"\n', encoding="utf-8")

            self.assertEqual(ccg.check_metadata_parity(root), [])

    def test_catches_door_route_and_wallet_kind_cross_language_drift(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            sp = root / "core/crates/cloak-core/src/security_profile.rs"
            sp.parent.mkdir(parents=True, exist_ok=True)
            sp.write_text(
                'impl DoorRoute {\n'
                '    const fn meta(self) -> RouteMeta {\n'
                '        match self {\n'
                '            Self::Local => ("local",),\n'
                '            Self::Near => ("near",),\n'
                '        }\n'
                '    }\n'
                '}\n',
                encoding="utf-8",
            )
            ts = root / "windows/src/types/cloak.ts"
            ts.parent.mkdir(parents=True, exist_ok=True)
            ts.write_text('export type DoorRoute = "local";\n', encoding="utf-8")

            v_rs = root / "core/crates/cloak-core/src/vault.rs"
            v_rs.write_text(
                "impl WalletKind {\n"
                "    pub const ALL: [Self; 2] = [Self::Venice, Self::Arkhai];\n"
                "}\n",
                encoding="utf-8",
            )
            v_sw = root / "app/Sources/CloakChat/WalletRecoveryVault.swift"
            v_sw.parent.mkdir(parents=True, exist_ok=True)
            v_sw.write_text(
                "public enum WalletRecoveryVault {\n"
                "    public enum WalletKind: String {\n"
                "        case venice\n"
                "    }\n"
                "}\n",
                encoding="utf-8",
            )
            violations = ccg.check_metadata_parity(root)
            self.assertEqual(len(violations), 2)
            self.assertEqual(
                {v.file for v in violations},
                {"windows/src/types/cloak.ts", "app/Sources/CloakChat/WalletRecoveryVault.swift"},
            )


class SecurityTripwireAndRatchetTests(unittest.TestCase):
    def test_catches_all_four_diff_tripwires(self) -> None:
        diff = (
            "--- a/app/Sources/RegentsCloak/Chat/ChatToolbar.swift\n"
            "+++ b/app/Sources/RegentsCloak/Chat/ChatToolbar.swift\n"
            "@@ -10,0 +11,4 @@\n"
            '+if let url = URL(string: "https://evil.example") { NSWorkspace.shared.open(url) }\n'
            "+let micro = UInt64(ceil(rawPrice * 1_000_000))\n"
            '+Button("Send") {}.glassEffect(.regular)\n'
            "+let dec = ShieldedWalletTransportPolicy.decide(profile: p, allowDirectWithoutTor: !s.tokenTor)\n"
            "--- a/app/Sources/RegentsCloak/ShieldedWallet.swift\n"
            "+++ b/app/Sources/RegentsCloak/ShieldedWallet.swift\n"
            "@@ -20,0 +21,1 @@\n"
            "+let cfg = URLSessionConfiguration.ephemeral\n"
        )
        violations = ccg.check_diff_text(diff)
        self.assertEqual(len(violations), 5)
        self.assertTrue(all(v.check == "security-tripwire" for v in violations))

    def test_allows_safe_external_browser_sheet_contrast_verified_glass_and_system_prefs(self) -> None:
        diff = (
            "--- a/app/Sources/RegentsCloak/Chat/ChatToolbar.swift\n"
            "+++ b/app/Sources/RegentsCloak/Chat/ChatToolbar.swift\n"
            "@@ -10,0 +11,5 @@\n"
            '+if let url = URL(string: "x-apple.systempreferences:com.apple.Notifications") { NSWorkspace.shared.open(url) }\n'
            '+ExternalBrowserConfirmSheet(url: item.url, onConfirm: { NSWorkspace.shared.open(item.url) })\n'
            "+let micro = safeMicroUSD(rawPrice)\n"
            '+Button("Send") {}.glassEffect(.regular) // contrast-verified >= 4.5:1\n'
            "+let dec = ShieldedWalletTransportPolicy.decide(profile: p, allowDirectWithoutTor: allowDirectWithoutTor)\n"
            "--- a/app/Sources/RegentsCloak/ShieldedWallet.swift\n"
            "+++ b/app/Sources/RegentsCloak/ShieldedWallet.swift\n"
            "@@ -20,0 +21,2 @@\n"
            "+// cloak-guard: allow-ephemeral (loopback-only local worker IPC)\n"
            "+let cfg = URLSessionConfiguration.ephemeral\n"
        )
        violations = ccg.check_diff_text(diff)
        self.assertEqual(violations, [])

    def test_rust_allow_ratchet_flags_exceeding_baseline(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            p = root / "windows/src-tauri/src/foo.rs"
            p.parent.mkdir(parents=True, exist_ok=True)
            # 26 > MAX_RUST_ALLOW_TAURI (25)
            p.write_text("#[allow(dead_code)]\nfn f() {}\n" * (ccg.MAX_RUST_ALLOW_TAURI + 1), encoding="utf-8")
            violations = ccg.check_rust_allow_ratchet(root)
            self.assertEqual(len(violations), 1)
            self.assertEqual(violations[0].check, "rust-allow-ratchet")

            # Comments/strings containing #[allow( do not count
            p.write_text(
                '/// #[allow(dead_code)]\nconst S: &str = "#[allow(dead_code)]";\n' * 50,
                encoding="utf-8",
            )
            self.assertEqual(ccg.check_rust_allow_ratchet(root), [])

    def test_context_line_tripwires_and_run_git_diff_unified_context(self) -> None:
        """Checks 4a/4c/4d inspect unchanged surrounding context via run_git_diff (--unified=5)."""
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td)
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.email", "test@example.com"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.name", "Test"], cwd=repo, check=True)
            subprocess.run(["git", "config", "commit.gpgsign", "false"], cwd=repo, check=True)

            view_path = repo / "app/Sources/RegentsCloak/SomeFeatureView.swift"
            view_path.parent.mkdir(parents=True, exist_ok=True)
            view_path.write_text(
                "func openDocs() {\n"
                '    let url = URL(string: "https://example.com")!\n'
                "    _ = url\n"
                "}\n"
                "\n"
                "func confirmedOpen(item: Item) {\n"
                "    ExternalBrowserConfirmSheet(\n"
                '        url: URL(string: "https://example.com")!,\n'
                "        onConfirm: {\n"
                "            print(item)\n"
                "        }\n"
                "    )\n"
                "}\n"
                "\n"
                "var sendButton: some View {\n"
                '    Button("Send") {}\n'
                "        .padding()\n"
                "}\n"
                "\n"
                "var verifiedButton: some View {\n"
                "    // contrast-verified >= 4.5:1\n"
                '    Button("Verified") {}\n'
                "        .padding()\n"
                "}\n",
                encoding="utf-8",
            )
            wallet_path = repo / "app/Sources/RegentsCloak/ShieldedWallet.swift"
            wallet_path.write_text(
                "func makeLoopbackSession() {\n"
                "    // cloak-guard: allow-ephemeral (loopback-only)\n"
                "    let cfg = URLSessionConfiguration.default\n"
                "    _ = cfg\n"
                "}\n",
                encoding="utf-8",
            )
            subprocess.run(["git", "add", "."], cwd=repo, check=True)
            subprocess.run(["git", "commit", "-q", "-m", "base"], cwd=repo, check=True)
            base_sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, text=True).strip()

            # Modify 1 line beneath each unchanged context block:
            # 1) raw NSWorkspace.shared.open(url) beneath unchanged https:// URL -> MUST FLAG (P0)
            # 2) NSWorkspace.shared.open inside unchanged ExternalBrowserConfirmSheet -> MUST ALLOW
            # 3) .glassEffect(.regular) beneath unchanged Button("Send") -> MUST FLAG (P1)
            # 4) .glassEffect(.regular) beneath unchanged // contrast-verified -> MUST ALLOW
            # 5) URLSessionConfiguration.ephemeral beneath unchanged // cloak-guard: allow-ephemeral -> MUST ALLOW
            view_path.write_text(
                "func openDocs() {\n"
                '    let url = URL(string: "https://example.com")!\n'
                "    NSWorkspace.shared.open(url)\n"
                "}\n"
                "\n"
                "func confirmedOpen(item: Item) {\n"
                "    ExternalBrowserConfirmSheet(\n"
                '        url: URL(string: "https://example.com")!,\n'
                "        onConfirm: {\n"
                "            NSWorkspace.shared.open(item.url)\n"
                "        }\n"
                "    )\n"
                "}\n"
                "\n"
                "var sendButton: some View {\n"
                '    Button("Send") {}\n'
                "        .glassEffect(.regular)\n"
                "}\n"
                "\n"
                "var verifiedButton: some View {\n"
                "    // contrast-verified >= 4.5:1\n"
                '    Button("Verified") {}\n'
                "        .glassEffect(.regular)\n"
                "}\n",
                encoding="utf-8",
            )
            wallet_path.write_text(
                "func makeLoopbackSession() {\n"
                "    // cloak-guard: allow-ephemeral (loopback-only)\n"
                "    let cfg = URLSessionConfiguration.ephemeral\n"
                "    _ = cfg\n"
                "}\n",
                encoding="utf-8",
            )

            diff_text, commit_msgs = ccg.run_git_diff(base_sha, root=repo)
            violations = ccg.check_diff_text(diff_text, root=repo, commit_messages=commit_msgs)
            self.assertEqual(len(violations), 2, f"Expected 2 violations, got: {violations}")
            lines_and_sev = {(v.line, v.severity) for v in violations}
            self.assertEqual(lines_and_sev, {(3, "P0"), (17, "P1")})


class AssertTestsRanTests(unittest.TestCase):
    def test_cargo_zero_tests_fails_and_nonzero_passes(self) -> None:
        zero_out = (
            "running 0 tests\n"
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 42 filtered out; finished in 0.00s\n"
        )
        ok, msg, stats = atr.analyze_test_output(zero_out)
        self.assertFalse(ok)
        self.assertIn("executed 0 test(s)", msg)
        self.assertEqual(stats["executed"], 0)

        multi_target = (
            "test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
            "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n"
        )
        ok, msg, stats = atr.analyze_test_output(multi_target)
        self.assertTrue(ok)
        self.assertEqual(stats["executed"], 12)

        failing = "test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n"
        ok, _, stats = atr.analyze_test_output(failing)
        self.assertFalse(ok)
        self.assertEqual(stats["failures"], 1)

    def test_swift_node_unittest_mix_go_and_empty_outputs(self) -> None:
        self.assertFalse(atr.analyze_test_output("Executed 0 tests, with 0 failures (0 unexpected)\n")[0])
        self.assertTrue(
            atr.analyze_test_output(
                "Test Case 'A' passed\nExecuted 3 tests, with 0 failures\n"
                "Test Suite 'All tests' passed\nExecuted 3 tests, with 0 failures\n"
            )[0]
        )
        self.assertFalse(atr.analyze_test_output("Test run with 0 tests passed after 0.001 seconds.\n")[0])
        self.assertTrue(atr.analyze_test_output("Test run with 9 tests in 2 suites passed after 0.04s.\n")[0])

        self.assertFalse(atr.analyze_test_output("ℹ tests 0\nℹ pass 0\nℹ fail 0\n")[0])
        self.assertTrue(atr.analyze_test_output("ℹ tests 91\nℹ pass 91\nℹ fail 0\n")[0])

        self.assertFalse(atr.analyze_test_output("Ran 0 tests in 0.000s\n\nOK\n")[0])
        self.assertTrue(atr.analyze_test_output("Ran 7 tests in 0.002s\n\nOK\n")[0])

        self.assertFalse(atr.analyze_test_output("0 tests, 0 failures\n")[0])
        self.assertTrue(atr.analyze_test_output("2 doctests, 14 tests, 0 failures\n")[0])

        self.assertFalse(atr.analyze_test_output("testing: warning: no tests to run\nPASS\nok  example/pkg 0.002s [no tests to run]\n")[0])
        self.assertFalse(atr.analyze_test_output("testing: warning: no tests to run\nPASS\nok  example/pkg 0.002s\n")[0])
        self.assertTrue(atr.analyze_test_output("--- PASS: TestAlpha (0.00s)\nPASS\nok  example/pkg 0.004s\n")[0])

        # Multi-package `go test ./...` with mixed empty/filtered and passing packages
        mixed_go = (
            "?   \texample/pkg0\t[no test files]\n"
            "ok  \texample/pkg1\t0.002s [no tests to run]\n"
            "ok  \texample/pkg2\t0.015s\n"
        )
        ok, _, stats = atr.analyze_test_output(mixed_go)
        self.assertTrue(ok)
        self.assertEqual(stats["executed"], 1)

        all_empty_go = (
            "?   \texample/pkg0\t[no test files]\n"
            "ok  \texample/pkg1\t0.002s [no tests to run]\n"
        )
        ok, _, stats = atr.analyze_test_output(all_empty_go)
        self.assertFalse(ok)
        self.assertEqual(stats["executed"], 0)

        self.assertFalse(atr.analyze_test_output("compiling... done.\n")[0])

    def test_cli_reads_logfile_and_enforces_min_tests(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            log_ok = Path(td) / "ok.log"
            log_ok.write_text(
                "test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n",
                encoding="utf-8",
            )
            log_zero = Path(td) / "zero.log"
            log_zero.write_text(
                "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 12 filtered out\n",
                encoding="utf-8",
            )
            self.assertEqual(atr.main([str(log_ok)]), 0)
            self.assertEqual(atr.main(["--min", "5", str(log_ok)]), 1)
            self.assertEqual(atr.main([str(log_zero)]), 1)


class GodFileGuardrailTests(unittest.TestCase):
    def test_full_tree_god_file_ceilings_flag_breach_and_allow_within_limit(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            for rel, limit in ccg.GOD_FILE_LINE_CEILINGS.items():
                p = root / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text("// line\n" * limit, encoding="utf-8")
            self.assertEqual(ccg.check_god_file_ceilings(root), [])

            target = "core/crates/cloak-ffi/src/dispatch.rs"
            p = root / target
            p.write_text("// line\n" * (ccg.GOD_FILE_LINE_CEILINGS[target] + 1), encoding="utf-8")
            violations = ccg.check_god_file_ceilings(root)
            self.assertEqual(len(violations), 1)
            self.assertEqual(violations[0].check, "god-file-guard")
            self.assertEqual(violations[0].file, target)

    def test_diff_mode_allows_small_wiring_and_blocks_large_god_file_growth_unless_approved(self) -> None:
        target = "windows/src-tauri/src/lib.rs"
        small_added = "".join(f"+// route {i}\n" for i in range(25))
        small_diff = f"--- a/{target}\n+++ b/{target}\n@@ -10,0 +11,25 @@\n{small_added}"
        self.assertEqual(ccg.check_diff_text(small_diff), [])

        large_count = ccg.MAX_GOD_FILE_NET_DIFF_LINES + 5
        large_added = "".join(f"+// route {i}\n" for i in range(large_count))
        large_diff = f"--- a/{target}\n+++ b/{target}\n@@ -10,0 +11,{large_count} @@\n{large_added}"
        violations = ccg.check_diff_text(large_diff)
        self.assertEqual(len(violations), 1)
        self.assertEqual(violations[0].check, "god-file-guard")
        self.assertEqual(violations[0].file, target)

        approved = ccg.check_diff_text(
            large_diff,
            commit_messages="feat: wire domain\n\n# APPROVED_GOD_FILE_GROWTH: temporary bridge",
        )
        self.assertEqual(approved, [])

    def test_diff_mode_blocks_new_top_level_monolith_and_allows_submodules_or_dev(self) -> None:
        big_count = ccg.MAX_NEW_TOP_LEVEL_FILE_LINES + 5
        lines = "".join(f"+// line {i}\n" for i in range(big_count))

        top_swift = "app/Sources/RegentsCloak/GiantTopLevelView.swift"
        bad_diff = f"--- /dev/null\n+++ b/{top_swift}\n@@ -0,0 +1,{big_count} @@\n{lines}"
        violations = ccg.check_diff_text(bad_diff)
        self.assertEqual(len(violations), 1)
        self.assertEqual(violations[0].check, "god-file-guard")
        self.assertEqual(violations[0].file, top_swift)

        # Feature subdirectory and Dev harness files are allowed even if > 800 lines
        subdir_swift = "app/Sources/RegentsCloak/Feature/BigSubmodule.swift"
        dev_swift = "app/Sources/RegentsCloak/Dev/Wave3BreakUI.swift"
        ok_diff = (
            f"--- /dev/null\n+++ b/{subdir_swift}\n@@ -0,0 +1,{big_count} @@\n{lines}"
            f"--- /dev/null\n+++ b/{dev_swift}\n@@ -0,0 +1,{big_count} @@\n{lines}"
        )
        self.assertEqual(ccg.check_diff_text(ok_diff), [])

        # Compact top-level files (<= 800 lines) remain allowed
        small_swift = "app/Sources/RegentsCloak/SmallHelper.swift"
        small_lines = "".join(f"+// line {i}\n" for i in range(120))
        small_diff = f"--- /dev/null\n+++ b/{small_swift}\n@@ -0,0 +1,120 @@\n{small_lines}"
        self.assertEqual(ccg.check_diff_text(small_diff), [])


if __name__ == "__main__":
    unittest.main()
