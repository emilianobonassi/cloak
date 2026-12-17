import assert from "node:assert/strict";
import test from "node:test";
import {
  buildAztecHandoffQrUrl,
  containsAztecSensitiveBankOrSecretLeak,
  createPreviewRevolutHandoff,
  evaluateZkMoneyFundingQuote,
  isValidSha256Digest,
  normalizeRevolutRevtag,
  normalizeZkMoneyTag,
  parseAztecHandoffQr,
} from "../src/lib/aztecZkMoney.ts";

test("zk.money tag normalizer and DAI/USDC/USDT funding cap quotes behave deterministically", () => {
  assert.equal(normalizeZkMoneyTag("@Alice.zk.money"), "alice");
  assert.equal(normalizeZkMoneyTag("valid-tag_01"), null);
  assert.equal(normalizeZkMoneyTag("xn--punycode"), null);
  assert.equal(normalizeZkMoneyTag("-bad"), null);

  const okQuote = evaluateZkMoneyFundingQuote("USDC", "1200.50");
  assert.ok(okQuote);
  assert.equal(okQuote.amountAtomic, "1200500000");
  assert.equal(okQuote.withinEarlyLaunchCap, true);
  assert.equal(okQuote.withinPolicyLimit, true);
  assert.equal(okQuote.swapsToDai, true);

  const highQuote = evaluateZkMoneyFundingQuote("DAI", "6000");
  assert.ok(highQuote);
  assert.equal(highQuote.withinEarlyLaunchCap, false);
  assert.equal(highQuote.withinPolicyLimit, false);
  assert.equal(highQuote.swapsToDai, false);
});

test("Aztec Revolut zkTLS QR codec round-trips all 4 canonical formats and blocks bank/secret leaks", () => {
  const ptr = {
    v: 1 as const,
    sessionId: "550e8400-e29b-41d4-a716-446655440000",
    action: "fund" as const,
    network: "aztec-sandbox" as const,
    fp: "0123456789abcdef",
    expiresAt: "2026-12-16T10:00:00Z",
  };
  const url = buildAztecHandoffQrUrl(ptr);
  assert.ok(url?.startsWith("regentsmobile://aztec-handoff?"));
  assert.deepEqual(parseAztecHandoffQr(url!), ptr);
  assert.deepEqual(parseAztecHandoffQr(url!.replace("regentsmobile://", "cloak://")), ptr);
  const universal = url!.replace("regentsmobile://aztec-handoff", "https://regents.sh/mobile/aztec-handoff");
  assert.deepEqual(parseAztecHandoffQr(universal), ptr);
  assert.deepEqual(parseAztecHandoffQr(JSON.stringify({ ...ptr, type: "aztec_handoff" })), ptr);
  assert.deepEqual(parseAztecHandoffQr(JSON.stringify({ ...ptr, type: "aztec-handoff" })), ptr);
  assert.equal(parseAztecHandoffQr(url!.replace("aztec-sandbox", "aztec-mainnet")), null);
  assert.equal(buildAztecHandoffQrUrl({ ...ptr, fp: "0000000000000000" }), null);
  assert.equal(parseAztecHandoffQr(url!.replace(ptr.fp, "0000000000000000")), null);
  assert.equal(parseAztecHandoffQr(universal.replace("https://regents.sh", "https://u:p@regents.sh")), null);
  assert.equal(parseAztecHandoffQr(universal.replace("https://regents.sh", "https://regents.sh:8443")), null);
  assert.equal(parseAztecHandoffQr(`${universal}#frag`), null);

  assert.equal(isValidSha256Digest(`sha256:${"a".repeat(64)}`), true);
  assert.equal(isValidSha256Digest(`0x${"a".repeat(64)}`), false);
  assert.equal(normalizeRevolutRevtag("@Alice.Pay_1"), "alice.pay_1");
  assert.equal(normalizeRevolutRevtag("ab"), null);
  assert.equal(normalizeRevolutRevtag("..."), null);
  assert.equal(normalizeRevolutRevtag(".alice"), null);
  assert.equal(normalizeRevolutRevtag("alice."), null);
  assert.equal(normalizeRevolutRevtag("al..ice"), null);

  assert.equal(containsAztecSensitiveBankOrSecretLeak("Cookie: revolut_session=secret"), true);
  assert.equal(containsAztecSensitiveBankOrSecretLeak("GB29NWBK60161331926819"), true);
  assert.equal(containsAztecSensitiveBankOrSecretLeak(`0x${"f".repeat(64)}`), true);
  assert.equal(containsAztecSensitiveBankOrSecretLeak("EUR 40.00 -> OXDAI via peer_tee_nitro_v3"), false);
});

test("createPreviewRevolutHandoff enforces amount bounds and privacy leak guard", () => {
  const ok = createPreviewRevolutHandoff({
    sessionId: "550e8400-e29b-41d4-a716-446655440000",
    network: "aztec-testnet",
    fiatCurrency: "EUR",
    amountDecimal: "40.00",
    targetAsset: "OXDAI",
    zkTlsScheme: "peer_tee_nitro_v3",
    fingerprint: "0123456789abcdef",
    revolutRevtag: "@alice.revolut",
    memoTag: "Private dinner",
  });
  assert.equal(ok.ok, true);
  if (ok.ok) {
    assert.equal(ok.session.expectedAmountDisplay, "EUR 40.00");
    assert.equal(ok.session.revision, 1);
    assert.ok(ok.session.qrUrl.startsWith("regentsmobile://aztec-handoff?"));
  }

  const badAmt = createPreviewRevolutHandoff({
    sessionId: "550e8400-e29b-41d4-a716-446655440000",
    network: "aztec-sandbox",
    fiatCurrency: "USD",
    amountDecimal: "9999.00",
    targetAsset: "DAI",
    zkTlsScheme: "zktls_tlsnotary_v1",
    fingerprint: "0123456789abcdef",
  });
  assert.equal(badAmt.ok, false);

  const badLeak = createPreviewRevolutHandoff({
    sessionId: "550e8400-e29b-41d4-a716-446655440000",
    network: "aztec-sandbox",
    fiatCurrency: "GBP",
    amountDecimal: "25.00",
    targetAsset: "USDC",
    zkTlsScheme: "zktls_primus_v1",
    fingerprint: "0123456789abcdef",
    memoTag: "IBAN DE89370400440532013000",
  });
  assert.equal(badLeak.ok, false);

  const badZeroFp = createPreviewRevolutHandoff({
    sessionId: "550e8400-e29b-41d4-a716-446655440000",
    network: "aztec-sandbox",
    fiatCurrency: "EUR",
    amountDecimal: "25.00",
    targetAsset: "OXDAI",
    zkTlsScheme: "peer_tee_nitro_v3",
    fingerprint: "0000000000000000",
  });
  assert.equal(badZeroFp.ok, false);
});
