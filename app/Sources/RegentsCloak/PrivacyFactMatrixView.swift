import CloakFFI
import SwiftUI

/// Honest 6-axis Privacy Fact Matrix backed by Rust `providers.privacy_matrix` via `CloakFFI`.
/// Never collapses independent security/retention/verification axes into one misleading green badge.
struct PrivacyFactMatrixView: View {
    struct Payload: Decodable {
        struct Retention: Decodable { let kind: AnyCodableValue; let policySource: String; let checkedAt: String }
        struct Matrix: Decodable {
            let executionLocation, accountLinkage, plaintextAccess, verificationStatus: String
            let retentionPolicy: Retention
        }
        let providerId, displayName, cancellationSemantics, torSupport: String
        let privacyMatrix: Matrix; let modes: [SettingsView.CloudPrivacyTaxonomy.Mode]?
        let localSpendCapDisclaimer: String?
    }
    enum AnyCodableValue: Decodable {
        case string(String), errorLog(Int), other
        init(from decoder: Decoder) throws {
            let c = try decoder.singleValueContainer()
            if let s = try? c.decode(String.self) { self = .string(s); return }
            if let d = try? c.decode([String: [String: Int]].self), let days = d["transientWithErrorLogException"]?["days"] {
                self = .errorLog(days); return
            }
            self = .other
        }
        var label: String {
            switch self {
            case .string("localOnly"): "Local only (leaves nothing)"
            case .string("zeroRetentionVerified"): "Zero retention (verified)"
            case .string("zeroRetentionContract"): "Zero retention (by contract)"
            case .string("safetyRetentionPossible"): "ZDR requested · Safety Retention possible"
            case .errorLog(let d): "Transient (\(d)-day error-log exception)"
            default: "Provider standard / unverified"
            }
        }
    }

    private struct CacheKey: Hashable {
        let providerID: String
        let context: SettingsView.CloudPrivacyTaxonomy.Context?
    }
    @MainActor private static var payloadCache: [CacheKey: Payload] = [:]

    let providerID: String
    var context: SettingsView.CloudPrivacyTaxonomy.Context? = nil

    private var info: Payload? {
        let key = CacheKey(providerID: providerID, context: context)
        if let cached = Self.payloadCache[key] {
            return cached
        }
        struct Req: Encodable {
            let providerId: String
            let context: SettingsView.CloudPrivacyTaxonomy.Context?
        }
        guard let fetched: Payload = try? CloakFFI.invoke("providers.privacy_matrix", params: Req(providerId: providerID, context: context)) else {
            return nil
        }
        if Self.payloadCache.count >= 64 {
            Self.payloadCache.removeAll(keepingCapacity: true)
        }
        Self.payloadCache[key] = fetched
        return fetched
    }

    var body: some View {
        if let info {
            let m = info.privacyMatrix
            let policyFull = "Policy source: \(m.retentionPolicy.policySource) (checked \(m.retentionPolicy.checkedAt))"
            VStack(alignment: .leading, spacing: 6) {
                Text(verbatim: "Privacy Fact Matrix · \(info.displayName)").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                fact("Execution", formatCamel(m.executionLocation))
                fact("Account linkage", formatCamel(m.accountLinkage))
                fact("Retention", m.retentionPolicy.kind.label)
                fact("Plaintext access", formatCamel(m.plaintextAccess))
                fact("Verification", formatCamel(m.verificationStatus))
                fact("Cancellation", formatCamel(info.cancellationSemantics))
                if let modes = info.modes, !modes.isEmpty { Divider().padding(.vertical, 2); ProviderPrivacyModesView(modes: modes) }
                Text(verbatim: policyFull)
                    .font(.caption2).foregroundStyle(.tertiary)
                    .lineLimit(3).truncationMode(.middle)
                    .help(policyFull)
                if let disclaimer = info.localSpendCapDisclaimer {
                    Text(verbatim: disclaimer).font(.caption2).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                }
            }.padding(.vertical, 2)
        } else {
            Text("Privacy details unavailable for this provider.").font(.caption).foregroundStyle(.secondary).padding(.vertical, 2)
        }
    }

    private func fact(_ title: String, _ value: String) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(title).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                Spacer(minLength: 8)
                Text(verbatim: value).font(.caption.weight(.medium)).multilineTextAlignment(.trailing).lineLimit(1)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.caption).foregroundStyle(.secondary)
                Text(verbatim: value).font(.caption.weight(.medium)).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func formatCamel(_ raw: String) -> String {
        let acronyms: [String: String] = [
            "api": "API", "e2ee": "E2EE", "tee": "TEE", "zdr": "ZDR", "ohttp": "OHTTP",
            "zk": "ZK", "https": "HTTPS", "ip": "IP", "tls": "TLS",
            "eu": "EU", "usd": "USD", "json": "JSON", "mcp": "MCP", "sse": "SSE",
        ]
        var spaced = ""
        spaced.reserveCapacity(raw.count + 8)
        var prev: Character?
        for ch in raw {
            if ch.isUppercase, let p = prev, p.isLowercase { spaced.append(" ") }
            spaced.append(ch)
            prev = ch
        }
        let words = spaced.split(separator: " ")
        return words.enumerated().map { idx, tok in
            let lower = tok.lowercased()
            if let acr = acronyms[lower] { return acr }
            return idx == 0 ? lower.prefix(1).uppercased() + lower.dropFirst() : lower
        }.joined(separator: " ")
    }
}

struct ProviderPrivacyModesView: View {
    let modes: [SettingsView.CloudPrivacyTaxonomy.Mode]
    @Environment(\.colorScheme) private var colorScheme
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Modes & Enforced Properties").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            ForEach(modes) { mode in
                VStack(alignment: .leading, spacing: 4) {
                    TMFlowLayout(spacing: 5) {
                        Text(verbatim: mode.label).font(.caption.weight(.medium)).foregroundStyle(mode.runnable ? .primary : .secondary)
                        if !mode.runnable && mode.enforcedTags.isEmpty && mode.upstreamTags.isEmpty { Text("Off").font(.caption2).foregroundStyle(.secondary).padding(.horizontal, 6).padding(.vertical, 2).background(Color.primary.opacity(0.06), in: Capsule()) }
                        ForEach(mode.enforcedTags) { tag in let c = tag.color(for: colorScheme)
                            HStack(spacing: 4) { Circle().fill(c).frame(width: 6, height: 6); Text(tag.title).font(.caption2.weight(.semibold)) }
                                .padding(.horizontal, 6).padding(.vertical, 2).background(c.opacity(0.16), in: Capsule()).tip(tag.summary)
                        }
                        ForEach(mode.upstreamTags) { tag in let c = tag.color(for: colorScheme)
                            Text("\(tag.title) · Upstream").font(.caption2).foregroundStyle(.secondary).padding(.horizontal, 6).padding(.vertical, 2)
                                .overlay(Capsule().strokeBorder(c.opacity(0.55), style: StrokeStyle(lineWidth: 0.9, dash: [3, 2])))
                                .tip("Supported upstream by the provider, but not yet verified or enforced by Cloak (never satisfies filters).")
                        }
                        if let badge = mode.nonPrivacyBadge { Text(verbatim: badge).font(.caption2).foregroundStyle(.secondary).padding(.horizontal, 6).padding(.vertical, 2).background(Color.primary.opacity(0.06), in: Capsule()) }
                    }
                    if let caveat = mode.caveat { Text(verbatim: caveat).font(.caption2).foregroundStyle(.tertiary).fixedSize(horizontal: false, vertical: true) }
                }
            }
        }
    }
}
