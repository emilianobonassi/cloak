import CloakChat
import CloakControl
import CloakSupervisor
import SwiftUI

func arkhaiVerbatimNote(_ text: String, font: Font = .caption, color: Color = .secondary) -> some View {
    Text(verbatim: text).font(font).monospacedDigit().foregroundStyle(color).fixedSize(horizontal: false, vertical: true)
}

func arkhaiVerbatimBanner(_ text: String, color: Color, symbol: String) -> some View {
    Label { arkhaiVerbatimNote(text, font: .callout, color: color) } icon: { Image(systemName: symbol).foregroundStyle(color) }
        .padding(9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(color.opacity(0.08), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
}

private struct ArkhaiCodeEditorModifier: ViewModifier {
    let font: Font; let minHeight: CGFloat; let maxHeight: CGFloat; let label: String
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 100
    func body(content: Content) -> some View {
        let factor = max(1, scale / 100)
        content.font(font).scrollContentBackground(.hidden).padding(6)
            .frame(minHeight: minHeight * factor, maxHeight: maxHeight * factor)
            .autocorrectionDisabled().cloakTextWell(cornerRadius: 7)
            .environment(\.layoutDirection, .leftToRight).accessibilityLabel(label)
    }
}

extension View {
    func arkhaiCodeEditorBox(font: Font, minHeight: CGFloat, maxHeight: CGFloat, label: String) -> some View {
        modifier(ArkhaiCodeEditorModifier(font: font, minHeight: minHeight, maxHeight: maxHeight, label: label))
    }
}

/// Clearly bordered, unmistakably editable single-line text input for grouped macOS Forms & DisclosureGroups.
struct ArkhaiBorderedField: View {
    let title: String
    let placeholder: String
    @Binding var text: String
    var isSecure = false
    var monospaced = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(verbatim: title).font(.caption.weight(.medium)).foregroundStyle(.secondary)
            Group {
                if isSecure { SecureField("", text: $text, prompt: Text(verbatim: placeholder)) }
                else { TextField("", text: $text, prompt: Text(verbatim: placeholder)) }
            }
            .textFieldStyle(.plain)
            .font(monospaced ? .callout.monospaced() : .callout)
            .autocorrectionDisabled()
            .padding(.horizontal, 9)
            .padding(.vertical, 6)
            .frame(maxWidth: .infinity, alignment: .leading)
            .cloakTextWell(cornerRadius: 7)
            .environment(\.layoutDirection, .leftToRight)
            .accessibilityLabel(title)
        }
    }
}

struct ArkhaiBusyLabel: View {
    let title: String
    let busyTitle: String
    var symbol: String? = nil
    let isBusy: Bool

    var body: some View {
        HStack(spacing: 6) {
            if isBusy {
                ProgressView().controlSize(.small).scaleEffect(0.75)
                Text(verbatim: busyTitle)
            } else {
                if let symbol { Image(systemName: symbol) }
                Text(verbatim: title)
            }
        }
    }
}

struct ArkhaiFeedbackLine: View {
    let feedback: ArkhaiInlineFeedback
    var onOpenPrivacySettings: (() -> Void)? = nil
    var onTryExamples: (() -> Void)? = nil
    var onReviewWalletTerms: (() -> Void)? = nil

    private var style: (Color, String) {
        switch feedback.tone {
        case .ready: (.green, "checkmark.circle.fill")
        case .working: (.accentColor, "arrow.triangle.2.circlepath")
        case .attention: (.orange, "exclamationmark.triangle.fill")
        case .blocked: (.red, "xmark.octagon.fill")
        case .off: (.secondary, "info.circle")
        }
    }

    var body: some View {
        let (tint, icon) = style
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 6) {
                Image(systemName: icon).foregroundStyle(tint).font(.callout)
                arkhaiVerbatimNote(feedback.text, font: .callout, color: feedback.tone == .off ? .secondary : .primary)
            }
            if feedback.offerPrivacySettings || feedback.offerExampleFallback || feedback.offerWalletTerms {
                TMFlowLayout(spacing: 8) {
                    if feedback.offerWalletTerms, let onReviewWalletTerms {
                        Button("Review Wallet Terms…", action: onReviewWalletTerms)
                            .buttonStyle(.cloakProminent)
                            .controlSize(.small)
                    }
                    if feedback.offerPrivacySettings, let onOpenPrivacySettings {
                        Button("Open Privacy Settings", action: onOpenPrivacySettings)
                            .buttonStyle(.cloakPush)
                            .controlSize(.small)
                    }
                    if feedback.offerExampleFallback, let onTryExamples {
                        Button("Try Example Offers", action: onTryExamples)
                            .buttonStyle(.cloakProminent)
                            .controlSize(.small)
                    }
                }
            }
        }
        .padding(9).frame(maxWidth: .infinity, alignment: .leading)
        .background(tint.opacity(0.08), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }
}

struct ArkhaiOfferComparisonCard: View {
    let row: ArkhaiDraft.Quote
    let budgetLimitCents: Int?
    let isSelected: Bool
    var isStaging = false
    let now: Date
    let onReview: () -> Void
    let onStageDeal: (() -> Void)?

    @State private var isHovered = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var statusInfo: (String, Tone, String) {
        guard let reason = row.reason else {
            return isSelected ? ("Selected", .ready, "checkmark.seal.fill") : ("Eligible", .ready, "checkmark.circle")
        }
        if reason.hasPrefix("Expired") { return ("Expired", .blocked, "clock.badge.xmark") }
        if reason == "Over budget." { return ("Over budget", .attention, "exclamationmark.triangle") }
        return ("Excluded", .off, "minus.circle")
    }

    private var expiryPill: (String, Tone)? {
        guard let exp = row.expiryDate else { return nil }
        let res = ArkhaiDraft.formatExpiryCountdown(until: exp, now: now)
        if res.isExpired { return (res.text, .blocked) }
        return (res.text, res.isUrgent ? .attention : .off)
    }

    var body: some View {
        let heading = row.reference.isEmpty ? "Offer \(row.id)" : "\u{2068}\(row.reference)\u{2069}"
        let status = statusInfo
        VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                TMFlowLayout(spacing: 6) {
                    if row.id > 0 {
                        Text(verbatim: heading).font(.callout.weight(.semibold)).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    }
                    CalmStatusLabel(status.0, status.1, symbol: status.2)
                    if let exp = expiryPill { CalmStatusLabel(exp.0, exp.1, symbol: "clock") }
                }
            } trailing: {
                if let total = row.total {
                    Text(verbatim: ArkhaiDraft.usd(total))
                        .font(.title3.weight(.semibold)).monospacedDigit().fixedSize()
                }
            }
            if let total = row.total {
                let metaParts: [String] = [
                    row.effectiveHourlyPerGpuCents.map { "\(ArkhaiDraft.usd($0))/GPU-hr" },
                    row.feeSharePercent.map { $0 == 0 ? "No extra fees" : "\($0)% fees" },
                    row.detail,
                ].compactMap { $0 }
                arkhaiVerbatimNote(metaParts.joined(separator: " · "), font: .caption)
                stackedCostBar(total: total)
            }
            if let reason = row.reason {
                arkhaiVerbatimNote(reason, font: .callout)
            } else {
                let title = isSelected ? "Open Review" : "Review"
                let refSuffix = row.reference.isEmpty ? "" : ", \(row.reference)"
                TMFlowLayout(spacing: 8) {
                    if let onStageDeal {
                        Button(action: onStageDeal) {
                            ArkhaiBusyLabel(title: "Start Escrow", busyTitle: "Preparing…", isBusy: isStaging)
                        }
                        .buttonStyle(.cloakProminent).controlSize(.small).disabled(isStaging)
                        .accessibilityLabel("Start Alkahest escrow, offer \(row.id)\(refSuffix)")
                    }
                    Button(title, action: onReview).buttonStyle(.cloakPush).controlSize(.small)
                        .accessibilityLabel("\(title), offer \(row.id)\(refSuffix)")
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            Color.primary.opacity(isHovered ? (scheme == .dark ? 0.065 : 0.038) : (scheme == .dark ? 0.03 : 0.018)),
            in: RoundedRectangle(cornerRadius: 10, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(isSelected ? Color.accentColor.opacity(0.6) : Color.secondary.opacity(0.16), lineWidth: isSelected ? 1.5 : 1)
        )
        .animation(reduceMotion ? nil : .easeOut(duration: 0.14), value: isHovered)
        .onHover { isHovered = $0 }
    }

    private func stackedCostBar(total: Int) -> some View {
        let ceiling = max(budgetLimitCents ?? total, total, 1)
        let rawBase = CGFloat(max(0, row.baseCents ?? total)) / CGFloat(ceiling)
        let clampedBase = min(max(rawBase, 0), 1)
        let rawFee = CGFloat(max(0, row.feeCents ?? 0)) / CGFloat(ceiling)
        let clampedFee = min(max(rawFee, 0), max(0, 1 - clampedBase))
        let limitRatio = budgetLimitCents.map { min(max(CGFloat($0) / CGFloat(ceiling), 0), 1) }
        return GeometryReader { geo in
            let w = max(0, geo.size.width)
            let feeW = (w > 0 && clampedFee > 0) ? min(w, max(2, w * clampedFee)) : 0
            let baseW = (w > 0 && clampedBase > 0) ? min(max(0, w - feeW), max(4, w * clampedBase)) : 0
            ZStack(alignment: .leading) {
                Capsule().fill(Color.primary.opacity(0.08))
                HStack(spacing: 0) {
                    if baseW > 0 {
                        Rectangle().fill(row.reason == nil ? Color.accentColor : Color.orange).frame(width: baseW)
                    }
                    if feeW > 0 {
                        Rectangle().fill(Color.orange.opacity(0.85)).frame(width: feeW)
                    }
                }.clipShape(Capsule())
                if let limitRatio, limitRatio < 0.99, w > 2 {
                    Rectangle().fill(Color.red.opacity(0.85)).frame(width: 2, height: 10).offset(x: min(w - 2, max(0, w * limitRatio - 1)))
                }
            }
        }.frame(height: 6).accessibilityHidden(true)
    }
}

struct AlkahestLifecycleRail: View {
    let stage: String
    private static let stages = ["Demand", "Escrow", "Verify", "Fulfilled", "Settled"]

    private var activeIndex: Int {
        switch stage {
        case "demand": 0
        case "escrowLocked": 1
        case "arbiterCheck", "reclaimable", "reclaimed", "disputed": 2
        case "fulfilled": 3
        case "settled": 4
        default: 0
        }
    }

    var body: some View {
        let issue = ["reclaimable", "reclaimed", "disputed"].contains(stage)
        TMFlowLayout(spacing: 8) {
            ForEach(Array(Self.stages.enumerated()), id: \.offset) { idx, title in
                let done = idx < activeIndex || stage == "settled"
                let failedVerify = stage == "disputed" && idx == 2
                let current = idx == activeIndex && !issue
                let iconName = failedVerify
                    ? "xmark.circle.fill"
                    : (done ? "checkmark.circle.fill" : (current ? "circle.inset.filled" : "circle"))
                let iconColor: Color = failedVerify
                    ? .red
                    : (done ? .green : (current ? .accentColor : .secondary.opacity(0.55)))
                HStack(spacing: 4) {
                    Image(systemName: iconName)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(iconColor)
                    Text(verbatim: title)
                        .font(.caption.weight(current || done || failedVerify ? .medium : .regular))
                        .foregroundStyle(failedVerify ? .red : (done || current ? .primary : .secondary))
                    if idx < Self.stages.count - 1 {
                        Image(systemName: "chevron.forward")
                            .font(.system(size: 8, weight: .semibold))
                            .foregroundStyle(.quaternary)
                            .padding(.leading, 2)
                            .accessibilityHidden(true)
                    }
                }
                .accessibilityElement(children: .combine)
                .accessibilityLabel(
                    "\(title), \(failedVerify ? "failed" : (done ? "completed" : (current ? "current step" : "upcoming")))"
                )
            }
            if stage == "disputed" { CalmStatusLabel("Disputed · Reclaimable", .blocked, symbol: "exclamationmark.octagon.fill") }
            if stage == "reclaimable" { CalmStatusLabel("Expired · Reclaimable", .attention, symbol: "arrow.uturn.backward.circle.fill") }
            if stage == "reclaimed" { CalmStatusLabel("Reclaimed · $0 Loss", .ready, symbol: "checkmark.shield.fill") }
        }
        .padding(.vertical, 2)
    }
}

struct HardwareTruthScorecard: View {
    let report: HardwareTruthReportDTO
    let receipt: DealReceiptDTO?
    let onCopyProof: (String) -> Void
    let onCopyReceiptHash: (String) -> Void

    var body: some View {
        let deliveredGpu = ArkhaiDraft.cleanDisplay(report.deliveredGpu) ?? "Unknown"
        let visibleReasons = Array(report.failureReasons.prefix(8))
        let hiddenReasons = max(0, report.failureReasons.count - visibleReasons.count)
        VStack(alignment: .leading, spacing: 7) {
            TMFlowLayout(spacing: 6) {
                CalmStatusLabel(report.passed ? "Hardware Verified" : "Hardware Mismatch", report.passed ? .ready : .blocked, symbol: report.passed ? "checkmark.shield.fill" : "xmark.shield.fill")
                arkhaiVerbatimNote("\(ArkhaiDraft.grouped(Int(report.deliveredCount))) × \(deliveredGpu) · \(ArkhaiDraft.grouped(Int(report.deliveredVramGb))) GB VRAM", color: .primary)
            }
            arkhaiVerbatimNote("Expected \(ArkhaiDraft.grouped(Int(report.promisedCount))) × \(report.promisedGpu) (≥ \(ArkhaiDraft.grouped(Int(report.promisedMinVramGb))) GB/GPU)\(report.eccEnabled.map { " · ECC \($0 ? "On" : "Off")" } ?? "")\(report.nvlinkGbps.map { " · NVLink \(ArkhaiDraft.grouped(Int($0))) GB/s" } ?? "")\(report.tflops.map { " · \(ArkhaiDraft.grouped(Int($0))) TFLOPS" } ?? "")")
            ForEach(Array(visibleReasons.enumerated()), id: \.offset) { _, reason in
                arkhaiVerbatimNote("• \(reason)", color: .red)
            }
            if hiddenReasons > 0 {
                arkhaiVerbatimNote("+ \(ArkhaiDraft.plural(hiddenReasons, singular: "more issue"))", color: .red)
            }
            if let receipt {
                CopyableAddressRow("Receipt Hash", value: receipt.receiptSha256, copyTitle: "Copy Receipt Hash") {
                    onCopyReceiptHash(receipt.receiptSha256)
                }
                TMFlowLayout(spacing: 8) {
                    Button("Copy Proof") { onCopyProof(receipt.shareableMarkdown) }.buttonStyle(.cloakPush).controlSize(.small)
                    Button("Copy Receipt Hash") { onCopyReceiptHash(receipt.receiptSha256) }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
        .padding(11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background((report.passed ? Color.green : Color.red).opacity(0.07), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}

struct LocalVsBurstRouterCard: View {
    let recommendation: ComputeRouteRecommendationDTO?
    @Binding var requiredVramGb: Int
    @Binding var preferPrivateWeights: Bool
    @Binding var needsDedicatedVm: Bool
    var isEvaluating = false
    var appliedNotice: String? = nil
    let onEvaluate: () -> Void
    let onApplyRecommended: (ArkhaiDraft.GPU, Int) -> Void

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                Text(verbatim: "Compare running your LLM locally vs. bursting to Arkhai SCM or cloud rails").font(.callout.weight(.medium)).fixedSize(horizontal: false, vertical: true)
            } trailing: {
                HStack(spacing: 6) {
                    if isEvaluating { ProgressView().controlSize(.small).scaleEffect(0.75) }
                    CalmStatusLabel("\(MacHardwareProfile.current.memoryGiB) GB System Memory", .off, symbol: "cpu")
                }
            }
            TMFlowLayout(spacing: 6) {
                ForEach([24, 80, 141, 320], id: \.self) { gb in
                    if requiredVramGb == gb {
                        Button("\(gb) GB VRAM") { onEvaluate() }.buttonStyle(.cloakProminent).controlSize(.small)
                    } else {
                        Button("\(gb) GB VRAM") { requiredVramGb = gb; onEvaluate() }.buttonStyle(.cloakPush).controlSize(.small)
                    }
                }
            }
            TMFlowLayout(spacing: 14) {
                Toggle("Private weights", isOn: Binding(get: { preferPrivateWeights }, set: { preferPrivateWeights = $0; onEvaluate() })).toggleStyle(.checkbox)
                Toggle("Dedicated VM", isOn: Binding(get: { needsDedicatedVm }, set: { needsDedicatedVm = $0; onEvaluate() })).toggleStyle(.checkbox)
            }
            if let rec = recommendation {
                VStack(alignment: .leading, spacing: 6) {
                    arkhaiVerbatimNote(rec.headline, font: .callout.weight(.semibold), color: .primary)
                    arkhaiVerbatimNote(rec.rationale)
                    ForEach(rec.rails) { rail in
                        VStack(alignment: .leading, spacing: 3) {
                            AdaptiveSplitRow(spacing: 8, verticalSpacing: 3, minSpacer: 4) {
                                TMFlowLayout(spacing: 6) {
                                    arkhaiVerbatimNote(rail.title, font: .callout.weight(rail.recommended ? .semibold : .medium), color: rail.eligible ? .primary : .secondary)
                                    if rail.recommended { CalmStatusLabel("Recommended", .ready, symbol: "sparkles") }
                                }
                            } trailing: {
                                Text(verbatim: rail.estimatedTotalCents == 0 ? "$0" : ArkhaiDraft.usd(Int(clamping: rail.estimatedTotalCents)))
                                    .font(.callout.weight(.semibold)).monospacedDigit()
                                    .foregroundStyle(rail.recommended ? .primary : .secondary)
                                    .fixedSize()
                            }
                            let railMeta = [ArkhaiDraft.cleanDisplay(rail.privacyPosture), ArkhaiDraft.cleanDisplay(rail.summary)].compactMap { $0 }.joined(separator: " · ")
                            if !railMeta.isEmpty { arkhaiVerbatimNote(railMeta, font: .caption) }
                            if let block = rail.blockReason { arkhaiVerbatimNote(block, font: .caption, color: .orange) }
                        }
                        .padding(.horizontal, 10).padding(.vertical, 8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(
                            rail.recommended ? Color.accentColor.opacity(scheme == .dark ? 0.14 : 0.08) : Color.primary.opacity(scheme == .dark ? 0.03 : 0.02),
                            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .strokeBorder(rail.recommended ? Color.accentColor.opacity(0.45) : Color.secondary.opacity(0.12), lineWidth: 1)
                        )
                    }
                    if rec.recommendedRail == "arkhaiScm" {
                        let gpu: ArkhaiDraft.GPU = requiredVramGb > 141
                            ? .B200
                            : (requiredVramGb > 80 ? .H200 : (requiredVramGb > 48 ? .H100 : .A100))
                        let perGpu = gpu == .B200 ? 180 : (gpu == .H200 ? 141 : 80)
                        let count = max(1, (requiredVramGb + perGpu - 1) / perGpu)
                        TMFlowLayout(spacing: 8) {
                            Button("Use \(ArkhaiDraft.grouped(count)) × \(gpu.rawValue)") { onApplyRecommended(gpu, count) }
                                .buttonStyle(.cloakProminent).controlSize(.small).monospacedDigit()
                            if let appliedNotice {
                                CalmStatusLabel(appliedNotice, .ready, symbol: "checkmark.circle.fill")
                            }
                        }.padding(.top, 2)
                    }
                }
            }
        }
    }
}

struct ArkhaiEscrowSheet: View {
    let deal: AlkahestDealDTO
    var actionKind = "lock"
    var clearSignPreview: ArkhaiClearSignPreviewDTO? = nil
    var isLoadingClearSign = false
    var clearSignError: String? = nil
    let isBusy: Bool
    let errorMessage: String?
    var liveBlockReason: String? = nil
    var liveBlockActionLabel: String? = nil
    var onLiveBlockAction: (() -> Void)? = nil
    var onSwitchToSimulation: (() -> Void)? = nil
    var onRetryClearSign: (() -> Void)? = nil
    let onApproveStepA: () -> Void
    let onAuthenticateStepB: () -> Void
    let onClose: () -> Void

    @State private var showCryptoDetails = false

    private var isReclaim: Bool { actionKind == "reclaim" }
    private var stepADone: Bool { isReclaim || deal.stepAApprovedAtUtc != nil }
    private var isLive: Bool { deal.isLive }
    private var amountText: String { ArkhaiDraft.usd(Int(clamping: deal.totalCents)) }
    private var usdcAmountText: String { ArkhaiDraft.usdc(Int(clamping: deal.totalCents)) }
    private var arbiterLabel: String {
        switch deal.arbiterKind {
        case "hardwareTruthProbe": "Hardware verification"
        case "signedSshBenchmark": "Signed SSH benchmark"
        case "manualOwnerRelease": "Manual release"
        default: ArkhaiDraft.cleanDisplay(deal.arbiterKind) ?? "Standard"
        }
    }

    private var sheetTitle: String {
        if isReclaim { return "Reclaim Alkahest Escrow" }
        return isLive ? "Lock Alkahest Escrow" : "Simulate Alkahest Escrow"
    }

    private var confirmTitle: String {
        if isReclaim { return "Reclaim \(usdcAmountText)" }
        return isLive ? "Lock \(usdcAmountText)" : "Lock with Touch ID"
    }

    private var confirmBusyTitle: String {
        if isReclaim { return "Reclaiming…" }
        return isLive ? "Locking USDC…" : "Locking…"
    }

    private var matchingPreview: ArkhaiClearSignPreviewDTO? {
        guard let preview = clearSignPreview,
              preview.dealId == deal.dealId,
              preview.actionKind == actionKind else { return nil }
        return preview
    }

    private var canConfirm: Bool {
        guard stepADone, !isBusy, !isLoadingClearSign, clearSignError == nil else { return false }
        if isLive && liveBlockReason != nil { return false }
        if let preview = matchingPreview {
            return !(isLive && !preview.walletBound)
        }
        return onRetryClearSign == nil && clearSignPreview == nil
    }

    var body: some View {
        ActionSheetChrome(
            title: sheetTitle,
            subtitle: isLive
                ? "\(ArkhaiStore.networkTitle(deal.network)) · Direct HTTPS · ERC-7730"
                : "Simulation · No funds leave your wallet",
            symbol: isReclaim ? "arrow.uturn.backward.circle.fill" : "lock.shield.fill",
            symbolTint: isLive ? .accentColor : .secondary,
            width: 560, maxHeight: 660, onDismissRequest: { if !isBusy { onClose() } }
        ) {
            CalmStatusLabel(
                isLive ? ArkhaiStore.networkTitle(deal.network) : "Simulation",
                isLive ? .working : .off,
                symbol: isLive ? "network" : "shield"
            )
        } content: {
            Form {
                if let errorMessage {
                    Section {
                        arkhaiVerbatimBanner(errorMessage, color: .red, symbol: "xmark.octagon.fill")
                        if let onRetryClearSign, !isBusy, !isLoadingClearSign {
                            Button("Refresh Clear-Sign Preview", action: onRetryClearSign)
                                .buttonStyle(.cloakPush).controlSize(.small)
                        }
                    }
                }
                if isLive, let block = liveBlockReason {
                    Section("Action Needed Before Signing") {
                        arkhaiVerbatimBanner(block, color: .orange, symbol: "exclamationmark.triangle.fill")
                        TMFlowLayout(spacing: 8) {
                            if let lbl = liveBlockActionLabel, let act = onLiveBlockAction {
                                Button(lbl, action: act).buttonStyle(.cloakProminent).controlSize(.small)
                            }
                            if !isReclaim, let sim = onSwitchToSimulation {
                                Button("Use Simulation Instead", action: sim)
                                    .buttonStyle(.cloakPush).controlSize(.small)
                            }
                        }
                    }
                }
                if !isReclaim {
                    Section("1. Compute Terms") {
                        let providerName = ArkhaiDraft.cleanDisplay(deal.reference)
                            .map { "\u{2068}\($0)\u{2069}" } ?? "Unspecified"
                        row("Provider", providerName)
                        let hwDesc = "\(ArkhaiDraft.grouped(Int(deal.gpuCount))) × \(deal.gpu)"
                        let termDesc = ArkhaiDraft.plural(Int(deal.hours), singular: "hour")
                        row("Hardware", "\(hwDesc) · \(termDesc) · Fixed term")
                        row("Verification", arbiterLabel)
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 4) {
                            Text(verbatim: "Terms confirmation").foregroundStyle(.secondary)
                        } trailing: {
                            if stepADone {
                                CalmStatusLabel("Confirmed", .ready, symbol: "checkmark.circle.fill")
                            } else {
                                Button(action: onApproveStepA) {
                                    ArkhaiBusyLabel(title: "Confirm Terms", busyTitle: "Confirming…", isBusy: isBusy)
                                }.buttonStyle(.cloakProminent).controlSize(.small).disabled(isBusy)
                            }
                        }
                    }
                }
                Section(isReclaim ? "1. ERC-7730 Clear-Sign Preview" : "2. ERC-7730 Clear-Sign & Escrow Protection") {
                    if isLive { row("Network", ArkhaiStore.networkTitle(deal.network)) }
                    row(
                        isReclaim ? "Refund amount" : "Maximum cost",
                        isLive ? usdcAmountText : "\(amountText) (simulated)"
                    )
                    row("Reclaim deadline", CloakDateFormat.isoTimestamp(deal.reclaimDeadlineUtc) ?? "Unspecified")
                    clearSignSectionBody
                    let maxLoss = ArkhaiDraft.usd(Int(clamping: deal.maxExposureAfterReclaimCents))
                    let protectionBody = if isReclaim {
                        "Reclaiming recovers 100% of expired escrowed USDC back to your Arkhai Wallet."
                    } else if isLive {
                        "Live mode locks bounded USDC with 100% on-chain reclaim after the deadline. "
                            + "Worst-case exposure after reclaim: \(maxLoss)."
                    } else {
                        "If verified hardware isn’t delivered before the deadline, you can reclaim 100%. "
                            + "Worst-case exposure after reclaim: \(maxLoss)."
                    }
                    InlineNoticeBanner(
                        protectionBody,
                        title: isReclaim
                            ? "100% On-Chain Reclaim"
                            : (isLive ? "Bounded USDC Escrow" : "Local Simulation"),
                        tone: .ready, symbol: "checkmark.shield.fill"
                    )
                    DisclosureGroup("Cryptographic Details", isExpanded: $showCryptoDetails) {
                        VStack(alignment: .leading, spacing: 8) {
                            if let preview = matchingPreview {
                                digest("ERC-7730 Clear-Sign Digest", preview.clearSigningDigestHex)
                                digest("ApprovalBindingV3 Digest", preview.approvalBindingSha256)
                                digest(
                                    "Policy Epoch / Stage",
                                    "Epoch \(preview.approvalBindingV3.policyEpoch) · \(preview.approvalBindingV3.stage)"
                                )
                                ForEach(preview.steps) { step in
                                    digest("\(step.stepLabel) Calldata SHA-256", step.calldataSha256)
                                }
                            }
                            if let c = deal.escrowContract { digest("Alkahest Escrow Contract", c) }
                            if let t = deal.tokenAddress { digest("USDC Token Contract", t) }
                            digest("Exact U256 Cap", deal.capU256Hex)
                            digest("Step A Digest", deal.approvalDigestA)
                            digest("Step B Digest", deal.approvalDigestB)
                        }.padding(.top, 4)
                    }.font(.callout)
                }
            }.formStyle(.grouped)
        } footer: {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 4, trailingWrap: .flow) {
                if isBusy || isLoadingClearSign { ProgressView().controlSize(.small) } else { EmptyView() }
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    Button("Cancel") { if !isBusy { onClose() } }
                        .keyboardShortcut(.cancelAction).disabled(isBusy).fixedSize()
                    Button(action: onAuthenticateStepB) {
                        ArkhaiBusyLabel(
                            title: confirmTitle,
                            busyTitle: confirmBusyTitle,
                            symbol: "touchid",
                            isBusy: isBusy
                        )
                    }
                    .buttonStyle(.cloakProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!canConfirm)
                    .fixedSize()
                    .accessibilityLabel(
                        isReclaim
                            ? "Authenticate with Touch ID and reclaim \(usdcAmountText) from Alkahest escrow"
                            : (isLive
                                ? "Authenticate with Touch ID and lock \(usdcAmountText) in Alkahest escrow"
                                : "Authenticate with Touch ID and lock simulated escrow")
                    )
                }
            }
        }.modalEditingGuard(isBusy)
    }

    @ViewBuilder
    private var clearSignSectionBody: some View {
        if isLoadingClearSign {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                arkhaiVerbatimNote("Decoding ERC-7730 calldata and binding policy posture…", font: .callout)
            }
        } else if let err = clearSignError {
            VStack(alignment: .leading, spacing: 6) {
                arkhaiVerbatimBanner(err, color: .red, symbol: "exclamationmark.triangle.fill")
                if let onRetryClearSign {
                    Button("Retry Preview", action: onRetryClearSign)
                        .buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        } else if let preview = matchingPreview {
            VStack(alignment: .leading, spacing: 8) {
                TMFlowLayout(spacing: 6) {
                    CalmStatusLabel("ApprovalBindingV3 Verified", .ready, symbol: "checkmark.seal.fill")
                    CalmStatusLabel(
                        ArkhaiDraft.plural(preview.steps.count, singular: "decoded call"),
                        .off, symbol: "doc.text.magnifyingglass"
                    )
                }
                ForEach(preview.steps) { step in
                    VStack(alignment: .leading, spacing: 5) {
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 2, minSpacer: 4) {
                            arkhaiVerbatimNote(step.stepLabel, font: .callout.weight(.semibold), color: .primary)
                        } trailing: {
                            Text(verbatim: step.selectorHex)
                                .font(.caption2.monospaced())
                                .foregroundStyle(.secondary)
                                .environment(\.layoutDirection, .leftToRight)
                        }
                        let gasNote = step.estimatedGasLimit > 0
                            ? " · est. \(ArkhaiDraft.grouped(Int(clamping: step.estimatedGasLimit))) gas"
                            : ""
                        arkhaiVerbatimNote("\(step.contractName) · \(step.methodSignature)\(gasNote)")
                        ForEach(Array(step.fields.enumerated()), id: \.offset) { _, field in
                            row(field.label, field.value)
                        }
                    }
                    .padding(9)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                ForEach(Array(preview.warnings.enumerated()), id: \.offset) { _, warn in
                    arkhaiVerbatimNote("• \(warn)", font: .caption, color: .orange)
                }
            }
        }
    }

    private func row(_ label: String, _ value: String) -> some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 3, minSpacer: 8, trailingWrap: .leading) {
            Text(verbatim: label).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        } trailing: {
            Text(verbatim: value)
                .fontWeight(.medium)
                .monospacedDigit()
                .lineLimit(4)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func digest(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            arkhaiVerbatimNote(title)
            Text(verbatim: value).font(.caption2.monospaced()).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                .environment(\.layoutDirection, .leftToRight)
        }
    }
}
