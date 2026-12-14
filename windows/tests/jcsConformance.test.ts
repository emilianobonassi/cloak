import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  JcsError,
  approvalBindingV3SigningPayload,
  canonicalJcsString,
  parseStrictJsonNoDups,
  type ApprovalBindingV3Payload,
} from "../src/lib/jcs.ts";

interface DecisionSigningExpectation {
  payload: string;
  sha256: string;
}

interface JcsVector {
  name: string;
  payload: unknown;
  canonicalJson: string;
  sha256: string;
  decisionSigningPayloads?: Record<"approved" | "rejected", DecisionSigningExpectation>;
}

interface InvalidJcsCase {
  name: string;
  rawJson: string;
  expectedError: JcsError["code"];
}

interface JcsFixtureDoc {
  schemaVersion: number;
  spec: string;
  vectors: JcsVector[];
  invalidPayloads: InvalidJcsCase[];
}

const REPO_ROOT = path.resolve(import.meta.dirname, "..", "..");
const FIXTURE_PATH = path.join(REPO_ROOT, "reference", "fixtures", "jcs-policy-vectors.v1.json");

function sha256Prefixed(text: string): string {
  return "sha256:" + crypto.createHash("sha256").update(Buffer.from(text, "utf8")).digest("hex");
}

function loadFixtures(): JcsFixtureDoc {
  return JSON.parse(fs.readFileSync(FIXTURE_PATH, "utf8")) as JcsFixtureDoc;
}

test("TypeScript RFC 8785 JCS implementation matches all shared cross-language vectors byte-for-byte", () => {
  const doc = loadFixtures();
  assert.ok(doc.vectors.length >= 9, `expected >= 9 shared vectors, got ${doc.vectors.length}`);

  for (const vec of doc.vectors) {
    const actualCanon = canonicalJcsString(vec.payload);
    const actualHash = sha256Prefixed(actualCanon);
    assert.equal(actualCanon, vec.canonicalJson, `canonical JSON mismatch on ${vec.name}`);
    assert.equal(actualHash, vec.sha256, `SHA-256 mismatch on ${vec.name}`);

    // Round-trip through strict duplicate-key-rejecting parser produces identical bytes.
    const reparsed = parseStrictJsonNoDups(actualCanon);
    assert.equal(canonicalJcsString(reparsed), vec.canonicalJson, `strict round-trip mismatch on ${vec.name}`);

    if (vec.decisionSigningPayloads) {
      const binding = vec.payload as ApprovalBindingV3Payload;
      for (const decision of ["approved", "rejected"] as const) {
        const expected = vec.decisionSigningPayloads[decision];
        const actualPayload = approvalBindingV3SigningPayload(binding, decision);
        assert.equal(actualPayload, expected.payload, `signing payload mismatch on ${vec.name}/${decision}`);
        assert.equal(sha256Prefixed(actualPayload), expected.sha256, `signing sha256 mismatch on ${vec.name}/${decision}`);
      }
      assert.notEqual(
        vec.decisionSigningPayloads.approved.sha256,
        vec.decisionSigningPayloads.rejected.sha256,
        `approved and rejected signing digests must differ on ${vec.name}`,
      );
    }
  }
});

test("TypeScript JCS enforces absent vs null, UTF-16BE key sorting, -0 normalization, and safe integer bounds", () => {
  const doc = loadFixtures();
  const byName = new Map(doc.vectors.map((v) => [v.name, v]));

  // Absent property (or undefined in TS object) produces different bytes/hash than explicit null.
  const absent = byName.get("absent_vs_null_absent");
  const explicitNull = byName.get("absent_vs_null_explicit_null");
  assert.ok(absent && explicitNull);
  assert.notEqual(absent.sha256, explicitNull.sha256);
  assert.equal(
    canonicalJcsString({ schemaVersion: 3, currency: "USDC", maxCostMicroUsd: 5000000, note: undefined }),
    absent.canonicalJson,
  );
  assert.equal(
    canonicalJcsString({ schemaVersion: 3, currency: "USDC", maxCostMicroUsd: 5000000, note: null }),
    explicitNull.canonicalJson,
  );

  // UTF-16 code unit ordering: supplementary U+1D11E (0xD834 0xDD1E) & U+1F512 (0xD83D 0xDD12)
  // MUST sort before BMP U+E000 and U+FB33 (opposite of UTF-8 order).
  const unicodeVec = byName.get("unicode_utf16be_key_ordering");
  assert.ok(unicodeVec);
  const canon = canonicalJcsString(unicodeVec.payload);
  assert.ok(canon.indexOf("\u{1d11e}") < canon.indexOf("\ue000"), "U+1D11E must precede U+E000 in UTF-16BE order");
  assert.ok(canon.indexOf("\u{1f512}") < canon.indexOf("\ufb33"), "U+1F512 must precede U+FB33 in UTF-16BE order");

  // Negative zero normalizes to "0".
  assert.equal(canonicalJcsString({ z: -0 }), '{"z":0}');

  // Non-finite numbers and undefined array elements fail closed.
  assert.throws(() => canonicalJcsString({ bad: Number.NaN }), (e: unknown) => e instanceof JcsError && e.code === "unsupportedNumber");
  assert.throws(() => canonicalJcsString({ bad: Number.POSITIVE_INFINITY }), (e: unknown) => e instanceof JcsError && e.code === "unsupportedNumber");
  assert.throws(() => canonicalJcsString([1, undefined]), (e: unknown) => e instanceof JcsError && e.code === "unsupportedType");
});

test("TypeScript strict JCS parser rejects all shared invalidPayloads fail-closed", () => {
  const doc = loadFixtures();
  assert.ok(doc.invalidPayloads.length >= 4, "expected >= 4 invalidPayloads conformance cases");
  for (const bad of doc.invalidPayloads) {
    assert.throws(
      () => {
        const parsed = parseStrictJsonNoDups(bad.rawJson);
        canonicalJcsString(parsed);
      },
      (err: unknown) => err instanceof JcsError && err.code === bad.expectedError,
      `expected ${bad.expectedError} on invalid case ${bad.name}`,
    );
  }
});
