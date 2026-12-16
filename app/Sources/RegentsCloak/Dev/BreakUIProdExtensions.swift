#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
import CloakChat
import SwiftUI

extension TacitBreakUIFixture {
    var liveState: TacitPreviewSession.LiveStatusState {
        liveSnapshot.map { .loaded($0) } ?? .idle
    }

    var pqCoverageState: TacitPreviewSession.PQCoverageState {
        pqCoverage.map { .checked($0) } ?? .idle
    }

    var vanityState: TacitPreviewSession.VanityMinerState {
        vanityResult.map {
            .stopped(best: $0, totalIterations: UInt64($0.iterationsRun))
        } ?? .idle
    }

    var archiveState: TacitPreviewSession.ArchiveState {
        guard let report else { return .idle }
        let copies = max(1, moveRepeat ?? 1)
        guard copies > 1, let seed = report.moves.first else { return .verified(report) }
        let expanded = (0..<copies).map { index in
            StarfishMoveDTO(
                block: seed.block + index,
                position: index,
                bookmark: "STARFISH V2 | \(report.chainId) | \(seed.block + index) | \(index) | 0x"
                    + String(repeating: "cd", count: 32),
                destination: seed.destination,
                item: "0x" + String(format: "%064x", index + 1),
                totals: seed.totals
            )
        }
        return .verified(
            StarfishArchiveReportDTO(
                example: report.example,
                chainId: report.chainId,
                blockCount: report.blockCount,
                moves: expanded
            )
        )
    }

    var proverState: TacitPreviewSession.ProverState {
        guard let status = proverStatus else { return .unchecked }
        return proverHealthy == true ? .healthy(status) : .unavailable(status)
    }

    var payDraft: TacitPayDraft? {
        guard let amount = payAmount else { return nil }
        return try? TacitPayDraft.build(
            asset: payAsset ?? .eth,
            amountText: amount,
            memo: payMemo ?? ""
        )
    }

    var payError: String? {
        guard let amount = payAmount else { return nil }
        do {
            _ = try TacitPayDraft.build(
                asset: payAsset ?? .eth,
                amountText: amount,
                memo: payMemo ?? ""
            )
            return nil
        } catch {
            return error.localizedDescription
        }
    }

    var managedWorkerState: TacitPreviewSession.ManagedWorkerState {
        if let kind = managedWorkerKind, let pid = managedWorkerPid {
            return .running(
                kind: kind,
                pid: pid,
                sandboxSummary: managedWorkerSandboxSummary
                    ?? "sandbox-exec: loopback localhost:47815 only"
            )
        }
        if let pause = managedWorkerPauseReason {
            return .pausedByQoS(kind: managedWorkerKind ?? .prover, reason: pause)
        }
        return .stopped
    }
}

extension ShieldedWalletView {
    static func breakUIOverview(searchQuery: String = "") -> AnyView {
        AnyView(PrivateFundsOverviewView(onSelect: { _ in }, onExternalURL: { _ in }, initialSearchQuery: searchQuery))
    }

    static func breakUIDevShell(rail: PrivateFundsRail, wallet: ShieldedWallet? = nil) -> AnyView {
        AnyView(
            GeometryReader { geo in
                let showSidebar = geo.size.width >= 900
                HStack(spacing: 0) {
                    if showSidebar {
                        PrivateFundsSidebar(selection: .constant(rail))
                            .frame(width: 196)
                            .background(.bar)
                        Divider()
                    }
                    VStack(spacing: 0) {
                        if rail == .overview {
                            PrivateFundsOverviewView(onSelect: { _ in }, onExternalURL: { _ in })
                        } else if rail == .privacyPools, let wallet {
                            WalletScreens(previewWallet: wallet, mode: .privacyPools, initialTab: .privacyPools)
                        } else if rail == .railgun, let wallet {
                            WalletScreens(previewWallet: wallet, mode: .railgun, initialTab: .overview)
                        } else if rail == .pqaiEthereum {
                            PqaiEthereumView(onSelectRail: { _ in }, onExternalURL: nil)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        )
    }

    static func breakUIPrivacyPools(wallet: ShieldedWallet, tab: Int) -> AnyView {
        let target: ShieldedWalletTab = tab == 1 ? .fundAI : (tab == 2 ? .walletAndNodes : .privacyPools)
        return AnyView(WalletScreens(previewWallet: wallet, mode: .privacyPools, initialTab: target))
    }

    static func breakUIRailgun(wallet: ShieldedWallet, tab: Int) -> AnyView {
        let target: ShieldedWalletTab = tab == 1 ? .poolAndNotes : (tab == 2 ? .swap : (tab == 3 ? .fundAI : .overview))
        return AnyView(WalletScreens(previewWallet: wallet, mode: .railgun, initialTab: target))
    }
}

extension AztecWalletView {
    static func breakUIView(wallet: AztecWallet, tab: AztecTab = .zkMoney) -> AnyView {
        AnyView(AztecWalletView(previewWallet: wallet, onOpenEvmWallet: {}, initialTab: tab))
    }

    static func breakUISendSheet(wallet: AztecWallet) -> AnyView {
        AnyView(AztecWalletView(previewWallet: wallet, initialTab: .assets).sendOrReviewSheet)
    }

    static func breakUIBridgeSheet(wallet: AztecWallet) -> AnyView {
        AnyView(AztecWalletView(previewWallet: wallet, initialTab: .assets).bridgeSheet)
    }

    static func breakUIClaimSheet(wallet: AztecWallet, claim: AztecBalancesSnapshot.PendingBridgeClaim) -> AnyView {
        AnyView(AztecWalletView(previewWallet: wallet, initialTab: .assets).claimBridgeSheet(claim))
    }

    static func breakUIExportSheet(wallet: AztecWallet) -> AnyView {
        AnyView(AztecWalletView(previewWallet: wallet, initialTab: .assets).exportBackupSheet)
    }
}
#endif
