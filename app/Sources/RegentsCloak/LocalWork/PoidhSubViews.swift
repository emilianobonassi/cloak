import AppKit
import CloakChat
import SwiftUI

enum PoidhWorkspaceTab: String, CaseIterable, Identifiable {
    case discover = "Discover"
    case myPoidh = "My POIDH"
    case post = "Post"
    case wallet = "Wallet"

    var id: String { rawValue }
    var symbol: String {
        switch self {
        case .discover: "sparkles.rectangle.stack"
        case .myPoidh: "person.crop.square"
        case .post: "plus.square"
        case .wallet: "wallet.bifold"
        }
    }
}

struct PoidhMediaPreviewItem: Identifiable, Equatable {
    let id: String
    let title: String
    let subtitle: String
    let imageData: Data
    let sourceURL: URL?
}

/// Safe raster image decoder using `NSImage(data:)` strictly on Rust-verified PNG/JPEG/GIF/WebP bytes.
enum PoidhImageDecoder {
    static func image(from media: PoidhClaimMediaDTO?) -> NSImage? {
        guard let media, let data = Data(base64Encoded: media.imageBase64) else { return nil }
        return NSImage(data: data)
    }

    static func data(from media: PoidhClaimMediaDTO?) -> Data? {
        guard let media else { return nil }
        return Data(base64Encoded: media.imageBase64)
    }
}

struct PoidhChainDot: View {
    let network: PoidhID.Network

    private var color: Color {
        switch network {
        case .base: Color(red: 0.05, green: 0.36, blue: 0.96)
        case .arbitrum: Color(red: 0.13, green: 0.56, blue: 0.86)
        case .ethereum: Color.secondary
        }
    }

    var body: some View {
        HStack(spacing: 5) {
            Circle().fill(color).frame(width: 7, height: 7)
            Text(network.name).font(.caption.weight(.medium)).foregroundStyle(.secondary)
        }
        .fixedSize()
    }
}

// MARK: - Visual Bounty Card (Discover Grid / List)

struct PoidhBountyCard: View {
    let bounty: PoidhBounty
    let ethUsdRate: Double?
    let isPinned: Bool
    let hasPin: Bool
    let isVerified: Bool
    let busy: Bool
    let now: Date
    let onPin: () -> Void
    let onInspect: () -> Void

    private var usdText: String? {
        PoidhMoney.usdLabel(amountWei: bounty.amountWei, indexedPriceUsd: bounty.priceUsd, ethUsdRate: ethUsdRate)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(alignment: .top, spacing: 8) {
                TMFlowLayout(spacing: 6, lineSpacing: 4) {
                    PoidhChainDot(network: bounty.id.network)
                    Text("#\(bounty.id.number.formatted())")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.tertiary)
                    StatusPill(bounty.kind, bounty.multiplayer ? .working : .off).fixedSize()
                    if bounty.stage == .voting {
                        StatusPill(bounty.voteDeadline.map { now >= $0 ? "Vote ready" : "Voting" } ?? "Voting", .attention).fixedSize()
                    }
                    if let album = bounty.album {
                        Text("/\(album)")
                            .font(.caption2.weight(.medium))
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(Color.primary.opacity(0.06), in: Capsule())
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .frame(maxWidth: 150, alignment: .leading)
                            .help("/\(album)")
                    }
                    if isVerified {
                        Image(systemName: "checkmark.shield.fill")
                            .font(.caption)
                            .foregroundStyle(.green)
                            .help("Verified on POIDH v3 contract")
                            .accessibilityLabel("Verified on POIDH v3 contract")
                    }
                }
            } trailing: {
                VStack(alignment: .trailing, spacing: 1) {
                    if let usdText {
                        Text(usdText)
                            .font(.title3.weight(.bold))
                            .monospacedDigit()
                            .lineLimit(1)
                            .minimumScaleFactor(0.75)
                        Text(bounty.compactReward)
                            .font(.caption)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .minimumScaleFactor(0.8)
                    } else {
                        Text(bounty.compactReward)
                            .font(.headline.weight(.bold))
                            .monospacedDigit()
                            .lineLimit(1)
                            .minimumScaleFactor(0.75)
                    }
                }
                .frame(maxWidth: 190, alignment: .trailing)
                .help(bounty.reward)
            }

            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: bounty.displayTitle)
                    .font(.headline)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
                    .help(bounty.displayTitle)
                let preview = bounty.requirementsPreview
                Text(verbatim: preview.isEmpty ? "No proof requirements written yet." : preview)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Divider()

            AdaptiveSplitRow(spacing: 8) {
                TMFlowLayout(spacing: 8, lineSpacing: 4) {
                    Label(bounty.submissions, systemImage: "photo.stack")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                    if let created = bounty.createdAt {
                        Text(PoidhMoney.shortTimestamp(created, relativeTo: now))
                            .font(.caption)
                            .foregroundStyle(.tertiary)
                    }
                }
            } trailing: {
                HStack(spacing: 8) {
                    Button(isPinned ? "Unpin" : "Pin", action: onPin)
                        .controlSize(.small)
                        .disabled(busy)
                        .fixedSize()
                        .help("Pin to compare two bounties side by side.")
                        .accessibilityIdentifier("cloak.poidh.pin.\(bounty.id.network.slug).\(bounty.id.number)")
                        .accessibilityLabel("\(isPinned ? "Unpin" : "Pin") \(bounty.id.label)")
                    Button(hasPin && !isPinned ? "Compare" : "Open", action: onInspect)
                        .buttonStyle(.cloakProminent)
                        .controlSize(.small)
                        .disabled(busy)
                        .fixedSize()
                        .accessibilityIdentifier("cloak.poidh.inspect.\(bounty.id.network.slug).\(bounty.id.number)")
                        .accessibilityLabel("\(hasPin && !isPinned ? "Compare" : "Open") \(bounty.id.label)")
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(Color(nsColor: .controlBackgroundColor))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(isPinned ? Color.accentColor.opacity(0.6) : Color.primary.opacity(0.08), lineWidth: isPinned ? 1.5 : 1)
        )
    }
}

// MARK: - Visual Claim Gallery Card & Lightbox

struct PoidhClaimGalleryCard: View {
    let claim: PoidhIndexedClaim
    let media: PoidhClaimMediaDTO?
    let loadingMedia: Bool
    let mediaError: String?
    let canAccept: Bool
    let canStartVote: Bool
    let busy: Bool
    let onRetryMedia: () -> Void
    let onPreview: (PoidhMediaPreviewItem) -> Void
    let onAccept: () -> Void
    let onStartVote: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            mediaFrame
            VStack(alignment: .leading, spacing: 4) {
                TMFlowLayout(spacing: 6) {
                    Text(verbatim: claim.displayTitle)
                        .font(.callout.weight(.semibold))
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                    if claim.isAccepted {
                        StatusPill("Winner", .ready, symbol: "trophy.fill").fixedSize()
                    }
                }
                if !claim.description.isEmpty {
                    Text(verbatim: claim.description)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(3)
                        .fixedSize(horizontal: false, vertical: true)
                }
                AdaptiveSplitRow(spacing: 6) {
                    Text(verbatim: claim.displayAuthor)
                        .font(.caption2.weight(.medium))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight)
                        .help(claim.issuerAddress)
                } trailing: {
                    if let cid = claim.claimId {
                        Text("#\(cid.formatted())")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.tertiary)
                    }
                }
            }
            if canAccept || canStartVote {
                Divider()
                HStack(spacing: 6) {
                    if canAccept {
                        Button("Accept Winner…", action: onAccept)
                            .buttonStyle(.cloakProminent)
                            .controlSize(.small)
                            .disabled(busy)
                            .fixedSize()
                    }
                    if canStartVote {
                        Button("Start Vote…", action: onStartVote)
                            .controlSize(.small)
                            .disabled(busy)
                            .fixedSize()
                    }
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .strokeBorder(claim.isAccepted ? Color.green.opacity(0.45) : Color.primary.opacity(0.08), lineWidth: 1)
        )
    }

    @ViewBuilder
    private var mediaFrame: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(Color.primary.opacity(0.045))
            if let nsImg = PoidhImageDecoder.image(from: media), let rawData = PoidhImageDecoder.data(from: media) {
                Button {
                    onPreview(PoidhMediaPreviewItem(
                        id: claim.id,
                        title: claim.displayTitle,
                        subtitle: "By \(claim.displayAuthor)",
                        imageData: rawData,
                        sourceURL: claim.uri.flatMap(URL.init(string:))
                    ))
                } label: {
                    Image(nsImage: nsImg)
                        .resizable()
                        .scaledToFill()
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .clipped()
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Preview proof image for \(claim.displayTitle)")
            } else if loadingMedia {
                VStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text("Loading proof media…").font(.caption2).foregroundStyle(.secondary)
                }
            } else if let mediaError {
                VStack(spacing: 6) {
                    Image(systemName: "photo.badge.exclamationmark")
                        .font(.title3)
                        .foregroundStyle(.secondary)
                    Text(verbatim: mediaError)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .lineLimit(2)
                        .padding(.horizontal, 8)
                    Button("Retry", action: onRetryMedia)
                        .controlSize(.mini)
                }
            } else {
                VStack(spacing: 4) {
                    Image(systemName: "doc.text.image")
                        .font(.title3)
                        .foregroundStyle(.tertiary)
                    Text(claim.uri?.isEmpty == false ? "External proof link" : "No media attached")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .frame(height: 148)
        .frame(maxWidth: .infinity)
        .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
    }
}

struct PoidhMediaLightboxSheet: View {
    let item: PoidhMediaPreviewItem
    let onOpenExternal: (URL) -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        ActionSheetChrome(
            title: item.title,
            subtitle: item.subtitle,
            symbol: "photo",
            width: 680,
            minWidth: 360,
            height: 540,
            onDismissRequest: { dismiss() }
        ) {
            VStack(spacing: 12) {
                if let img = NSImage(data: item.imageData) {
                    Image(nsImage: img)
                        .resizable()
                        .scaledToFit()
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
            }
            .padding(16)
        } footer: {
            if let url = item.sourceURL, url.scheme == "https" {
                Button("Open Source Link…") { onOpenExternal(url) }
                    .fixedSize()
            }
            Spacer()
            Button("Done") { dismiss() }
                .buttonStyle(.cloakProminent)
                .keyboardShortcut(.cancelAction)
                .fixedSize()
        }
    }
}

// MARK: - Full Community Discussion Section

struct PoidhCommentsSection: View {
    let comments: [PoidhComment]
    @Binding var visibleLimit: Int
    @State private var expandedCommentIDs: Set<String> = []

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(comments.count == 1 ? "Discussion (1 comment)" : "Discussion (\(comments.count.formatted()) comments)")
                .font(.headline)
                .monospacedDigit()
            ForEach(comments.prefix(visibleLimit)) { comment in
                let expanded = expandedCommentIDs.contains(comment.id)
                VStack(alignment: .leading, spacing: 4) {
                    AdaptiveSplitRow(spacing: 6) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: comment.displayAuthor)
                                .font(.caption.weight(.semibold))
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .environment(\.layoutDirection, .leftToRight)
                                .help(comment.authorAddress)
                            if comment.isIssuer {
                                StatusPill("Issuer", .ready).fixedSize()
                            }
                            if comment.parentId != nil {
                                Text("Reply")
                                    .font(.caption2)
                                    .foregroundStyle(.tertiary)
                            }
                        }
                    } trailing: {
                        HStack(spacing: 8) {
                            if comment.upvotes > 0 {
                                Label(comment.upvotes.formatted(), systemImage: "hand.thumbsup")
                                    .font(.caption2.monospacedDigit())
                                    .foregroundStyle(.secondary)
                            }
                            if let ts = comment.createdAt {
                                Text(PoidhMoney.shortTimestamp(ts))
                                    .font(.caption2)
                                    .foregroundStyle(.tertiary)
                            }
                        }
                        .fixedSize()
                    }
                    Text(verbatim: (!expanded && comment.body.count > 600) ? "\(comment.body.prefix(600))…" : comment.body)
                        .font(.callout)
                        .fixedSize(horizontal: false, vertical: true)
                    if comment.body.count > 600 {
                        Button(expanded ? "Show less" : "Show more") {
                            if expanded { expandedCommentIDs.remove(comment.id) } else { expandedCommentIDs.insert(comment.id) }
                        }
                        .controlSize(.mini)
                    }
                }
                .padding(10)
                .padding(.leading, comment.parentId != nil ? 14 : 0)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    Color.primary.opacity(comment.isIssuer ? 0.055 : 0.03),
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )
            }
            PagedListFooter(total: comments.count, visible: $visibleLimit, step: 20, noun: "comments")
        }
    }
}

// MARK: - My POIDH Profile & Claim NFTs Tab

struct PoidhMyProfileTabView: View {
    @Bindable var store: PoidhStore
    let policy: PoidhPolicyContext
    let readLiveContext: @MainActor () -> PoidhLiveAuthContext
    let networkNotice: String?
    let onInspectBountyLink: (String) -> Void
    let onPreviewMedia: (PoidhMediaPreviewItem) -> Void
    @State private var claimsLimit = 12
    @State private var bountiesLimit = 12
    @State private var nftsLimit = 12

    private var validAddress: Bool {
        store.inspectedAccountAddress.trimmingCharacters(in: .whitespacesAndNewlines)
            .wholeMatch(of: /0x[0-9A-Fa-f]{40}/) != nil
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                AdaptiveSplitRow(minSpacer: nil) {
                    TextField("Your POIDH wallet or any 0x address", text: $store.inspectedAccountAddress)
                        .textFieldStyle(.roundedBorder)
                        .font(.callout.monospaced())
                        .environment(\.layoutDirection, .leftToRight)
                } trailing: {
                    HStack(spacing: 8) {
                        if let myAddr = store.walletStatus?.walletAddress,
                           myAddr.lowercased() != store.inspectedAccountAddress.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                        {
                            Button("My Wallet") {
                                store.inspectedAccountAddress = myAddr
                                Task { await store.loadAccountActivity(address: myAddr, policy: readLiveContext().policy) }
                            }
                            .fixedSize()
                        }
                        Button(store.loadingAccount ? "Loading…" : "Load Profile") {
                            Task { await store.loadAccountActivity(address: store.inspectedAccountAddress, policy: readLiveContext().policy) }
                        }
                        .buttonStyle(.cloakProminent)
                        .disabled(store.loadingAccount || networkNotice != nil || !validAddress)
                        .fixedSize()
                    }
                }

                if let err = store.accountError {
                    InlineNoticeBanner(err, tone: .attention)
                }

                if let account = store.accountActivity {
                    profileHeader(account)
                    if let nfts = account.nfts, !nfts.isEmpty {
                        nftGallerySection(nfts)
                    }
                    if let bounties = account.bounties, !bounties.isEmpty {
                        accountBountiesSection(bounties)
                    }
                    if let claims = account.claims, !claims.isEmpty {
                        accountClaimsSection(claims)
                    }
                } else if store.loadingAccount {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text("Loading POIDH profile, bounties, and claim NFTs…")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                    .padding(.vertical, 24)
                } else {
                    ContentUnavailableView(
                        "My POIDH",
                        systemImage: "person.crop.square",
                        description: Text("Create a POIDH Work Wallet or enter any 0x address to inspect your bounties, submitted claims, score, and collected claim NFTs.")
                    )
                    .padding(.vertical, 32)
                }
            }
            .padding(16)
            .frame(maxWidth: 960, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .task(id: store.walletStatus?.walletAddress) {
            if store.accountActivity == nil,
               let addr = store.walletStatus?.walletAddress,
               !addr.isEmpty,
               networkNotice == nil
            {
                store.inspectedAccountAddress = addr
                await store.loadAccountActivity(address: addr, policy: readLiveContext().policy)
            }
        }
    }

    private func profileHeader(_ account: PoidhAccountActivityDTO) -> some View {
        let handle = PoidhMoney.displayHandle(
            name: account.profile?.name,
            farcaster: account.profile?.farcasterHandle,
            twitter: account.profile?.twitterHandle,
            address: account.address
        )
        let summary = account.summary
        return VStack(alignment: .leading, spacing: 12) {
            AdaptiveSplitRow(spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: handle)
                        .font(.title3.weight(.semibold))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(handle)
                    Text(account.address)
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight)
                }
            } trailing: {
                if let score = account.poidhScore {
                    VStack(alignment: .trailing, spacing: 1) {
                        Text(score.formatted())
                            .font(.title2.weight(.bold))
                            .monospacedDigit()
                            .lineLimit(1)
                            .minimumScaleFactor(0.8)
                        Text("POIDH score").font(.caption2).foregroundStyle(.secondary)
                    }
                    .fixedSize()
                }
            }
            TMFlowLayout(spacing: 10, lineSpacing: 8) {
                statChip("Bounties Created", value: summary?.bountiesCreated ?? 0)
                statChip("Claims Submitted", value: summary?.claimsSubmitted ?? 0)
                statChip("Claims Won", value: summary?.claimsWon ?? 0)
                statChip("Claim NFTs", value: summary?.nftsHeld ?? account.nfts?.count ?? 0)
            }
        }
        .padding(14)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
    }

    private func statChip(_ label: String, value: Int) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(value.formatted()).font(.headline.monospacedDigit())
            Text(label).font(.caption2).foregroundStyle(.secondary)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    private func nftGallerySection(_ nfts: [PoidhAccountActivityDTO.AccountNFT]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(nfts.count == 1 ? "Collected Claim NFT (1)" : "Collected Claim NFTs (\(nfts.count.formatted()))")
                .font(.headline)
                .monospacedDigit()
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 180, maximum: 260), spacing: 12)], spacing: 12) {
                ForEach(nfts.prefix(nftsLimit)) { nft in
                    let uri = nft.uri ?? nft.proofUri ?? nft.image ?? ""
                    let media = store.claimMedia[uri]
                    VStack(alignment: .leading, spacing: 6) {
                        ZStack {
                            RoundedRectangle(cornerRadius: 6, style: .continuous).fill(Color.primary.opacity(0.05))
                            if let img = PoidhImageDecoder.image(from: media), let raw = PoidhImageDecoder.data(from: media) {
                                Button {
                                    onPreviewMedia(PoidhMediaPreviewItem(
                                        id: nft.id,
                                        title: nft.title ?? nft.name ?? "Claim NFT",
                                        subtitle: "POIDH Claim NFT",
                                        imageData: raw,
                                        sourceURL: URL(string: uri)
                                    ))
                                } label: {
                                    Image(nsImage: img).resizable().scaledToFill().frame(maxWidth: .infinity, maxHeight: .infinity).clipped()
                                }
                                .buttonStyle(.plain)
                            } else if store.loadingMediaURIs.contains(uri) {
                                ProgressView().controlSize(.small)
                            } else {
                                Image(systemName: "photo").foregroundStyle(.tertiary)
                            }
                        }
                        .frame(height: 128)
                        .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                        Text(verbatim: nft.title ?? nft.name ?? "Claim NFT")
                            .font(.caption.weight(.medium))
                            .lineLimit(2)
                    }
                    .padding(8)
                    .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
                    .task(id: "\(uri)|\(networkNotice == nil)") {
                        if !uri.isEmpty && networkNotice == nil {
                            await store.loadClaimMedia(uri: uri, policy: readLiveContext().policy)
                        }
                    }
                }
            }
            PagedListFooter(total: nfts.count, visible: $nftsLimit, step: 12, noun: "NFTs")
        }
    }

    private func accountBountiesSection(_ bounties: [PoidhAccountActivityDTO.AccountBounty]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(bounties.count == 1 ? "Bounties (1)" : "Bounties (\(bounties.count.formatted()))")
                .font(.headline)
                .monospacedDigit()
            ForEach(bounties.prefix(bountiesLimit)) { b in
                AdaptiveSplitRow(spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: b.title ?? "Untitled bounty")
                            .font(.callout.weight(.medium))
                            .lineLimit(2)
                        TMFlowLayout(spacing: 6) {
                            if let st = b.statusLabel ?? b.status { StatusPill(st, .off).fixedSize() }
                            if let rel = b.relationship { Text(rel.capitalized).font(.caption).foregroundStyle(.secondary) }
                            if let album = b.album, !album.isEmpty { Text("/\(album)").font(.caption).foregroundStyle(.secondary) }
                            if let usd = b.priceUsd.flatMap(PoidhMoney.formatUSD) {
                                Text(usd).font(.caption.weight(.semibold)).monospacedDigit()
                            }
                        }
                    }
                } trailing: {
                    if let url = b.url, !url.isEmpty {
                        Button("Inspect") { onInspectBountyLink(url) }
                            .controlSize(.small)
                            .fixedSize()
                    }
                }
                .padding(10)
                .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            PagedListFooter(total: bounties.count, visible: $bountiesLimit, step: 12, noun: "bounties")
        }
    }

    private func accountClaimsSection(_ claims: [PoidhAccountActivityDTO.AccountClaim]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(claims.count == 1 ? "Submitted Claims (1)" : "Submitted Claims (\(claims.count.formatted()))")
                .font(.headline)
                .monospacedDigit()
            ForEach(claims.prefix(claimsLimit)) { c in
                AdaptiveSplitRow(spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: c.title ?? "Claim")
                                .font(.callout.weight(.medium))
                                .lineLimit(2)
                            if c.isAccepted == true { StatusPill("Won", .ready).fixedSize() }
                            else if let st = c.claimStatus { StatusPill(st.capitalized, .off).fixedSize() }
                        }
                        if let desc = c.description, !desc.isEmpty {
                            Text(verbatim: desc).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                        }
                    }
                } trailing: {
                    if let cid = c.claimId {
                        Text("#\(cid.formatted())").font(.caption2.monospacedDigit()).foregroundStyle(.tertiary).fixedSize()
                    }
                }
                .padding(10)
                .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            PagedListFooter(total: claims.count, visible: $claimsLimit, step: 12, noun: "claims")
        }
    }
}

// MARK: - Post Bounty & Private Drafts Tab

struct PoidhPostTabView: View {
    @Bindable var store: PoidhStore
    let policy: PoidhPolicyContext
    let networkNotice: String?
    let onCreateNew: () -> Void
    let onOpenDraft: (PoidhLocalDraftDTO) -> Void
    @State private var draftsLimit = 20

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading, spacing: 10) {
                    Text("Post a Proof Bounty")
                        .font(.title3.weight(.semibold))
                    Text("Escrow ETH on Base, Arbitrum, or Ethereum. Draft privately on this Mac (0600, zero network traffic) or publish directly on POIDH v3 with simulation and Touch ID.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 10) {
                        Button("New Bounty…", action: onCreateNew)
                            .buttonStyle(.cloakProminent)
                            .disabled(networkNotice != nil)
                            .fixedSize()
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))

                VStack(alignment: .leading, spacing: 8) {
                    Text(store.drafts.count == 1 ? "Private Local Draft (1)" : "Private Local Drafts (\(store.drafts.count.formatted()))")
                        .font(.headline)
                        .monospacedDigit()
                    if store.drafts.isEmpty {
                        Text("No saved drafts yet. Drafts stay strictly local on this Mac until you publish on chain.")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(store.drafts.prefix(draftsLimit)) { draft in
                            AdaptiveSplitRow(spacing: 10) {
                                VStack(alignment: .leading, spacing: 3) {
                                    Text(verbatim: draft.name)
                                        .font(.callout.weight(.semibold))
                                        .lineLimit(2)
                                    TMFlowLayout(spacing: 8) {
                                        Text(draft.amountEth).font(.caption.weight(.semibold)).monospacedDigit()
                                        Text(draft.network.capitalized).font(.caption).foregroundStyle(.secondary)
                                        StatusPill(draft.isOpen ? "Open pool" : "Solo", .off).fixedSize()
                                    }
                                    if !draft.description.isEmpty {
                                        Text(verbatim: draft.description).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                                    }
                                }
                            } trailing: {
                                HStack(spacing: 6) {
                                    Button("Continue…") { onOpenDraft(draft) }
                                        .buttonStyle(.cloakProminent)
                                        .controlSize(.small)
                                        .fixedSize()
                                    Button("Delete", role: .destructive) {
                                        Task { await store.deleteDraft(draft.draftId, policy: policy) }
                                    }
                                    .controlSize(.small)
                                    .fixedSize()
                                }
                            }
                            .padding(12)
                            .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
                        }
                        PagedListFooter(total: store.drafts.count, visible: $draftsLimit, step: 20, noun: "drafts")
                    }
                }
            }
            .padding(16)
            .frame(maxWidth: 840, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

// MARK: - Wallet, Private Funds Bridge, IPFS Pinning & Activity Tab

struct PoidhWalletTabView: View {
    @Bindable var store: PoidhStore
    let policy: PoidhPolicyContext
    let readLiveContext: @MainActor () -> PoidhLiveAuthContext
    let networkNotice: String?
    let onWithdraw: (PoidhID.Network, String) -> Void
    let onReviewProposal: (PoidhOpRecordDTO) -> Void
    let onOpenPrivateFunds: () -> Void
    @State private var showDepositToPrivateSheet = false
    @State private var pinningProvider = "pinataJwt"
    @State private var pinataJWT = ""
    @State private var kuboURL = "http://127.0.0.1:5001"
    @State private var pinningSavedNotice: String?
    @State private var withdrawalAddress = ""
    @State private var withdrawalNetwork: PoidhID.Network = .base
    @State private var opsVisibleLimit = 15

    private var validWithdrawalAddress: Bool {
        withdrawalAddress.trimmingCharacters(in: .whitespacesAndNewlines)
            .wholeMatch(of: /0x[0-9A-Fa-f]{40}/) != nil
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                walletCard
                privateFundsCard
                ipfsPinningCard
                activityCard
                anyAddressWithdrawCard
            }
            .padding(16)
            .frame(maxWidth: 920, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .sheet(isPresented: $showDepositToPrivateSheet) {
            SendToPrivateWalletSheet(initialSourceKind: .poidh)
        }
        .task {
            let live = readLiveContext()
            guard live.connection.canRead, store.walletStatus?.configured == true else { return }
            for net in PoidhID.Network.allCases where store.walletBalances[net] == nil {
                await store.refreshWalletBalance(network: net, policy: live.policy)
            }
        }
    }

    private var walletCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            AdaptiveSplitRow(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("POIDH Work Wallet (EOA)")
                        .font(.headline)
                    Text("Dedicated v3 EOA sealed locally on this Mac and backed up in .cloakvault.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            } trailing: {
                if store.walletStatus?.configured == true {
                    Button("Refresh All Chains") {
                        Task {
                            let live = readLiveContext()
                            for net in PoidhID.Network.allCases {
                                await store.refreshWalletBalance(network: net, policy: live.policy)
                            }
                            await store.refreshEthUsdPrice(network: .base, policy: live.policy)
                        }
                    }
                    .controlSize(.small)
                    .disabled(networkNotice != nil)
                    .fixedSize()
                } else {
                    Button(store.loadingWallet ? "Creating…" : "Create POIDH Wallet") {
                        Task { await store.createWallet(policy: policy) }
                    }
                    .buttonStyle(.cloakProminent)
                    .disabled(store.loadingWallet)
                    .fixedSize()
                }
            }

            if let addr = store.walletStatus?.walletAddress {
                HStack(spacing: 8) {
                    StatusPill("EOA Ready", .ready, symbol: "key.fill").fixedSize()
                    Text(addr)
                        .font(.callout.monospaced())
                        .textSelection(.enabled)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight)
                        .help(addr)
                    CopyButton("Copy POIDH wallet address", side: 20, text: addr)
                }

                Divider()

                ForEach(PoidhID.Network.allCases) { net in
                    let bal = store.walletBalances[net]
                    let loading = store.loadingBalanceNetworks.contains(net)
                    let rate = store.ethUsdRates[net]?.priceUsd ?? store.primaryEthUsdRate
                    AdaptiveSplitRow(spacing: 8) {
                        TMFlowLayout(spacing: 10, lineSpacing: 4) {
                            PoidhChainDot(network: net)
                            if let bal {
                                VStack(alignment: .leading, spacing: 1) {
                                    let usd = PoidhMoney.usdLabel(amountWei: bal.balanceWei, indexedPriceUsd: nil, ethUsdRate: rate)
                                    Text(verbatim: usd.map { "\(bal.balanceEth) (\($0))" } ?? bal.balanceEth)
                                        .font(.callout.weight(.medium))
                                        .monospacedDigit()
                                        .fixedSize(horizontal: false, vertical: true)
                                    Text(verbatim: "Pending withdrawal: \(bal.pendingWithdrawalEth)")
                                        .font(.caption)
                                        .monospacedDigit()
                                        .foregroundStyle(bal.hasWithdrawable ? .green : .secondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            } else {
                                Text(loading ? "Checking…" : "Not loaded yet")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    } trailing: {
                        HStack(spacing: 6) {
                            if let bal, bal.hasWithdrawable, bal.isEoa, networkNotice == nil {
                                Button("Withdraw…") { onWithdraw(net, bal.pendingWithdrawalEth) }
                                    .buttonStyle(.cloakProminent)
                                    .controlSize(.small)
                                    .fixedSize()
                            }
                            Button(loading ? "…" : "Check") {
                                Task { await store.refreshWalletBalance(network: net, policy: readLiveContext().policy) }
                            }
                            .controlSize(.small)
                            .disabled(loading || networkNotice != nil)
                            .fixedSize()
                        }
                    }
                }
            }
            if let err = store.walletError {
                Text(verbatim: err).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(14)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
    }

    private var privateFundsCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Label("Private Funds Bridge (Privacy Pools v2 · Tor)", systemImage: "lock.shield")
                        .font(.headline)
                    Text("Fund your isolated POIDH EOA from shielded Base ETH, or sweep Base bounty winnings back into Private Funds over Tor.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } trailing: {
                EmptyView()
            }
            TMFlowLayout(spacing: 8) {
                Button {
                    if let addr = store.walletStatus?.walletAddress { Clipboard.copy(addr) }
                    onOpenPrivateFunds()
                } label: {
                    Label("Fund Privately from Private Funds…", systemImage: "arrow.down.left.circle")
                }
                .disabled(store.walletStatus?.configured != true)
                .help("Copies your POIDH EOA address and opens Private Funds to withdraw shielded ETH over Tor.")

                Button {
                    showDepositToPrivateSheet = true
                } label: {
                    Label("Shield POIDH Winnings to Private Funds…", systemImage: "arrow.up.right.circle")
                }
                .buttonStyle(.cloakProminent)
                .disabled(store.walletStatus?.configured != true)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
    }

    private var ipfsPinningCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("IPFS Proof Pinning (1-Click Claim Uploads)")
                        .font(.headline)
                    Text("Bring your own Pinata JWT or local IPFS (Kubo) node. Credentials are sealed locally (0600) — Cloak never embeds shared upload keys.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } trailing: {
                if store.pinningStatus?.configured == true {
                    StatusPill("Connected", .ready).fixedSize()
                }
            }

            if let st = store.pinningStatus, st.configured {
                AdaptiveSplitRow(spacing: 8) {
                    Text(verbatim: "\(st.endpointDisplay ?? "IPFS") · sealed in \(st.secretBacking)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                } trailing: {
                    Button("Disconnect", role: .destructive) {
                        Task { await store.clearPinningConfig(policy: policy) }
                    }
                    .controlSize(.small)
                    .fixedSize()
                }
            } else {
                Picker("Provider", selection: $pinningProvider) {
                    Text("Pinata JWT").tag("pinataJwt")
                    Text("Local IPFS (Kubo)").tag("localKubo")
                }
                .pickerStyle(.segmented)
                .frame(maxWidth: 320)

                if pinningProvider == "pinataJwt" {
                    SecureField("Pinata JWT", text: $pinataJWT, prompt: Text("eyJhbGciOi…"))
                        .textFieldStyle(.roundedBorder)
                        .environment(\.layoutDirection, .leftToRight)
                } else {
                    TextField("Local Kubo RPC URL", text: $kuboURL, prompt: Text("http://127.0.0.1:5001"))
                        .textFieldStyle(.roundedBorder)
                        .environment(\.layoutDirection, .leftToRight)
                    Text("Local Kubo publishes CIDs to the public IPFS network and requires All modes with Strict Offline Session off.")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack {
                    if let pinningSavedNotice {
                        Text(pinningSavedNotice).font(.caption).foregroundStyle(.green)
                    }
                    Spacer()
                    Button("Save Pinning Config") {
                        Task {
                            let ok = await store.savePinningConfig(
                                provider: pinningProvider,
                                jwt: pinningProvider == "pinataJwt" ? pinataJWT : nil,
                                kuboURL: pinningProvider == "localKubo" ? kuboURL : nil,
                                policy: policy
                            )
                            if ok {
                                pinataJWT = ""
                                pinningSavedNotice = "Sealed locally."
                            }
                        }
                    }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
                    .disabled(pinningProvider == "pinataJwt" && pinataJWT.trimmingCharacters(in: .whitespacesAndNewlines).count < 16)
                    .fixedSize()
                }
            }
            if let err = store.pinningError {
                Text(verbatim: err).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(14)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
    }

    private var activityCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Transaction & Proposal Activity").font(.headline)
                Spacer()
                Button("Refresh") { Task { await store.refreshOps(policy: policy) } }
                    .controlSize(.small)
                    .fixedSize()
            }
            if store.ops.isEmpty {
                Text("No POIDH transactions or agent proposals yet.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(store.ops.prefix(opsVisibleLimit)) { op in
                    AdaptiveSplitRow(spacing: 8) {
                        VStack(alignment: .leading, spacing: 3) {
                            TMFlowLayout(spacing: 6) {
                                StatusPill(op.status.label, opTone(op.status)).fixedSize()
                                Text(verbatim: "\(op.actionLabel) · \(op.network.capitalized)")
                                    .font(.callout.weight(.medium))
                                if let proposer = op.proposedBy, !proposer.isEmpty {
                                    StatusPill(proposer, .off).fixedSize()
                                }
                                if op.valueWei != "0" {
                                    Text(op.valueEth).font(.caption).monospacedDigit().foregroundStyle(.secondary)
                                }
                            }
                            if let txHash = op.txHash {
                                HStack(spacing: 4) {
                                    Text(verbatim: "\(txHash.prefix(14))…\(txHash.suffix(6))")
                                        .font(.caption2.monospaced())
                                        .foregroundStyle(.secondary)
                                        .textSelection(.enabled)
                                        .environment(\.layoutDirection, .leftToRight)
                                        .help(txHash)
                                    CopyButton("Copy transaction hash", side: 16, text: txHash)
                                    if let block = op.blockNumber {
                                        Text("Block \(block.formatted())").font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
                                    }
                                }
                            }
                            if let err = op.lastError {
                                Text(verbatim: err).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    } trailing: {
                        if op.status == .prepared {
                            let liveEpoch = AgentHomeStore.shared.livePolicy?.policyEpoch ?? store.walletStatus?.livePolicyEpoch
                            let staleEpoch = op.isPolicyEpochDrifted(livePolicyEpoch: liveEpoch)
                            HStack(spacing: 6) {
                                if op.isExpired {
                                    StatusPill("Expired", .off).fixedSize()
                                } else if staleEpoch {
                                    StatusPill("Stale Epoch", .blocked).fixedSize()
                                } else {
                                    Button("Review & Sign…") { onReviewProposal(op) }
                                        .buttonStyle(.cloakProminent)
                                        .controlSize(.small)
                                        .fixedSize()
                                }
                                Button("Dismiss") { Task { await store.dismissPreparedOp(op.opId, policy: policy) } }
                                    .controlSize(.small)
                                    .fixedSize()
                            }
                        } else if op.status.needsReconciliation && networkNotice == nil {
                            Button(store.reconcilingOpIDs.contains(op.opId) ? "Checking…" : "Refresh") {
                                Task { await store.reconcileOp(op.opId, policy: readLiveContext().policy) }
                            }
                            .controlSize(.small)
                            .disabled(store.reconcilingOpIDs.contains(op.opId))
                            .fixedSize()
                        }
                    }
                    Divider()
                }
                PagedListFooter(total: store.ops.count, visible: $opsVisibleLimit, step: 15, noun: "transactions")
            }
        }
        .padding(14)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
    }

    private var anyAddressWithdrawCard: some View {
        let addrBinding = Binding(get: { withdrawalAddress }, set: { withdrawalAddress = String($0.prefix(64)) })
        return VStack(alignment: .leading, spacing: 8) {
            Text("Check Withdrawable ETH for Any Address")
                .font(.subheadline.weight(.semibold))
            AdaptiveSplitRow(minSpacer: nil) {
                TextField("0x EVM address", text: addrBinding)
                    .textFieldStyle(.roundedBorder)
                    .environment(\.layoutDirection, .leftToRight)
            } trailing: {
                HStack(spacing: 8) {
                    Picker("Chain", selection: $withdrawalNetwork) {
                        ForEach(PoidhID.Network.allCases) { Text($0.name).tag($0) }
                    }
                    .labelsHidden()
                    .fixedSize()
                    Button(store.checkingWithdrawal ? "Checking…" : "Check") {
                        Task {
                            await store.checkPendingWithdrawals(
                                network: withdrawalNetwork,
                                address: withdrawalAddress,
                                policy: readLiveContext().policy
                            )
                        }
                    }
                    .disabled(store.checkingWithdrawal || networkNotice != nil || !validWithdrawalAddress)
                    .fixedSize()
                }
            }
            if !withdrawalAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !validWithdrawalAddress {
                Text("Enter a valid 42-character 0x EVM address.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            if let check = store.withdrawalCheck {
                Text(verbatim: "\(check.network.capitalized) Withdrawable ETH: \(check.amountEth) (\(check.verifiedViaTor ? "Tor" : "Direct HTTPS"))")
                    .font(.caption)
                    .monospacedDigit()
                    .textSelection(.enabled)
            } else if let err = store.withdrawalError {
                Text(verbatim: err).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(14)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 1))
    }

    private func opTone(_ status: PoidhOpStatusDTO) -> Tone {
        switch status {
        case .confirmed: .ready
        case .reverted, .failedPreSend: .blocked
        case .dispatching, .submitted: .working
        case .prepared: .attention
        }
    }
}
