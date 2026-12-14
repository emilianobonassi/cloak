import CloakChat
import CloakControl
import CloakSupervisor
import SwiftUI

func arkhaiVerbatimNote(_ text: String, font: Font = .caption, color: Color = .secondary) -> some View {
    Text(verbatim: text).font(font).monospacedDigit().foregroundStyle(color).fixedSize(horizontal: false, vertical: true)
}

func arkhaiVerbatimBanner(_ text: String, color: Color, symbol: String) -> some View {
    Label { arkhaiVerbatimNote(text, font: .callout, color: color) } icon: { Image(systemName: symbol).foregroundStyle(color) }
        .padding(8)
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
            .autocorrectionDisabled().cloakTextWell(cornerRadius: 6)
            .environment(\.layoutDirection, .leftToRight).accessibilityLabel(label)
    }
}

extension View {
    func arkhaiCodeEditorBox(font: Font, minHeight: CGFloat, maxHeight: CGFloat, label: String) -> some View {
        modifier(ArkhaiCodeEditorModifier(font: font, minHeight: minHeight, maxHeight: maxHeight, label: label))
    }
}

struct ArkhaiOfferComparisonCard: View {
    let row: ArkhaiDraft.Quote
    let budgetLimitCents: Int?
    let isSelected: Bool
    let now: Date
    let onReview: () -> Void
    let onStageDeal: (() -> Void)?

    @State private var isHovered = false
    @Environment(\.colorScheme) private var scheme

    private var statusInfo: (String, Tone, String) {
        guard let reason = row.reason else {
            return isSelected ? ("Under review", .ready, "checkmark.seal.fill") : ("Eligible", .ready, "checkmark.circle")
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
        let heading = row.reference.isEmpty ? "Row \(row.id)" : "Row \(row.id) · \u{2068}\(row.reference)\u{2069}"
        let status = statusInfo
        VStack(alignment: .leading, spacing: 7) {
            TMFlowLayout(spacing: 6) {
                if row.id > 0 {
                    Text(verbatim: heading).font(.callout.weight(.semibold)).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                }
                StatusPill(status.0, status.1, symbol: status.2)
                if let exp = expiryPill { StatusPill(exp.0, exp.1, symbol: "timer") }
            }
            if let total = row.total {
                TMFlowLayout(spacing: 10) {
                    Text(verbatim: "\(ArkhaiDraft.usd(total)) total").font(.headline).monospacedDigit().fixedSize(horizontal: false, vertical: true)
                    if let perGpuHr = row.effectiveHourlyPerGpuCents {
                        Text(verbatim: "\(ArkhaiDraft.usd(perGpuHr))/GPU-hr").font(.callout).foregroundStyle(.secondary).monospacedDigit().fixedSize(horizontal: false, vertical: true)
                    }
                    if let pct = row.feeSharePercent {
                        StatusPill(pct == 0 ? "0% fees" : "\(pct)% fees", pct >= 15 ? .attention : .off, symbol: "percent")
                    }
                }
                stackedCostBar(total: total)
                arkhaiVerbatimNote(row.detail)
                TMFlowLayout(spacing: 6) {
                    StatusPill("Pricing", .ready, symbol: "checkmark")
                    StatusPill("Fees", (row.feeCents ?? -1) >= 0 ? .ready : .attention, symbol: "doc.text")
                    StatusPill("Preemption ?", .attention, symbol: "questionmark.circle")
                    StatusPill("HW Probe ?", .attention, symbol: "cpu")
                    StatusPill("Simulation", .off, symbol: "lock.shield")
                }
            }
            if let reason = row.reason {
                arkhaiVerbatimNote("Excluded · \(reason)", font: .callout)
            } else {
                let title = isSelected ? "Open review" : "Review quote"
                let refSuffix = row.reference.isEmpty ? "" : ", \(row.reference)"
                TMFlowLayout(spacing: 8) {
                    Button(title, action: onReview).buttonStyle(.cloakPush).accessibilityLabel("\(title), row \(row.id)\(refSuffix)")
                    if let onStageDeal {
                        Button("Stage Alkahest Deal", action: onStageDeal).buttonStyle(.cloakProminent).accessibilityLabel("Stage Alkahest deal, row \(row.id)\(refSuffix)")
                    }
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(isHovered ? (scheme == .dark ? 0.07 : 0.04) : (scheme == .dark ? 0.03 : 0.02)), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(isSelected ? Color.accentColor.opacity(0.6) : Color.secondary.opacity(0.18), lineWidth: isSelected ? 1.5 : 1))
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
        }.frame(height: 8).accessibilityHidden(true)
    }
}

struct AlkahestLifecycleRail: View {
    let stage: String
    private static let stages = [
        ("1. Demand", "doc.badge.plus"), ("2. Escrow", "lock.fill"), ("3. Arbiter", "cpu"),
        ("4. Fulfilled", "checkmark.seal"), ("5. Settled", "flag.checkered"),
    ]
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
        TMFlowLayout(spacing: 6) {
            ForEach(Array(Self.stages.enumerated()), id: \.offset) { idx, item in
                let done = idx < activeIndex || stage == "settled"
                StatusPill(item.0, done ? .ready : (idx == activeIndex && !issue ? .working : .off), symbol: done ? "checkmark.circle.fill" : item.1)
            }
            if stage == "disputed" { StatusPill("Disputed · Reclaimable", .blocked, symbol: "exclamationmark.octagon.fill") }
            if stage == "reclaimable" { StatusPill("Expired · Reclaimable", .attention, symbol: "arrow.uturn.backward.circle.fill") }
            if stage == "reclaimed" { StatusPill("Reclaimed · $0 Loss", .ready, symbol: "checkmark.shield.fill") }
        }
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
                StatusPill(report.passed ? "Hardware Truth PASS" : "Hardware Truth FAIL", report.passed ? .ready : .blocked, symbol: report.passed ? "checkmark.shield.fill" : "xmark.shield.fill")
                arkhaiVerbatimNote("Delivered: \(ArkhaiDraft.grouped(Int(report.deliveredCount))) × \(deliveredGpu) · \(ArkhaiDraft.grouped(Int(report.deliveredVramGb))) GB VRAM", color: .primary)
            }
            arkhaiVerbatimNote("Promised: \(ArkhaiDraft.grouped(Int(report.promisedCount))) × \(report.promisedGpu) (≥ \(ArkhaiDraft.grouped(Int(report.promisedMinVramGb))) GB/GPU)\(report.eccEnabled.map { " · ECC \($0 ? "On" : "Off")" } ?? "")\(report.nvlinkGbps.map { " · NVLink \(ArkhaiDraft.grouped(Int($0))) GB/s" } ?? "")\(report.tflops.map { " · \(ArkhaiDraft.grouped(Int($0))) TFLOPS" } ?? "")")
            ForEach(Array(visibleReasons.enumerated()), id: \.offset) { _, reason in
                arkhaiVerbatimNote("• \(reason)", color: .red)
            }
            if hiddenReasons > 0 {
                arkhaiVerbatimNote("+ \(ArkhaiDraft.plural(hiddenReasons, singular: "more failure reason"))", color: .red)
            }
            if let receipt {
                CopyableAddressRow("JCS Receipt", value: receipt.receiptSha256, copyTitle: "Copy Receipt SHA-256") {
                    onCopyReceiptHash(receipt.receiptSha256)
                }
                TMFlowLayout(spacing: 8) {
                    Button("Copy Redacted Keyfleet Proof") { onCopyProof(receipt.shareableMarkdown) }.buttonStyle(.cloakPush).controlSize(.small)
                    Button("Copy Receipt SHA-256") { onCopyReceiptHash(receipt.receiptSha256) }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background((report.passed ? Color.green : Color.red).opacity(0.07), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }
}

struct LocalVsBurstRouterCard: View {
    let recommendation: ComputeRouteRecommendationDTO?
    @Binding var requiredVramGb: Int
    @Binding var preferPrivateWeights: Bool
    @Binding var needsDedicatedVm: Bool
    let onEvaluate: () -> Void
    let onApplyRecommended: (ArkhaiDraft.GPU, Int) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            TMFlowLayout(spacing: 6) {
                Text(verbatim: "Run on This Mac vs. Burst to Arkhai").font(.callout.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
                StatusPill("\(MacHardwareProfile.current.memoryGiB) GB Unified RAM", .off, symbol: "laptopcomputer")
            }
            TMFlowLayout(spacing: 6) {
                ForEach([24, 80, 141, 320], id: \.self) { gb in
                    Button("\(gb) GB VRAM") {
                        requiredVramGb = gb
                        onEvaluate()
                    }.buttonStyle(.cloakPush).controlSize(.small)
                }
            }
            TMFlowLayout(spacing: 12) {
                Toggle("Private custom weights", isOn: $preferPrivateWeights).toggleStyle(.checkbox)
                Toggle("Dedicated VM required", isOn: $needsDedicatedVm).toggleStyle(.checkbox)
                Button("Compare 4 Rails", action: onEvaluate).buttonStyle(.cloakPush).controlSize(.small)
            }
            if let rec = recommendation {
                arkhaiVerbatimNote(rec.headline, font: .callout.weight(.semibold), color: .primary)
                arkhaiVerbatimNote(rec.rationale)
                ForEach(rec.rails) { rail in
                    VStack(alignment: .leading, spacing: 2) {
                        TMFlowLayout(spacing: 6) {
                            arkhaiVerbatimNote(rail.title, font: .caption.weight(.semibold), color: .primary)
                            if rail.recommended { StatusPill("Recommended", .ready, symbol: "sparkles") }
                            StatusPill(rail.estimatedTotalCents == 0 ? "$0" : ArkhaiDraft.usd(Int(clamping: rail.estimatedTotalCents)), rail.eligible ? .off : .attention, truncatable: false)
                        }
                        let railMeta = [ArkhaiDraft.cleanDisplay(rail.privacyPosture), ArkhaiDraft.cleanDisplay(rail.summary)].compactMap { $0 }.joined(separator: " · ")
                        if !railMeta.isEmpty { arkhaiVerbatimNote(railMeta, font: .caption2) }
                        if let block = rail.blockReason { arkhaiVerbatimNote(block, font: .caption2, color: .orange) }
                    }.padding(.vertical, 2)
                }
                if rec.recommendedRail == "arkhaiScm" {
                    let gpu: ArkhaiDraft.GPU = requiredVramGb > 141 ? .B200 : (requiredVramGb > 80 ? .H200 : .H100)
                    let perGpu = gpu == .B200 ? 180 : (gpu == .H200 ? 141 : 80)
                    let count = max(1, (requiredVramGb + perGpu - 1) / perGpu)
                    Button("Fill Request: \(ArkhaiDraft.grouped(count)) × \(gpu.rawValue)") { onApplyRecommended(gpu, count) }.buttonStyle(.cloakProminent).controlSize(.small).monospacedDigit()
                }
            }
        }
    }
}

struct ArkhaiEscrowSheet: View {
    let deal: AlkahestDealDTO
    let isBusy: Bool
    let errorMessage: String?
    let onApproveStepA: () -> Void
    let onAuthenticateStepB: () -> Void
    let onClose: () -> Void

    private var stepADone: Bool { deal.stepAApprovedAtUtc != nil }
    private var arbiterLabel: String {
        switch deal.arbiterKind {
        case "hardwareTruthProbe": "Hardware truth probe"
        case "signedSshBenchmark": "Signed SSH benchmark"
        case "manualOwnerRelease": "Manual owner release"
        default: ArkhaiDraft.cleanDisplay(deal.arbiterKind) ?? "Unspecified"
        }
    }

    var body: some View {
        ActionSheetChrome(
            title: "Alkahest Escrow Approval",
            subtitle: [ArkhaiDraft.cleanDisplay(deal.dealId), "Two-Step Local Simulation"].compactMap { $0 }.joined(separator: " · "),
            symbol: "lock.shield.fill",
            symbolTint: .accentColor,
            width: 560,
            maxHeight: 620,
            onDismissRequest: { if !isBusy { onClose() } }
        ) {
            StatusPill("Local Simulation", .attention, symbol: "exclamationmark.shield")
        } content: {
            Form {
                Section {
                    InlineNoticeBanner(
                        "Local simulation · Alkahest contract not yet pinned — zero on-chain funds moved.",
                        title: "Contract Pinning Gate Active",
                        tone: .attention,
                        symbol: "shield.lefthalf.filled"
                    )
                    if let errorMessage { arkhaiVerbatimBanner(errorMessage, color: .red, symbol: "xmark.octagon.fill") }
                }
                Section("Step A · Demand & Arbiter (Zero Funds)") {
                    row("Reference", ArkhaiDraft.cleanDisplay(deal.reference).map { "\u{2068}\($0)\u{2069}" } ?? "Unspecified")
                    row("Hardware", "\(ArkhaiDraft.grouped(Int(deal.gpuCount))) × \(deal.gpu) · \(ArkhaiDraft.grouped(Int(deal.hours))) h · No renewal")
                    row("Arbiter", "\(arbiterLabel) · \(stepADone ? "Approved" : "Pending")")
                    digest("Step A JCS Digest", deal.approvalDigestA)
                    if !stepADone {
                        Button("Approve Step A Demand (Zero Funds)", action: onApproveStepA).buttonStyle(.cloakPush).disabled(isBusy)
                    }
                }
                Section("Step B · Exact Escrow Cap & Reclaim Deadline") {
                    row("Escrow Cap (All-In)", ArkhaiDraft.usd(Int(clamping: deal.totalCents)))
                    row("Reclaim Deadline (UTC)", ArkhaiDraft.cleanDisplay(deal.reclaimDeadlineUtc) ?? "Unspecified")
                    InlineNoticeBanner(
                        "Worst-case exposure after reclaimDeadline: \(ArkhaiDraft.usd(Int(clamping: deal.maxExposureAfterReclaimCents))). Unfulfilled or failed-hardware escrows reclaim 100%.",
                        tone: .ready,
                        symbol: "checkmark.shield.fill"
                    )
                    digest("Exact [u8; 32] U256 Micro-USD Cap", deal.capU256Hex)
                    digest("Step B JCS Escrow Digest", deal.approvalDigestB)
                }
            }.formStyle(.grouped)
        } footer: {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 4, trailingWrap: .flow) {
                if isBusy { ProgressView().controlSize(.small) } else { EmptyView() }
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    Button("Close") { if !isBusy { onClose() } }.keyboardShortcut(.cancelAction).disabled(isBusy).fixedSize()
                    Button(action: onAuthenticateStepB) { Label("Touch ID & Lock Escrow", systemImage: "touchid") }
                        .buttonStyle(.cloakProminent).keyboardShortcut(.defaultAction).disabled(!stepADone || isBusy).fixedSize()
                        .accessibilityLabel("Authenticate with Touch ID and lock simulated escrow")
                }
            }
        }.modalEditingGuard(isBusy)
    }

    private func row(_ label: String, _ value: String) -> some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 3, minSpacer: 8, trailingWrap: .leading) {
            Text(verbatim: label).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        } trailing: {
            Text(verbatim: value)
                .fontWeight(.medium)
                .monospacedDigit()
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
