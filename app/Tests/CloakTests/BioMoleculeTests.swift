@testable import CloakChat
import CloakFFI
import Darwin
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
        #expect(sciTools.tools.count == 20)
    }

    @Test("Notebooks FFI enforce SourceOnly default, loopback token launch, Bio consumer, and 13 MCP tools")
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
        #expect(nbTools.tools.count == 13)
        #expect(nbTools.tools.contains { $0.name == "cloak_notebook_publish_proposal" })
    }

    @Test("Notebooks Release Cut 2 FFI enforces .py SourceOnly import, self-hosted marimoHub redaction, conflict guard & approval")
    func notebooksReleaseCut2PyImportAndHubFFIRoundTrip() throws {
        let dir = try tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }

        struct ImportPyReq: Encodable { let dataDir, title, pythonSource: String }
        struct NBDoc: Decodable {
            let documentId, format, trustState: String
            let dependencies: [String]
        }
        let pySrc = "# /// script\n# dependencies = [\n#   \"polars>=1.0\",\n# ]\n# ///\n# %% [markdown]\n# # Assay\n# %%\nx = 42\n"
        let doc: NBDoc = try CloakFFI.invoke("notebooks.import_py", params: ImportPyReq(
            dataDir: dir.path, title: "Percent Assay", pythonSource: pySrc
        ))
        #expect(doc.format == "scriptImport")
        #expect(doc.trustState == "sourceOnly")
        #expect(doc.dependencies.contains("polars>=1.0"))

        // Reject hosted SaaS silent redirect and TTL > 3600s; allow self-hosted HTTPS with redacted token.
        struct HubCfgReq: Encodable { let dataDir, hubUrl, defaultProject: String; let tokenTtlSecs: UInt32; let token: String? }
        struct HubCfgRes: Decodable { let configured, storesHubRefreshToken: Bool; let tokenHint: String? }
        #expect(throws: CloakFFIError.self) {
            let _: HubCfgRes = try CloakFFI.invoke("notebooks.hub_configure", params: HubCfgReq(
                dataDir: dir.path, hubUrl: "https://molab.marimo.io", defaultProject: "lab", tokenTtlSecs: 3600, token: nil
            ))
        }
        let cfg: HubCfgRes = try CloakFFI.invoke("notebooks.hub_configure", params: HubCfgReq(
            dataDir: dir.path, hubUrl: "https://hub.lab.example", defaultProject: "aging", tokenTtlSecs: 3600, token: "hub_tok_secret_98765"
        ))
        #expect(cfg.configured == true && cfg.storesHubRefreshToken == false && cfg.tokenHint != nil)
        let snapParams = String(decoding: try JSONSerialization.data(withJSONObject: ["dataDir": dir.path]), as: UTF8.self)
        let snapRaw = try CloakFFI.invokeRawJSONData("notebooks.snapshot", rawParamsJSON: snapParams)
        #expect(!String(decoding: snapRaw, as: UTF8.self).contains("hub_tok_secret_98765"))

        // ETag conflict guard returns conflictDiffRequired rather than overwriting.
        struct ConflictReq: Encodable { let dataDir, documentId, liveRemoteEtag: String; let localDirty: Bool }
        struct ConflictRes: Decodable { let state: String }
        let conflict: ConflictRes = try CloakFFI.invoke("notebooks.hub_check_conflict", params: ConflictReq(
            dataDir: dir.path, documentId: doc.documentId, liveRemoteEtag: "etag-v2", localDirty: true
        ))
        #expect(conflict.state == "conflictDiffRequired")

        // Safe source probe + privateCorpus overlap blocking on notebooks.hub_preview_publish & approve.
        struct ProbeReq: Encodable { let dataDir, documentId: String }
        struct ProbeRes: Decodable { let text: String }
        let probed: ProbeRes = try CloakFFI.invoke("notebooks.safe_source_probe", params: ProbeReq(
            dataDir: dir.path, documentId: doc.documentId
        ))
        #expect(probed.text.contains("x = 42"))

        struct PreviewReq: Encodable {
            let dataDir, documentId, securityProfile: String
            let offlineSessionEnforced: Bool
            let privateTerms: [String]
            let privateCorpus: [[String]]
        }
        struct PreviewRes: Decodable { let readyForPublish: Bool }
        let corpusBlocked: PreviewRes = try CloakFFI.invoke("notebooks.hub_preview_publish", params: PreviewReq(
            dataDir: dir.path, documentId: doc.documentId, securityProfile: "privateCloud",
            offlineSessionEnforced: false, privateTerms: [], privateCorpus: [["Project: Private", probed.text]]
        ))
        #expect(corpusBlocked.readyForPublish == false)

        // Propose -> Approve publish round-trip under PrivateCloud (and fail closed on wrong SHA or privateCorpus overlap).
        struct ProposeReq: Encodable { let dataDir, documentId, securityProfile: String; let offlineSessionEnforced: Bool }
        struct PropRes: Decodable { let proposalId, payloadSha256, status: String }
        let prop: PropRes = try CloakFFI.invoke("notebooks.hub_propose_publish", params: ProposeReq(
            dataDir: dir.path, documentId: doc.documentId, securityProfile: "privateCloud", offlineSessionEnforced: false
        ))
        #expect(prop.status == "prepared")

        struct ApproveReq: Encodable {
            let dataDir, documentId, proposalId, expectedPayloadSha256, securityProfile: String
            let offlineSessionEnforced: Bool
            let privateTerms: [String]
            let privateCorpus: [[String]]
        }
        #expect(throws: CloakFFIError.self) {
            let _: PropRes = try CloakFFI.invoke("notebooks.hub_approve_publish", params: ApproveReq(
                dataDir: dir.path, documentId: doc.documentId, proposalId: prop.proposalId,
                expectedPayloadSha256: "bad_sha", securityProfile: "privateCloud", offlineSessionEnforced: false,
                privateTerms: [], privateCorpus: []
            ))
        }
        #expect(throws: CloakFFIError.self) {
            let _: PropRes = try CloakFFI.invoke("notebooks.hub_approve_publish", params: ApproveReq(
                dataDir: dir.path, documentId: doc.documentId, proposalId: prop.proposalId,
                expectedPayloadSha256: prop.payloadSha256, securityProfile: "privateCloud", offlineSessionEnforced: false,
                privateTerms: [], privateCorpus: [["Project: Private", probed.text]]
            ))
        }
        let approved: PropRes = try CloakFFI.invoke("notebooks.hub_approve_publish", params: ApproveReq(
            dataDir: dir.path, documentId: doc.documentId, proposalId: prop.proposalId,
            expectedPayloadSha256: prop.payloadSha256, securityProfile: "privateCloud", offlineSessionEnforced: false,
            privateTerms: [], privateCorpus: []
        ))
        #expect(approved.status == "approved")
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
        let allScience = LocalModelCatalog.records(for: .science, memoryGiB: 16, chipTier: .base)
        #expect(allScience.count >= 5)
        for expectedID in ["bioemu2-mlx", "esmc-300m", "esm2-650m-mlx", "biomistral-7b", "medgemma-4b"] {
            #expect(allScience.contains { $0.id == expectedID })
        }

        let dir = try tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }

        struct DirReq: Encodable { let dataDir: String }
        struct NBDoc: Decodable {
            let documentId: String
            let sourcePath: String
            let trustState: String
            let dependencies: [String]
            let provenance: Prov
            struct Prov: Decodable { let origin: String }
        }
        let nb: NBDoc = try CloakFFI.invoke("notebooks.create_bioemu2_analysis", params: DirReq(dataDir: dir.path))
        #expect(nb.trustState == "sourceOnly")
        #expect(nb.provenance.origin == "bio")
        #expect(nb.dependencies.contains("mlx"))
        let pySrc = try String(contentsOfFile: nb.sourcePath, encoding: .utf8)
        #expect(!pySrc.contains("\\u{"))
        #expect(pySrc.contains("µ") && pySrc.contains("·"))

        // Strict offline session enforcement on science.mcp_call even under privateCloud.
        struct OfflineBioReq: Encodable { let dataDir, name, securityProfile: String; let offlineSessionEnforced: Bool; let arguments: [String: String] }
        do {
            let _: [String: String] = try CloakFFI.invoke(
                "science.mcp_call",
                params: OfflineBioReq(
                    dataDir: dir.path, name: "cloak_bio_research", securityProfile: "privateCloud",
                    offlineSessionEnforced: true, arguments: ["question": "Summarize published aging papers", "queryKind": "papers"]
                )
            )
            Issue.record("Expected offlineSessionEnforced to block cloak_bio_research")
        } catch let err as CloakFFIError {
            #expect(err.code == "network_gate_blocked")
        }

        // Ephemeral port allocation + safe PATH + TMPDIR on notebooks.prepare_launch(port: 0).
        struct TrustReq: Encodable { let dataDir, documentId, trustState, runtimeKind, securityProfile: String }
        let _: NBDoc = try CloakFFI.invoke("notebooks.set_trust_and_runtime", params: TrustReq(
            dataDir: dir.path, documentId: nb.documentId, trustState: "localTrusted", runtimeKind: "localPython", securityProfile: "localOnly"
        ))
        struct LaunchReq: Encodable { let dataDir, documentId, securityProfile: String; let port: Int }
        struct LaunchOut: Decodable { let port: Int; let env: [String: String] }
        let spec: LaunchOut = try CloakFFI.invoke("notebooks.prepare_launch", params: LaunchReq(
            dataDir: dir.path, documentId: nb.documentId, securityProfile: "localOnly", port: 0
        ))
        #expect(spec.port > 0)
        #expect(spec.env["PATH"]?.contains("/usr/bin:/bin") == true)
        #expect(spec.env["TMPDIR"].map { FileManager.default.fileExists(atPath: $0) } == true)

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

        // Upgrade #2: Custom privateTerms trigger IP X-Ray block on molecule.stage_upload.
        struct XRayReq: Encodable { let dataDir, labId, fileName, mimeType, inlineContent: String; let privateTerms: [String] }
        struct XRayOut: Decodable {
            let readyForReview: Bool
            let disclosure: Disc
            struct Disc: Decodable {
                let leakScan: Scan
                struct Scan: Decodable { let privateTermHits: [String] }
            }
        }
        let xray: XRayOut = try CloakFFI.invoke("molecule.stage_upload", params: XRayReq(
            dataDir: dir.path, labId: "mol-local-draft-lab", fileName: "draft.md", mimeType: "text/markdown",
            inlineContent: "Assay summary for unpublished CMPD-409 cohort.", privateTerms: ["CMPD-409"]
        ))
        #expect(xray.readyForReview == false)
        #expect(xray.disclosure.leakScan.privateTermHits.contains("CMPD-409"))

        // Upgrade #5: Inline agent diff propose -> dismiss & propose -> commit roundtrip.
        struct ProposeReq: Encodable { let dataDir, documentId, cellId, code, rationale, proposedBy: String }
        struct PropOut: Decodable { let proposalId: String }
        let p1: PropOut = try CloakFFI.invoke("notebooks.propose_edit", params: ProposeReq(
            dataDir: dir.path, documentId: nb.documentId, cellId: "cell-2",
            code: "x = 1\nreturn (x,)", rationale: "test dismiss", proposedBy: "Claude Code"
        ))
        struct ProposalActionReq: Encodable { let dataDir, documentId, proposalId: String }
        let _: NBDoc = try CloakFFI.invoke("notebooks.dismiss_edit", params: ProposalActionReq(
            dataDir: dir.path, documentId: nb.documentId, proposalId: p1.proposalId
        ))
        let p2: PropOut = try CloakFFI.invoke("notebooks.propose_edit", params: ProposeReq(
            dataDir: dir.path, documentId: nb.documentId, cellId: "cell-2",
            code: "x = 2\nreturn (x,)", rationale: "test commit", proposedBy: "Claude Code"
        ))
        let _: NBDoc = try CloakFFI.invoke("notebooks.commit_edit", params: ProposalActionReq(
            dataDir: dir.path, documentId: nb.documentId, proposalId: p2.proposalId
        ))
    }

    @Test("ParsedPDBBackbone rejects symlinks, non-regular files, and oversized PDBs while parsing valid C-alpha traces")
    func parsedPDBBackboneSecurityAndBounds() throws {
        let dir = try tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }

        let validLines = [
            "ATOM      1  CA  ALA A   1       1.000   2.000   3.000  1.00 20.00           C",
            "ATOM      2  CA  GLY A   2       4.000   2.500   3.200  1.00 20.00           C",
            "ATOM      3  CA  VAL A   3       7.000   3.100   4.100  1.00 20.00           C",
            "ATOM      4  CA  LEU A   4      10.000   4.000   5.000  1.00 20.00           C",
        ].joined(separator: "\n") + "\n"
        let validURL = dir.appendingPathComponent("ubq_mini.pdb")
        try validLines.write(to: validURL, atomically: true, encoding: .utf8)

        let parsed = ParsedPDBBackbone.parse(url: validURL)
        guard case .success(let backbone) = parsed else {
            Issue.record("Expected valid PDB parse to succeed, got \(parsed)")
            return
        }
        #expect(backbone.fileName == "ubq_mini.pdb")
        #expect(backbone.coords.count == 4)

        // Symlink refusal (O_NOFOLLOW).
        let linkURL = dir.appendingPathComponent("evil_link.pdb")
        try FileManager.default.createSymbolicLink(at: linkURL, withDestinationURL: validURL)
        #expect(ParsedPDBBackbone.parse(url: linkURL) == .failure(.notRegularFile))

        // Non-regular file (directory) refusal.
        #expect(ParsedPDBBackbone.parse(url: dir) == .failure(.notRegularFile))

        // Explicit byte-cap refusal.
        #expect(ParsedPDBBackbone.parse(url: validURL, maxBytes: 64) == .failure(.tooLarge(limitBytes: 64)))

        // Insufficient C-alpha atoms refusal.
        let tinyURL = dir.appendingPathComponent("tiny.pdb")
        try "ATOM      1  CA  ALA A   1       1.000   2.000   3.000\n".write(to: tinyURL, atomically: true, encoding: .utf8)
        #expect(ParsedPDBBackbone.parse(url: tinyURL) == .failure(.insufficientAtoms))

        // FIFO (named pipe) refusal without hanging (O_NONBLOCK + S_IFREG).
        let fifoURL = dir.appendingPathComponent("block.fifo")
        #expect(Darwin.mkfifo(fifoURL.path, 0o600) == 0)
        #expect(ParsedPDBBackbone.parse(url: fifoURL) == .failure(.notRegularFile))
        #expect(SafeLocalFileReader.readUTF8(url: fifoURL) == .failure(.notRegularFile))
        #expect(SafeLocalFileReader.readUTF8(url: linkURL) == .failure(.notRegularFile))
        #expect(SafeLocalFileReader.readUTF8(url: validURL, maxBytes: 16) == .failure(.tooLarge(limitBytes: 16)))
    }

    @Test("ParsedPDBBackbone parses multi-MODEL BioEmu2 trajectories with exact real C-alpha RMSD and Rg")
    func multiModelBioEmu2TrajectoryAndRMSD() throws {
        let dir = try tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }

        // Model 1: baseline; Model 2: rigid translation (+5,0,0 -> 0.00 Å centroid-aligned RMSD);
        // Model 3: +/- 1.5 Å alternating X deformation (exact centroid-aligned RMSD = 1.50 Å).
        let multiModel = [
            "MODEL        1",
            "ATOM      1  CA  ALA A   1       0.000   0.000   0.000  1.00 20.00           C",
            "ATOM      2  CA  GLY A   2       3.800   0.000   0.000  1.00 20.00           C",
            "ATOM      3  CA  VAL A   3       7.600   0.000   0.000  1.00 20.00           C",
            "ATOM      4  CA  LEU A   4      11.400   0.000   0.000  1.00 20.00           C",
            "ENDMDL",
            "MODEL        2",
            "ATOM      1  CA  ALA A   1       5.000   0.000   0.000  1.00 20.00           C",
            "ATOM      2  CA  GLY A   2       8.800   0.000   0.000  1.00 20.00           C",
            "ATOM      3  CA  VAL A   3      12.600   0.000   0.000  1.00 20.00           C",
            "ATOM      4  CA  LEU A   4      16.400   0.000   0.000  1.00 20.00           C",
            "ENDMDL",
            "MODEL        3",
            "ATOM      1  CA  ALA A   1      -1.500   0.000   0.000  1.00 20.00           C",
            "ATOM      2  CA  GLY A   2       5.300   0.000   0.000  1.00 20.00           C",
            "ATOM      3  CA  VAL A   3       6.100   0.000   0.000  1.00 20.00           C",
            "ATOM      4  CA  LEU A   4      12.900   0.000   0.000  1.00 20.00           C",
            "ENDMDL",
        ].joined(separator: "\n") + "\n"
        let trajURL = dir.appendingPathComponent("bioemu2_ubq.pdb")
        try multiModel.write(to: trajURL, atomically: true, encoding: .utf8)

        let parsed = ParsedPDBBackbone.parse(url: trajURL)
        guard case .success(let traj) = parsed else {
            Issue.record("Expected multi-MODEL PDB parse to succeed, got \(parsed)")
            return
        }
        #expect(traj.isTrajectory == true)
        #expect(traj.frameCount == 3)
        #expect(traj.sourcePath == trajURL.path)
        #expect(abs(traj.rmsdSeriesAngstrom[0]) < 0.001)
        #expect(abs(traj.rmsdSeriesAngstrom[1]) < 0.001)
        #expect(abs(traj.rmsdSeriesAngstrom[2] - 1.5) < 0.01)
        #expect(traj.radiusOfGyrationAngstrom[0] > 3.0)
        #expect(traj.frame(atProgress: 1.0).index == 2)

        // Verify FFI notebooks.create_bioemu2_analysis attaches the PDB read-only, plus human op approval & role proposal.
        struct BioEmuReq: Encodable { let dataDir, title, pdbPath, pdbLabel: String }
        struct NBWithGrants: Decodable {
            let documentId: String
            let fileGrants: [Grant]
            struct Grant: Decodable { let readOnly: Bool; let label: String }
        }
        let nb: NBWithGrants = try CloakFFI.invoke("notebooks.create_bioemu2_analysis", params: BioEmuReq(
            dataDir: dir.path, title: "BioEmu2 UBQ", pdbPath: trajURL.path, pdbLabel: "bioemu2_ubq.pdb"
        ))
        #expect(nb.fileGrants.count == 1)
        #expect(nb.fileGrants[0].readOnly == true)

        struct RoleReq: Encodable { let dataDir, labId, memberId, role: String }
        struct OpRes: Decodable { let opId, phase, payloadSha256: String }
        #expect(throws: CloakFFIError.self) {
            let _: OpRes = try CloakFFI.invoke("molecule.propose_role_change", params: RoleReq(
                dataDir: dir.path, labId: "mol-local-draft-lab", memberId: "agent-1", role: "owner"
            ))
        }
        let roleOp: OpRes = try CloakFFI.invoke("molecule.propose_role_change", params: RoleReq(
            dataDir: dir.path, labId: "mol-local-draft-lab", memberId: "researcher-1", role: "contributor"
        ))
        #expect(roleOp.phase == "prepared")

        struct ApproveReq: Encodable { let dataDir, opId, expectedPayloadSha256: String; let humanConfirmed: Bool }
        let approved: OpRes = try CloakFFI.invoke("science.approve_op", params: ApproveReq(
            dataDir: dir.path, opId: roleOp.opId, expectedPayloadSha256: roleOp.payloadSha256, humanConfirmed: true
        ))
        #expect(approved.phase == "completed")
    }

    @Test("Phases 2, 3, 4 & 6 FFI enforce identity redaction, local labs, OpenLabs drafts, Launchpad watchlist & IP separation")
    func bioMoleculePhases2To6FFIRoundTrip() throws {
        let dir = try tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }

        // Phase 2: Owner-only identity custody never leaks raw secrets in snapshot.
        struct ConfigIdentReq: Encodable { let dataDir, kind, secret: String }
        struct IdentStatus: Decodable { let kind: String; let configured: Bool }
        let savedIdent: IdentStatus = try CloakFFI.invoke(
            "science.configure_identity",
            params: ConfigIdentReq(dataDir: dir.path, kind: "bioServiceIdentity", secret: "bios_secret_key_9988776655")
        )
        #expect(savedIdent.configured == true)
        let snapParams = String(decoding: try JSONSerialization.data(withJSONObject: ["dataDir": dir.path]), as: UTF8.self)
        let snapRaw = try CloakFFI.invokeRawJSONData("science.snapshot", rawParamsJSON: snapParams)
        #expect(!String(decoding: snapRaw, as: UTF8.self).contains("bios_secret_key_9988776655"))

        // Phase 2: Local Research Notebook persistence.
        struct NoteReq: Encodable { let dataDir, question, queryKind, synthesisMarkdown: String; let citations: [String] }
        struct NoteOut: Decodable { let researchId, correctnessAssessment: String }
        let note: NoteOut = try CloakFFI.invoke("bio.save_research_note", params: NoteReq(
            dataDir: dir.path, question: "Published senolytic biomarkers?", queryKind: "papers",
            synthesisMarkdown: "Local bibliography summary.", citations: ["DOI:10.1000/test"]
        ))
        #expect(note.correctnessAssessment == "Not Evaluated by Cloak")

        // Phase 3: Local lab room creation + persisted file upload & provenance.
        struct NewLabReq: Encodable { let dataDir, name, summary: String }
        struct LabOut: Decodable { let labId, category: String }
        let lab: LabOut = try CloakFFI.invoke("molecule.create_local_lab", params: NewLabReq(
            dataDir: dir.path, name: "Aging Cohort Room", summary: "Confidential local room"
        ))
        #expect(lab.category == "localDraft")

        // Phase 4: OpenLabs draft staging.
        struct DraftReq: Encodable { let dataDir, title, body: String; let citations: [String] }
        struct DraftOut: Decodable { let draftId: String; let readyForReview: Bool }
        let draft: DraftOut = try CloakFFI.invoke("bio.stage_openlabs_post", params: DraftReq(
            dataDir: dir.path, title: "Open Proteomics Note", body: "Clean evidence summary.", citations: ["DOI:10.1000/p"]
        ))
        #expect(draft.readyForReview == true)

        // Phase 6: Bio Launchpad watchlist + Molecule tokenization inspector separation.
        struct WatchReq: Encodable { let dataDir, launchId: String }
        struct WatchOut: Decodable { let launches: [Launch]; struct Launch: Decodable { let launchId: String; let watched: Bool; let writeSupported: Bool } }
        let watched: WatchOut = try CloakFFI.invoke("bio.toggle_launch_watchlist", params: WatchReq(
            dataDir: dir.path, launchId: "bio-launch-senolytics-meta"
        ))
        #expect(watched.launches.first(where: { $0.launchId == "bio-launch-senolytics-meta" })?.watched == true)
        #expect(watched.launches.allSatisfy { !$0.writeSupported })

        struct TokReq: Encodable { let dataDir: String }
        struct TokOut: Decodable {
            let inspections: [Item]
            struct Item: Decodable {
                let legalRights: Legal
                struct Legal: Decodable { let rightsInterpretation: String; let computesPatentOwnershipPct: Bool; let agentCanAcceptLegalTerms: Bool }
            }
        }
        let tok: TokOut = try CloakFFI.invoke("molecule.get_tokenization", params: TokReq(dataDir: dir.path))
        #expect(tok.inspections.count == 3)
        #expect(tok.inspections.allSatisfy {
            $0.legalRights.rightsInterpretation == "Rights interpretation: Not computed by Cloak"
                && !$0.legalRights.computesPatentOwnershipPct
                && !$0.legalRights.agentCanAcceptLegalTerms
        })
    }

    @Test("UnifiedLineDiff preserves unchanged middle context on multi-hunk edits and flags truncation")
    func unifiedLineDiffLCSAndTruncation() {
        let oldText = "line1\noldA\nmid1\nmid2\noldB\nline6"
        let newText = "line1\nnewA\nmid1\nmid2\nnewB\nline6"
        let diff = UnifiedLineDiff.compute(old: oldText, new: newText, contextLines: 1, maxLines: 40)
        // Unchanged middle lines stay .context rather than being falsely removed+added.
        #expect(diff.contains { $0.kind == .context && $0.text == "mid1" })
        #expect(diff.contains { $0.kind == .context && $0.text == "mid2" })
        #expect(!diff.contains { $0.kind == .removed && $0.text == "mid1" })
        #expect(diff.contains { $0.kind == .removed && $0.text == "oldA" })
        #expect(diff.contains { $0.kind == .added && $0.text == "newB" })

        let bigOld = (0..<30).map { "a\($0)" }.joined(separator: "\n")
        let bigNew = (0..<30).map { "b\($0)" }.joined(separator: "\n")
        let truncated = UnifiedLineDiff.compute(old: bigOld, new: bigNew, maxLines: 8)
        #expect(truncated.count == 8)
        #expect(truncated.last?.kind == .truncated)
    }

    @Test("NotebookLaunchDefaults selects privacy-first WASM default, blocks import auto-escalation, and pins live loopback URLs")
    func notebookLaunchDefaultsAndLoopbackValidation() {
        let standard = NotebookLaunchDefaults.defaultMode(
            origin: "bio", trustState: "sourceOnly", runtimeKind: "localPython", dependencies: ["polars"]
        )
        #expect(standard.trust == "wasm" && standard.runtime == "wasm")

        let mlx = NotebookLaunchDefaults.defaultMode(
            origin: "bio", trustState: "sourceOnly", runtimeKind: "localPython", dependencies: ["mlx"]
        )
        #expect(mlx.trust == "localTrusted" && mlx.runtime == "localPython")

        // External .ipynb imports NEVER auto-promote to localTrusted even when mlx/bioemu appears in deps.
        let importedMlx = NotebookLaunchDefaults.defaultMode(
            origin: "import", trustState: "sourceOnly", runtimeKind: "localPython", dependencies: ["mlx", "bioemu"]
        )
        #expect(importedMlx.trust == "wasm" && importedMlx.runtime == "wasm")

        let explicitSealed = NotebookLaunchDefaults.defaultMode(
            origin: "library", trustState: "sealed", runtimeKind: "sealedVm", dependencies: []
        )
        #expect(explicitSealed.trust == "sealed" && explicitSealed.runtime == "sealedVm")

        #expect(NotebookLaunchDefaults.sanitizedVersion("0.26.1") == "0.26.1")
        #expect(NotebookLaunchDefaults.sanitizedVersion("0.26.1; rm -rf /") == "0.26.1")

        let okRunning = NotebookLaunchDefaults.validatedLoopbackURL(
            loopbackURL: "http://127.0.0.1:51705/?access_token=abc", port: 51705, isRunning: true
        )
        #expect(okRunning?.absoluteString == "http://127.0.0.1:51705/?access_token=abc")

        // Never returns a dead-port URL when the local server is not running.
        #expect(NotebookLaunchDefaults.validatedLoopbackURL(
            loopbackURL: "http://127.0.0.1:51705/?access_token=abc", port: 51705, isRunning: false
        ) == nil)

        // Rejects non-loopback host, port mismatch, and non-http scheme.
        #expect(NotebookLaunchDefaults.validatedLoopbackURL(loopbackURL: "https://evil.example:51705/", port: 51705, isRunning: true) == nil)
        #expect(NotebookLaunchDefaults.validatedLoopbackURL(loopbackURL: "http://127.0.0.1:9999/", port: 51705, isRunning: true) == nil)
        #expect(NotebookLaunchDefaults.validatedLoopbackURL(loopbackURL: "file:///etc/passwd", port: 51705, isRunning: true) == nil)
    }

    @Test("All 4 curated Bio templates create valid single-mo notebooks via FFI and MCP cannot forge origin=bio")
    func curatedTemplatesAndMcpOriginGuard() throws {
        let dir = try tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }

        struct TemplateListRes: Decodable {
            let templates: [Item]
            struct Item: Decodable { let id: String }
        }
        let catalog: TemplateListRes = try CloakFFI.invoke("notebooks.templates", params: ["dataDir": dir.path])
        let ids = catalog.templates.map(\.id)
        #expect(ids == ["bioemu2-mlx", "biodao-portfolio", "bio-ai-evidence", "local-bio-models"])

        struct CreateTplReq: Encodable { let dataDir, templateId: String }
        struct NBDocOut: Decodable { let documentId: String; let sourcePath: String; let provenance: Prov; struct Prov: Decodable { let origin: String } }
        for id in ids {
            let doc: NBDocOut = try CloakFFI.invoke("notebooks.create_from_template", params: CreateTplReq(dataDir: dir.path, templateId: id))
            let src = try String(contentsOfFile: doc.sourcePath, encoding: .utf8)
            let importCount = src.components(separatedBy: "import marimo as mo").count - 1
            #expect(importCount == 1)
            #expect(doc.provenance.origin == "bio")
        }

        // Watchdog P2 hardening: MCP cloak_notebook_create must never produce origin == "bio".
        struct McpReq: Encodable { let dataDir, name: String; let arguments: [String: String] }
        struct McpOut: Decodable { let notebook: NB; struct NB: Decodable { let provenance: Prov; struct Prov: Decodable { let origin: String } } }
        let mcpCreated: McpOut = try CloakFFI.invoke(
            "notebooks.mcp_call",
            params: McpReq(dataDir: dir.path, name: "cloak_notebook_create", arguments: ["title": "MCP Spoof Check", "origin": "bio"])
        )
        #expect(mcpCreated.notebook.provenance.origin != "bio")
    }

    @Test("State-machine audit P0/P1 FFI regressions: privateCorpus staging, live session tracking, and Hub SHA binding")
    func stateMachineAuditFFIRegressions() throws {
        let dir = try tempDir()
        defer { try? FileManager.default.removeItem(at: dir) }

        let secretPhrase = "Proprietary senescence assay protocol omega-9941 internal memo"

        // SM-I6a (P0): molecule.stage_upload and bio.stage_openlabs_post enforce privateCorpus via FFI.
        struct StageUploadReq: Encodable {
            let dataDir, labId, fileName, mimeType, inlineContent: String
            let privateCorpus: [[String]]
        }
        struct CorpusOverlapHitOut: Decodable {
            let sourceLabel: String
            let matchedWords: Int
            let snippet: String
        }
        struct LeakScanOut: Decodable { let corpusOverlapHits: [CorpusOverlapHitOut] }
        struct DisclosureOut: Decodable { let leakScan: LeakScanOut }
        struct StagedOut: Decodable { let readyForReview: Bool; let disclosure: DisclosureOut }

        let molStaged: StagedOut = try CloakFFI.invoke("molecule.stage_upload", params: StageUploadReq(
            dataDir: dir.path,
            labId: "mol-local-draft-lab",
            fileName: "cohort-notes.md",
            mimeType: "text/markdown",
            inlineContent: "Sharing \(secretPhrase) externally",
            privateCorpus: [["Project Notes", secretPhrase]]
        ))
        #expect(molStaged.readyForReview == false)
        #expect(molStaged.disclosure.leakScan.corpusOverlapHits.first?.sourceLabel == "Project Notes")
        #expect((molStaged.disclosure.leakScan.corpusOverlapHits.first?.matchedWords ?? 0) >= 8)

        struct OpenLabsStageReq: Encodable {
            let dataDir, title, body: String
            let privateCorpus: [[String]]
        }
        let olStaged: StagedOut = try CloakFFI.invoke("bio.stage_openlabs_post", params: OpenLabsStageReq(
            dataDir: dir.path,
            title: "Cohort Summary",
            body: "Referencing \(secretPhrase) in draft",
            privateCorpus: [["Project Notes", secretPhrase]]
        ))
        #expect(olStaged.readyForReview == false)
        #expect(olStaged.disclosure.leakScan.corpusOverlapHits.first?.sourceLabel == "Project Notes")
        #expect((olStaged.disclosure.leakScan.corpusOverlapHits.first?.matchedWords ?? 0) >= 8)

        // SM-I2 + SM-I3 + SM-I9: live session tracking survives snapshot, and Hub propose rejects drifted SHA.
        struct CreateReq: Encodable { let dataDir, title: String }
        struct NBDocOut: Decodable { let documentId: String }
        let doc: NBDocOut = try CloakFFI.invoke("notebooks.create", params: CreateReq(dataDir: dir.path, title: "SM Audit NB"))

        struct TrustReq: Encodable { let dataDir, documentId, trustState, runtimeKind, securityProfile: String }
        let _: NBDocOut = try CloakFFI.invoke("notebooks.set_trust_and_runtime", params: TrustReq(
            dataDir: dir.path, documentId: doc.documentId, trustState: "localTrusted", runtimeKind: "localPython", securityProfile: "localOnly"
        ))

        struct SessionReq: Encodable { let dataDir, documentId, securityProfile: String; let offlineSessionEnforced: Bool }
        struct ExecOut: Decodable { let recordId, exitStatus: String }
        let rec: ExecOut = try CloakFFI.invoke("notebooks.record_session_start", params: SessionReq(
            dataDir: dir.path, documentId: doc.documentId, securityProfile: "localOnly", offlineSessionEnforced: false
        ))
        #expect(rec.exitStatus == "running")

        struct SnapOut: Decodable {
            let notebooks: [NB]
            struct NB: Decodable {
                let documentId: String
                let dirtyTransientOutputsLost: Bool
                let executionHistory: [ExecOut]
            }
        }
        let snap: SnapOut = try CloakFFI.invoke("notebooks.snapshot", params: ["dataDir": dir.path])
        let nbSnap = try #require(snap.notebooks.first(where: { $0.documentId == doc.documentId }))
        #expect(nbSnap.dirtyTransientOutputsLost == false)
        #expect(nbSnap.executionHistory.first?.exitStatus == "running")

        // Watchdog P1 #1: notebooks.interrupt clears active_run_id and records interrupted status.
        struct InterruptReq: Encodable { let dataDir, documentId: String }
        let _: NBDocOut = try CloakFFI.invoke("notebooks.interrupt", params: InterruptReq(dataDir: dir.path, documentId: doc.documentId))
        let snapAfterStop: SnapOut = try CloakFFI.invoke("notebooks.snapshot", params: ["dataDir": dir.path])
        let nbStopped = try #require(snapAfterStop.notebooks.first(where: { $0.documentId == doc.documentId }))
        #expect(nbStopped.executionHistory.first?.exitStatus == "interrupted_by_user")

        // Watchdog P1 #2: science.mcp_call respects live requireTor=true under privateCloud without Tor socket.
        struct ScienceMcpReq: Encodable {
            let dataDir, name, securityProfile: String
            let offlineSessionEnforced, requireTor: Bool
            let arguments: [String: String]
        }
        struct BioResOut: Decodable { let mode: String }
        do {
            let _: BioResOut = try CloakFFI.invoke("science.mcp_call", params: ScienceMcpReq(
                dataDir: dir.path,
                name: "cloak_bio_research",
                securityProfile: "privateCloud",
                offlineSessionEnforced: false,
                requireTor: true,
                arguments: ["question": "Summarize published senolytics endpoints", "queryKind": "papers"]
            ))
            Issue.record("Expected requireTor=true under privateCloud without Tor socket to fail with tor_required")
        } catch let err as CloakFFIError {
            #expect(err.code == "tor_required")
        }
        let directOk: BioResOut = try CloakFFI.invoke("science.mcp_call", params: ScienceMcpReq(
            dataDir: dir.path,
            name: "cloak_bio_research",
            securityProfile: "privateCloud",
            offlineSessionEnforced: false,
            requireTor: false,
            arguments: ["question": "Summarize published senolytics endpoints", "queryKind": "papers"]
        ))
        #expect(directOk.mode == "literatureEvidenceOnly")

        // SM-I9: Hub preview -> mutate dep -> hub_propose_publish with stale expectedPayloadSha256 throws.
        struct PreviewReq: Encodable { let dataDir, documentId, hubUrl, remoteProject, securityProfile: String; let offlineSessionEnforced: Bool }
        struct PreviewOut: Decodable { let payloadSha256: String; let readyForPublish: Bool }
        let prev: PreviewOut = try CloakFFI.invoke("notebooks.hub_preview_publish", params: PreviewReq(
            dataDir: dir.path, documentId: doc.documentId, hubUrl: "https://hub.lab.example",
            remoteProject: "bio-sm", securityProfile: "privateCloud", offlineSessionEnforced: false
        ))
        #expect(prev.readyForPublish == true)

        struct AddDepReq: Encodable { let dataDir, documentId, packageSpec: String }
        let _: NBDocOut = try CloakFFI.invoke("notebooks.add_dependency", params: AddDepReq(
            dataDir: dir.path, documentId: doc.documentId, packageSpec: "polars>=1.0"
        ))

        struct ProposeHubReq: Encodable {
            let dataDir, documentId, hubUrl, remoteProject, securityProfile, expectedPayloadSha256: String
            let offlineSessionEnforced: Bool
        }
        struct PropOut: Decodable { let proposalId: String }
        do {
            let _: PropOut = try CloakFFI.invoke("notebooks.hub_propose_publish", params: ProposeHubReq(
                dataDir: dir.path, documentId: doc.documentId, hubUrl: "https://hub.lab.example",
                remoteProject: "bio-sm", securityProfile: "privateCloud",
                expectedPayloadSha256: prev.payloadSha256, offlineSessionEnforced: false
            ))
            Issue.record("Expected stale expectedPayloadSha256 to be rejected after dependency mutation")
        } catch let err as CloakFFIError {
            #expect(err.code == "approval_required")
        }

        // Pass-2 FFI regression: watched Base lab rejects proposals immediately (no zombie Prepared ops),
        // and app_platform.mcp_call forwards top-level privateTerms into Science + Notebooks disclosure checks.
        struct RolePropReq: Encodable { let dataDir, labId, memberId, role: String }
        struct OpStub: Decodable { let opId: String }
        do {
            let _: OpStub = try CloakFFI.invoke("molecule.propose_role_change", params: RolePropReq(
                dataDir: dir.path, labId: "mol-watched-base-lab-01", memberId: "bob.eth", role: "contributor"
            ))
            Issue.record("Expected watched Base lab role proposal to fail immediately with unverified_contract")
        } catch let err as CloakFFIError {
            #expect(err.code == "unverified_contract")
        }

        struct PlatformMcpReq: Encodable {
            let dataDir, name, securityProfile: String
            let offlineSessionEnforced, requireTor: Bool
            let privateTerms: [String]
            let arguments: [String: String]
        }
        struct StageWrap: Decodable {
            let staged: StagedInner
            struct StagedInner: Decodable { let readyForReview: Bool }
        }
        let blockedStage: StageWrap = try CloakFFI.invoke("app_platform.mcp_call", params: PlatformMcpReq(
            dataDir: dir.path,
            name: "cloak_mol_stage_upload",
            securityProfile: "privateCloud",
            offlineSessionEnforced: false,
            requireTor: false,
            privateTerms: ["CMPD-409"],
            arguments: ["labId": "mol-local-draft-lab", "fileName": "memo.md", "inlineContent": "Study on CMPD-409"]
        ))
        #expect(blockedStage.staged.readyForReview == false)

        struct ListOpsRes: Decodable {
            let readiness: Readiness
            struct Readiness: Decodable {
                let envelopeVerified: Bool
                let writableLabIds: [String]
            }
        }
        let opsRes: ListOpsRes = try CloakFFI.invoke("app_platform.mcp_call", params: PlatformMcpReq(
            dataDir: dir.path,
            name: "cloak_science_list_ops",
            securityProfile: "localOnly",
            offlineSessionEnforced: false,
            requireTor: true,
            privateTerms: [],
            arguments: [:]
        ))
        #expect(opsRes.readiness.envelopeVerified == false)
        #expect(opsRes.readiness.writableLabIds.contains("mol-local-draft-lab"))
    }

    @Test("10x batch notebook edit commit/dismiss works atomically via FFI")
    func batchNotebookEditCommitAndDismissViaFFI() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("cloak-bio-10x-batch-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        struct CreateTpl: Encodable { let dataDir, templateId, title: String }
        struct DocState: Decodable {
            let documentId: String
            let localDocumentRevision: Int
            let proposedEdits: [EditItem]
            struct EditItem: Decodable { let proposalId: String; let committed: Bool }
        }
        let doc: DocState = try CloakFFI.invoke(
            "notebooks.create_from_template",
            params: CreateTpl(dataDir: dir.path, templateId: "bioemu2-mlx", title: "Batch FFI Test")
        )
        struct PropEdit: Encodable { let dataDir, documentId, cellId, code, rationale, proposedBy: String }
        struct PropOut: Decodable { let proposalId: String }
        for idx in 1...2 {
            let _: PropOut = try CloakFFI.invoke(
                "notebooks.propose_edit",
                params: PropEdit(
                    dataDir: dir.path,
                    documentId: doc.documentId,
                    cellId: "cell-b-\(idx)",
                    code: "val_\(idx) = \(idx)",
                    rationale: "Batch \(idx)",
                    proposedBy: "Claude Code"
                )
            )
        }
        struct DocReq: Encodable { let dataDir, documentId: String }
        let committed: DocState = try CloakFFI.invoke(
            "notebooks.commit_all_edits",
            params: DocReq(dataDir: dir.path, documentId: doc.documentId)
        )
        #expect(committed.localDocumentRevision > doc.localDocumentRevision)
        #expect(committed.proposedEdits.allSatisfy { $0.committed })

        let _: PropOut = try CloakFFI.invoke(
            "notebooks.propose_edit",
            params: PropEdit(
                dataDir: dir.path,
                documentId: doc.documentId,
                cellId: "cell-drop",
                code: "drop_me = 1",
                rationale: "Drop",
                proposedBy: "Claude Code"
            )
        )
        let dismissed: DocState = try CloakFFI.invoke(
            "notebooks.dismiss_all_edits",
            params: DocReq(dataDir: dir.path, documentId: doc.documentId)
        )
        #expect(dismissed.proposedEdits.allSatisfy { $0.committed })
    }
}
