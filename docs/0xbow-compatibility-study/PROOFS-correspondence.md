# Machine-Checked Lean 4 Models & Correspondence Manifest

- **Toolchain:** `leanprover/lean4:v4.36.0` (zero external dependencies; zero `Mathlib` download required)
- **Package Location:** [`formal/lean/`](../../formal/lean/)
- **CI Workflow:** [`.github/workflows/formal-lean.yml`](../../.github/workflows/formal-lean.yml) (pinned `elan` + `leanprover/lean4:v4.36.0` build + strict axiom audit)
- **Pinned PPv2 Target:** `0xbow-io/privacy-pools-v2-monorepo@61fac03acd1fc306164ddc234f7fac4147d04493`
- **Reproduction Command (from repo root):**
  ```bash
  (cd formal/lean && lake build && lake env lean CloakPPv2/AxiomsCheck.lean)
  ```
  *(Also enforced strictly by `./formal/check.sh --require-prover --require-lean`.)*

---

## 1. Axiom Audit (`#print axioms`)

Every theorem in `CloakPPv2` has **zero `sorryAx`**, **zero custom axioms**, and **does not use `Classical.choice`**. Verified output of `lake env lean CloakPPv2/AxiomsCheck.lean`:

| Theorem | Axioms Used |
| --- | --- |
| `CloakPPv2.ValueConservation.three_bound_lt_bn254` | `[]` (none) |
| `CloakPPv2.ValueConservation.integer_value_conservation` | `[propext, Quot.sound]` |
| `CloakPPv2.ValueConservation.output_label_inheritance` | `[propext]` |
| `CloakPPv2.ValueConservation.zero_value_output_cannot_forge_label` | `[propext]` |
| `CloakPPv2.ValueConservation.per_label_out_le_in` | `[propext, Quot.sound]` |
| `CloakPPv2.ValueConservation.binary_field_xor_breaks_integer_addition` | `[propext, Quot.sound]` |
| `CloakPPv2.ValueConservation.arithmetic_relation_correspondence` | `[propext, Quot.sound]` |
| `CloakPPv2.BinaryCarryGadget.fullAdder_nat_eq` | `[]` (none) |
| `CloakPPv2.BinaryCarryGadget.rippleCarry_sound` | `[propext, Quot.sound]` |
| `CloakPPv2.BinaryCarryGadget.rippleCarry_complete` | `[propext, Quot.sound]` |
| `CloakPPv2.BinaryCarryGadget.binary_carry_1x2_complete` | `[propext, Quot.sound]` |
| `CloakPPv2.BinaryCarryGadget.binary_carry_1x2_sound` | `[propext, Quot.sound]` |
| `CloakPPv2.BinaryCarryGadget.decode_encode_carry_roundtrip` | `[propext, Quot.sound]` |
| `CloakPPv2.BinaryCarryGadget.carry_tamper_rejected` | `[]` (none) |
| `CloakPPv2.BinaryCarryGadget.overflow_128_rejected` | `[propext, Quot.sound]` |
| `CloakPPv2.SpentNullifierMonotonicity.step_spent_monotone` | `[]` (none) |
| `CloakPPv2.SpentNullifierMonotonicity.spent_set_monotone` | `[]` (none) |
| `CloakPPv2.SpentNullifierMonotonicity.cannot_accept_spent_note` | `[propext]` |
| `CloakPPv2.SpentNullifierMonotonicity.verifier_upgrade_cannot_revive_spent_note` | `[propext]` |
| `CloakPPv2.SpentNullifierMonotonicity.spend_then_upgrade_rejects_replay` | `[propext]` |
| `CloakPPv2.SpentNullifierMonotonicity.domain_changing_nullifier_allows_double_spend` | `[propext]` |

---

## 2. Model 1 — Bounded `1x2` Integer Accounting (`ValueConservation.lean`)

### What Is Modeled
- **Reference Circom Source:** `packages/circuits/circuits/templates/helpers/ValueConservation.circom` (`61fac03`, specialized to `nInputs = 1`, `mOutputs = 2`).
- **Contract Convention:** `amountOut` (\(u\)) is the **total** public outflow inclusive of any relayer fee paid through that leg; fees are not deducted a second time.
- **Definitions:**
  - `BN254_FR = 21888242871839275222246405745257275088548364400416034343698204186575808495617`
  - `AMOUNT_BOUND = 2^128`
  - `ValueConservation1x2Satisfied tx` encodes the 4 `Num2Bits(128)` range checks, modular equation `inVal % BN254_FR = (outVal0 + outVal1 + amountOut) % BN254_FR`, per-label `≤` constraints, and AW-L-01 output-label inheritance (`eqIndicator inLabel outLabel ≠ 0`).
- **Machine-Checked Results:**
  1. `integer_value_conservation`: with the 128-bit bounds (`3 * 2^128 < BN254_FR`), the modular equation cannot wrap and implies exact integer equality `tx.inVal = tx.outVal0 + tx.outVal1 + tx.amountOut` over `Nat`.
  2. `output_label_inheritance` & `zero_value_output_cannot_forge_label`: both output labels must equal `tx.inLabel`, including when `tx.outVal1 = 0`.
  3. `binary_field_xor_breaks_integer_addition`: constructive witness `a = b = 1 : BitVec 128` with `(a ^^^ b).toNat ≠ a.toNat + b.toNat`.
  4. `arithmetic_relation_correspondence`: within the 128-bit domain, `ValueConservation1x2Satisfied tx ↔ BitEncodedConservation1x2 (encodeSpend1x2 tx)`, where `BitEncodedConservation1x2` uses **Lean's widened 130-bit `BitVec` addition**.

> **Explicit Scope Boundary:** `BitEncodedConservation1x2` in `ValueConservation.lean` is an abstract widened `BitVec 130` specification. The implementation-boundary binary-field carry-witness gate circuit that closes this sub-relation gap is implemented and proved in Model 2.5 below (`BinaryCarryGadget.lean` + `wallet/lean-interop/src/ppv2_binary_gadget.rs`).

---

## 2.5. Model 2.5 — Implementation-Boundary `GF(2)` Ripple-Carry Gadget (`BinaryCarryGadget.lean`)

### What Is Modeled & Implemented
- **Lean 4 Module:** [`formal/lean/CloakPPv2/BinaryCarryGadget.lean`](../../formal/lean/CloakPPv2/BinaryCarryGadget.lean)
- **Executable Rust Twin:** [`wallet/lean-interop/src/ppv2_binary_gadget.rs`](../../wallet/lean-interop/src/ppv2_binary_gadget.rs) + [`wallet/lean-interop/tests/ppv2_binary_gadget.rs`](../../wallet/lean-interop/tests/ppv2_binary_gadget.rs)
- **Constraint System (`R_GF2`):** Pure degree-2 `GF(2)` Boolean polynomial equations (`xor` = field addition, `&&` = field multiplication) over explicit 128-bit amount bit-vectors (`inValBits`, `outVal0Bits`, `outVal1Bits`, `amountOutBits`, `partialSumBits`) and two explicit 129-bit carry-witness vectors (`carry1`, `carry2`):
  - `sum_i = a_i ⊕ b_i ⊕ c_i`
  - `c_{i+1} = (a_i · b_i) ⊕ (c_i · (a_i ⊕ b_i))`
  - Boundary carries `c_0 = 0` and `c_128 = 0` (256 scalar full-adder equations + 4 boundary carries + 898 Booleanity wire constraints in Rust + AW-L-01 output-label inheritance).
- **Machine-Checked Results (8 theorems, `0` `sorryAx`, axioms `⊆ {propext, Quot.sound}`):**
  1. `fullAdder_nat_eq`, `rippleCarry_sound`, and `rippleCarry_complete`: exact `Nat` soundness and completeness for the 128-bit `GF(2)` ripple-carry gadget.
  2. `binary_carry_1x2_complete` (*Forward Completeness*): \(R_{\mathrm{PPv2}}(tx) \Rightarrow R_{\mathrm{GF2}}(E_w(tx))\).
  3. `binary_carry_1x2_sound` (*Backward Soundness over EVERY Arbitrary/Malformed Witness*): \(\forall w,\ R_{\mathrm{GF2}}(w) \Rightarrow R_{\mathrm{PPv2}}(\mathrm{decode}(w))\).
  4. `decode_encode_carry_roundtrip`, `carry_tamper_rejected`, and `overflow_128_rejected`: round-trip fidelity plus constructive counterexamples proving carry tampering and 128-bit wraparound overflow (`(2^128 - 1) + 1`) are unsatisfiable.

> **Explicit Scope Boundary:** `BinaryCarryGadget.lean` + `ppv2_binary_gadget.rs` close the binary-field integer-addition/carry sub-relation boundary. They do **not** implement Poseidon over `BN254_FR`, LeanIMT Merkle membership, keystore authorization, context binding, or a hiding ZK-WHIR backend; optional packed-witness WHIR openings under `--features leanpcs-whir` remain strictly `HidingMode::NonZkPrototypeGf192` at `EvidenceLevel::PcsOpeningVerified` (hard-blocking `RealWalletNote`).

---

## 3. Model 2 — Replay Prevention Under Stated Upgrade Invariants (`SpentNullifierMonotonicity.lean`)

### What Is Modeled
- **Reference Solidity Source:** `packages/contracts/src/contracts/PoolVault.sol` (`61fac03`, `deposit`, `transact`, `ragequit`, `spentNullifiers`).
- **Explicitly Assumed Transition Rules (Hand-Written Abstract Model):**
  1. Canonical nullifier function `nf : Note → Nullifier` is independent of `VerifierVersion`.
  2. Both `transact` and `ragequit` check `¬ s.spent (nf n)` and atomically insert `nf n` into the same `s.spent` predicate.
  3. No transition (`deposit`, `updateStateRoot`, `updateKeystoreRoot`, `updateAspRoot`, `upgradeVerifier`) removes entries from `s.spent`.
- **Machine-Checked Results:**
  1. `spent_set_monotone`, `verifier_upgrade_cannot_revive_spent_note`, and `spend_then_upgrade_rejects_replay`: in any reachable trace of this model, once `nf n` is spent via `transact` or `ragequit`, subsequent root updates and `upgradeVerifier` transitions cannot accept a replay of `n`.
  2. `domain_changing_nullifier_allows_double_spend`: constructive counterexample showing that changing `nfByVer v1 n ≠ nfByVer v2 n` across a verifier upgrade permits double-spending the same note even when `s.spent` is preserved.

> **Explicit Scope Boundary:** This is a specification of the invariants an upgrade must preserve. It does **not** prove that deployed `PoolVault` Solidity contracts or an arbitrary upgrade implementation satisfy those invariants.

---

## 4. Correspondence Matrix (Proved vs. Tested vs. Missing)

| Claim / Layer | Modeled & Checked (Lean 4 / TLA+) | Executed in Tests | Still Missing (Not Claimed) |
| --- | --- | --- | --- |
| Bounded `1x2` `ValueConservation` mod-`p` → `Nat` accounting + `GF(2)` carry-witness gadget + AW-L-01 label inheritance | **Yes** (`ValueConservation.lean` + `BinaryCarryGadget.lean`: forward completeness + backward soundness over EVERY arbitrary/malformed witness, 256 degree-2 `GF(2)` full-adder equations + 4 boundary carries) | **Executable Rust `GF(2)` gadget + adapter checks** (`ppv2_binary_gadget.rs`, `ppv2-1x2-eth-vectors.json`, `ppv2_compat_vectors.rs`, `transact_protocol.test.mjs`; exhaustive single-bit carry/sum tamper & overflow rejection; no Groth16 proving) | Circom R1CS → Lean extraction; non-native Poseidon, LeanIMT Merkle path, keystore auth, and context-binding gadgets |
| Replay prevention across `transact`, `ragequit`, & `upgradeVerifier` under canonical `NF(n)` | **Yes, in hand-written transition model** (`SpentNullifierMonotonicity.lean`) | **Local emulator tests** (`ppv2_recovery_demo_e2e.rs`, `ppv2_milestone1_process_crash.rs`, `privacy_pools_phase1.rs`) | Solidity bytecode → Lean refinement; ERC-7201 storage-slot layout proof; Poseidon collision resistance |
| Full `Transact(1, 2)` relation equivalence (`R_PPv2 ↔ R_new`) | **Partial** (bounded `1x2` `ValueConservation` + `GF(2)` carry-witness sub-relation proved) | **Executable Rust carry gadget + SDK witness/adapter consistency** (9 executed adapter rejections + 4 linked lifecycle scenarios + Rust GF(2) adversarial suite) | Independent Rust circuit/verifier for full `Transact(1,2)`: Poseidon, LeanIMT Merkle path, keystore auth, and context-binding proofs |
| Wallet pre-submit persistence, lost-response reconciliation, & duplicate-spend blocking | **Bounded TLA+** (`PrivacyPoolsV2Lifecycle.tla`, 6 configs + runtime-matched `ppv2-lost-response-recovery-valid.jsonl`) | **Local relay/chain emulator + real OS `SIGKILL` crash/cold-restart** (`ppv2_recovery_demo_e2e.rs` in-process + `ppv2_milestone1_process_crash.rs` self-reexec OS `SIGKILL` signal 9 + cold process reload + live `everystate conform`) | Single local-devnet Milestone 1 unifying real Groth16 proving, deployed `PoolVault` contracts, and OS `SIGKILL` crash/restart |
| `leanPCS` WHIR opening & `leanSPHINCS` signing | **Upstream WIP** (`leanEthereum/leanPCS` plain-WHIR does NOT satisfy hiding) | **Component tests** (`cloak-lean-interop` orthogonal `VerifiedProperties`; `LWHIR1` + packed `GF(2)` carry-witness WHIR opening = `PcsOpeningVerified` only) | Real application-relation verifier, real recursive aggregate verifier, and audited hiding ZK-WHIR over `GF(2^128)` |
