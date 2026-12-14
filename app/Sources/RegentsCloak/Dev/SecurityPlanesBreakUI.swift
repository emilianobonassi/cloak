#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
import CloakChat
import CloakControl
import Foundation
import SwiftUI

/// Dev-only BreakUI fixture generator for Cloak's 6 Security Planes (excluded from production builds & prod LOC).
/// Exercises realistic CATALOG.md edge cases across Demo, Worst case, Empty, One, and Huge (1,000+ rows).
struct SecurityPlanesBreakUISnapshot: Sendable {
    let policy: PolicySnapshot
    let proposals: [WorkProposal]
    let packs: [ProjectContextPack]
    let brokerVaults: [String]
    let brokerSSHKeys: [String]
    let brokerKnownHosts: [SecretsBrokerKnownHost]
    let brokerApprovals: [SecretsBrokerApprovalSnapshot]
    let brokerAudit: [SecretsBrokerAuditEntry]
    let governorUnavailableReason: String?
}

enum SecurityPlanesBreakUIFixtures {
    private static func decode<T: Decodable>(_ obj: Any) -> T? {
        guard let data = try? JSONSerialization.data(withJSONObject: obj) else { return nil }
        return try? JSONDecoder().decode(T.self, from: data)
    }

    static func snapshot(for mode: BreakUIDatasetMode) -> SecurityPlanesBreakUISnapshot {
        let now = Date()
        let authHash = "sha256:" + String(repeating: "a4", count: 32)
        let dims = PolicyDimensions(
            securityProfile: mode == .worst ? "privateCloud" : "localOnly",
            appsPaused: mode == .worst,
            offlineSessionEnforced: mode == .one,
            torRunning: mode == .demo || mode == .worst,
            requireTorForCloud: true,
            requireTorForWork: true,
            servingEnabled: mode == .worst
        )
        let policy = PolicySnapshot(
            policyEpoch: mode == .huge ? 1_284 : (mode == .worst ? 42 : 1),
            postureHash: mode == .worst ? "preview-sha256:" + String(repeating: "b", count: 64) : authHash,
            dimensions: dims,
            capturedAt: now
        )

        let principalId = UUID()
        let count = switch mode {
        case .off, .empty: 0
        case .one: 1
        case .demo: 3
        case .worst: 8
        case .huge: 1_000
        }

        let worstNames = [
            "Aleksandra Wiśniewska-Kowalczyk",
            "Christopher Alexander Montgomery III",
            "Đặng Thị Ngọc Hân",
            "نور الهدى عبد الرحمن",
            "Jo",
            "🦊 Fox",
            "Seán O'Brien-Ó Súilleabháin",
            "bartholomew.fitzgerald@northwind-industries-holdings.example.com",
        ]
        let worstFiles = [
            "Q3 Board Deck — FINAL (revised) v12 [approved by legal].md",
            "IMG_20250914_183022_HDR_portrait_edited_edited.md",
            "Benachrichtigungseinstellungen-Paramètres-de-confidentialité.md",
            "<script>alert(1)</script>-handoff-notes.md",
        ]

        let proposals: [WorkProposal] = (0..<count).map { idx in
            let isWorst = mode == .worst || mode == .huge
            let isLegacyPreV3 = isWorst && idx == 0
            let isExpired = isWorst && idx == 2
            let summary = isWorst
                ? "\(worstNames[idx % worstNames.count]) — \(worstFiles[idx % worstFiles.count])"
                : "Save architecture handoff #\(idx + 1)"
            let effect = isWorst
                ? "Write 0600 file into Pack Private Handoffs/\(worstFiles[idx % worstFiles.count]) (no symlinks)"
                : "Write verified Markdown handoff artifact"
            let binding: ApprovalBindingV3? = isLegacyPreV3
                ? nil
                : ApprovalBindingV3(
                    approvalId: UUID(),
                    operationKind: "cloak_pack_save_handoff",
                    stage: .finalPublish,
                    destination: "Pack Private Handoffs/note-\(idx + 1).md",
                    artifactOrArgsSha256: "sha256:" + String(repeating: "c", count: 64),
                    maxCostMicroUsd: 0,
                    currency: "NONE",
                    expiresAtRfc3339: "2099-01-01T00:00:00Z",
                    policyEpoch: policy.policyEpoch,
                    postureHash: authHash,
                    challengeNonce: "break-ui-nonce-\(idx)",
                    approvingPrincipalId: principalId,
                    approvingDeviceId: "local-desktop"
                )
            return WorkProposal(
                principalId: principalId,
                opId: "cloak_pack_save_handoff",
                policyEpoch: isWorst && idx == 1 ? max(1, policy.policyEpoch - 1) : policy.policyEpoch,
                postureHash: authHash,
                stateSnapshotHash: "sha256:" + String(repeating: "d", count: 64),
                proposalHash: "sha256:" + String(repeating: "e", count: 64),
                plainEnglishSummary: summary,
                exactEffect: effect,
                reversibility: .locallyReversible,
                redactedTermCount: mode == .one ? 1 : (isWorst ? 1_284 : 0),
                destinationLabel: "Pack Private Handoffs/handoff-\(idx + 1).md",
                costCeilingMicroUsd: 0,
                expiresAt: isExpired ? now.addingTimeInterval(-3600) : now.addingTimeInterval(900),
                status: .pending,
                approvalBindingV3: binding
            )
        }

        let packs: [ProjectContextPack] = (0..<min(count, 12)).map { idx in
            let isWorst = mode == .worst || mode == .huge
            return ProjectContextPack(
                name: isWorst && idx == 0
                    ? "Senior Product Design Engineer · Platform Infrastructure — Benachrichtigungseinstellungen"
                    : "Project Pack \(idx + 1)",
                privateTerms: isWorst ? ["bartholomew.fitzgerald@northwind-industries-holdings.example.com", "cedar-relay"] : ["acme-secret"],
                localNotes: isWorst
                    ? "Line one with Đặng Thị Ngọc Hân and نور الهدى عبد الرحمن.\nLine two with <script>alert(1)</script> &amp; **markdown**."
                    : "Approved local workspace notes."
            )
        }

        let vaults: [String] = switch mode {
        case .off, .empty: []
        case .one: ["Agents"]
        case .demo: ["Agents", "Local-Dev"]
        case .worst, .huge: [
            "customer-feedback-from-enterprise-onboarding-vault-eu-central-01",
            "Benachrichtigungseinstellungen",
            "نور-الهدى-vault",
            "Agents",
        ]
        }

        let sshKeys: [String] = switch mode {
        case .off, .empty: []
        case .one: ["devbox-ssh"]
        case .demo: ["devbox-ssh", "git-signing-ed25519"]
        case .worst, .huge: [
            "prod-eu-central-cluster-deploy-key-ed25519-rotation-v12-primary",
            "prod-eu-central-cluster-deploy-key-ed25519-rotation-v12-backup",
            "J",
        ]
        }

        let knownHosts: [SecretsBrokerKnownHost] = (0..<min(count, 20)).compactMap { idx in
            decode([
                "id": "host-\(idx)",
                "alias": idx == 0 && mode == .worst ? "ops.sub.department.region.example.test" : "devbox-\(idx + 1)",
                "allNames": ["devbox-\(idx + 1)"],
                "keyType": "ssh-ed25519",
                "fingerprint": "SHA256:9f8e7d6c5b4a4c3d8e2f1a0b9c8d7e6f\(idx)",
                "rawLine": "devbox-\(idx + 1) ssh-ed25519 AAAA...",
            ])
        }

        let approvals: [SecretsBrokerApprovalSnapshot] = (0..<min(count, 10)).compactMap { idx in
            decode([
                "id": "appr-\(idx)",
                "hosts": mode == .worst
                    ? ["ops.sub.department.region.example.test", "gpu-eu-west-01.example.org", "build-arm64-02.example.net"]
                    : ["devbox-\(idx + 1)"],
                "keys": [sshKeys.first ?? "devbox-ssh"],
                "why": mode == .worst
                    ? "Deploy Q3 Board Deck — FINAL (revised) v12 [approved by legal] with Aleksandra Wiśniewska-Kowalczyk"
                    : "Run remote cargo check",
                "secondsLeft": idx == 0 && mode == .worst ? 0 : (mode == .one ? 60 : 900),
            ])
        }

        let audit: [SecretsBrokerAuditEntry] = (0..<count).compactMap { idx in
            decode([
                "id": "audit-\(idx)",
                "ts": "2026-12-14T19:00:00Z",
                "kind": idx % 2 == 0 ? "secret" : "ssh",
                "decision": idx % 3 == 0 ? "blocked_policy" : "approved",
                "host": mode == .worst ? "ops.sub.department.region.example.test" : "devbox",
                "summary": mode == .worst
                    ? "op://customer-feedback-from-enterprise-onboarding/bartholomew.fitzgerald/api-token-\(idx)"
                    : "op://Agents/ci-token-\(idx)",
            ])
        }

        return SecurityPlanesBreakUISnapshot(
            policy: policy,
            proposals: proposals,
            packs: packs,
            brokerVaults: vaults,
            brokerSSHKeys: sshKeys,
            brokerKnownHosts: knownHosts,
            brokerApprovals: approvals,
            brokerAudit: audit,
            governorUnavailableReason: mode == .worst
                ? "Memory coordinator initialization failed: simulated FFI budget check failure for BreakUI verification."
                : nil
        )
    }
}

/// Dev-only segmented toggle strip (Demo / Worst case / Empty / One / 1,000 rows) for testing Security Plane fixtures.
struct SecurityPlanesBreakUIToggleBar: View {
    @Binding var mode: BreakUIDatasetMode

    var body: some View {
        HStack(spacing: 4) {
            ForEach(BreakUIDatasetMode.allCases) { item in
                Button(item.rawValue) { mode = item }
                    .buttonStyle(.plain)
                    .font(.caption.weight(mode == item ? .semibold : .regular))
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(mode == item ? Color(nsColor: .controlBackgroundColor) : Color.clear, in: Capsule())
            }
        }
        .padding(4)
        .background(Color.primary.opacity(0.08), in: Capsule())
        .overlay(Capsule().strokeBorder(Color.primary.opacity(0.14), lineWidth: 0.75))
    }
}
#endif
