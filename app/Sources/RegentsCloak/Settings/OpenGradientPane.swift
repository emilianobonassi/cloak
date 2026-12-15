import AppKit
import CloakChat
import CloakControl
import SwiftUI

struct OpenGradientPane: View {
    @Bindable var og: OpenGradientMode
    let settings: AppSettings
    var previewTab: Int? = nil

    @State private var tab = 0
    @State private var apiKeyDraft = ""
    @FocusState private var apiKeyFocused: Bool
    @State private var pcrPinDraft = ""
    @State private var opgCapDraft = "2.0"
    @State private var selectedModel = "anthropic/claude-haiku-4-5"
    @State private var promptDraft = ""
    @State private var teeQuery = ""
    @State private var shownTees = 20
    @State private var shownReceipts = 20
    @State private var showExistingWallet = false
    @State private var showWalletTerms = false

    private static let maxPromptChars = 32_000

    private var opgCapError: String? { OpenGradientMode.validateOpgCap(opgCapDraft) }
    private var pcrPinError: String? {
        let t = pcrPinDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return nil }
        return t.wholeMatch(of: /^0[xX][0-9a-fA-F]{64}$/) == nil ? "PCR hash must be 0x followed by 64 hex characters." : nil
    }
    private var shownTab: Int { previewTab ?? tab }
    private var profileAllowed: Bool { settings.effectiveSecurityProfile == .privateCloud }
    private var torBlocked: Bool { settings.tokenTor && Launch.supervisor.torSocket == nil }
    private var filteredTees: [OpenGradientTeeSummaryDTO] {
        let q = teeQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return q.isEmpty ? og.activeTees : og.activeTees.filter { $0.endpoint.lowercased().contains(q) || $0.teeId.lowercased().contains(q) || $0.pcrHash.lowercased().contains(q) || $0.paymentAddress.lowercased().contains(q) }
    }

    var body: some View {
        Section {
            HStack(spacing: 10) {
                CloudProviderLogo(provider: .openGradient, size: 20).frame(width: 32, height: 32).background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                VStack(alignment: .leading, spacing: 2) {
                    Text("OpenGradient").font(.headline)
                    Text("Confidential OHTTP (no wallet) & Direct Base $OPG x402 · Registry-attested AWS Nitro TEEs").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(); Button("Doctor") { og.runDoctor() }.controlSize(.small).disabled(og.busyMessage != nil || torBlocked || !profileAllowed)
            }
            let trackBinding = Binding(get: { shownTab }, set: { tab = $0 })
            AdaptiveSegmentedPicker(title: "Track", selection: trackBinding, labelsHidden: false, fixedSegmented: false) {
                Text("OHTTP").tag(0); Text("$OPG x402").tag(1); Text("Receipts").tag(2)
            }
        }.onAppear { if pcrPinDraft.isEmpty, let pin = og.status?.expectedPcrHash { pcrPinDraft = pin } }
        .onDisappear { og.cancelCliAuth(clearSummary: false) }
        .onChange(of: settings.effectiveSecurityProfile) { _, next in
            if next != .privateCloud { og.cancelCliAuth(clearSummary: false) }
            og.refreshStatus()
        }
        .cloakExternalBrowserSheet($og.pendingCliAuthURL) { og.startCliAuthPolling(for: $0) }
        .sheet(isPresented: $showWalletTerms) {
            WalletTermsGateView(settings: settings)
                .frame(minWidth: 320, idealWidth: 640, maxWidth: 680, minHeight: 420, idealHeight: 580)
        }

        if let notice = og.status?.profileNotice {
            Section { InlineNoticeBanner(notice, tone: .attention) }
        }
        if torBlocked { Section { InlineStartTorBanner(message: "OpenGradient requires Tor while Tor routing is enabled.", settings: settings) } }
        if let busy = og.busyMessage {
            Section {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(verbatim: busy)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        if let err = og.errorMessage {
            Section { InlineNoticeBanner(err, tone: .attention, onDismiss: { og.errorMessage = nil }) }
        }
        if let summary = og.doctorSummary {
            Section("OpenGradient Status") {
                ScrollView { Text(verbatim: summary).font(.caption.monospaced()).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled).fixedSize(horizontal: false, vertical: true) }.frame(maxHeight: 130)
                HStack(spacing: 8) { CopyActionButton("Copy", text: summary).controlSize(.small); Button("Dismiss") { og.doctorSummary = nil }.controlSize(.small) }
            }
        }
        if shownTab == 0 { privateOhttpSections } else if shownTab == 1 { verifiedX402Sections } else { receiptsAndEnclavesSections }
        if let res = og.lastResult {
            Section("Latest Verified Reply") {
                ScrollView { Text(verbatim: res.text).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled) }.frame(maxHeight: 220)
                LabeledContent("Verified Locally", value: res.receipt.verifiedLocally ? "RSA-PSS-SHA256 Verified" : "Unverified")
                CopyableMonoRow(label: "TEE Enclave", value: res.receipt.teeId); CopyableMonoRow(label: "PCR Measurement", value: res.receipt.pcrHash)
                if let sm = res.receipt.settlementMode { LabeledContent("Settlement Mode", value: sm) }
                if let tx = res.receipt.paymentTxHash { CopyableMonoRow(label: "Base $OPG Payment Tx", value: tx) }
                if let stx = res.receipt.settlementTxHash { CopyableMonoRow(label: "Settlement Tx", value: stx) }
            }
        }
    }

    @ViewBuilder private var privateOhttpSections: some View {
        Section("Track 1 · OpenGradient Private (Confidential OHTTP · No Wallet)") {
            Text("HPKE-encrypts your prompt client-side to an on-chain registered TEE (`DHKEM-X25519 + ChaCha20-Poly1305`) and verifies the enclave's RSA-PSS signature locally before releasing plaintext. Relay sees account/IP + ciphertext only; commercial upstream LLM providers (OpenAI, Anthropic, Google, xAI) still receive plaintext from the proxy enclave.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            LabeledContent("Auth Status", value: authStatusLabel(og.status?.authKind))
            if let email = og.status?.accountEmail, !email.isEmpty {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Account").font(.caption).foregroundStyle(.secondary)
                    CopyableAddressRow(value: email, copyTitle: "Copy account email")
                }
            }
            VStack(alignment: .leading, spacing: 3) {
                Text("OHTTP Relay").font(.caption).foregroundStyle(.secondary)
                CopyableAddressRow(value: og.status?.relayUrl ?? "https://chat-api.memchat.io/api/v1/developer/ohttp", copyTitle: "Copy OHTTP relay URL")
            }
            let keyField = SecureField("Developer API Key", text: $apiKeyDraft, prompt: Text("Paste key (df_sk_…)")).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading).focused($apiKeyFocused)
                .onSubmit { guard og.busyMessage == nil, !apiKeyDraft.trimmingCharacters(in: .whitespaces).isEmpty else { return }; og.saveApiKey(apiKeyDraft); apiKeyDraft = "" }
            let saveBtn = Button("Save Key") { og.saveApiKey(apiKeyDraft); apiKeyDraft = "" }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(og.busyMessage != nil || apiKeyDraft.trimmingCharacters(in: .whitespaces).isEmpty)
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 8) {
                Text("Developer API Key").fixedSize().onTapGesture { apiKeyFocused = true }
            } trailing: {
                HStack(spacing: 8) {
                    keyField.frame(minWidth: 140, maxWidth: 220)
                    saveBtn
                }
            }
            if og.status?.authKind == "refreshUncertain" {
                InlineNoticeBanner("Your OpenGradient session was interrupted during refresh. Sign in again or disconnect to reset.", tone: .attention)
            }
            TMFlowLayout(spacing: 8) {
                Button { og.openBrowserCliAuth() } label: {
                    HStack(spacing: 4) { Text("Sign in on Web"); Image(systemName: "arrow.up.right").font(.caption2).accessibilityHidden(true) }
                }.controlSize(.small).fixedSize().disabled(og.busyMessage != nil || !profileAllowed)
                if og.cliAuthPolling { Button("Cancel Sign-In") { og.cancelCliAuth() }.controlSize(.small).fixedSize() }
                if og.hasPrivateSession { Button("Disconnect", role: .destructive) { og.disconnectPrivate() }.controlSize(.small).fixedSize().disabled(og.busyMessage != nil) }
            }
        }
        Section("Test Verified OHTTP Prompt") { modelAndPromptControls(verifiedX402: false) }
    }

    @ViewBuilder private var verifiedX402Sections: some View {
        Section("Track 2 · OpenGradient Verified (Direct Base $OPG x402)") {
            Text("Connects directly to an on-chain registered TEE with strict X.509 DER TLS certificate pinning, pays `$OPG` on Base via bounded Permit2 x402 from a dedicated isolated wallet, and verifies RSA-PSS locally.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            if !settings.walletTermsAccepted {
                VStack(alignment: .leading, spacing: 6) {
                    Label("Accept Beta Wallet Terms to create or spend from an isolated OpenGradient Base $OPG wallet.", systemImage: "exclamationmark.shield")
                        .font(.callout).foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                    Button("Review Beta Wallet Terms…") { showWalletTerms = true }
                        .buttonStyle(.cloakProminent).controlSize(.small)
                }
            } else {
                if og.status?.paymentUncertainPending == true {
                    VStack(alignment: .leading, spacing: 6) {
                        Label("Previous Base $OPG x402 payment status is pending reconciliation. Verify your Base $OPG balance before clearing this guard so Cloak never double-signs an ambiguous charge.", systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                        Button("I Checked My Balance — Clear Guard") { og.clearPaymentGuard() }.controlSize(.small).disabled(og.busyMessage != nil)
                    }
                }
                if let addr = og.walletAddress {
                    CopyableMonoRow(label: "Isolated Base Wallet", value: addr)
                    HStack(spacing: 8) { ExportPrivateKeyButton(title: "OpenGradient Wallet", address: addr, loadKey: { try OpenGradientWalletKeychain.key() }); Spacer(minLength: 0) }
                    if let w = og.opgWallet {
                        LabeledContent("$OPG Balance") { Text(verbatim: w.opgBalanceDisplay).monospacedDigit() }
                        let allowance = formatPermit2Allowance(w.permit2AllowanceDisplay)
                        if allowance.isUnlimited { CopyableMonoRow(label: "Permit2 Allowance", value: w.permit2AllowanceDisplay, display: "Unlimited", tooltip: "Raw allowance: \(w.permit2AllowanceDisplay) OPG") }
                        else { LabeledContent("Permit2 Allowance") { Text(verbatim: allowance.display).monospacedDigit() } }
                        LabeledContent("Base ETH Gas", value: w.hasMinimumGas ? "Ready" : "Low ETH for Permit2 gas")
                    }
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 8) {
                            Text("Bounded $OPG cap:").font(.caption).foregroundStyle(.secondary)
                            TextField("2.0", text: $opgCapDraft, prompt: Text("2.0")).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading).frame(minWidth: 90, maxWidth: 130)
                            Spacer(minLength: 0)
                        }
                        if let capErr = opgCapError { Text(capErr).font(.caption).foregroundStyle(.red) }
                        let baseBlocked = AppSettings.spendPolicy(in: .standard).enabled && !AppSettings.spendPolicy(in: .standard).allowedNetworks.contains(.base)
                        let lowGas = og.opgWallet?.hasMinimumGas == false
                        let permit2BlockTip: String? = !profileAllowed ? settings.effectiveSecurityProfile.refusalMessage(for: "OpenGradient")
                            : (torBlocked ? "Start Tor or disable Tor routing first."
                                : (baseBlocked ? "Base is disabled in Spend Guardrails."
                                    : (lowGas ? "Add ~$0.01 Base ETH to this OpenGradient wallet for Permit2 gas." : nil)))
                        TMFlowLayout(spacing: 8) {
                            Button("Approve Permit2 Cap") { og.approvePermit2(opgCap: opgCapDraft.trimmingCharacters(in: .whitespacesAndNewlines)) }
                                .controlSize(.small).fixedSize()
                                .disabled(og.busyMessage != nil || permit2BlockTip != nil || opgCapError != nil || og.status?.paymentUncertainPending == true)
                                .tip(permit2BlockTip ?? "Approve a bounded $OPG Permit2 cap.")
                            if let w = og.opgWallet, w.permit2AllowanceWei != "0" {
                                Button("Revoke", role: .destructive) { og.approvePermit2(opgCap: "0") }
                                    .controlSize(.small).fixedSize()
                                    .disabled(og.busyMessage != nil || permit2BlockTip != nil || og.status?.paymentUncertainPending == true)
                                    .tip(permit2BlockTip ?? "Revoke $OPG Permit2 allowance (set to 0).")
                            }
                            Button("Refresh Balances") { og.refreshOpgWalletStatus() }
                                .controlSize(.small).fixedSize()
                                .disabled(og.busyMessage != nil || torBlocked || !profileAllowed)
                        }
                    }
                } else {
                    TMFlowLayout(spacing: 8) {
                        Button("Create Isolated OpenGradient Base Wallet") { og.createIsolatedBaseWallet() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(og.busyMessage != nil)
                        Button("Use Existing…") { showExistingWallet = true }.controlSize(.small).fixedSize().disabled(og.busyMessage != nil)
                    }.sheet(isPresented: $showExistingWallet) {
                        ExistingWalletSheet(targetName: "OpenGradient", excludeSlot: "OpenGradient", onImportHex: { try await og.importWallet(privateKeyHex: $0) }, onImportData: { try await og.importWallet(keyData: $0) })
                    }
                }
            }
            Picker("Proof Settlement Mode", selection: Binding(
                get: { og.status?.settlementMode ?? "private" },
                set: { og.setSettlementMode($0) }
            )) {
                Text("Private (default)").tag("private")
                Text("Batch hashed").tag("batchHashed")
            }
            Text((og.status?.settlementMode ?? "private") == "private"
                ? "Private mode settles Base $OPG payment only without publishing prompt or reply hashes on-chain."
                : "Batch hashed mode publishes Merkle proof hashes and enclave signatures on-chain.")
                .font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
        Section("Test Verified $OPG x402 Prompt") {
            modelAndPromptControls(verifiedX402: true)
        }
    }

    @ViewBuilder private var receiptsAndEnclavesSections: some View {
        Section("Optional Enclave PCR Pinning") {
            Text("Leave blank to accept any active enclave from `TEERegistry`. Pin a 32-byte AWS Nitro `pcrHash` to refuse any enclave whose code measurement differs.")
                .font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            let pcrField = TextField("0x… 64-hex PCR hash (optional)", text: $pcrPinDraft, prompt: Text("0x… 64-hex PCR hash (optional)")).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading)
            let pcrBtns = HStack(spacing: 6) {
                Button("Save Pin") { og.savePcrPin(pcrPinDraft) }.controlSize(.small).fixedSize().disabled(og.busyMessage != nil || pcrPinError != nil)
                if og.status?.expectedPcrHash != nil { Button("Clear") { pcrPinDraft = ""; og.savePcrPin("") }.controlSize(.small).fixedSize().disabled(og.busyMessage != nil) }
            }
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: nil, leadingMinWidth: 180, trailingWrap: .trailing) { pcrField } trailing: { pcrBtns }
            if let pcrPinError { Text(pcrPinError).font(.caption).foregroundStyle(.red) }
            if let activePin = og.status?.expectedPcrHash {
                CopyableMonoRow(label: "Active PCR Pin", value: activePin)
            }
        }
        if !og.activeTees.isEmpty {
            let matching = filteredTees
            let visible = Array(matching.prefix(shownTees))
            Section("Active On-Chain TEEs (\(og.activeTees.count.formatted()))") {
                if og.activeTees.count > 5 {
                    TextField("Filter enclaves by endpoint, ID, or PCR…", text: $teeQuery, prompt: Text("Filter enclaves by endpoint, ID, or PCR…"))
                        .labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading)
                        .onChange(of: teeQuery) { _, _ in shownTees = 20 }
                }
                if visible.isEmpty {
                    Text("No active enclaves match your filter.").font(.caption).foregroundStyle(.secondary)
                } else {
                    ForEach(visible) { tee in
                        VStack(alignment: .leading, spacing: 3) {
                            HStack(spacing: 6) {
                                Text(verbatim: tee.endpoint)
                                    .font(.callout.weight(.medium))
                                    .lineLimit(1).truncationMode(.middle)
                                    .help(tee.endpoint)
                                Spacer(minLength: 4)
                                Button("Copy PCR") { _ = Clipboard.copy(tee.pcrHash) }
                                    .controlSize(.mini)
                                    .help(tee.pcrHash)
                            }
                            Text(verbatim: "TEE \(cloakShortMiddle(tee.teeId)) · PCR \(cloakShortMiddle(tee.pcrHash)) · OHTTP: \(tee.hasOhttp ? "yes" : "no") · TLS pin: \(tee.hasTlsPin ? "yes" : "no")")
                                .font(.caption.monospaced()).foregroundStyle(.secondary)
                                .lineLimit(1).truncationMode(.middle)
                                .help("TEE: \(tee.teeId)\nPCR: \(tee.pcrHash)\nPayTo: \(tee.paymentAddress)")
                        }
                    }
                    PagedListFooter(total: matching.count, visible: $shownTees, step: 20, suffix: "left")
                }
            }
        }
        let allReceipts = og.status?.recentReceipts ?? []
        Section("Recent Verified Receipts (\(allReceipts.count.formatted()))") {
            if allReceipts.isEmpty {
                Text("No verified OpenGradient receipts yet.").font(.caption).foregroundStyle(.secondary)
            } else {
                let visible = Array(allReceipts.prefix(shownReceipts))
                ForEach(visible) { r in
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 8) {
                            Text(verbatim: "\(r.model) · \(r.mode)")
                                .font(.callout.weight(.medium))
                                .lineLimit(1).truncationMode(.middle)
                                .help("\(r.model) · \(r.mode)")
                            Spacer(minLength: 4)
                            Text(r.verifiedLocally ? "RSA-PSS Verified" : "Unverified")
                                .font(.caption)
                                .foregroundStyle(r.verifiedLocally ? .green : .red)
                                .fixedSize()
                        }
                        Text(verbatim: "TEE \(cloakShortMiddle(r.teeId)) · req \(cloakShortMiddle(r.requestHash)) · out \(cloakShortMiddle(r.outputHash))")
                            .font(.caption2.monospaced()).foregroundStyle(.secondary)
                            .lineLimit(1).truncationMode(.middle)
                            .help("TEE: \(r.teeId)\nReq: \(r.requestHash)\nOut: \(r.outputHash)")
                    }
                }
                PagedListFooter(total: allReceipts.count, visible: $shownReceipts, step: 20, suffix: "left")
            }
        }
    }

    @ViewBuilder private func modelAndPromptControls(verifiedX402: Bool) -> some View {
        let eligible = og.models.filter { verifiedX402 ? $0.x402Supported : $0.ohttpSupported }
        let capped = Array(eligible.prefix(50))
        let effectiveModel = capped.contains(where: { $0.id == selectedModel }) ? selectedModel : (capped.first?.id ?? selectedModel)
        if capped.isEmpty {
            HStack(spacing: 8) {
                Text("No OpenGradient models loaded yet.").font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button("Reload Models") { og.loadModels() }.controlSize(.small)
            }
        } else {
            let modelBinding = Binding(get: { effectiveModel }, set: { selectedModel = $0 })
            Picker("Model", selection: modelBinding) {
                ForEach(capped) { m in Text(verbatim: "\(m.name) (\(m.upstreamProvider))").tag(m.id) }
            }
            if eligible.count > 50 { Text("Showing first 50 of \(eligible.count.formatted()) models.").font(.caption2).foregroundStyle(.secondary) }
        }
        TextField("Ask OpenGradient…", text: $promptDraft, prompt: Text("Ask OpenGradient…"), axis: .vertical).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading).lineLimit(2...5)
        if promptDraft.count > Self.maxPromptChars {
            Text("Prompt exceeds \(Self.maxPromptChars.formatted()) characters (\(promptDraft.count.formatted())).")
                .font(.caption).foregroundStyle(.red)
        }
        Button(verifiedX402 ? "Send Paid Test ($OPG)" : "Send Private Test") {
            og.runTestPrompt(verifiedX402: verifiedX402, model: effectiveModel, prompt: promptDraft)
        }
        .buttonStyle(.cloakProminent).controlSize(.small)
        .disabled(
            og.busyMessage != nil
                || !profileAllowed
                || torBlocked
                || capped.isEmpty
                || promptDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                || promptDraft.count > Self.maxPromptChars
                || (!verifiedX402 && !og.isPrivateConfigured)
                || (verifiedX402 && (!settings.walletTermsAccepted || og.walletAddress == nil || og.status?.paymentUncertainPending == true))
        )
    }

    private func authStatusLabel(_ kind: String?) -> String {
        switch kind {
        case "developerApiKey": return "Developer API Key"
        case "chatSession": return "CLI-Auth Session"
        case "refreshUncertain": return "Session Needs Re-Auth"
        default: return "Not Configured"
        }
    }

    private func formatPermit2Allowance(_ raw: String) -> (display: String, isUnlimited: Bool) {
        let cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: ",", with: "")
        let token = cleaned.split(separator: " ").first.map(String.init) ?? cleaned
        let intPart = token.split(separator: ".").first.map(String.init) ?? token
        if intPart.count >= 19 || (Double(token).map { $0.isFinite && $0 >= 1e18 } ?? false) {
            return ("Unlimited", true)
        }
        return (raw, false)
    }
}
