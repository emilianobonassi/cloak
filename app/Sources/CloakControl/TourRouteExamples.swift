import Foundation

/// Top-level route sphere grouping shown in Cloak's interactive "Explore by route" Tour.
public enum TourRouteSphere: String, CaseIterable, Identifiable, Hashable, Sendable {
    case apps
    case local
    case cloud
    case privateFunds
    case work
    case regents

    public var id: Self { self }

    public var title: String {
        switch self {
        case .apps: "Apps"
        case .local: "Local"
        case .cloud: "Cloud"
        case .privateFunds: "Private"
        case .work: "Work"
        case .regents: "Regents"
        }
    }

    public var symbol: String {
        switch self {
        case .apps: "cable.connector"
        case .local: "laptopcomputer"
        case .cloud: "cloud"
        case .privateFunds: "lock.shield"
        case .work: "briefcase"
        case .regents: "crown"
        }
    }
}

/// Typed live macOS navigation destinations launched from the Tour's "Explore by route" track.
public enum TourRouteTarget: String, CaseIterable, Hashable, Sendable {
    case appsAgentHome
    case localModels
    case localSwarm
    case localSecretsAndSSH
    case cloudPrivacyShield
    case cloudWallets
    case walletsAllowances
    case privatePrivacyPools
    case workBio
    case workTaskmarket
    case workYukon
    case workArkhaiSCM
    case workPOIDH
    case workIMD
    case workAntseed
    case workMalibu
    case workPearl
    case workDarkbloom
    case regentsToday
}

/// Pure, testable product story and live interactive example card for a shipped macOS Cloak route.
public struct TourRouteExample: Identifiable, Hashable, Sendable {
    public let id: String
    public let sphere: TourRouteSphere
    public let routeLabel: String
    public let shortLabel: String
    public let symbol: String
    public let title: String
    public let story: String
    public let demoSteps: [String]
    public let honestyNote: String
    public let ctaLabel: String
    public let target: TourRouteTarget

    public init(
        id: String,
        sphere: TourRouteSphere,
        routeLabel: String,
        shortLabel: String,
        symbol: String,
        title: String,
        story: String,
        demoSteps: [String],
        honestyNote: String,
        ctaLabel: String,
        target: TourRouteTarget
    ) {
        self.id = id
        self.sphere = sphere
        self.routeLabel = routeLabel
        self.shortLabel = shortLabel
        self.symbol = symbol
        self.title = title
        self.story = story
        self.demoSteps = demoSteps
        self.honestyNote = honestyNote
        self.ctaLabel = ctaLabel
        self.target = target
    }

    public static func examples(in sphere: TourRouteSphere) -> [TourRouteExample] {
        liveExamples.filter { $0.sphere == sphere }
    }

    /// All 19 default production macOS Beta routes across all 6 spheres.
    /// Dev-only previews are strictly excluded from default production Tour data.
    public static let liveExamples: [TourRouteExample] = [
        TourRouteExample(
            id: "apps-agent-home",
            sphere: .apps,
            routeLabel: "Apps → Agent Home",
            shortLabel: "Agent Home",
            symbol: "tray.full",
            title: "Hand off work between your agents offline",
            story: "Save your project's approved folders, private terms, and notes once in Cloak so tools like Claude Code and Codex can pick up right where another agent left off, even offline. Agents can draft a handoff for review, but nothing is written to disk until you approve it and every handoff is checked for secrets and tampering.",
            demoSteps: [
                "Click New Pack… to pick approved folders and private terms for your project.",
                "Let a connected coding agent rehearse a handoff into Proposals Inbox without overwriting files.",
                "Click Review… and Approve & Save (0600) to write a verified handoff with a signed receipt.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta; Windows and Linux run the shared CLI and core engine while the desktop Agent Home UI is macOS-first.",
            ctaLabel: "Open Agent Home",
            target: .appsAgentHome
        ),
        TourRouteExample(
            id: "local-models",
            sphere: .local,
            routeLabel: "Local → Models",
            shortLabel: "Models",
            symbol: "cpu",
            title: "Run fast AI on your Mac, no setup required",
            story: "Pick one open-weight model sized for your Mac and start chatting offline with no account, no Python setup, and no cloud bill. Your Mac apps and connected coding agents share that same local model while Cloak manages memory and unloads weights automatically when idle.",
            demoSteps: [
                "Inspect Recommended for This Mac to see the model sized for your Apple Silicon memory.",
                "Click Install for verified weights with live progress and Cancel, or click Chat on an installed model.",
                "Point any coding agent in Connected Apps at Local ($0) to share the same managed model.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta with built-in vmlx, llama, and nano workers; opt-in managed mlx-serve runtime pack staging follows.",
            ctaLabel: "Open Local Models",
            target: .localModels
        ),
        TourRouteExample(
            id: "local-swarm",
            sphere: .local,
            routeLabel: "Local → Swarm",
            shortLabel: "Swarm",
            symbol: "arrow.trianglehead.branch",
            title: "Find and verify open AI models privately",
            story: "Search open-weight models offline without anyone logging what you look up, check publisher integrity before a file lands on your Mac, and pick a size your hardware can run. One click exports verified weights into your standard Hugging Face cache with zero extra disk blocks.",
            demoSteps: [
                "Click Sync Snapshot once (optionally over Tor), then switch to Local Snapshot for offline search.",
                "Keep Hide pickle & Python code and Official orgs only enabled to flag lookalike publishers.",
                "Pick a Fits Mac quant, download with full SHA-256 verification, and click Export to HF Cache.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta; Windows and Linux UI is merged on main while Windows P2P stays blocked until AppContainer ships.",
            ctaLabel: "Open Model Swarm",
            target: .localSwarm
        ),
        TourRouteExample(
            id: "local-secrets-ssh",
            sphere: .local,
            routeLabel: "Local → Secrets & SSH",
            shortLabel: "Secrets & SSH",
            symbol: "key.viewfinder",
            title: "Let agents use secrets without saving them",
            story: "Your coding agents can read a 1Password secret, sign a Git commit, or open a timed SSH session without saving keys or .env files on disk. Every request pauses for your Touch ID approval, and remote tunnels shut off automatically in Local only, Anon only, or Offline Session.",
            demoSteps: [
                "Review the automatic checks for 1Password CLI, 1Password SSH Agent, Touch ID, and Local CLI.",
                "Click Start Broker and allow one vault or SSH key title in Policy (empty policy blocks all access).",
                "Click Install Local CLI and Copy Agent Prompt, or use Revoke Approvals anytime to clear access.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta and across Windows/Linux core; requires your own 1Password CLI or 1Password Desktop SSH Agent.",
            ctaLabel: "Open Secrets & SSH",
            target: .localSecretsAndSSH
        ),
        TourRouteExample(
            id: "cloud-privacy-shield",
            sphere: .cloud,
            routeLabel: "Cloud → Privacy Shield",
            shortLabel: "Privacy Shield",
            symbol: "shield.lefthalf.filled",
            title: "See and scrub what leaves your Mac before it sends",
            story: "Before you or a connected coding agent sends a message to a cloud model, Cloak checks it on your Mac to catch leaked keys and swap names, emails, and private terms for placeholders. You can review the exact outgoing request, block or reroute locally in one click, and get real details restored in the reply.",
            demoSteps: [
                "Review your Private Data Mask, secret detection, and custom private terms inside Privacy Shield.",
                "Run the synthetic fake-key test to see the Secret Detected prompt pause outbound agent traffic.",
                "Turn on Review before sending in Chat to inspect outgoing placeholders and save local receipts.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta; scans report detected matches and are not a guarantee that free-form text has zero identifying clues.",
            ctaLabel: "Open Privacy Shield",
            target: .cloudPrivacyShield
        ),
        TourRouteExample(
            id: "cloud-wallets",
            sphere: .cloud,
            routeLabel: "Cloud → Wallets",
            shortLabel: "Wallets",
            symbol: "creditcard",
            title: "Give your AI tools a daily spend cap, not a card",
            story: "Fund a small balance in Cloak once and let your chat and coding tools pay per request instead of handing out API keys or open billing limits. Cloak enforces your daily ($5), monthly ($50), and per-request ($0.50) caps locally before signing, requires Touch ID, and locks wallets in Local only or Offline Session.",
            demoSteps: [
                "Review your provider privacy tags and API-key or OAuth connections at $0 before funding anything.",
                "Accept Beta Wallet Terms to view Unified Balance, encrypted .cloakvault backup, and Bridge quotes.",
                "Adjust Daily, Monthly, and Per-Request caps in Connected Apps before funding a small working balance.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta without a third-party security audit yet; treat built-in wallets as small working balances ($5–$50).",
            ctaLabel: "Open Cloud Wallets",
            target: .cloudWallets
        ),
        TourRouteExample(
            id: "wallets-allowances",
            sphere: .cloud,
            routeLabel: "Wallets → Allowances",
            shortLabel: "Allowances",
            symbol: "hand.raised.shield",
            title: "See what a transaction really does before signing",
            story: "Check old ERC-20 token approvals across DeFi protocols over Tor and prepare a clean revoke transaction without browser extensions or local root certificates. Before you confirm with Touch ID or USB hardware, Cloak explains the action in plain English, flags unlimited approvals, and locks the exact review digest.",
            demoSteps: [
                "Click Scan Allowances to inspect active token approvals for CoW, Permit2, Uniswap, and Morpho over Tor.",
                "Spot any Unlimited approval badge and click Preview Revoke… to build an exact zero-allowance plan.",
                "Inspect the plain-English Clear-Signing sheet and simulation status before verifying with Touch ID.",
            ],
            honestyNote: "Live Tor allowance scan and local clear-signed revoke preview in 0.11.0-1188 Mac Beta; live broadcast and physical USB sign-off follow.",
            ctaLabel: "Open Allowances",
            target: .walletsAllowances
        ),
        TourRouteExample(
            id: "private-privacy-pools",
            sphere: .privateFunds,
            routeLabel: "Private → Privacy Pools",
            shortLabel: "Privacy Pools",
            symbol: "lock.shield",
            title: "Pay privately from earnings without linking your wallet",
            story: "When you or your agent earn ETH or USDC, Cloak shields funds into Privacy Pools v2 over Tor so your deposit address never links to where you pay next. You can withdraw to a 0x address or Tor-resolved .eth name, or reclaim directly to your original deposit address even if an ASP server goes offline.",
            demoSteps: [
                "Review and sign the local Private Funds Beta notice so keys stay on this Mac and never sync to iCloud.",
                "Select Deposit or Sync ASP to verify the runtime pack and download the bulk association set over Tor.",
                "Use Withdraw to send to a 0x address or .eth name, or Ragequit for an emergency public self-exit.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta (Base, Ethereum, Sepolia); experimental unaudited beta using BN254 proofs, while Zcash runs on testnet.",
            ctaLabel: "Open Privacy Pools",
            target: .privatePrivacyPools
        ),
        TourRouteExample(
            id: "work-bio",
            sphere: .work,
            routeLabel: "Work → Bio",
            shortLabel: "Bio",
            symbol: "atom",
            title: "Explore proteins locally on your Mac",
            story: "Inspect 3D protein conformations locally on Apple Silicon with BioEmu2-MLX and launch a local marimo notebook with network off, so unpublished sequences stay on your Mac. Let your personal agent propose notebook edits or literature summaries while you review every diff and disclosure check first.",
            demoSteps: [
                "Scrub the 3D protein backbone viewer and RMSD chart in Explore using reference structures or a local .pdb.",
                "Click Open BioEmu2 Notebook and Run to start an authenticated loopback session with network proxy off.",
                "Review any agent notebook diff or Molecule Lab airlock scan before committing or sharing anything.",
            ],
            honestyNote: "Live macOS-first in 0.11.0-1188 Beta for benign literature and conformation analysis; Molecule private files are encrypted, not zero-knowledge.",
            ctaLabel: "Open Bio",
            target: .workBio
        ),
        TourRouteExample(
            id: "work-taskmarket",
            sphere: .work,
            routeLabel: "Work → Taskmarket",
            shortLabel: "Taskmarket",
            symbol: "briefcase.fill",
            title: "Earn USDC with local agents while you hold the keys",
            story: "Let your local models and connected coding agents browse paid Taskmarket bounties, work in isolated workspaces, and check deliverables for secrets before anything goes out. You keep wallet keys in macOS Keychain, approve every claim or payout with Touch ID, and can route earnings into Private Funds over Tor.",
            demoSteps: [
                "Click Set Up Wallet… in the header to create a dedicated Base wallet and review the in-app terms.",
                "Browse Live Tasks, click Inspect Brief without claiming, and open Work in Isolated Cloak Chat.",
                "Use Stage Deliverable… to run local secret checks before approving any submission with Touch ID.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta and Windows/Linux 0.11.0-beta.1 under All modes; paused automatically in Local only or Anon only.",
            ctaLabel: "Open Taskmarket",
            target: .workTaskmarket
        ),
        TourRouteExample(
            id: "work-yukon",
            sphere: .work,
            routeLabel: "Work → Yukon",
            shortLabel: "Yukon",
            symbol: "mountain.2",
            title: "Run coding agents on Yukon without leaking keys",
            story: "Let Claude Code, Codex, OpenCode, or Pi tackle Yukon benchmarks through Cloak while your Privacy Shield, spend cap, and connection rules stay in charge. You inspect checkouts for secrets before submitting, track hypotheses against the frontier, and copy scrubbed notes without Cloak ever invoking the Yukon CLI.",
            demoSteps: [
                "Click Refresh challenges in Challenges and pick a public track such as labinius.fast or MLX.fast.",
                "Open Runs, pick your coding agent and lens, and click Copy guarded agent command to review before running.",
                "Click Inspect checkout… to scan local files offline, then compare pinned receipts in Submissions.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta with Windows/Linux UI merged on main; local timings stay labeled unverified and Cloak never auto-submits.",
            ctaLabel: "Open Yukon",
            target: .workYukon
        ),
        TourRouteExample(
            id: "work-arkhai-scm",
            sphere: .work,
            routeLabel: "Work → Arkhai SCM",
            shortLabel: "Arkhai SCM",
            symbol: "server.rack",
            title: "Shop GPU power with your agent, approve with Touch ID",
            story: "Check whether a workload fits on your Mac for $0 first, or paste messy GPU quotes to extract, scrub, and compare them locally without leaking private details. Let your coding agent propose bounded deals while you verify specs and walk through two-step Touch ID approval locally.",
            demoSteps: [
                "Pick a VRAM tier in Compute Intent Router and click Compare 4 Rails to test Mac vs. cloud options.",
                "Click Sample Slack Quotes and Extract & Scrub Locally to block prompt injections and leaked secrets.",
                "Stage a simulated deal, test Sample Spoofed GPU vs. Matching Probe, and inspect Hardware Truth verdicts.",
            ],
            honestyNote: "Live macOS-first local simulation in 0.11.0-1188 Beta; zero on-chain funds move until official Alkahest contracts are pinned.",
            ctaLabel: "Open Arkhai SCM",
            target: .workArkhaiSCM
        ),
        TourRouteExample(
            id: "work-poidh",
            sphere: .work,
            routeLabel: "Work → POIDH",
            shortLabel: "POIDH",
            symbol: "photo.badge.checkmark",
            title: "Verify a proof bounty and plan privately",
            story: "Browse Ethereum, Base, and Arbitrum photo bounties in Cloak, compare two side by side, and check the real v3 contract before spending time on a proof. When a bounty checks out, open an unsent brief in isolated local Chat so your AI maps what to capture without reading your private notes.",
            demoSteps: [
                "Click Load bounties (or paste a poidh.xyz link) to fetch recent v3 listings under All modes.",
                "Click Inspect or Pin two listings to Compare requirements side by side, then click Verify on chain.",
                "Click Open unsent brief in Chat to plan privately with local context excluded automatically.",
            ],
            honestyNote: "Live macOS-first read-only and zero-custody workspace in 0.11.0-1188 Beta; no signing, uploads, or automatic submissions occur.",
            ctaLabel: "Open POIDH",
            target: .workPOIDH
        ),
        TourRouteExample(
            id: "work-imd",
            sphere: .work,
            routeLabel: "Work → IMD",
            shortLabel: "IMD",
            symbol: "point.3.connected.trianglepath.dotted",
            title: "Draft a public AI brief without leaking private notes",
            story: "Draft a report, website, or research request for public IMD workers—yourself or with your coding agent—while Cloak checks it locally against your secrets, personal details, and saved notes. If anything private slips in, Cloak blocks the handoff before a byte leaves your Mac and only opens the site after you confirm.",
            demoSteps: [
                "Switch to Request, pick an output type, and paste a test brief containing an email or note line.",
                "Click Run Disclosure Check offline to see matched findings and confirm nothing was sent or signed.",
                "Remove the private text and re-run to unlock the confirmed Open on explorer.imd.fun… handoff.",
            ],
            honestyNote: "Live macOS-first public inspection and local disclosure checks in 0.11.0-1188 Beta; in-app paid checkout and local worker hosting are not shipped.",
            ctaLabel: "Open IMD",
            target: .workIMD
        ),
        TourRouteExample(
            id: "work-antseed",
            sphere: .work,
            routeLabel: "Work → Antseed",
            shortLabel: "Antseed",
            symbol: "leaf.fill",
            title: "Compare AI compute offers or share idle Mac power",
            story: "Compare live peer AI offers side by side for the exact size of your job before spending anything, or share an idle local model on your Mac with an Antseed Colony pool. Your security mode stays in charge, and one click hands the local model right back to Cloak Chat whenever you need your Mac.",
            demoSteps: [
                "Open Network under All modes to search live offers, pin up to 3 listings, and compare by Job cost.",
                "Click Review in Use to inspect a peer chat route without sending any prompt.",
                "Switch to Colony, test a Local Model, Start Sharing, or click Stop and Chat to reclaim your Mac.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta (read-only Network on Windows/Linux); Colony workers run outside Tor and earnings are estimates only.",
            ctaLabel: "Open Antseed",
            target: .workAntseed
        ),
        TourRouteExample(
            id: "work-malibu",
            sphere: .work,
            routeLabel: "Work → Malibu",
            shortLabel: "Malibu",
            symbol: "water.waves",
            title: "Run a Malibu Mac host or use Malibu safely in Cloak",
            story: "Check live Apple Silicon pool capacity, save your Malibu host invite in macOS Keychain, and inspect the host installer checksum and syntax before anything runs. You can also connect Malibu's cloud API once so Chat and coding agents route behind Privacy Shield and spend caps without holding your raw key.",
            demoSteps: [
                "Review the Protocol & Economics Honesty card and click Refresh on Live Network Pool.",
                "Save an invite key to Keychain or click Fetch & Inspect install.sh to verify checksum and bash -n syntax.",
                "Click Set Up Cloud API to keep your Malibu key in Keychain behind Cloak Incognito and Privacy Shield.",
            ],
            honestyNote: "Live macOS-only in 0.11.0-1188 Beta; Malibu serving hosts read plaintext prompts (no TEE) and stay blocked outside All modes.",
            ctaLabel: "Open Malibu",
            target: .workMalibu
        ),
        TourRouteExample(
            id: "work-pearl",
            sphere: .work,
            routeLabel: "Work → Pearl",
            shortLabel: "Pearl",
            symbol: "sparkles.rectangle.stack",
            title: "Let agents use Pearl while you hold the key and limits",
            story: "Store your prepaid USD Pearl API key once in macOS Keychain, lock in Global or EU residency and daily USD caps, and wire OpenCode, Aider, Continue, or Cline in one click with a local pass. Your coding agents stream live models while Privacy Shield catches leaks and risky tool calls wait for Touch ID.",
            demoSteps: [
                "Try Validate JSON Locally and Check Gate right away at $0 with the built-in sample schema and tool call.",
                "Save your Pearl API key to Keychain, pick Global or Enterprise EU, and click Refresh Models.",
                "Click Connect via Cloak beside your coding tool and lock your Daily Cap and Per-Request USD limits.",
            ],
            honestyNote: "Live macOS-first (Pearl v2) in 0.11.0-1188 Beta; prepaid USD direct cloud host (no TEE), and prompt retention is user-declared.",
            ctaLabel: "Open Pearl",
            target: .workPearl
        ),
        TourRouteExample(
            id: "work-darkbloom",
            sphere: .work,
            routeLabel: "Work → Darkbloom",
            shortLabel: "Darkbloom",
            symbol: "bolt.fill",
            title: "Use idle Mac power without slowing your work",
            story: "Serve open-weight models for your own apps on Apple Silicon, or earn from idle memory while Cloak enforces your RAM limit, battery, thermal, and quiet-hour rules. Your own prompts go first via Instant Handoff, and switching away from All modes or turning on Offline Session stops network earning immediately.",
            demoSteps: [
                "Check Apple Silicon and macOS 27+ readiness plus Apple Developer ID verification for the runtime.",
                "Set your Idle RAM limit and pause rules, then choose Off, My apps (local loopback), or Earn.",
                "Enable Instant Handoff so Connected Apps reuse the loaded model without duplicating memory.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta on Apple Silicon macOS 27+ only (shows Needs macOS 27 on macOS 26); coordinator is not requester E2EE.",
            ctaLabel: "Open Darkbloom",
            target: .workDarkbloom
        ),
        TourRouteExample(
            id: "regents-today",
            sphere: .regents,
            routeLabel: "Regents → Today",
            shortLabel: "Today",
            symbol: "crown",
            title: "Keep your Regents apps and agents in one place",
            story: "Open the Regents workspace to check Today, agent identities (SIWA), phone pairing, and connected Regents services without keeping raw keys or drafts scattered across browser tabs. Everything obeys your desktop security profile and stays read-only or offline whenever you tighten Connections.",
            demoSteps: [
                "Open Today for a single local overview of connected Regents products and workspace items.",
                "Switch between SIWA identities, Mobile pairing, and Regents services from the left sidebar.",
                "Toggle Local only or Offline Session anytime to pause online Regents products immediately.",
            ],
            honestyNote: "Live in 0.11.0-1188 Mac Beta and Windows/Linux 0.11.0-beta.1; online Regents services fail closed unless All modes is active.",
            ctaLabel: "Open Regents",
            target: .regentsToday
        ),
    ]
}
