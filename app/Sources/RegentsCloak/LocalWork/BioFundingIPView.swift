import CloakControl
import SwiftUI

/// Phase 6: Unified Read-Only Bio Launchpad Watchlist + Molecule IP & Tokenization Inspector.
/// Strictly separates Onchain State from Legal Rights ("Rights interpretation: Not computed by Cloak").
struct BioFundingIPView: View {
    @Bindable var store: BioStore
    let activeSnap: ScienceWorkspaceSnapshotDTO?
    let onExternalURL: (URL) -> Void
    @State private var showContracts = false
    @State private var launchesLimit = 20
    @State private var inspectionsLimit = 20

    private var launches: [BioLaunchListingDTO] { activeSnap?.launches ?? [] }
    private var inspections: [MoleculeTokenizationInspectionDTO] { activeSnap?.tokenization ?? [] }
    private var contracts: [ContractManifestEntryDTO] { activeSnap?.contracts ?? [] }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            launchpadSection
            moleculeTokenizationSection
            compiledContractsSection
        }
    }

    // MARK: - Bio Launchpad (Science-First Read-Only Discovery + Watchlist)

    private var launchpadSection: some View {
        let watchedCount = launches.filter(\.watched).count
        return VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Bio Launchpad").font(.headline).accessibilityAddTraits(.isHeader)
                    ScienceUI.wrappedNote("Science thesis first. Funding writes remain disabled until launchpad contracts are Live-verified.")
                }
            } trailing: {
                Text(verbatim: "\(ScienceUI.plural(watchedCount, "watched", "watched")) · \(ScienceUI.plural(launches.count, "listing", "listings"))")
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }

            if launches.isEmpty {
                ScienceUI.wrappedNote("No Bio Launchpad listings loaded.")
            } else {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 280), spacing: 12)], spacing: 12) {
                    ForEach(launches.prefix(launchesLimit)) { item in
                        BioLaunchCard(
                            listing: item,
                            isBusy: store.isBusy,
                            onToggleWatch: { Task { await store.toggleLaunchWatchlist(launchID: item.launchId) } },
                            onExternalURL: onExternalURL
                        )
                    }
                }
                BioPagedFooter(total: launches.count, limit: $launchesLimit, step: 20, noun: "listings")
            }
        }
        .bioCard(pad: 14, radius: 12, fill: 0.025)
    }

    // MARK: - Molecule Unified IP & Tokenization Inspector (Onchain != Legal)

    private var moleculeTokenizationSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Molecule IP & Tokenization Inspector").font(.headline).accessibilityAddTraits(.isHeader)
                    ScienceUI.wrappedNote("Base Labs (Source-observed) and Legacy Ethereum IP-NFT (Documented) stay strictly read-only.")
                }
            } trailing: {
                StatusPill("Read-Only Inspector", .off, symbol: "eye")
            }

            if inspections.isEmpty {
                ScienceUI.wrappedNote("No tokenization contracts loaded.")
            } else {
                ForEach(inspections.prefix(inspectionsLimit)) { item in
                    TokenizationSplitCard(inspection: item, onExternalURL: onExternalURL)
                }
                BioPagedFooter(total: inspections.count, limit: $inspectionsLimit, step: 20, noun: "targets")
            }
        }
        .bioCard(pad: 14, radius: 12, fill: 0.025)
    }

    // MARK: - Compiled Pinned Contract Manifest (Full-Row Clickable Disclosure)

    private var compiledContractsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button {
                showContracts.toggle()
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: showContracts ? "chevron.down" : "chevron.right")
                        .font(.caption.weight(.semibold)).foregroundStyle(.secondary).frame(width: 12)
                    Text(verbatim: "Pinned Contract Registry (\(contracts.count.formatted()))")
                        .font(.subheadline.weight(.semibold)).monospacedDigit()
                    Spacer(minLength: 4)
                    Text("Fail-closed · Runtime APIs cannot widen")
                        .font(.caption2).foregroundStyle(.secondary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(.isHeader)

            if showContracts {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: 8)], spacing: 8) {
                    ForEach(contracts.prefix(20)) { c in
                        let ev = ScienceUI.evidenceStatus(c.evidenceState)
                        HStack(spacing: 8) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(verbatim: "\(c.name) · Chain \(c.chainId)")
                                    .font(.caption.weight(.medium)).monospacedDigit()
                                Text(verbatim: c.address)
                                    .font(.caption2.monospaced()).foregroundStyle(.secondary)
                                    .lineLimit(1).truncationMode(.middle)
                                    .environment(\.layoutDirection, .leftToRight)
                                    .help(c.address)
                            }.frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                            StatusPill(ev.title, ev.tone)
                        }
                        .padding(8)
                        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 7))
                    }
                }
                .padding(.top, 4)
            }
        }
        .bioCard(pad: 14, radius: 12, fill: 0.02)
    }
}

private struct BioLaunchCard: View {
    let listing: BioLaunchListingDTO
    let isBusy: Bool
    let onToggleWatch: () -> Void
    let onExternalURL: (URL) -> Void

    var body: some View {
        let title = ScienceUI.nonEmpty(listing.name, listing.launchId)
        let ev = ScienceUI.evidenceStatus(listing.evidenceState, readOnlySuffix: true)
        VStack(alignment: .leading, spacing: 6) {
            TMFlowLayout(spacing: 6) {
                Text(verbatim: title).font(.callout.weight(.semibold)).lineLimit(2).help(title)
                StatusPill(ev.title, ev.tone)
            }
            ScienceUI.wrappedNote(listing.thesisSummary, color: .primary, lineLimit: 4)
            ScienceUI.wrappedNote(listing.fundingStatus)
            Text(verbatim: "Chain \(listing.chainId) · \(listing.contractAddress)")
                .font(.caption2.monospaced()).foregroundStyle(.secondary)
                .lineLimit(1).truncationMode(.middle)
                .environment(\.layoutDirection, .leftToRight)
                .help(listing.contractAddress)
            Spacer(minLength: 2)
            TMFlowLayout(spacing: 8) {
                Button {
                    onToggleWatch()
                } label: {
                    Label(listing.watched ? "Watching" : "Watch", systemImage: listing.watched ? "bookmark.fill" : "bookmark")
                }
                .buttonStyle(.cloakPush).controlSize(.small)
                .disabled(isBusy)
                if let url = URL(string: listing.browserUrl), url.scheme == "https" {
                    ScienceUI.externalLinkButton("Open on Bio", url: url, onExternalURL: onExternalURL)
                }
            }
        }
        .bioCard(pad: 12, radius: 10, fill: 0.025)
    }
}

private struct TokenizationSplitCard: View {
    let inspection: MoleculeTokenizationInspectionDTO
    let onExternalURL: (URL) -> Void

    var body: some View {
        let chain = inspection.onchainState
        let legal = inspection.legalRights
        let ev = ScienceUI.evidenceStatus(chain.evidenceState, readOnlySuffix: true)
        VStack(alignment: .leading, spacing: 8) {
            Text(verbatim: ScienceUI.nonEmpty(inspection.title, inspection.targetId))
                .font(.callout.weight(.semibold))
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 12) {
                    onchainCard(chain: chain, ev: ev).frame(minWidth: 260, maxWidth: .infinity)
                    legalCard(legal: legal).frame(minWidth: 260, maxWidth: .infinity)
                }
                VStack(alignment: .leading, spacing: 10) {
                    onchainCard(chain: chain, ev: ev)
                    legalCard(legal: legal)
                }
            }
        }
        .bioCard(pad: 12, radius: 10, fill: 0.02)
    }

    private func onchainCard(chain: OnchainIpStateDTO, ev: (title: String, tone: Tone)) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(spacing: 6, verticalSpacing: 4) {
                Label("Onchain State", systemImage: "link").font(.caption.weight(.semibold))
            } trailing: {
                StatusPill(ev.title, ev.tone)
            }
            Text(verbatim: "\(chain.contractName) · \(chain.chainName) (Chain \(chain.chainId))")
                .font(.caption.weight(.medium)).monospacedDigit()
            Text(verbatim: chain.contractAddress)
                .font(.caption2.monospaced()).foregroundStyle(.secondary)
                .lineLimit(1).truncationMode(.middle)
                .environment(\.layoutDirection, .leftToRight)
                .help(chain.contractAddress)
            Text(verbatim: chain.eip55Verified ? "EIP-55 checksum verified · Read-only" : "Lowercase address — pending EIP-55 checksum corroboration · Read-only")
                .font(.caption2).foregroundStyle(chain.eip55Verified ? .secondary : .orange)
            ScienceUI.wrappedNote(chain.observedSummary)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    private func legalCard(legal: LegalRightsNoticeDTO) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(spacing: 6, verticalSpacing: 4) {
                Label("Legal Rights", systemImage: "scale.3d").font(.caption.weight(.semibold)).foregroundStyle(.orange)
            } trailing: {
                StatusPill("Human Only", .working, symbol: "person.badge.shield.checkmark")
            }
            Text(verbatim: legal.rightsInterpretation)
                .font(.callout.weight(.semibold)).foregroundStyle(.orange)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("cloak.bio.funding.rightsNotComputed")
            ScienceUI.wrappedNote(legal.ownershipWarning, color: .primary)
            ScienceUI.wrappedNote("Agents cannot accept legal terms, transfer lab ownership, or compute patent ownership percentages.")
            if let url = URL(string: legal.browserHandoffUrl), url.scheme == "https" {
                ScienceUI.externalLinkButton("Review on Molecule", url: url, onExternalURL: onExternalURL)
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.orange.opacity(0.06), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.orange.opacity(0.22), lineWidth: 0.75))
    }
}
