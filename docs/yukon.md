# Yukon in Work

**Unreleased Mac preview.** Browse public challenges and results, inspect a local `labinius.fast` checkout, and prepare an unsent Local Chat brief. You can do this without a Yukon account or wallet. Cloak never invokes the `yukon` CLI, never launches a solver, never submits code, and never shares work with a fleet.

## Challenges

1. Open **Work → Yukon**, or choose **Open in Work** under Yukon in Connected Apps.
2. Public reads require **All modes** with Offline Session off. If Tor is required, start Tor first. Public catalog and submission history reads route through Cloak's shared Rust FFI layer (`cloak-core::yukon`) with redirects disabled, strict byte caps (`4 MiB` catalog, `64 MiB` history), and clamped `Retry-After` handling (`1–3,600` seconds). Cloak reads the [catalog](https://api.yukon.org/api/benchmarks) on the first visit without a saved copy. Use **Refresh challenges** to check for changes.
3. Choose **Cryptography** or paste [the labinius.fast link](https://www.yukon.org/labinius). A supported collection link can match several tracks. Select one to see its requirements, allowed paths, score direction, and deadline. For other challenges use the exact benchmark name or ID.
4. Choose **Leaderboard and results**, then **Refresh results**. Histories can be large. Cancel stops the in-flight request immediately and leaves the previous saved copy available.

| Track | Allowed folder | Hardware |
| --- | --- | --- |
| `labinius.fast` ARM, `Holindauer/labinius-fast/arm` | `solution-arm/` | Apple silicon can provide development estimates. Official timing uses Graviton4. |
| `labinius.fast` x86, `Holindauer/labinius-fast` | `solution/` | Standard checks need Ubuntu 24.04 and AVX-512. |

Both minimize the median prover time in milliseconds over five runs. Compare scores within the same track. See the [challenge guide](https://github.com/Layr-Labs/labinius-fast-challenge) and [privacy terms](https://www.yukon.org/labinius/privacy).

## Runs

Managed runs are unavailable. Even before you choose a track, **Runs** explains what Cloak must verify: trace capture must be off, the runner must be isolated, and each run needs its own spending limit.

1. Select the exact labinius track and choose **Inspect checkout…**. Pick a folder containing the [supported benchmark definition](https://github.com/Layr-Labs/labinius-fast-challenge/blob/881029e44fd75cbee853cfa046421e2b795cab6b/benchmark.json). The catalog source, revision, and editable folder must match the supported track. An inspection reads the manifest and solution folder without running code, rejecting symlinks, hard links (`st_nlink > 1`), `.env*`, and `.git` metadata using `O_NOFOLLOW` descriptor checks.
2. Open **File list and SHA-256**. Review each relative path, size, hash, and any binary or executable labels. Changes compare the two most recent distinct inventories on this track. Cloak saves those inventories and review dates locally with owner-only permissions (`0600`). It keeps no source bytes or ongoing folder access.
3. Choose **Recheck and mark reviewed…** and select the checkout again. A match records your review of this inventory. Added, removed, or changed files and changes to executable status leave a new inventory unreviewed. **Cancel** keeps the previous inspection.
4. After restarting, return to **Runs** for the selected track. **Withdraw review** clears the local review mark. If saving fails, pending changes remain in memory while Work is open; choose **Retry saving** before closing Work. A restart restores only the last saved inspection.

Review applies to the dated inventory. Cloak does not watch the checkout. Inspect again after edits. This comparison cannot verify the Git base or upload archive, authorize publication, or establish eligibility.

Choose **Draft a Local Chat brief** to prepare a planning prompt for the selected architecture. Review it in Chat before sending. The brief excludes local paths, file contents, credentials, and public notes. Under **Cloak Incognito**, Cloak always reports **Actual solver model: Unknown** — a matching app name in Connected Apps alone cannot confirm a live connection or the actual model serving requests.

## Submissions

Search the public history by solver or receipt ID. Choose **Save receipt** inside a result to keep one per track across restarts with **Last seen** provenance dates. If a saved receipt disappears from a later response, Cloak labels it with **Missing from results dated…** and keeps the last saved copy visible. Expand a result for the reason, available revisions, and claimed score. An official score can accompany rejection; a missing score stays unavailable. Promotion records whether a solution landed.

The leaderboard compares each solver's best accepted score using arbitrary-precision signed plain-decimal comparison only when the track and result identify the same current scalar evaluation and `officialScoreExact` agrees with `officialScore`. A missing, conflicting, or different evaluation leaves the receipt visible and unranked. [Yukon Points](https://www.yukon.org/leaderboard) are separate from scores and compute costs. Consult Yukon for official standings and multi-objective rankings.

## Settings and recovery

- **Storage full or unavailable.** Fetched data remains visible in memory per track until you quit. Only a successful write shows **Saved**. Failed writes keep previous saved data untouched (in `Yukon/v1/state.json`) and expose **Retry saving** (and **Retry saving receipt** for a pending receipt replacement), even offline.
- **Offline or stale data.** Reopen the selected track to see the dated copy. Refresh challenges and results separately when online. A cached open status cannot establish eligibility. If Yukon pauses requests (`HTTP 429` or `503` with `Retry-After`), wait until the displayed time. A failed refresh leaves the last successful copy intact.
- **Clearing saved data.** Choose **Clear saved data…** → **Confirm clear** in **Settings** to remove saved Yukon caches, pinned receipts, and local file inventories from this Mac without touching other Cloak data.
- **No match.** Clear the filters or use the exact benchmark name. The unsuffixed labinius name selects x86 in the catalog. A missing ID never switches to a sibling.
- **Inspection failed.** Use a clean copy with the supported manifest. The inspection limit is 16 MiB and 4,096 entries. Linked files, nested Git metadata, and environment files are unsupported. Preserve your original work.
- **Privacy & CLI tool paths.** Yukon Settings shows trace capture and CLI telemetry separately as **Unknown**, and offers **Recheck paths** to refresh detected `yukon` / `regents` binary locations without running either CLI. Trace capture can remain on with telemetry off or no transcript on file. Even a CLI status check can start syncing transcripts in the background, so Cloak skips it and leaves both settings unchanged. Code, notes, and attribution may become public if you submit separately.
- **Preferences.** The preferred agent, benchmark, MLX lens, hours, power choices, and optional Keyfleet ID remain local. No switch enables a schedule. The optional [Regents guidance](https://regents.sh/keyfleet/skills/yukon/SKILL.md) is separate from the Yukon CLI and requires matching the exact 6,946-byte SHA-256 digest pinned by Cloak before writing.
