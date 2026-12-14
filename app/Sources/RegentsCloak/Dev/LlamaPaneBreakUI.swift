#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
import CloakChat
import Foundation
import SwiftUI

enum BreakUIFixtureMode: String, CaseIterable, Identifiable {
    case live = "Live", demo = "Demo", worst = "Worst case", empty = "Empty", one = "One", many = "1,000 rows"
    var id: Self { self }
}

extension ModelSharingSection {
    var activeStatus: ModelShareStatusDTO? {
        breakUIMode == .live ? status : Self.syntheticStatus(mode: breakUIMode)
    }

    var activeBrowse: OpenFaceBrowseDTO? {
        breakUIMode == .live ? browseResult : Self.syntheticBrowse(mode: breakUIMode)
    }

    var activeInspect: LocalTorrentInspectDTO? {
        breakUIMode == .worst ? Self.syntheticWorstInspect() : inspectResult
    }

    var activeSnapshotInfo: OpenFaceSnapshotSyncDTO? {
        breakUIMode == .live ? snapshotInfo : Self.syntheticSnapshotInfo(mode: breakUIMode)
    }

    var activePirateFaceHome: PirateFaceHomeDTO? {
        breakUIMode == .live ? pirateFaceHome : Self.syntheticPirateFaceHome(mode: breakUIMode)
    }

    var activePirateFaceLookup: PirateFaceLookupDTO? {
        breakUIMode == .live ? pirateFaceState.lookup : Self.syntheticPirateFaceLookup(mode: breakUIMode)
    }

    var isLiveFixtureMode: Bool {
        breakUIMode == .live
    }

    @ViewBuilder
    var devFixtureBar: some View {
        VStack(alignment: .leading, spacing: 4) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) {
                    Text("Dev UI Test:").font(.caption2.weight(.semibold)).foregroundStyle(.secondary).fixedSize()
                    Picker("Fixture", selection: $breakUIMode) {
                        ForEach(BreakUIFixtureMode.allCases) { Text($0.rawValue).tag($0) }
                    }.pickerStyle(.segmented).labelsHidden().controlSize(.mini)
                }
                HStack(spacing: 6) {
                    Text("Dev UI Test:").font(.caption2.weight(.semibold)).foregroundStyle(.secondary).fixedSize()
                    Picker("Fixture", selection: $breakUIMode) {
                        ForEach(BreakUIFixtureMode.allCases) { Text($0.rawValue).tag($0) }
                    }.pickerStyle(.menu).labelsHidden().controlSize(.small)
                    Spacer(minLength: 0)
                }
            }
        }.padding(6).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
    }

    static func syntheticItem(
        repoId: String, rev: String, upstream: String, h1: String, h2: String, health: String,
        torrentUrl: String, license: String? = "Apache-2.0", denial: String? = nil, bytes: UInt64,
        seeders: UInt64, trackerSeeders: UInt64? = nil, files: Int = 1, witnesses: Int = 1,
        formats: [String] = ["gguf"], pickles: [String] = [], pythonFiles: [String] = [],
        witnessLabels: [String] = ["openface-witness-1"], seeding: Bool = true,
        mirrorUrl: String = "https://openface.co", includeFileList: Bool = false,
        isOfficialOrg: Bool? = nil, typosquatOf: String? = nil,
        includeIncompleteSplitShards: Bool = false
    ) -> OpenFaceBrowseDTO.Item {
        let sel = includeFileList ? OpenFaceSelection(id: "sel-\(h1)", mirrorUrl: mirrorUrl, repoType: "model", repoId: repoId, revision: rev, subset: "", partIndex: 0, partTotal: 0, archiveOnly: true, trustPolicyVersion: "openface-witness-v2", infohashV1: h1, infohashV2: h2, manifestSha256: h2, signedPayloadSha256: h2) : nil
        let fileRows: [OpenFaceBrowseDTO.File]? = includeFileList ? (1...files).map { idx in
            let path: String = if includeIncompleteSplitShards && idx == 1 {
                "model-Q4_K_M-00001-of-00003.gguf"
            } else if includeIncompleteSplitShards && idx == 2 {
                "model-Q4_K_M-00003-of-00003.gguf"
            } else if idx == 1 {
                "model-Q4_K_M.gguf"
            } else if idx == 2 && formats.contains("gguf") {
                "model-Q8_0.gguf"
            } else if includeIncompleteSplitShards && idx == 3 && formats.contains("gguf") {
                "model-Q8_0.gguf"
            } else {
                "weights/shard-\(String(format: "%04d", idx))-northwind.safetensors"
            }
            let size = idx == 2 && formats.contains("gguf") ? max(1, bytes / UInt64(max(1, files))) * 2 : max(1, bytes / UInt64(max(1, files)))
            return .init(path: path, sha256: String(format: "%064x", idx), url: "\(upstream)/resolve/\(rev)/\(path)", size: size)
        } : nil
        return .init(repoId: repoId, repoType: "model", revision: rev, upstreamUrl: upstream, infohashV1: h1, infohashV2: h2, health: health, trustBadge: "openFaceWitnessAttested", summary: "", torrentUrl: torrentUrl, license: license, seedingDenialReason: denial, totalSizeBytes: bytes, seederCount: seeders, trackerSeeders: trackerSeeders ?? seeders, fileCount: files, locallyVerifiedWitnesses: witnesses, formats: formats, pickleWarningFiles: pickles, hasTorrentBlob: true, seedingEligible: seeding, hasPythonCode: !pythonFiles.isEmpty, pythonWarningFiles: pythonFiles, verifiedWitnessLabels: witnesses > 0 ? witnessLabels : [], selection: sel, files: fileRows, downloadIssue: nil, validSignatureCount: witnesses > 0 ? witnesses : 1, isOfficialOrg: isOfficialOrg, typosquatOf: typosquatOf)
    }

    static func syntheticBrowse(mode: BreakUIFixtureMode) -> OpenFaceBrowseDTO {
        let note = "Dev fixture (\(mode.rawValue)) — exercises /break-ui catalog states."
        let r40 = { (c: String) in String(repeating: c, count: 40) }
        let r64 = { (c: String) in String(repeating: c, count: 64) }
        switch mode {
        case .empty:
            return OpenFaceBrowseDTO(mirrorUrl: "https://mirror.northwind-industries-holdings.example.test", note: note, total: 0, stats: .init(verified_repos: 0, endangered_count: 0, active_swarm_seeders: 0), items: [])
        case .one:
            return OpenFaceBrowseDTO(mirrorUrl: "https://openface.co", note: note, total: 1, stats: .init(verified_repos: 1, endangered_count: 1, active_swarm_seeders: 1), items: [
                syntheticItem(repoId: "j/x", rev: r40("a"), upstream: "https://huggingface.co/j/x", h1: r40("1"), h2: r64("2"), health: "endangered", torrentUrl: "https://openface.co/api/v1/torrents/2.torrent", license: "MIT", bytes: 1, seeders: 1, files: 1, witnesses: 1, includeFileList: true)
            ])
        case .demo:
            return OpenFaceBrowseDTO(mirrorUrl: "https://openface.co", note: "Demo fixture — OpenFace witnessed mirrors & Pirate Face Spotlight seeding campaigns.", total: 428, stats: .init(verified_repos: 428, endangered_count: 37, active_swarm_seeders: 1_842), items: [
                syntheticItem(repoId: "LYSIOS/Inkling-2-Mini-OBLITERATED", rev: r40("4"), upstream: "https://huggingface.co/LYSIOS/Inkling-2-Mini-OBLITERATED", h1: r40("4"), h2: r64("4"), health: "healthy", torrentUrl: "https://openface.co/api/v1/torrents/4.torrent", license: "Apache-2.0", bytes: 6_140_000_000, seeders: 113, files: 5, witnesses: 2, formats: ["gguf", "safetensors"], witnessLabels: ["openface-witness-1", "openface-epyc-datasets"], includeFileList: true),
                syntheticItem(repoId: "Qwen/Qwen3.5-4B-MLX-4bit", rev: r40("5"), upstream: "https://huggingface.co/Qwen/Qwen3.5-4B-MLX-4bit", h1: r40("5"), h2: r64("5"), health: "endangered", torrentUrl: "https://openface.co/api/v1/torrents/5.torrent", license: "Apache-2.0", bytes: 2_680_000_000, seeders: 0, files: 4, witnesses: 2, formats: ["safetensors"], includeFileList: true, isOfficialOrg: true),
            ])
        case .worst:
            return OpenFaceBrowseDTO(mirrorUrl: "https://mirror.northwind-industries-holdings.example.test", note: note, total: 1_000_000, stats: .init(verified_repos: 1_000_000, endangered_count: 12_840, active_swarm_seeders: 999_999), items: [
                syntheticItem(repoId: "qwen-official/Qwen3.8-235B-A22B-Instruct-Benachrichtigungseinstellungen-GGUF-Q4_K_M-FINAL-revised-v12", rev: r40("a"), upstream: "https://huggingface.co/example", h1: r40("a"), h2: r64("b"), health: "endangered", torrentUrl: "https://example.test/t.torrent", license: "   \t  ", denial: "missing", bytes: 498_474_749_563, seeders: 1_000_000, files: 60, witnesses: 0, formats: ["gguf", "safetensors", "onnx", "parquet", "bin", "pt", "mlx"], pickles: ["pytorch_model-00001.bin", "pytorch_model-00002.bin", "weights/legacy_head.pt", "checkpoint_v2.ckpt"], pythonFiles: ["modeling_custom.py", "configuration_custom.py"], seeding: false, mirrorUrl: "https://mirror.northwind-industries-holdings.example.test", includeFileList: true, isOfficialOrg: false, typosquatOf: "Qwen", includeIncompleteSplitShards: true),
                syntheticItem(repoId: "Đặng-Thị-Ngọc-Hân/王秀英-نور-الهدى-👩🏽‍💻-model-<script>alert(1)</script>", rev: r40("c"), upstream: "https://huggingface.co/example2", h1: r40("c"), h2: r64("d"), health: "   ", torrentUrl: "https://example.test/t2.torrent", license: nil, bytes: 0, seeders: 0, trackerSeeders: 0, files: 1, witnesses: 2, formats: [], witnessLabels: ["openface-witness-1", "openface-epyc-datasets"], seeding: false, includeFileList: true),
            ])
        case .many, .live:
            let rev40 = r40("f")
            let items = (1...1_000).map { i in
                let h1 = String(format: "%040x", i), h2 = String(format: "%064x", i)
                return syntheticItem(repoId: "community-archive/open-model-variant-\(String(format: "%04d", i))", rev: rev40, upstream: "https://huggingface.co/example/\(i)", h1: h1, h2: h2, health: i % 3 == 0 ? "endangered" : "vulnerable", torrentUrl: "https://example.test/\(i).torrent", bytes: UInt64(i) * 512_000_000, seeders: UInt64(i), files: 4, witnesses: 2)
            }
            return OpenFaceBrowseDTO(mirrorUrl: "https://openface.co", note: note, total: 1_000, stats: .init(verified_repos: 1_000, endangered_count: 333, active_swarm_seeders: 500_500), items: items)
        }
    }

    static func syntheticStatus(mode: BreakUIFixtureMode) -> ModelShareStatusDTO {
        let count = mode == .empty ? 0 : (mode == .one ? 1 : (mode == .many ? 1_000 : (mode == .demo ? 2 : 3)))
        let installs: [String: ModelShareStatusDTO.Install] = count == 0 ? [:] : Dictionary(uniqueKeysWithValues: (1...count).map { i in
            let id = "inst-sha256-3d03cee88c0acbe4-\(String(format: "%04d", i))"
            let repo = mode == .worst && i == 1 ? "northwind-ai-research-collective/Qwen3.8-235B-A22B-Instruct-Benachrichtigungseinstellungen-GGUF-Q4_K_M" : (mode == .demo && i == 1 ? "LYSIOS/Inkling-2-Mini-OBLITERATED" : "Qwen/Qwen3-0.6B-FP8-\(i)")
            let lic: String? = (mode == .worst && i == 2) ? "   " : "Apache-2.0"
            return (id, ModelShareStatusDTO.Install(installId: id, artifactId: "sha256:abc\(i)", groupId: "openface-snapshot", runtimeViewDir: "/tmp", repoId: repo, licenseSpdx: lic, totalBytes: mode == .one ? 1 : 9_090_000_000))
        })
        let blocks: [String: String] = mode == .worst ? ["inst-sha256-3d03cee88c0acbe4-0002": "The saved permission allows downloads only (missing SPDX license)."] : [:]
        let probe: ModelShareStatusDTO.FsProbe? = mode == .worst ? .init(probed: true, supportsSparseFiles: false, supportsHardLinks: false, warning: "External volume lacks sparse files and hard links (HFS+/exFAT/SMB). Large downloads reserve 2× disk space and may pause briefly while allocating.") : .init(probed: true, supportsSparseFiles: true, supportsHardLinks: true, warning: nil)
        let live: [ModelShareStatusDTO.Transfer] = switch mode {
        case .demo: [
            .init(id: "d1", kind: "download-p2p", repoId: "LYSIOS/Inkling-2-Mini-OBLITERATED", infohashV1: String(repeating: "4", count: 40), phase: "downloading", installId: nil, infohashV2: String(repeating: "4", count: 64), error: nil, downloadedBytes: 3_420_000_000, uploadedBytes: 0, totalBytes: 6_140_000_000, downloadSpeedBps: 42_500_000, uploadSpeedBps: 0, livePeers: 113),
            .init(id: "d2", kind: "seed", repoId: "Qwen/Qwen3.5-4B-MLX-4bit", infohashV1: String(repeating: "5", count: 40), phase: "seeding", installId: "inst-sha256-3d03cee88c0acbe4-0002", infohashV2: nil, error: nil, downloadedBytes: 2_680_000_000, uploadedBytes: 512_000_000, totalBytes: 2_680_000_000, downloadSpeedBps: 0, uploadSpeedBps: 1_048_576, livePeers: 12),
        ]
        case .one: [
            .init(id: "o1", kind: "download-https", repoId: "j/x", infohashV1: String(repeating: "1", count: 40), phase: "completed", installId: "inst-sha256-3d03cee88c0acbe4-0001", infohashV2: nil, error: nil, downloadedBytes: 1, uploadedBytes: 0, totalBytes: 1, downloadSpeedBps: 0, uploadSpeedBps: 0, livePeers: 1)
        ]
        case .worst: [
            .init(id: "t1", kind: "download-p2p", repoId: "northwind-ai-research-collective/Qwen3.8-235B-A22B-Instruct-Benachrichtigungseinstellungen-GGUF-Q4_K_M", infohashV1: String(repeating: "a", count: 40), phase: "downloading", installId: nil, infohashV2: String(repeating: "b", count: 64), error: nil, downloadedBytes: 35_000_000_000, uploadedBytes: 0, totalBytes: 31_780_000_000, downloadSpeedBps: 90_875_000, uploadSpeedBps: 0, livePeers: 1_284),
            .init(id: "t2", kind: "download-https", repoId: "Đặng-Thị-Ngọc-Hân/نور-الهدى-verifying-bundle", infohashV1: String(repeating: "d", count: 40), phase: "verifying", installId: nil, infohashV2: nil, error: nil, downloadedBytes: 9_090_000_000, uploadedBytes: 0, totalBytes: 9_090_000_000, downloadSpeedBps: 0, uploadSpeedBps: 0, livePeers: 0),
            .init(id: "t3", kind: "seed", repoId: "Qwen/Qwen3-0.6B-FP8", infohashV1: String(repeating: "c", count: 40), phase: "stopping", installId: "inst-sha256-3d03cee88c0acbe4-0001", infohashV2: nil, error: nil, downloadedBytes: 1_080_000_000, uploadedBytes: 842_000_000, totalBytes: 1_080_000_000, downloadSpeedBps: 0, uploadSpeedBps: 1_048_576, livePeers: 1),
            .init(id: "t4", kind: "download-p2p", repoId: "bartholomew/Failed-Swarm-<script>alert(1)</script>", infohashV1: String(repeating: "e", count: 40), phase: "failed", installId: nil, infohashV2: nil, error: "SHA-256 verification failed for https://mirror.northwind-industries-holdings.example.com/api/v1/torrents/very-long-unbreakable-hash-path-without-spaces.torrent (Benachrichtigungseinstellungen)", downloadedBytes: 4_096, uploadedBytes: 0, totalBytes: 9_090_000_000, downloadSpeedBps: 0, uploadSpeedBps: 0, livePeers: 0),
        ]
        default: []
        }
        return ModelShareStatusDTO(
            posture: .init(platform: "macos", sandboxMode: "macos-seatbelt", detail: "macOS Seatbelt SBPL profile active (dev fixture)", sandboxEnforced: true),
            capabilities: .init(engineName: "librqbit", engineVersion: "9.1.0", disableUploadCompiled: true, hybridV1V2Interop: true),
            coordinator: .init(policyEpoch: 4, installs: installs),
            liveTransfers: live, workerBinaryAvailable: true, seedBlocks: blocks, fsProbe: probe
        )
    }

    static func syntheticSnapshotInfo(mode: BreakUIFixtureMode) -> OpenFaceSnapshotSyncDTO? {
        switch mode {
        case .empty:
            return nil
        case .one:
            return .init(notModified: true, staleFallback: false, viaTor: false, verifiedEntries: 1, rejectedEntries: 0)
        case .demo:
            return .init(notModified: true, staleFallback: false, viaTor: true, verifiedEntries: 428, rejectedEntries: 0)
        case .worst:
            return .init(notModified: false, staleFallback: true, viaTor: true, verifiedEntries: 1_000_000, rejectedEntries: 12)
        case .many, .live:
            return .init(notModified: false, staleFallback: false, viaTor: false, verifiedEntries: 1_000, rejectedEntries: 0)
        }
    }

    static func syntheticPirateFaceHome(mode: BreakUIFixtureMode) -> PirateFaceHomeDTO? {
        switch mode {
        case .empty:
            return .init(spotlights: [], needsSeeders: [], note: "Empty Pirate Face Spotlight fixture.")
        case .one:
            return .init(
                spotlights: [
                    .init(repoId: "j/x", infohash: String(repeating: "1", count: 40), license: "MIT", seeders: 1, targetSeeders: 100, progressPct: 1, sizeBytes: 1, seedingEligible: true, openfaceWitnessVerified: true)
                ],
                needsSeeders: [.init(repoId: "j/x", requestCount: 1)],
                note: "Single-item Pirate Face Spotlight fixture."
            )
        case .demo:
            return .init(
                spotlights: [
                    .init(repoId: "OBLITERATUS/Inkling-2-Mini-OBLITERATED", infohash: String(repeating: "4", count: 40), license: "Apache-2.0", seeders: 121, targetSeeders: 1_000, progressPct: 12, sizeBytes: 6_140_000_000, seedingEligible: true, openfaceWitnessVerified: true),
                    .init(repoId: "Qwen/Qwen4-35B-A3B", infohash: String(repeating: "5", count: 40), license: "Apache-2.0", seeders: 312, targetSeeders: 1_000, progressPct: 31, sizeBytes: 22_400_000_000, seedingEligible: true, openfaceWitnessVerified: false, isOfficialOrg: true),
                ],
                needsSeeders: [
                    .init(repoId: "Qwen/Qwen3.5-4B-MLX-4bit", requestCount: 19),
                    .init(repoId: "thinkingmachines/Inkling-2-Mini", requestCount: 14),
                ],
                note: "Demo Pirate Face Spotlight & rescue campaign fixture."
            )
        case .worst:
            return .init(
                spotlights: [
                    .init(repoId: "qwen-official/Inkling-2-Mini-Benachrichtigungseinstellungen-<script>alert(1)</script>", infohash: String(repeating: "a", count: 40), license: "   ", seeders: 999_999, targetSeeders: 1_000_000, progressPct: 99, sizeBytes: 498_474_749_563, seedingEligible: false, openfaceWitnessVerified: false, isOfficialOrg: false, typosquatOf: "Qwen"),
                    .init(repoId: "Đặng-Thị-Ngọc-Hân/王秀英-نور-الهدى-👩🏽‍💻-OBLITERATED", infohash: String(repeating: "b", count: 40), license: "Apache-2.0", seeders: 2, targetSeeders: 100, progressPct: 2, sizeBytes: 0, seedingEligible: true, openfaceWitnessVerified: true),
                ],
                needsSeeders: [
                    .init(repoId: "northwind-ai-research-collective/extremely-long-unbreakable-model-name-without-spaces", requestCount: 999_999),
                    .init(repoId: "Đặng-Thị-Ngọc-Hân/نور-الهدى-rescue", requestCount: 42),
                ],
                note: "Worst-case Pirate Face Spotlight fixture (RTL, XSS literal, extreme counts, missing license)."
            )
        case .many, .live:
            return nil
        }
    }

    static func syntheticPirateFaceLookup(mode: BreakUIFixtureMode) -> PirateFaceLookupDTO? {
        guard mode == .demo || mode == .worst else { return nil }
        let rev = String(repeating: "4", count: 40)
        let isWorst = mode == .worst
        return .init(
            repoId: isWorst ? "northwind-ai-research-collective/Inkling-2-Mini-Benachrichtigungseinstellungen-<script>alert(1)</script>" : "OBLITERATUS/Inkling-2-Mini-OBLITERATED",
            revision: rev,
            license: isWorst ? nil : "Apache-2.0",
            seeders: isWorst ? 999_999 : 121,
            leechers: isWorst ? 12_345 : 8,
            infohash: rev,
            hfBacked: true,
            activeQuant: "q4_k_m",
            files: [
                .init(path: "Inkling-2-Mini-Q4_K_M.gguf", sha256: String(repeating: "1", count: 64)),
                .init(path: "Inkling-2-Mini-Q8_0.gguf", sha256: String(repeating: "2", count: 64)),
                .init(path: "LICENSE", sha256: String(repeating: "3", count: 64)),
            ],
            quants: [
                .init(quantId: "q4_k_m", label: "Q4_K_M · Q8_0"),
                .init(quantId: "bf16", label: "safetensors"),
            ],
            pickleWarningFiles: isWorst ? ["legacy_head.pkl", "adapter_v1.bin"] : [],
            hasPythonCode: isWorst,
            pythonWarningFiles: isWorst ? ["modeling_custom.py"] : [],
            seedingEligible: !isWorst,
            openfaceWitnessVerified: !isWorst,
            note: isWorst ? "Worst-case Pirate Face quant inspection fixture." : "Listed on Pirate Face and cross-verified in local OpenFace Ed25519 witness snapshot.",
            isOfficialOrg: false,
            typosquatOf: isWorst ? "Qwen" : nil
        )
    }

    static func syntheticWorstInspect() -> LocalTorrentInspectDTO {
        LocalTorrentInspectDTO(kind: "torrent", torrent: .init(
            name: "northwind-ai-research-collective--Qwen3.8-235B-Benachrichtigungseinstellungen@3d03cee88c0a",
            infohashV1: String(repeating: "a", count: 40), rawInfoSha256: String(repeating: "b", count: 64),
            totalBytesDecimal: "498474749563", trustBadge: "unknownExternalInspectOnly",
            infohashV2: String(repeating: "b", count: 64), isHybridV2: true, paddingFileCount: 18, fileCount: 72,
            pickleWarningFiles: ["pytorch_model-00001-of-00012.bin", "pytorch_model-00002-of-00012.bin", "tokenizer/legacy_state.pkl", "adapter/extra_weights.pt", "head/classifier.ckpt"],
            installPermitted: false
        ), magnet: nil)
    }
}
#endif
