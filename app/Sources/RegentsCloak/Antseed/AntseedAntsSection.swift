import CloakAntseed
import SwiftUI

/// ANTS: balances, staked positions, seller pools to stake with, rewards and Antseed's own dashboard.
struct AntseedAntsSection: View {
    fileprivate enum Lock: Identifiable {
        case stake(AntseedPools.Pool), extend(AntseedPositions.Position)
        var id: String { switch self { case .stake(let pool): "stake \(pool.id)"; case .extend(let position): "extend \(position.id)" } }
    }

    let mode: AntseedMode
    let openUse: () -> Void
    let confirm: (AntseedConfirm) -> Void
    @State private var lock: Lock?; @State private var leaving: Int?; @State private var acceptBurn = false

    private var knownNoGas: Bool {
        Antseed.hasPositiveUnits(mode.ants?.wallet?.eth) == false
    }

    @State private var previewID: UUID?
    @State private var positionLimit = 20; @State private var poolLimit = 20; @State private var noticeLimit = 10
    @ScaledMetric(relativeTo: .caption) private var previewMaxHeight: CGFloat = 160

    private var epochs: ClosedRange<Int> {
        let low = max(1, mode.positions?.config?.minStakeEpochs ?? 1), high = min(104, mode.positions?.config?.maxStakeEpochs ?? 104)
        return low <= high ? low...high : 1...104
    }

    private func poolTitle(_ pool: AntseedPools.Pool) -> String {
        let name = pool.profile?.name?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return name.isEmpty ? "Seller #\(pool.agentId)" : name
    }

    private func tokenText(_ base: String?, _ symbol: String) -> some View {
        let parts = AntseedFormat.tokenParts(base, symbol)
        return Text(verbatim: parts.display).monospacedDigit().help(parts.full ?? parts.display)
    }

    var body: some View {
        Group {
            AntseedActionGuideSection(steps: AntseedActionGraph.antsSteps(mode: mode)) { intent in
                switch intent {
                case .switchToUse: openUse()
                case .checkCliSetup: Task { await mode.recheck() }
                case .copyWalletAddress:
                    if case .ready(let addr) = mode.wallet { _ = Clipboard.copy(addr) }
                default: break
                }
            }
            Section {
            if !mode.canUseWallet {
                AntseedAdaptiveRow {
                    Text("An available Antseed wallet is required. Start Antseed in Use to create one.")
                        .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    if mode.wallet == .missing {
                        Button("Go to Use", action: openUse).buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    }
                }
            } else if let failure = mode.antsFailure { AntseedFailureRow(failure: failure) { Task { await mode.refreshAnts() } } }
            if let ants = mode.ants {
                LabeledContent("ANTS") { tokenText(ants.wallet?.ants, "ANTS") }
                LabeledContent("ETH") { tokenText(ants.wallet?.eth, "ETH") }
                if let epoch = ants.epoch?.current {
                    LabeledContent("Epoch") {
                        let boundary: String? = ants.epoch?.secondsToBoundary.map { secs in
                            if secs <= 0 { return "boundary reached" }
                            let units: Duration.UnitsFormatStyle.Unit = secs < 60 ? .seconds : .minutes
                            let allowed: Set<Duration.UnitsFormatStyle.Unit> = secs < 60 ? [units] : [.days, .hours, .minutes]
                            return "next in \(Duration.seconds(secs).formatted(.units(allowed: allowed, width: .abbreviated, maximumUnitCount: 2)))"
                        }
                        Text(verbatim: boundary.map { "\(epoch.formatted()) · \($0)" } ?? epoch.formatted()).monospacedDigit()
                    }
                }
                LabeledContent("Rewards") { tokenText(ants.rewards?.total, "ANTS") }
                if ants.wallet?.canTransfer == false {
                    Text("ANTS transfers aren't open yet.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                let notices = (ants.notices ?? []).map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
                ForEach(Array(notices.prefix(noticeLimit).enumerated()), id: \.offset) { _, notice in
                    Text(verbatim: notice).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                AntseedMoreButton(total: notices.count, limit: $noticeLimit, step: 10)
            } else if mode.canUseWallet && mode.antsFailure == nil {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity).accessibilityLabel("Loading ANTS")
            }
            let knownNoRewards = Antseed.hasPositiveUnits(mode.ants?.rewards?.total) == false
            AntseedAdaptiveRow {
                if knownNoRewards {
                    Text("No pending rewards to claim.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } else if knownNoGas {
                    Text("Add a little ETH on Base for gas before claiming rewards.")
                        .font(.caption)
                        .foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } trailing: {
                HStack(spacing: 8) {
                    AntseedPressPill(mode: mode) { $0 == .claimRewards }
                    Button("Claim Rewards") {
                        confirm(AntseedConfirm(title: "Claim rewards?", message: "Your pending ANTS rewards move to your wallet. The transaction needs a little ETH on Base.", button: "Claim Rewards", action: .claimRewards, reason: "Authenticate to claim ANTS rewards."))
                    }.controlSize(.small).fixedSize().disabled(!mode.canUseWallet || mode.ants == nil || knownNoRewards || knownNoGas)
                }
            }
            AntseedProcessRow(mode: mode, role: .dashboard, start: mode.openDashboard)
        } header: {
            AntseedAdaptiveRow {
                Text("Staking")
            } trailing: {
                HStack(spacing: 8) {
                    if mode.loadingAnts { ProgressView().controlSize(.mini).accessibilityLabel("Loading ANTS") }
                    Button("Refresh") { Task { await mode.refreshAnts() } }
                        .controlSize(.small)
                        .fixedSize()
                        .disabled(!mode.canUseWallet || mode.loadingAnts)
                }
            }
        }
        if let positions = mode.positions?.positions {
            Section("Positions") {
                if positions.isEmpty {
                    Text("No staked positions yet.").font(.callout).foregroundStyle(.secondary)
                } else {
                    ForEach(positions.prefix(positionLimit)) { row($0) }
                    AntseedMoreButton(total: positions.count, limit: $positionLimit)
                }
            }
        }
        if mode.canUseWallet {
            Section("Pools") {
                if let error = mode.pools?.sourceError { AntseedFailureRow(failure: AntseedFailure("Some pools missing", detail: error)) { Task { await mode.refreshAnts() } } }
                let pools = mode.pools?.pools ?? []
                if mode.pools == nil && mode.antsFailure == nil {
                    ProgressView().controlSize(.small).frame(maxWidth: .infinity).accessibilityLabel("Loading pools")
                } else if pools.isEmpty, mode.pools != nil {
                    Text("No seller pools yet.").font(.callout).foregroundStyle(.secondary)
                }
                let knownNoAnts = Antseed.hasPositiveUnits(mode.ants?.wallet?.ants) == false
                ForEach(pools.prefix(poolLimit)) { pool in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(verbatim: poolTitle(pool)).fontWeight(.medium).fixedSize(horizontal: false, vertical: true)
                        AntseedAdaptiveRow(alignment: .top) {
                            Text(verbatim: poolLine(pool)).font(.caption).foregroundStyle(.secondary).monospacedDigit().fixedSize(horizontal: false, vertical: true)
                        } trailing: {
                            TMFlowLayout(spacing: 8) {
                                if pool.stakeable == false { Text("Not open for stake").font(.caption).foregroundStyle(.secondary) }
                                else if knownNoAnts { Text("No ANTS balance").font(.caption).foregroundStyle(.secondary) }
                                else if knownNoGas { Text("Needs Base ETH gas").font(.caption).foregroundStyle(.orange) }
                                AntseedPressPill(mode: mode) { if case .stake(_, pool.agentId, _) = $0 { true } else { false } }
                                Button("Stake") { lock = .stake(pool) }.controlSize(.small).fixedSize()
                                    .disabled(!mode.canUseWallet || pool.stakeable == false || knownNoAnts || knownNoGas)
                            }
                        }
                    }
                }
                AntseedMoreButton(total: pools.count, limit: $poolLimit)
            }
        }
        }
        .onChange(of: mode.wallet) { lock = nil; leaving = nil; previewID = nil; acceptBurn = false }
        .onChange(of: mode.positions) { lock = nil; leaving = nil; previewID = nil; acceptBurn = false }
        .onChange(of: mode.pools) { lock = nil }
        .onChange(of: mode.ants?.wallet) { lock = nil; leaving = nil; previewID = nil; acceptBurn = false }
        .onChange(of: mode.canUseWallet) { if !mode.canUseWallet { lock = nil; leaving = nil; previewID = nil; acceptBurn = false } }
        .sheet(item: $lock) { AntseedLockSheet(lock: $0, epochs: epochs, epochSeconds: mode.ants?.epoch?.epochDuration, mode: mode).applyBreakUILayoutDirection() }
    }

    private func row(_ position: AntseedPositions.Position) -> some View {
        let previewing = leaving == position.id && mode.activity.contains { $0.id == previewID && $0.state == .running }
        return VStack(alignment: .leading, spacing: 6) {
            TMFlowLayout(spacing: 6) {
                Text(verbatim: "#\(position.id)").monospaced().monospacedDigit()
                if let agent = position.agentId { Text(verbatim: "· Seller #\(agent)").foregroundStyle(.secondary).monospacedDigit() }
                Text("·").foregroundStyle(.tertiary).accessibilityHidden(true)
                tokenText(position.amount, "ANTS")
                if let s = position.state?.trimmingCharacters(in: .whitespacesAndNewlines), !s.isEmpty {
                    Text("·").font(.caption).foregroundStyle(.tertiary).accessibilityHidden(true)
                    CalmStatusLabel(s.replacingOccurrences(of: "_", with: " ").capitalized, s.lowercased() == "active" ? .ready : .off)
                }
                if position.maxLocked == true { Text("· Max Lock").font(.caption).foregroundStyle(.secondary) }
                if let left = position.epochsRemaining {
                    if left > 0 {
                        let text = left == 1 ? "· 1 epoch left" : "· \(left.formatted()) epochs left"
                        Text(verbatim: text).font(.caption).foregroundStyle(.secondary).monospacedDigit()
                    } else if position.state?.lowercased() != "unlocked" {
                        Text("· Lock ended").font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            TMFlowLayout(spacing: 8) {
                AntseedPressPill(mode: mode) { if case .extend(position.id, _) = $0 { true } else { false } }
                Button("Extend") { lock = .extend(position) }.controlSize(.small).fixedSize().disabled(!mode.canUseWallet || knownNoGas)
                AntseedPressPill(mode: mode) { if case .maxLock(position.id, _) = $0 { true } else { false } }
                Button(position.maxLocked == true ? "Max Lock Off" : "Max Lock") { maxLock(position) }
                    .controlSize(.small)
                    .fixedSize()
                    .disabled(!mode.canUseWallet || knownNoGas)
                AntseedPressPill(mode: mode) { $0 == .withdrawPreview(positions: [position.id]) }
                Button("Withdraw") {
                    guard mode.canUseWallet, !previewing else { return }
                    let request = UUID()
                    previewID = request; leaving = position.id; acceptBurn = false
                    Task { await mode.press(.withdrawPreview(positions: [position.id]), title: "Withdrawal check for #\(position.id)", reason: "", id: request) }
                }.controlSize(.small).fixedSize().disabled(!mode.canUseWallet || previewing)
            }
            if leaving == position.id { withdrawal(position) }
        }
    }

    @ViewBuilder private func withdrawal(_ position: AntseedPositions.Position) -> some View {
        let check = mode.activity.first { $0.owner == mode.wallet && $0.id == previewID && $0.action == .withdrawPreview(positions: [position.id]) }
        let reviewed = check?.state == .succeeded && check?.lines.isEmpty == false
        if let check, !check.lines.isEmpty {
            ScrollView {
                Text(verbatim: check.lines.joined(separator: "\n")).font(.caption.monospaced())
                    .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
            }
            .scrollIndicators(.visible).environment(\.layoutDirection, .leftToRight).frame(maxHeight: min(previewMaxHeight, 320))
            .padding(8).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        if !reviewed {
            Text(check?.state == .running ? "Checking withdrawal…" : "A successful withdrawal check is required. Choose Withdraw to retry.")
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
        Toggle(isOn: $acceptBurn) {
            Text("I accept the early-exit burn").fixedSize(horizontal: false, vertical: true)
        }.toggleStyle(.checkbox).disabled(!reviewed)
        if knownNoGas {
            Text("Add a little ETH on Base for gas before withdrawing ANTS.")
                .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
        }
        TMFlowLayout(spacing: 8) {
            AntseedPressPill(mode: mode) { if case .withdraw(let ids, _) = $0 { ids == [position.id] } else { false } }
            Button("Withdraw ANTS", role: .destructive) {
                confirm(AntseedConfirm(
                    title: "Withdraw position #\(position.id)?",
                    message: acceptBurn ? "The ANTS returns to your wallet. Leaving before the lock ends burns part of it, as the check above shows." : "The ANTS returns to your wallet. If the lock hasn't ended, Antseed refuses unless you accept the burn.",
                    button: "Withdraw ANTS", action: .withdraw(positions: [position.id], acceptBurn: acceptBurn), reason: "Authenticate to withdraw ANTS position \(position.id).", destructive: true))
            }.controlSize(.small).fixedSize().disabled(!reviewed || !mode.canUseWallet || knownNoGas)
            Button("Close") { leaving = nil; previewID = nil; acceptBurn = false }.controlSize(.small).fixedSize()
        }
    }

    private func maxLock(_ position: AntseedPositions.Position) {
        let on = position.maxLocked != true
        confirm(AntseedConfirm(
            title: on ? "Turn on Max Lock for #\(position.id)?" : "Turn off Max Lock for #\(position.id)?",
            message: on ? "Position #\(position.id) keeps the longest lock and the most reward power until you turn Max Lock off. The transaction needs a little ETH on Base." : "A full lock countdown for position #\(position.id) starts next epoch. The transaction needs a little ETH on Base.",
            button: on ? "Turn On" : "Turn Off", action: .maxLock(position: position.id, on: on), reason: "Authenticate to change Max Lock on ANTS position \(position.id)."))
    }

    private func poolLine(_ pool: AntseedPools.Pool) -> String {
        var parts = ["Staked \(AntseedFormat.token(pool.activeStake, "ANTS"))"]
        if let bps = pool.powerShareBps {
            let share = min(max(Double(bps) / 10_000, 0), 1)
            parts.append("Share \(share.formatted(.percent.precision(.fractionLength(0...2))))")
        }
        if let reward = pool.projectedRewardPer1kPower ?? pool.lastEpochRewardPer1kPower {
            parts.append("Reward \(AntseedFormat.token(reward, "ANTS")) per 1k power")
        }
        if Antseed.hasPositiveUnits(pool.yourStake) == true {
            parts.append("Yours \(AntseedFormat.token(pool.yourStake, "ANTS"))")
        }
        return parts.joined(separator: " · ")
    }
}

/// Stake with a seller, or extend a position. The primary button states the lock, then Touch ID or the Mac password follows.
private struct AntseedLockSheet: View {
    let lock: AntseedAntsSection.Lock; let epochs: ClosedRange<Int>; let epochSeconds: Int?; let mode: AntseedMode
    @Environment(\.dismiss) private var dismiss; @State private var amount = ""; @State private var count: Int?

    private func sellerName(_ pool: AntseedPools.Pool) -> String {
        let n = pool.profile?.name?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return n.isEmpty ? "Seller #\(pool.agentId)" : n
    }

    var body: some View {
        let clamped = min(max(count ?? epochs.lowerBound, epochs.lowerBound), epochs.upperBound)
        let valid = AntseedAction.amount(amount, decimals: 18)
        let walletAntsExact = mode.ants?.wallet?.ants.map { Antseed.units($0, decimals: 18, places: 18) }
        let exceedsBalance: Bool = {
            guard case .stake = lock, let valid, let walletAntsExact else { return false }
            return Antseed.compareDecimal(valid, walletAntsExact) == .orderedDescending
        }()
        let knownNoGas = Antseed.hasPositiveUnits(mode.ants?.wallet?.eth) == false
        let canSubmit: Bool = {
            guard mode.canUseWallet, !knownNoGas else { return false }
            if case .stake = lock { return valid != nil && !exceedsBalance }
            return true
        }()
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                switch lock {
                case .stake(let pool):
                    Text("Stake ANTS").font(.headline)
                    AntseedAdaptiveRow(alignment: .top) {
                        Text("Seller").foregroundStyle(.secondary)
                    } trailing: {
                        Text(verbatim: sellerName(pool)).lineLimit(2).truncationMode(.middle).help(sellerName(pool))
                    }
                    AntseedAdaptiveRow {
                        Text("Amount").foregroundStyle(.secondary)
                    } trailing: {
                        HStack(spacing: 6) {
                            TextField("Amount", text: $amount, prompt: Text("100"))
                                .labelsHidden()
                                .textFieldStyle(.roundedBorder)
                                .monospacedDigit()
                                .environment(\.layoutDirection, .leftToRight)
                                .frame(minWidth: 100, idealWidth: 150, maxWidth: 180)
                            Text("ANTS").foregroundStyle(.secondary).fixedSize()
                        }
                    }
                    if exceedsBalance {
                        Text(verbatim: "Amount exceeds available balance (\(AntseedFormat.token(mode.ants?.wallet?.ants, "ANTS"))).")
                            .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                    }
                case .extend(let position):
                    Text(verbatim: "Extend #\(position.id)").font(.headline)
                }
                Stepper(value: Binding(get: { clamped }, set: { self.count = $0 }), in: epochs) { Text(verbatim: length(clamped)).monospacedDigit() }
                Text(verbatim: consequence(clamped, valid)).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                let hint: Text? = if !mode.canUseWallet {
                    Text("Wallet unavailable").font(.caption).foregroundStyle(.orange)
                } else if knownNoGas {
                    Text("Needs Base ETH for gas").font(.caption).foregroundStyle(.orange)
                } else if case .stake = lock, valid == nil {
                    Text("Enter an ANTS amount").font(.caption).foregroundStyle(.secondary)
                } else { nil }
                let cancelBtn = Button("Cancel", role: .cancel) { dismiss() }.fixedSize()
                let submitBtn = Button(buttonTitle()) {
                    switch lock {
                    case .stake(let pool):
                        guard let valid, !exceedsBalance, mode.canUseWallet else { return }
                        Task { await mode.press(.stake(ants: valid, agent: pool.agentId, epochs: clamped), title: "Stake \(valid) ANTS", reason: "Authenticate to stake \(valid) ANTS for \(clamped) \(clamped == 1 ? "epoch" : "epochs").") }
                    case .extend(let position):
                        guard mode.canUseWallet else { return }
                        Task { await mode.press(.extend(position: position.id, epochs: clamped), title: "Extend #\(position.id)", reason: "Authenticate to extend ANTS position \(position.id).") }
                    }
                    dismiss()
                }.buttonStyle(.cloakProminent).keyboardShortcut(.defaultAction).fixedSize().disabled(!canSubmit)
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { Spacer(); hint; cancelBtn; submitBtn }
                    TMFlowLayout(spacing: 8) { hint; cancelBtn; submitBtn }
                }
            }.padding(20)
        }.frame(minWidth: 320, idealWidth: 420, maxWidth: 480)
    }

    private func length(_ count: Int) -> String {
        let label = count == 1 ? "1 epoch" : "\(count.formatted()) epochs"
        guard let epochSeconds, epochSeconds > 0, epochSeconds <= Int.max / count else { return label }
        return "\(label) · about \(Duration.seconds(count * epochSeconds).formatted(.units(allowed: [.weeks, .days, .hours, .minutes], width: .wide, maximumUnitCount: 1)))"
    }

    private func consequence(_ count: Int, _ valid: String?) -> String {
        let span = count == 1 ? "1 epoch" : "\(count) epochs"
        switch lock {
        case .stake(let pool):
            return "\(valid ?? "Your") ANTS stays locked with \(sellerName(pool)) for \(span). Leaving early burns part of it. The transaction needs a little ETH on Base."
        case .extend(let position):
            return "Position #\(position.id) stays locked \(span) longer. Leaving early burns part of it. The transaction needs a little ETH on Base."
        }
    }

    private func buttonTitle() -> String {
        switch lock {
        case .stake: "Stake ANTS"
        case .extend: "Extend"
        }
    }
}
