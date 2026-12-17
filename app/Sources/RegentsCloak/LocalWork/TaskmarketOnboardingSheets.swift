import CloakChat
import CloakControl
import CloakSupervisor
import SwiftUI

/// In-app combined Taskmarket Terms of Service document (all 4 SHA-256 verified policies in one reader, with offline cache + upgrade notice).
struct CombinedLegalTosView: View {
    private enum LegalLineKind {
        case divider, h1(String), h2(String), h3(String), code(String), body(AttributedString, String)

        var searchText: String {
            switch self {
            case .divider: ""
            case .h1(let s), .h2(let s), .h3(let s), .code(let s), .body(_, let s): s
            }
        }
    }
    private struct ParsedLegalLine: Identifiable {
        let id: Int
        let kind: LegalLineKind
    }

    @Bindable var store: TaskmarketStore
    var showAcceptControls = true
    var onExternalURL: ((URL) -> Void)? = nil
    @State private var selectedSectionKey = "__all__"
    @State private var parsedLines: [ParsedLegalLine] = []
    @State private var filterQuery = ""

    private var activeMarkdown: String {
        guard let doc = store.combinedLegalDoc else { return "" }
        return selectedSectionKey == "__all__"
            ? doc.combinedMarkdown
            : (doc.sections.first(where: { $0.key == selectedSectionKey })?.markdown ?? doc.combinedMarkdown)
    }
    private var cacheKey: String {
        "\(store.combinedLegalDoc?.bundleDigest ?? "")|\(store.combinedLegalDoc?.combinedMarkdown.count ?? 0)|\(selectedSectionKey)"
    }

    var body: some View {
        let st = store.legalStatus, doc = store.combinedLegalDoc, isDraft = (doc?.isDraftNotRequired == true) || (st?.isDraftNotRequired == true)
        let version = TaskmarketHelpers.nonEmpty(doc?.bundleVersion) ?? TaskmarketHelpers.nonEmpty(st?.currentBundleVersion)
        let digest = TaskmarketHelpers.nonEmpty(doc?.bundleDigest) ?? TaskmarketHelpers.nonEmpty(st?.currentBundleDigest) ?? "—"
        let sections = doc?.sections ?? [], allVerified = !sections.isEmpty && sections.allSatisfy(\.sha256Verified)
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(alignment: .top, trailingWrap: .trailing) {
                TMFlowLayout(spacing: 6) {
                    if let version {
                        Text(verbatim: "Version \(version)")
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .help(version)
                    }
                    if isDraft {
                        CalmStatusLabel("Draft · Counsel Review", .off, sep: version != nil)
                    } else if st?.accepted == true {
                        CalmStatusLabel("Accepted", .ready, sep: version != nil)
                    } else {
                        CalmStatusLabel("Signature Required", .attention, sep: version != nil)
                    }
                    if allVerified {
                        CalmStatusLabel("SHA-256 Verified", .ready, symbol: "checkmark.shield", sep: true)
                    }
                    if doc?.fromCache == true {
                        CalmStatusLabel("Offline Cache", .off, sep: true)
                    }
                }
            } trailing: {
                if store.loadingLegalDoc { ProgressView().controlSize(.small).fixedSize() }
                else { Button("Refresh") { Task { await store.loadLegalStatus(); await store.loadCombinedLegalDocument() } }.controlSize(.small).disabled(store.isBusy).fixedSize() }
            }
            if doc?.versionChangedSinceCache == true || doc?.enforcementActivatedSinceCache == true || st?.versionChanged == true || st?.enforcementActivated == true {
                Label { Text(verbatim: "Taskmarket updated its legal bundle to \(version ?? "—")\(doc?.enforcementEnabled == true || st?.isEnforcementEnabled == true ? " and activated signing enforcement" : ""). Review the updated terms below.") } icon: { Image(systemName: "bell.badge.fill") }
                    .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true).padding(10).frame(maxWidth: .infinity, alignment: .leading).background(Color.orange.opacity(0.10), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            if isDraft {
                Label { Text(verbatim: "Preview Draft — Taskmarket is finalizing counsel review on \(version ?? "—"). Signing is not required yet and activates automatically once published.") } icon: { Image(systemName: "info.circle.fill") }
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(10).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            if !sections.isEmpty {
                let picker = Picker("Policy Section", selection: $selectedSectionKey) {
                    Text("All (\(TaskmarketHelpers.formatCount(sections.count)))").monospacedDigit().tag("__all__")
                    ForEach(sections) { Text(shortTitle($0.title)).tag($0.key) }
                }
                let menuPicker = HStack(spacing: 8) {
                    Text("Section").font(.caption).foregroundStyle(.secondary)
                    picker.pickerStyle(.menu).labelsHidden()
                    Spacer(minLength: 0)
                }
                if sections.count <= 4 {
                    ViewThatFits(in: .horizontal) {
                        picker.pickerStyle(.segmented).labelsHidden().fixedSize(horizontal: true, vertical: false)
                        menuPicker
                    }
                } else {
                    menuPicker
                }
            }
            if store.loadingLegalDoc && doc == nil {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Fetching & SHA-256 verifying legal documents…").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }.frame(maxWidth: .infinity, minHeight: 160)
            } else if let doc, !doc.combinedMarkdown.isEmpty {
                let q = filterQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                let shownLines = q.isEmpty ? parsedLines : parsedLines.filter { $0.kind.searchText.lowercased().contains(q) }
                TaskmarketInlineFilterBar(
                    prompt: "Filter legal terms",
                    query: $filterQuery,
                    shownCount: shownLines.count,
                    totalCount: parsedLines.count
                )
                if shownLines.isEmpty && !parsedLines.isEmpty {
                    TaskmarketEmptyFilterRow(message: "No legal terms lines match this filter.") { filterQuery = "" }
                } else {
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 8) {
                            ForEach(shownLines) { item in legalLineView(item.kind) }
                        }
                        .padding(14)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(minHeight: 180, maxHeight: 340)
                    .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
                    .textSelection(.enabled)
                    .environment(\.openURL, OpenURLAction { url in
                        if let onExternalURL, let safe = TaskmarketHelpers.safeHttpsURL(url.absoluteString) { onExternalURL(safe) }
                        return .handled
                    })
                }
            } else {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Combined Terms of Service unavailable while offline (no cached SHA-256 bundle yet).").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if let st, !st.policies.isEmpty {
                        Text("Includes: " + st.policies.map(\.key).joined(separator: " · ")).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }.padding(12).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            Text(verbatim: "Bundle digest: \(digest)").font(.caption2.monospaced()).foregroundStyle(.tertiary).lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).textSelection(.enabled).help(digest)
            if showAcceptControls && !isDraft {
                Toggle(isOn: $store.legalHumanConfirmed) {
                    Text(doc?.acceptanceStatement ?? st?.acceptanceStatement ?? "I have read and agree to the combined Taskmarket Terms of Service, Acceptable Use Policy, Risk Disclosure, and Privacy Policy.")
                        .font(.callout).fixedSize(horizontal: false, vertical: true)
                }.toggleStyle(.checkbox)
            }
        }
        .onAppear { rebuildParsedLines() }
        .onChange(of: cacheKey) { _, _ in rebuildParsedLines() }
    }

    @ViewBuilder
    private func legalLineView(_ kind: LegalLineKind) -> some View {
        switch kind {
        case .divider: Divider().padding(.vertical, 4)
        case .h1(let s): Text(verbatim: s).font(.title3.weight(.semibold)).fixedSize(horizontal: false, vertical: true).padding(.top, 6)
        case .h2(let s): Text(verbatim: s).font(.headline).fixedSize(horizontal: false, vertical: true).padding(.top, 4)
        case .h3(let s):
            Text(verbatim: s)
                .font(.subheadline.weight(.semibold))
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 2)
        case .code(let s):
            Text(verbatim: s).font(.caption.monospaced()).foregroundStyle(.secondary)
                .environment(\.layoutDirection, .leftToRight).fixedSize(horizontal: false, vertical: true)
        case .body(let attr, _):
            Text(attr)
                .font(.callout)
                .foregroundStyle(.primary.opacity(0.90))
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func rebuildParsedLines() {
        if selectedSectionKey != "__all__", !(store.combinedLegalDoc?.sections.contains(where: { $0.key == selectedSectionKey }) ?? false) {
            selectedSectionKey = "__all__"
        }
        let raw = activeMarkdown
        guard !raw.isEmpty else { parsedLines = []; return }
        var out: [ParsedLegalLine] = []
        var inFence = false
        let lines = raw.components(separatedBy: .newlines)
        out.reserveCapacity(lines.count)
        for (idx, line) in lines.enumerated() {
            let t = line.trimmingCharacters(in: .whitespaces)
            if t.hasPrefix("```") { inFence.toggle(); continue }
            if inFence { out.append(.init(id: idx, kind: .code(line))); continue }
            if t == "---" { out.append(.init(id: idx, kind: .divider)) }
            else if t.hasPrefix("# ") { out.append(.init(id: idx, kind: .h1(String(t.dropFirst(2))))) }
            else if t.hasPrefix("## ") { out.append(.init(id: idx, kind: .h2(String(t.dropFirst(3))))) }
            else if t.hasPrefix("### ") { out.append(.init(id: idx, kind: .h3(String(t.dropFirst(4))))) }
            else if t.hasPrefix("#### ") { out.append(.init(id: idx, kind: .h3(String(t.dropFirst(5))))) }
            else if !t.isEmpty {
                let cleaned = (t.hasPrefix("- ") || t.hasPrefix("* ")) ? "• " + t.dropFirst(2) : t
                let attr = (try? AttributedString(markdown: cleaned, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(cleaned)
                out.append(.init(id: idx, kind: .body(attr, cleaned)))
            }
        }
        parsedLines = out
    }

    private func shortTitle(_ raw: String) -> String { let l = raw.lowercased(); return l.contains("term") ? "Terms" : l.contains("privacy") ? "Privacy" : l.contains("risk") ? "Risks" : l.contains("accept") ? "Acceptable Use" : raw }
}

/// Single-modal First-Time Taskmarket Setup Tour: Welcome & Work↔Cloud↔Private flow → Base Wallet → Network & Enable → Combined Legal ToS.
struct TaskmarketTourSheet: View {
    @Bindable var store: TaskmarketStore; var onExternalURL: ((URL) -> Void)? = nil; @State private var step = 0; @State private var showKeyImport = false
    @ScaledMetric(relativeTo: .title3) private var tourIconWidth: CGFloat = 24
    private let stepTitles = ["Welcome", "Base Wallet", "Network", "Legal Terms"]
    private var tourBusyOrDirty: Bool { store.isBusy || !store.importKeyHex.isEmpty }

    var body: some View {
        let isDraftOrAccepted = (store.combinedLegalDoc?.isDraftNotRequired == true) || (store.legalStatus?.isDraftNotRequired == true) || store.legalAccepted
        let signDisabledReason: String? = store.isBusy ? "Signing legal terms…"
            : (!store.vaultWalletSealed ? "Create or select a Base wallet in Step 2 first."
            : (!store.legalHumanConfirmed ? "Check the agreement box above first." : nil))
        ActionSheetChrome(
            title: "Set Up Taskmarket",
            subtitle: "Step \(step + 1) of \(stepTitles.count) · \(stepTitles[step])",
            symbol: "briefcase.fill",
            width: 640,
            minWidth: 320,
            minHeight: 420,
            height: 610,
            onDismissRequest: {
                if !tourBusyOrDirty {
                    store.finishOnboardingOrLegalSheet(completed: false)
                }
            }
        ) {
            VStack(spacing: 0) {
                AdaptiveSegmentedPicker(title: "Setup Step", selection: $step, fixedSegmented: false) {
                    ForEach(stepTitles.indices, id: \.self) { idx in
                        Text("\(idx + 1). \(stepTitles[idx])").monospacedDigit().tag(idx)
                    }
                }
                .controlSize(.small)
                .disabled(store.isBusy)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 20).padding(.vertical, 10)
                Divider()
                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        if let err = store.errorText, !err.isEmpty { InlineNoticeBanner(err, tone: .blocked) }
                        switch step {
                        case 0: welcomeStep
                        case 1: walletStep
                        case 2: networkStep
                        default:
                            if !isDraftOrAccepted && !store.vaultWalletSealed {
                                InlineNoticeBanner("Create or select a Base wallet in Step 2 before signing legal terms.", tone: .attention)
                            }
                            CombinedLegalTosView(store: store, showAcceptControls: true, onExternalURL: onExternalURL)
                        }
                    }.padding(20).frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        } footer: {
            let skipBtn = Button("Skip") {
                store.markTourCompleted()
                store.finishOnboardingOrLegalSheet(completed: false)
            }
            .controlSize(.small)
            .disabled(store.isBusy)
            .fixedSize()
            let backBtn = Button("Back") { step -= 1 }.disabled(store.isBusy).fixedSize()
            let primaryBtn = Group {
                if step < stepTitles.count - 1 {
                    Button("Continue") { step += 1 }.buttonStyle(.cloakProminent).keyboardShortcut(.defaultAction).fixedSize()
                } else if isDraftOrAccepted {
                    Button("Finish Setup") {
                        store.markTourCompleted()
                        store.finishOnboardingOrLegalSheet(completed: true)
                    }
                    .buttonStyle(.cloakProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(store.isBusy)
                    .fixedSize()
                } else {
                    Button("Sign & Finish") { Task { await store.acceptLegalBundle(); if store.legalAccepted { store.markTourCompleted() } } }
                        .buttonStyle(.cloakProminent).disabled(signDisabledReason != nil).tip(signDisabledReason ?? "Sign and accept Taskmarket legal terms.").fixedSize()
                }
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    skipBtn
                    if store.isBusy { ProgressView().controlSize(.small) }
                    Spacer(minLength: 4)
                    if step > 0 { backBtn }
                    primaryBtn
                }
                TMFlowLayout(spacing: 8) {
                    skipBtn
                    if store.isBusy { ProgressView().controlSize(.small) }
                    if step > 0 { backBtn }
                    primaryBtn
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .modalEditingGuard(tourBusyOrDirty)
        .onDisappear { store.importKeyHex = "" }
        .task { await store.discoverExistingCloakBaseWallets(); if store.legalStatus == nil { await store.loadLegalStatusQuietly() }; if store.combinedLegalDoc == nil { await store.loadCombinedLegalDocument() } }
    }
    private var welcomeStep: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Earn USDC on Base locally — connected across Cloak").font(.title3.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
            Text("Complete supervised agent tasks with your $0 local models, keep keys sealed in macOS Keychain, and route earnings anywhere in Cloak:").font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            tourCard("arrow.triangle.2.circlepath.circle.fill", .blue, "Share a Wallet with Cloud AI", "Designate an existing Venice, Surplus, or OpenGradient Base wallet so Taskmarket earnings pay for Cloud inference directly — zero transfers.")
            tourCard("lock.shield.fill", .green, "Deposit Earnings into Private Funds (2 Steps, Tor)", "Step 1 moves Base USDC or ETH to your Private Funds 0x staging address over Tor (public). Step 2 shields into Privacy Pools v2 (Base) or RAILGUN (Ethereum) — required for privacy.")
            tourCard("touchid", .orange, "Supervised by Default", "Local agent harnesses (Claude Code, Codex, OpenCode, Goose, Hermes) can browse, stage, and propose — never sign or move funds without your Touch ID approval.")
        }
    }
    private var walletStep: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let addr = store.walletAddr, store.vaultWalletSealed {
                AdaptiveSplitRow(alignment: .top, trailingWrap: .trailing) {
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).padding(.top, 2)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Base Wallet Ready").font(.subheadline.weight(.semibold))
                            HStack(spacing: 4) {
                                Text(verbatim: addr).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).textSelection(.enabled).help(addr)
                                CopyButton(side: 20, text: addr)
                            }
                        }.frame(minWidth: 0, alignment: .leading)
                    }
                } trailing: {
                    CalmStatusLabel(store.snap?.walletStatus?.secretBacking ?? "Keychain", .ready)
                }.padding(12).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            } else {
                Text("Choose a Base wallet for Taskmarket").font(.headline).fixedSize(horizontal: false, vertical: true)
                Text("Create a fresh dedicated wallet, designate an existing Cloak Cloud wallet so earnings immediately fund Cloud AI, or import an external Base key.").font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            TMFlowLayout(spacing: 8) {
                Button(store.vaultWalletSealed ? "Wallet Created" : "Create Dedicated Base Wallet") {
                    Task { await store.createDedicatedWallet() }
                }
                    .buttonStyle(.cloakProminent).lineLimit(1).minimumScaleFactor(0.85).disabled(store.vaultWalletSealed || store.isBusy)
                Button(showKeyImport ? "Hide Key Import" : "Import External Base Key…") { showKeyImport.toggle() }
                    .lineLimit(1).minimumScaleFactor(0.85).disabled(store.isBusy)
            }
            if !store.existingCloakBaseWallets.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Or designate an existing Cloak Cloud wallet (shared Base address)").font(.caption.weight(.semibold)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Text("Privacy note: sharing a Cloud wallet links Taskmarket payouts and Cloud top-ups on-chain. Create a dedicated wallet to keep them separate.").font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    ForEach(store.existingCloakBaseWallets) { cand in
                        let isActive = store.walletAddr?.caseInsensitiveCompare(cand.address) == .orderedSame
                        AdaptiveSplitRow(trailingWrap: .trailing) {
                            VStack(alignment: .leading, spacing: 2) {
                                TMFlowLayout(spacing: 5) {
                                    Text(verbatim: cand.label)
                                        .font(.callout.weight(.medium))
                                        .lineLimit(1)
                                        .truncationMode(.tail)
                                        .help(cand.label)
                                    if let err = cand.rpcError, !err.isEmpty {
                                        Text("·").font(.caption).foregroundStyle(.tertiary)
                                        Text("Balance unavailable").font(.caption).foregroundStyle(.secondary).help(err)
                                    } else if let micro = cand.stableMicroUsd {
                                        Text("·").font(.caption).foregroundStyle(.tertiary)
                                        Text(verbatim: "\(TaskmarketHelpers.formatMicro(micro)) USDC")
                                            .font(.caption.monospacedDigit())
                                            .foregroundStyle(.secondary)
                                        if micro > 0 {
                                            Text("·").font(.caption).foregroundStyle(.tertiary)
                                            Text("Funded")
                                                .font(.caption.weight(.medium))
                                                .foregroundStyle(.green)
                                        }
                                    }
                                }
                                Text(verbatim: cand.address).font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, .leftToRight).textSelection(.enabled).help(cand.address)
                            }.frame(minWidth: 0, alignment: .leading)
                        } trailing: {
                            if isActive {
                                CalmStatusLabel("Selected", .ready, truncatable: false)
                            } else {
                                Button("Use This Wallet") {
                                    Task { await store.reuseExistingCloakBaseWallet(cand) }
                                }
                                .controlSize(.small)
                                .disabled(store.isBusy)
                                .fixedSize()
                            }
                        }.padding(10).background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    }
                }
            }
            if case .ready(let opened) = ShieldedWallet.shared.phase, let pub = opened.publicAddress {
                HStack(alignment: .top, spacing: 8) { Image(systemName: "lock.shield").foregroundStyle(.secondary).padding(.top, 1); Text("Private Funds detected (\(ShieldedWalletAddress.short(pub))). Cloak keeps your public Taskmarket identity separate from your Private seed, and guides you through a 2-step deposit (public staging transfer → shield into pool).").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }.padding(10).background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            if showKeyImport {
                AdaptiveSplitRow(leadingMinWidth: 160, trailingWrap: .trailing) {
                    SecureField("Base private key", text: $store.importKeyHex, prompt: Text("0x… 64-hex private key")).labelsHidden().font(.caption.monospaced()).textFieldStyle(.roundedBorder).environment(\.layoutDirection, .leftToRight)
                } trailing: {
                    Button("Import & Seal") { Task { await store.importDedicatedWallet() } }.buttonStyle(.cloakProminent).controlSize(.small).disabled(TaskmarketHelpers.nonEmpty(store.importKeyHex) == nil || store.isBusy).fixedSize()
                }
            }
        }
    }
    private var networkStep: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Network & Activation").font(.headline)
            if store.isOfflineSessionActive {
                AdaptiveSplitRow(alignment: .top, spacing: 10, trailingWrap: .trailing) {
                    Label("Offline Session is active — network tasks and market sync are paused.", systemImage: "wifi.slash")
                        .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    Button("End Offline Session") { Task { await store.endOfflineSessionAndSync() } }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                }.padding(10).background(Color.orange.opacity(0.10), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            } else if store.settings.effectiveSecurityProfile != .privateCloud {
                AdaptiveSplitRow(alignment: .top, spacing: 10, trailingWrap: .trailing) {
                    Label("Taskmarket requires All modes in Settings → General (currently \(store.settings.effectiveSecurityProfile.title)).", systemImage: "exclamationmark.triangle.fill")
                        .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    Button("Open Settings") { AppDelegate.current?.showSettings(on: .general) }.controlSize(.small).fixedSize()
                }.padding(10).background(Color.orange.opacity(0.10), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            SubtitledSwitchRow(
                title: "Enable Taskmarket",
                subtitle: "Allows supervised claims, bids, posting, and local agent MCP tool proposals.",
                isOn: Binding(
                    get: { store.snap?.config.enabled == true },
                    set: { v in Task { await store.patchConfig(enabled: v) } }
                ),
                mediumTitle: true
            )
            .disabled(store.isBusy)
            Divider()
            let activeNet = TaskmarketNetwork(rawValue: store.activeChainID) ?? .base
            VStack(alignment: .leading, spacing: 6) {
                AdaptiveSplitRow(alignment: .center, spacing: 10, verticalSpacing: 6, trailingWrap: .leading) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Taskmarket Network").font(.callout.weight(.medium))
                        Text("Choose Base Mainnet (live USDC), Tempo Mainnet (OUSD MPP), or a testnet for experiments.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                } trailing: {
                    Picker("Network", selection: Binding(
                        get: { activeNet },
                        set: { net in Task { await store.switchNetwork(to: net) } }
                    )) {
                        ForEach(TaskmarketNetwork.allCases) { net in
                            Text(net.displayLabel).tag(net)
                        }
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .disabled(store.isBusy)
                }
            }
        }
    }
    private func tourCard(_ symbol: String, _ tint: Color, _ title: String, _ detail: String) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: symbol).font(.title3).foregroundStyle(tint).frame(width: tourIconWidth).padding(.top, 1)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.callout.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
                Text(detail).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }.padding(10).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }
}
