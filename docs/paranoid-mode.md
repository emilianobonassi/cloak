# Cloak Paranoid Mode

Paranoid Mode lets you consult a stronger remote model without handing it your conversation, private documents, customer spreadsheets, or tool definitions. Your local model keeps your project context on this device, asks for at most one self-contained abstract question when outside advice helps, and finishes the work locally with citations back to your original files.

## 1. One-click local-first status

Chat and Cloak Incognito share the same Paranoid Mode policy and status pill next to the composer:

- **On this device** — Local work runs directly on your machine with no remote traffic.
- **Review one question** — Your local model proposed a single self-contained abstract question; inspect the exact outbound text and spending quote before deciding whether to send it.
- **Cloud paused · Tor disconnected / Cover stopped / Cover limit reached / Budget ceiling unavailable / zkAPI unavailable on this OS** — Remote consultation stays paused with your draft preserved so you can finish locally or resolve the missing prerequisite.
- **Setup needed · Local model** — Shows the smallest compatible local model for your RAM along with its download size, source repository, and hardware requirements. Cloak never downloads models automatically.

### Strict Offline and Local Only preservation
Turning on Paranoid Mode never widens your permissions. If **Local Only** or **Strict Offline Session** is active, Cloak preserves it strictly: no network requests, no remote spending, and no automatic downloads can occur. Connected agents receive the same structured status, reason, and allowed next steps from `GET /v1/cloak/paranoid/status` and cannot widen permissions.

> **Important boundary for cloud agents:** A cloud coding agent that already received your original text before calling Cloak is outside Cloak's local protection.

## 2. Local model ownership (Launch-Memo workflow)

Keep documents, CSVs, memory, retrieval, tools, and final composition on your machine:

1. Attach your local launch memo, customer list (`customers.csv`), and delayed shipments spreadsheet (`delayed-shipments.csv`), and ask: *"Which accounts need a call today, and how should we prioritize them?"*
2. Cloak computes every deadline locally on your device.
3. If ranking advice helps, Cloak proposes one self-contained abstract question with fresh remote context (zero customer names, emails, company details, exact dates, dollar amounts, prior chat history, attachments, or tool schemas):
   > *"How should a team rank delayed orders using time until deadline, promised service level and whether a substitute is available? Give a rule and explain how to break ties."*
4. Cloak treats the remote reply strictly as untrusted advice — it cannot invoke tools, read files, change policy, or trigger follow-up spend — and applies the rule locally to produce a ranked call list with links back to your original rows (`[delayed-shipments.csv#row-N, customers.csv#row-M]`). No calls or messages are sent.

## 3. Concrete review and interactive fact removal

Before any consultation leaves your device, Cloak runs Private Data Mask alongside an in-memory, conversation-scoped check for both direct identifiers (names, emails, secrets, project codes, dollar amounts) and **quasi-identifier combinations** across turns (for example, disclosing a niche role and city in turn 1 and an exact incident date in turn 2).

The review screen shows:
- **Stays here** — Which local files, private history, and tool schemas remain on your device.
- **Question sent** — The exact single question proposed for the remote model.
- **Still reveals** — Any remaining identifiers or cross-turn clue combinations, each with a **Remove** button that immediately updates the draft and previewed outbound text.
- **Recipient & spending quote** — Exact destination, model, maximum charge, remaining budget, and stoppability.

Before dispatch, Cloak checks the final serialized wire payload against the reviewed SHA-256 digest and rejects requests containing conversation history, `tools`, `web_search_options`, or unredacted prohibited values. Masked aliases are never restored into tool calls, and draft text, rewrites, and restored values are excluded from default logs.

## 4. Honest, bounded, observable Tor and cover traffic

Cloak displays separate live states for **Tor**, **cover traffic**, and your **protected request**:

- **Single cover worker:** One cover worker runs per protected session (no duplicate host and guest daemon workers).
- **Strict cover URL hygiene:** Cover fetches allow only public HTTPS pages with no query strings, credentials, localhost/LAN targets, `.onion` addresses, or paid AI provider domains.
- **User-set session limits:** Default cap is **16 MiB** and **60 requests** per protected session, tracked with aggregate counters only (bytes, requests, failures).
- **Pause on fault:** If Tor drops, required cover stops, or your session cap is reached, remote consultation pauses while keeping your draft intact. Ending your protected session stops cover traffic immediately.
- **Honest limits:** Background traffic consumes bandwidth and battery and cannot prove anonymity against an observer who sees both ends of a connection. Cloak reports only what it directly observed and never claims to retract an accepted request.

## 5. Predictable zkAPI spending and local receipts

Every paid consultation review includes a plain-language quote showing the model, provider, maximum charge, remaining budget, and whether the request can still be stopped. If Cloak cannot enforce a spending ceiling, the paid request stays paused.

- **Exact-effect approval:** Approval binds cryptographically to the reviewed question SHA-256, destination, model, live policy epoch, posture hash, expiry, and maximum charge. Any edit requires a fresh review.
- **Five-state lifecycle:** **Preparing** (Cancel prevents dispatch) → **Submitted** (only local waiting can stop) → **Settling** → **Complete** or **Outcome unknown** (on interruption, Cloak requires reconciling the original request before offering another so it never silently spends twice).
- **Platform availability:** Local chat, Paranoid review, status, cover limits, and local receipts work across **macOS, Windows 11, and Linux**. Anonymous **zkAPI** payments (Sealed VM + encrypted payment disk) are currently available only on **macOS**; Windows 11 and Linux keep zkAPI consultations honestly unavailable with a clear explanation rather than substituting an account-linked API.
- **Honest receipts:** Local receipts record route, model, time, actual or pending charge, and observed protections without storing raw prompt text. zkAPI separates payment credentials from inference, but the provider can still read the submitted question; a local receipt cannot certify provider retention or hardware behavior.
