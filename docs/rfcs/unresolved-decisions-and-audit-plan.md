# Unresolved Architectural Decisions — Evidence Gates & External Audit Roadmap (Q8, Q15, Q16, Q20, Q27/Q42, Q48, Q57, Q80)

> **Principle:** These 7 technical/product decisions remain **deliberately unresolved** until measured evidence satisfies their declared exit criteria. Do not declare winners prematurely or commit to irreversible migrations before collecting the required benchmarks and review evidence.

## 1. Seven Deliberately Unresolved Decisions & Required Evidence

| Decision | Candidate Options | Required Empirical Evidence Before Decision | Harness / Gate |
| :--- | :--- | :--- | :--- |
| **Q8: `fx` vs. `Pi` guest runner** | `@earendil-works/pi-coding-agent` vs. `vercel-labs/fx` | Equivalent end-to-end tasks, extension compatibility, mid-run cancellation, crash recovery, isolation parity, and sustained multi-phase memory (`scripts/bench_memory.py --live-tree-pid`) | `scripts/evals/eval_matrix.py --decision q8` |
| **Q15: Keep `nano-worker`?** | Retain `cloak-worker-nano` vs. consolidate on `vmlx` / `llama` | Supported-hardware comparison covering output quality, sustained tok/s, TTFT, peak RAM, energy/thermal pressure, vision/tool support, and ongoing maintenance cost | `scripts/evals/eval_matrix.py --decision q15` |
| **Q16: Smaller local rewriter?** | `Qwen 3.5 9B` vs. smaller candidate | Held-out evaluation of stylometric privacy benefit vs. semantic preservation (especially code, identifiers, file paths, and structured JSON/YAML) | `scripts/evals/eval_matrix.py --decision q16` |
| **Q20: Paid P2P seeding** | Paid torrent/model seeding vs. free opt-in / no paid tier | Distribution demand, metering & settlement overhead, sybil/fraud resistance, legal/compliance economics (note: Tor Project advises against ordinary torrenting over Tor) | `scripts/evals/eval_matrix.py --decision q20` |
| **Q27/Q42: Native migrations** | Keep isolated sidecars vs. native Rust/Swift ports | Protocol conformance, upstream-change maintenance burden, measured RAM/binary/latency delta, cross-platform packaging. **Factual note:** `rapidsnark` is implemented in **C++ and assembly**, not pure Rust. | `scripts/evals/eval_matrix.py --decision q27_q42` |
| **Q48: Prototype graduation order** | RAILGUN, Privacy Pools v2, Zcash Orchard, Aztec, PQ Frames | Per-prototype clean-device backup/restore, clear signing, interrupted tx recovery, restart reconciliation, reorg handling, proof/runtime-pack integrity, independent review + remediation retest | `scripts/evals/eval_matrix.py --decision q48` |
| **Q57: App Attest partnership** | Apple App Attest / hardware attestation for Malibu/Work | Explicit upstream verifier protocol support, platform eligibility terms, and validated end-to-end attestation proof | `scripts/evals/eval_matrix.py --decision q57` |

## 2. Mainnet Custody Graduation Gate (Q41/Q44)

Neither small successful test transfers nor a general audit alone satisfies mainnet graduation. Every supported wallet rail must pass:
1. Clean-device backup and restore rehearsal (`.cloakvault` / seed recovery).
2. Deterministic transaction construction and clear human signing preview (zero opaque calldata).
3. Interrupted operation recovery and uncertain transaction outcome reconciliation.
4. State reconciliation across app crash and restart.
5. Chain-reorganization handling for the target chain.
6. Proof/witness handling and runtime-pack SHA-256 / signature integrity.
7. Independent security review, findings remediation, and retesting against the **actual shipped release configuration**.

## 3. Revised 5-Stage External Security Audit Sequencing (Q80)

| Audit Stage | Gate | Scope | Why It Belongs Here |
| :--- | :--- | :--- | :--- |
| **Stage 1** | **Audit Gate A** | Policy engine (`agent_home.rs`), grants, `ApprovalBindingV3`, IPC/FFI boundaries, owner authentication | Establishes who can authorize consequential effects |
| **Stage 2** | **Audit Gate A** | Release signing (Developer ID, Sparkle Ed25519, `ML-DSA-65`), update gates, runtime packs, TUF pin updates (`pin_updates.rs`) | Establishes what code and trust roots the app accepts |
| **Stage 3** | **Audit Gate B** | Cloak Incognito gateway, MCP Firewall, Secrets & SSH Brokers, worker/VM/Linux sandbox isolation | Establishes what can access data and execute actions |
| **Stage 4** | **Audit Gate B** | Supported wallet integrations, recovery/restore, reorg & interrupted-tx reconciliation | Mandatory gate whenever custody exposure expands |
| **Stage 5** | **Audit Gate B** | Mobile pairing, scoped grants, `ApprovalBindingV3` hardware signing, minimal-info push, revocation & lockdown honesty | Extends the authorization boundary to another device and network |
