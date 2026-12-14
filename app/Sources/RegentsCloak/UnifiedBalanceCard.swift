import CloakChat
import CloakSupervisor
import SwiftUI

/// Projects Cloak's self-custodial rails into a `UnifiedBalanceSummary` with zero extra network calls.
@MainActor
enum UnifiedBalanceBuilder {
    static func snapshot(
        settings: AppSettings, wallet: Wallet, veniceMode: VeniceMode,
        surplusMode: SurplusMode? = nil, arcMode: ArcMode, payer: Payer, nearMode: NearMode
    ) -> UnifiedBalanceSummary {
        let boundlessDeposit = (wallet.look?.deposit).flatMap { $0.gone == true ? nil : $0.left.units } ?? 0
        let keyAccount = veniceMode.keyAccount
        let arcTotal = arcMode.status.map { $0.erc20Units.units &+ ($0.gatewayArcUnits?.units ?? 0) &+ ($0.gatewayBaseUnits?.units ?? 0) &+ ($0.gatewayEthUnits?.units ?? 0) } ?? 0
        return UnifiedBalanceSummary(inputs: .init(
            profile: settings.effectiveSecurityProfile,
            boundlessDepositMicroUSD: boundlessDeposit,
            boundlessWalletMicroUSD: wallet.look?.balance.units ?? 0,
            boundlessReadFailed: wallet.look == nil && wallet.readStop != nil,
            veniceCreditMicroUSD: settings.venicePays == .wallet ? UnifiedBalanceSummary.microUSD(fromDecimal: veniceMode.credit?.usd) : 0,
            veniceWalletMicroUSD: veniceMode.funds?.units ?? 0,
            veniceKeySaved: veniceMode.hasKey == true,
            veniceUsesKey: settings.venicePays == .key,
            veniceAccountDIEMMicroUSD: keyAccount?.diem.map { UnifiedBalanceSummary.microUSD(fromDecimal: $0) },
            veniceAccountUSDMicroUSD: keyAccount?.usd.map { UnifiedBalanceSummary.microUSD(fromDecimal: $0) },
            veniceAccountBundledMicroUSD: keyAccount?.bundledCredits.map { UnifiedBalanceSummary.microUSD(fromDecimal: $0) },
            veniceAccountAccessPermitted: keyAccount?.canSpend,
            veniceAccountExpired: keyAccount?.isExpired() ?? false,
            veniceAccountCheckFailed: keyAccount == nil && veniceMode.keyAccountStop != nil,
            surplusCreditMicroUSD: settings.surplusPays == .key ? UnifiedBalanceSummary.microUSD(fromDecimal: surplusMode?.keyAccount?.usd) : 0,
            surplusWalletMicroUSD: surplusMode?.funds?.units ?? 0,
            surplusKeySaved: surplusMode?.hasKey == true,
            surplusUsesKey: settings.surplusPays == .key,
            arcBridgeMicroUSD: arcTotal,
            nearKeySaved: nearMode.hasKey == true,
            nearKeyRejected: nearMode.keyVerification == .rejected,
            zkAPIPrivateGwei: payer.withdrawal?.privateBalance ?? 0,
            zkAPIFundingGwei: UnifiedBalanceSummary.gwei(fromWeiString: payer.funding?.ethBalance),
            zkAPIDepositExpired: payer.band(at: .now) == .due,
            zkAPIDepositClosed: payer.state == .taken,
            zkAPIReadFailed: payer.state == .unread && payer.readStop != nil))
    }
}

/// Whole-fleet readiness and live account credits across all Cloud AI providers (wallets, API keys, OAuth).
struct CloudReadinessOverview: Equatable {
    struct CreditChip: Identifiable, Equatable {
        let id: SettingsView.CloudProviderTab
        let title: String
        let value: String
    }
    let readyCount: Int
    let totalCount: Int
    let fundedWalletCount: Int
    let apiKeyOrAccountCount: Int
    let accountCredits: [CreditChip]
}

struct UnifiedBalanceCard: View {
    let summary: UnifiedBalanceSummary
    var readiness: CloudReadinessOverview? = nil
    var primaryActionTitle: String? = nil
    var primaryActionBusy: Bool = false
    var secondaryActionTitle: String? = nil
    var secondaryAction: (() -> Void)? = nil
    var lastRefreshedAt: Date? = nil
    var arrivalTarget: ArrivalTarget? = nil
    var primaryAction: (() -> Void)? = nil
    var onSelectProvider: ((SettingsView.CloudProviderTab) -> Void)? = nil
    var embeddedInForm: Bool = true
    @State private var showEmptyRails = false
    @ScaledMetric(relativeTo: .title) private var totalSize: CGFloat = 24

    private var isETHOnly: Bool { summary.chains.count == 1 && summary.chains.first?.id == .ethereum }
    private var hasAnyWalletBalance: Bool { summary.chains.contains(where: \.hasBalance) }
    private var headlineText: String {
        if hasAnyWalletBalance {
            return isETHOnly ? UnifiedBalanceSummary.formatETH(gwei: summary.totalZkAPIGwei) : summary.formattedTotalUSD
        }
        if let r = readiness, r.readyCount > 0 {
            return "\(r.readyCount) of \(r.totalCount) ready"
        }
        return isETHOnly ? UnifiedBalanceSummary.formatETH(gwei: summary.totalZkAPIGwei) : summary.formattedTotalUSD
    }
    private var readinessSubtitle: String? {
        guard let r = readiness else { return nil }
        if !hasAnyWalletBalance && r.readyCount > 0 {
            return "API keys & accounts active · \(summary.formattedTotalUSD) in self-custodial wallets"
        }
        if r.readyCount == 0 {
            return "0 of \(r.totalCount) providers ready · add an API key or fund a wallet below"
        }
        var parts: [String] = ["\(r.readyCount) of \(r.totalCount) providers ready"]
        if r.fundedWalletCount > 0 { parts.append("\(r.fundedWalletCount) funded \(r.fundedWalletCount == 1 ? "wallet" : "wallets")") }
        if r.apiKeyOrAccountCount > 0 { parts.append("\(r.apiKeyOrAccountCount) \(r.apiKeyOrAccountCount == 1 ? "key / account" : "keys & accounts")") }
        return parts.joined(separator: " · ")
    }

    var body: some View {
        if embeddedInForm {
            Section { contentRows }
        } else {
            VStack(alignment: .leading, spacing: 12) { contentRows }
                .padding(14)
                .background(Color.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
        }
    }

    @ViewBuilder private var contentRows: some View {
        let heroLeft = VStack(alignment: .leading, spacing: 3) {
            Text(hasAnyWalletBalance ? "Self-custodial balance" : "Cloud overview")
                .font(.caption.weight(.medium))
                .foregroundStyle(.secondary)
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(headlineText)
                    .font(.system(size: totalSize, weight: .semibold, design: .rounded).monospacedDigit())
                    .tracking(-0.4)
                    .foregroundStyle(.primary).lineLimit(1).minimumScaleFactor(0.75)
                if hasAnyWalletBalance, !isETHOnly, let ethText = summary.zkAPIETHText {
                    Text("+ \(ethText)").font(.callout.weight(.medium).monospacedDigit()).foregroundStyle(.secondary).lineLimit(1).minimumScaleFactor(0.8)
                }
            }
            if let sub = readinessSubtitle {
                Text(sub).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
        let actions = HStack(spacing: 8) {
            if let lastRefreshedAt, !primaryActionBusy {
                Text("Updated \(lastRefreshedAt.formatted(date: .omitted, time: .standard))")
                    .font(.caption2.monospacedDigit()).foregroundStyle(.tertiary).lineLimit(1)
            }
            if let secondaryActionTitle, let secondaryAction {
                Button(secondaryActionTitle, action: secondaryAction).buttonStyle(.cloakPush).controlSize(.small).fixedSize()
            }
            if let primaryActionTitle, let primaryAction {
                let btn = Button(action: primaryAction) {
                    HStack(spacing: 5) {
                        if primaryActionBusy { ProgressView().controlSize(.mini) }
                        Text(primaryActionBusy ? "Refreshing…" : primaryActionTitle).lineLimit(1)
                    }
                }.buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(primaryActionBusy)
                if let arrivalTarget { btn.arrivalPulse(arrivalTarget, cornerRadius: 7) } else { btn }
            }
        }
        AdaptiveSplitRow(alignment: .top, spacing: 10, verticalSpacing: 8, trailingWrap: .trailing) {
            heroLeft
        } trailing: {
            actions
        }

        if let credits = readiness?.accountCredits, !credits.isEmpty {
            TMFlowLayout(spacing: 6) {
                Text("Account credits").font(.caption2.weight(.medium)).foregroundStyle(.secondary).padding(.trailing, 2).padding(.vertical, 4)
                ForEach(credits) { chip in
                    Button { onSelectProvider?(chip.id) } label: {
                        HStack(spacing: 5) {
                            CloudProviderLogo(provider: chip.id, size: 13)
                            Text(chip.title).font(.caption.weight(.medium)).foregroundStyle(.primary)
                            Text(chip.value).font(.caption.weight(.semibold).monospacedDigit()).foregroundStyle(.secondary)
                        }
                        .padding(.horizontal, 8).padding(.vertical, 4)
                        .background(Color.primary.opacity(0.055), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(Color.primary.opacity(0.09), lineWidth: 0.75))
                    }
                    .buttonStyle(.plain)
                    .tip("Open \(chip.title) settings")
                }
            }
        }

        if hasAnyWalletBalance || showEmptyRails || readiness == nil {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 155), spacing: 8, alignment: .top)], alignment: .leading, spacing: 8) {
                ForEach(summary.chains) { chain in
                    chainTile(chain)
                }
            }
        } else if !summary.chains.isEmpty {
            HStack(spacing: 8) {
                Text("On-chain rails (\(summary.chains.map(\.name).joined(separator: " · "))): \(summary.formattedTotalUSD)")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                Spacer(minLength: 4)
                Button("Show rails") { withAnimation(Motion.quick) { showEmptyRails = true } }
                    .buttonStyle(.borderless).font(.caption)
            }
            .padding(.top, 2)
        }

        if summary.isLowBalance {
            Label("Running low — consider topping up $5–$20 on your preferred chain.", systemImage: "exclamationmark.circle.fill")
                .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
        } else if summary.exceedsBetaGuidance {
            Label("Beta reminder: keep cloud wallet balances small ($5–$20) and keep an encrypted .cloakvault backup.", systemImage: "shield.lefthalf.filled")
                .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func chainTile(_ chain: UnifiedBalanceSummary.ChainRow) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 5) {
                Text(chain.name).font(.caption.weight(.semibold)).foregroundStyle(chain.hasBalance ? .primary : .secondary)
                Text(chain.assetLabel).font(.caption2).foregroundStyle(.tertiary)
                Spacer(minLength: 2)
            }
            Text(chain.amountText)
                .font(.callout.monospacedDigit().weight(chain.hasBalance ? .semibold : .regular))
                .foregroundStyle(chain.hasBalance ? .primary : .secondary)
                .lineLimit(1).minimumScaleFactor(0.8)
            if let detail = chain.detailText {
                Text(detail).font(.caption2.monospacedDigit()).foregroundStyle(.secondary).lineLimit(2).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, 10).padding(.vertical, 8)
        .frame(maxWidth: .infinity, minHeight: 54, alignment: .topLeading)
        .background(Color.primary.opacity(chain.hasBalance ? 0.06 : 0.025), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(chain.hasBalance ? 0.12 : 0.06), lineWidth: 0.75))
        .opacity(chain.hasBalance ? 1.0 : 0.72)
        .tip(Self.chainTooltip(chain.id))
    }

    private static func chainTooltip(_ id: UnifiedBalanceSummary.ChainID) -> String {
        switch id {
        case .arc: "Arc USDC — fast bridge & settlement rail across Cloak wallets."
        case .base: "Base USDC — funds Base x402 and credit-backed cloud providers."
        case .tempo: "Tempo USDC.e — pay-per-message MPP inference balance."
        case .ethereum: "Ethereum ETH — unlinkable zero-knowledge deposits over Tor."
        }
    }
}
