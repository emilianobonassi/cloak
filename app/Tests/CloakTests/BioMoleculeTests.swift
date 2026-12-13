import CloakChat
import CloakFFI
import Foundation
import Testing

@Suite("Bio, Molecule & First-Class marimo Notebooks FFI")
struct BioMoleculeAndNotebookFFITests {
    private func tempDir() throws -> URL {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("cloak-bio-nb-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    @Test("Bio & Molecule FFI enforce safety boundary, honest non-ZK labels, legal separation, and Base read-only")
    func bioAndMoleculeFFIRoundTrip() throws {
        let dir = try tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }

        struct DirReq: Encodable { let dataDir: String }
        struct SciSnap: Decodable {
            let biosMode: String
            let envelopeVerified: Bool
            let rightsInterpretation: String
            let computesPatentOwnershipPct: Bool
            let networkGate: Gate
            let identities: [Ident]
            struct Gate: Decodable { let allowed: Bool }
            struct Ident: Decodable { let kind: String; let isolated: Bool; let agentAccessible: Bool }
        }
        let snap: SciSnap = try CloakFFI.invoke("science.snapshot", params: DirReq(dataDir: dir.path))
        #expect(snap.biosMode == "literatureEvidenceOnly")
        #expect(snap.envelopeVerified == false)
        #expect(snap.rightsInterpretation == "Rights interpretation: Not computed by Cloak")
        #expect(snap.computesPatentOwnershipPct == false)
        #expect(snap.networkGate.allowed == false)
        #expect(snap.identities.count == 5)
        #expect(snap.identities.allSatisfy { $0.isolated && !$0.agentAccessible })

        struct ResearchReq: Encodable { let dataDir, question, queryKind: String }
        #expect(throws: CloakFFIError.self) {
            let _: [String: String] = try CloakFFI.invoke(
                "bio.preview_research",
                params: ResearchReq(dataDir: dir.path, question: "Run binder design for target Z", queryKind: "papers")
            )
        }

        struct VerifyReq: Encodable { let chainId: UInt64; let address: String; let requireWrite: Bool }
        #expect(throws: CloakFFIError.self) {
            let _: [String: String] = try CloakFFI.invoke(
                "science.verify_contract",
                params: VerifyReq(chainId: 8453, address: "0xECdF4f05384056507485C90aeAb0a83268760D6E", requireWrite: true)
            )
        }

        struct ToolsRes: Decodable { let tools: [ToolName]; struct ToolName: Decodable { let name: String } }
        let sciTools: ToolsRes = try CloakFFI.invoke("science.mcp_tools", params: [String: String]())
        #expect(sciTools.tools.count == 12)
    }

    @Test("Notebooks FFI enforce SourceOnly default, loopback token launch, Bio consumer, and 12 MCP tools")
    func notebooksFFIRoundTrip() throws {
        let dir = try tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }

        struct BioNBReq: Encodable { let dataDir, title, contextSummary: String; let citations: [String] }
        struct NBDoc: Decodable {
            let documentId: String
            let trustState: String
            let provenance: Prov
            struct Prov: Decodable { let origin: String; let marimoVersion: String }
        }
        let created: NBDoc = try CloakFFI.invoke(
            "notebooks.create_bio_analysis",
            params: BioNBReq(dataDir: dir.path, title: "Cohort Analysis", contextSummary: "Read-only evidence table", citations: ["PMID:12345"])
        )
        #expect(created.trustState == "sourceOnly")
        #expect(created.provenance.origin == "bio")
        #expect(created.provenance.marimoVersion == "0.26.1")

        struct LaunchReq: Encodable { let dataDir, documentId, securityProfile: String; let offlineSessionEnforced, readOnlyApp: Bool; let port: UInt16 }
        #expect(throws: CloakFFIError.self) {
            let _: [String: String] = try CloakFFI.invoke(
                "notebooks.prepare_launch",
                params: LaunchReq(dataDir: dir.path, documentId: created.documentId, securityProfile: "localOnly", offlineSessionEnforced: true, readOnlyApp: false, port: 27180)
            )
        }

        struct TrustReq: Encodable { let dataDir, documentId, trustState, runtimeKind, networkPolicy, securityProfile: String; let offlineSessionEnforced: Bool }
        let _: NBDoc = try CloakFFI.invoke(
            "notebooks.set_trust_and_runtime",
            params: TrustReq(dataDir: dir.path, documentId: created.documentId, trustState: "localTrusted", runtimeKind: "localPython", networkPolicy: "off", securityProfile: "localOnly", offlineSessionEnforced: true)
        )
        struct LaunchSpec: Decodable { let host: String; let ephemeralToken: String; let walletSigningAllowed: Bool; let marimoSandboxIsNotHostIsolation: Bool }
        let spec: LaunchSpec = try CloakFFI.invoke(
            "notebooks.prepare_launch",
            params: LaunchReq(dataDir: dir.path, documentId: created.documentId, securityProfile: "localOnly", offlineSessionEnforced: true, readOnlyApp: false, port: 27180)
        )
        #expect(spec.host == "127.0.0.1")
        #expect(spec.ephemeralToken.count == 64)
        #expect(spec.walletSigningAllowed == false)
        #expect(spec.marimoSandboxIsNotHostIsolation == true)

        struct ToolsRes: Decodable { let tools: [ToolName]; struct ToolName: Decodable { let name: String } }
        let nbTools: ToolsRes = try CloakFFI.invoke("notebooks.mcp_tools", params: [String: String]())
        #expect(nbTools.tools.count == 12)
    }

    @Test("BioEmu2-MLX is cataloged as recommended for science, creates starter notebook, and supports SM-1 cancel")
    func bioEmu2ScienceCatalogAndStarterNotebook() throws {
        let science = LocalModelCatalog.recommended(for: .science, memoryGiB: 16, chipTier: .base)
        #expect(science?.id == "bioemu2-mlx")
        #expect(science?.repo == "bios-labs/BioEmu2-MLX")
        #expect(science?.highlightBadge == "Recommended for Science")
        #expect(science?.license == "MIT")
        #expect(science?.resourceSummary.contains("0 ctx") == false)
        #expect(science?.resourceSummary.contains("MLX + Metal") == true)

        let dir = try tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }

        struct DirReq: Encodable { let dataDir: String }
        struct NBDoc: Decodable {
            let documentId: String
            let trustState: String
            let dependencies: [String]
            let provenance: Prov
            struct Prov: Decodable { let origin: String }
        }
        let nb: NBDoc = try CloakFFI.invoke("notebooks.create_bioemu2_analysis", params: DirReq(dataDir: dir.path))
        #expect(nb.trustState == "sourceOnly")
        #expect(nb.provenance.origin == "bio")
        #expect(nb.dependencies.contains("mlx"))

        struct DocReq: Encodable { let dataDir, documentId: String }
        struct WasmRep: Decodable { let compatible: Bool; let incompatiblePackages: [String] }
        let rep: WasmRep = try CloakFFI.invoke("notebooks.check_wasm", params: DocReq(dataDir: dir.path, documentId: nb.documentId))
        #expect(rep.compatible == false)
        #expect(rep.incompatiblePackages.contains("mlx"))

        // SM-1: Staging an upload and proposing it via MCP -> cancelling transitions cleanly to cancelled.
        struct StageReq: Encodable { let dataDir, labId, fileName, mimeType, inlineContent: String; let isRemote: Bool }
        struct StageRes: Decodable { let stageId: String }
        let staged: StageRes = try CloakFFI.invoke(
            "molecule.stage_upload",
            params: StageReq(dataDir: dir.path, labId: "mol-local-draft-lab", fileName: "notes.md", mimeType: "text/markdown", inlineContent: "Clean summary.", isRemote: true)
        )
        struct CallReq: Encodable { let dataDir, name: String; let arguments: [String: String] }
        struct PropRes: Decodable { let operation: Op; struct Op: Decodable { let opId: String; let phase: String } }
        let proposed: PropRes = try CloakFFI.invoke(
            "science.mcp_call",
            params: CallReq(dataDir: dir.path, name: "cloak_mol_propose_upload", arguments: ["labId": "mol-local-draft-lab", "stageId": staged.stageId, "visibility": "localConfidential"])
        )
        #expect(proposed.operation.phase == "prepared")

        struct CancelReq: Encodable { let dataDir, opId: String }
        struct OpOut: Decodable { let phase: String }
        let cancelled: OpOut = try CloakFFI.invoke("science.cancel_op", params: CancelReq(dataDir: dir.path, opId: proposed.operation.opId))
        #expect(cancelled.phase == "cancelled")
    }
}
