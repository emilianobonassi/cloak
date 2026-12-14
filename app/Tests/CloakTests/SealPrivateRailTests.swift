import CloakChat
import CloakFFI
import CryptoKit
import Darwin
import Foundation
import Testing

@Suite("SEAL Private Rail — Prod Exclusion, Sepolia Pins, Backup Warnings & Break-UI States")
struct SealPrivateRailTests {
    @Test("PrivateFundsTeardownCoordinator coordinates 'seal' adapter across all 14 lifecycle teardown triggers")
    @MainActor
    func lifecycleTeardownCoordinatesSealAdapter() {
        var deactivated: [PrivateFundsTeardownReason] = []
        var profileEvents: [PrivateFundsTeardownReason] = []
        var quitCalls = 0
        var clipboardClears = 0

        let coordinator = PrivateFundsTeardownCoordinator(
            adapters: [
                .init(
                    id: "seal",
                    deactivate: { deactivated.append($0) },
                    profileChanged: { profileEvents.append($0) },
                    stopForQuit: { quitCalls += 1 }
                )
            ],
            clearClipboard: { clipboardClears += 1 }
        )

        #expect(coordinator.enterSurface(railID: "seal", termsAccepted: true))
        #expect(coordinator.surfaceState == .active(railID: "seal"))

        for reason in PrivateFundsTeardownReason.allCases {
            coordinator.deactivateAll(reason: reason)
        }
        #expect(deactivated == PrivateFundsTeardownReason.allCases)
        #expect(clipboardClears == PrivateFundsTeardownReason.allCases.count)

        coordinator.handleSecurityOrProfileChange(reason: .securityProfileChanged, lockedOut: false)
        #expect(profileEvents == [.securityProfileChanged])

        coordinator.handleSecurityOrProfileChange(reason: .securityProfileChanged, lockedOut: true)
        #expect(deactivated.last == .localOnlyProfile)
        #expect(deactivated.last?.locksWalletsHard == true)

        coordinator.stopAllForQuit()
        #expect(quitCalls == 1)
    }

    #if !CLOAK_DEV_PRIVATE_FUNDS
    @Test("Default production build rejects all seal.* FFI operations with unknown_op")
    func defaultProdBuildExposesZeroSealOps() {
        struct AnyJSON: Decodable {}
        for op in [
            "seal.registry",
            "seal.validate_address",
            "seal.validate_config",
            "seal.plan_command",
            "seal.parse_envelope",
            "seal.write_backup",
        ] {
            do {
                let _: AnyJSON = try CloakFFI.invoke(op)
                Issue.record("Production FFI unexpectedly accepted \(op)")
            } catch let err as CloakFFIError {
                #expect(err.code == "unknown_op")
            } catch {
                Issue.record("Unexpected error for \(op): \(error)")
            }
        }
    }
    #endif

    #if CLOAK_DEV_PRIVATE_FUNDS
    private static let validUpstreamSealAddress = "SEAL_AMMrbCLypqOBCipoVJeNLbPaNDTGnuCjbLDtVoXFXEebLFUOYDGxellJGVbtUewSCxeCCHDPhPtqoBwoIPYcdkRcmuSTgnqrpomURUoIAwVBqtONXayzkMvLKgVPDqiGITFNyhCIQNfCPyHIIZvgBaOWbmDyFwZgAtEASfxNgnRnmLfnvuUGJmtBsnbvGZEkTJHNxSXdDFTSkBtjObVMKqSXzAVhJljiaXsXOrMmHypmvfGzWwFvgLMyHyMMfwGGnYNhMfhgpiibLOZflhpQyTtFXmGAPJwgRyZJHOcqOlTuKfSBeqntEOHhQKvKFyRmPIlVWhRqRYKArNYyuPLSHvMXDsRQivYXqAdTRwALTfUpjMvQcDMAgSSrYvmrUvvgIGEmRwDscTMhfQZDPBynpmmJkcBhgCHbhRWpRmrWgroWrzOutrgWnKWnVmbovujGrfDCokrWnFLCMfRfxzvffeAXNXXqzDefVlIoMFwTUWIGAeuHRUieGtCXBgWgaHIwwGNCayaxHKWXIntiWYQDIUGnefrnSOyBPCpBnnAFGDrUmMjLXOGQpdvrrwKkbcxboaiuSPZqCXWdSkImvVwfvwJVCxMgBkPDNHCWufstPFhiHePMQNRNVAMelbLlpIiPKsigLbcxkJEddFjMExukZeHROvXCFBZgdRyRLRUZNvtsfIMWWxBoCgHaTXJvWYlhwunCZFRhTMzFKviUFzuuWAWVcOCmusaqvAsiURknDsMOhaTkbvgpwMUmVjZZPaRkDUOeytFYoeiQSuiuZhkhSmEzJEEpWUsvYdixVUtuZlLxyhpWhsYOAgJyFZUuZIPLTEtvXHqkAtcoQnscuhVbjCCbbwIFOmBWntgoCLTzQTsrwhGNTYXJRxEDzINYGxEtVvNoAebSYDUQurHelZUoVDtHNsdSATwLsMBJzcplLXewWEGQSPEJwLBIOlKnRBXwNSDSAnZFjMFdaOmlCtlfKuJwciqYNLZAPNjQbNksXMsRaIUiPiKyRoFvyquxITEppqdmciPtipFmAOYTFlEMJfVOjjHWcFsiBZbXNOzZIKhMZbFjzTFNYaTGElRjpoNnKtFxrCeYruelZNohPqKyxNTzplLDwVoTSYXbIcjAFVKynnFyVRbxUoNdWzMtHGJvjCoKhrkkVnGvKGrGRaKibCKbNNEsDyRSveppOuWbYSbQcyGkOzyBlUQcVcDYzJbKbMbaEQzfRbNDAKNMmYOeHUYQLtxuyYIuZWVRNFMVqWFNGnIQMynFWPBuKsWVfLDqZiNOxzjnPDFDhJvMDgDtKiShAceusIKOiBmQWkVrOFZYZRJTsVZrWfrTNvIlGEktylgjHUIrZCbrlTxSNmCgBSWcTEMlKbCOnkYODrZFXuHTPFDEJcEKQTGHSyBtfZdUpXRsrLcTWQPIRjIduJYadvGTfWTjkzcNDDgVFHEPVDZgqudugHGNIENJpYsCUXXefSXeSOXqUNYKnJzYkXXWgWkGyDcxFoRtwIVXDYAvfMjyLXyjHqBhVVgFwePmelzStnsvZoygDrZtHjNrTkPNJhpxYBzLAgumNXRkNrdjedhoFRxEmzYESDZdWLjcPNKsZOylusEyxkClYGNShVnPXebRLSoMOnHZBMtedawUUeAcvniVUbHVIvRJzzSBMGqDfzHviXKvRmGCNzwiGiUjWCfPEhFODfYIwEwCMxLvVFMNOENcFlfXKncePWhkICskhbJBiUsRbnJUMbkXlJnidmCDy"

    @Test("FFI seal.registry pins Sepolia only, locks out mainnet, and surfaces mandatory disclosures")
    func ffiRegistryAndMainnetHardBlock() throws {
        struct RamParams: Encodable { let hostRamBytes: UInt64 }
        let reg: SealRegistryDTO = try CloakFFI.invoke("seal.registry", params: RamParams(hostRamBytes: 16 * 1_073_741_824))
        #expect(reg.chainId == 11_155_111)
        #expect(reg.mainnetAudited == false)
        #expect(reg.positions.count == 9)
        #expect(reg.positions.contains { $0.symbol == "USDC" && $0.isAaveEarn })
        #expect(reg.pinnedCodeHashCount == 21)
        #expect(reg.securityDisclosure.contains("Sepolia testnet preview only"))
        #expect(reg.backupWarning.contains("24 recovery words alone do NOT recover"))
        #expect(reg.proverMemory.sufficient)

        struct CfgParams: Encodable { let rawJson: String }
        struct AnyRes: Decodable {}
        do {
            let _: AnyRes = try CloakFFI.invoke(
                "seal.validate_config",
                params: CfgParams(rawJson: #"{"chainId":1,"pool":"0x0B81B27C1F6Be9e38e3c26a1704733a8605525d3"}"#)
            )
            Issue.record("Ethereum Mainnet config must be hard-blocked")
        } catch let err as CloakFFIError {
            #expect(err.code == "seal_mainnet_blocked")
        }
    }

    @Test("SEAL_... address validation enforces SPEC §4.13 and abbreviates 1,758-char addresses safely")
    func sealAddressValidationAndFormatting() throws {
        struct AddrParams: Encodable { let address: String }
        let valid: SealAddressSummaryDTO = try CloakFFI.invoke(
            "seal.validate_address",
            params: AddrParams(address: Self.validUpstreamSealAddress)
        )
        #expect(valid.suite == 2)
        #expect(valid.length == 1_758)
        #expect(valid.fingerprint.hasPrefix("SEAL "))

        let abbrev = SealAddressFormatter.abbreviated(Self.validUpstreamSealAddress)
        #expect(abbrev.contains("…"))
        #expect(abbrev.contains("1758 chars"))
        #expect(abbrev.count < 64)

        do {
            let _: SealAddressSummaryDTO = try CloakFFI.invoke(
                "seal.validate_address",
                params: AddrParams(address: "0x0B81B27C1F6Be9e38e3c26a1704733a8605525d3")
            )
            Issue.record("Non-SEAL address must fail")
        } catch let err as CloakFFIError {
            #expect(err.code == "seal_address_prefix")
        }
    }

    @Test("Backup state warnings, payment modes, RFQ pins, deposit bridge, and network posture invariants")
    func domainStateTransitionsAndInvariants() throws {
        // Backup warning invariants
        var backup: SealBackupState = .requiredBeforeDeposits
        #expect(backup.needsExport)
        #expect(SealBackupState.mandatoryWarning.contains("24 recovery words alone do NOT recover"))
        backup = .verified(path: "/tmp/seal-backup.json", sha256Prefix: "deadbeef1234", exportedAt: .now)
        #expect(!backup.needsExport)
        backup = .staleAfterActivity(reason: "private payment queued")
        #expect(backup.needsExport)

        // Payment kinds
        #expect(!SealPaymentKind.reclaimable7Day.isDirectFinal)
        #expect(SealPaymentKind.reclaimable7Day.disclosure.contains("7 days"))
        #expect(SealPaymentKind.finalDirect.isDirectFinal)
        #expect(SealPaymentKind.finalDirect.disclosure.contains("cannot reclaim"))

        // RFQ quote adapter pin & maker visibility
        let goodRfq = SealRfqQuoteSummary(
            sellPosition: "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave",
            buyPosition: "0xFF34B3d4Aee8ddCd6F9AFFFB6Fe49bD371b8a357:aave",
            shares: "5000000",
            toPrecommitment: "0x" + String(repeating: "11", count: 32),
            tradeHash: "0x" + String(repeating: "22", count: 32),
            deadline: 2_000_000_000
        )
        #expect(goodRfq.isAdapterPinned)
        #expect(!goodRfq.isExpired(nowUnix: 1_900_000_000))
        #expect(goodRfq.isExpired(nowUnix: 2_000_000_000))
        #expect(SealRfqQuoteSummary.makerVisibilityNote.localizedCaseInsensitiveContains("makers see"))

        let badRfq = SealRfqQuoteSummary(
            sellPosition: "eth", buyPosition: "eth", shares: "1",
            toPrecommitment: "0x0", tradeHash: "0x0",
            adapter: "0x0000000000000000000000000000000000000001", deadline: 2_000_000_000
        )
        #expect(!badRfq.isAdapterPinned)

        // Deposit bridge Sepolia native EVM signer
        let usdcAave = try JSONDecoder().decode(
            SealPositionDTO.self,
            from: Data(#"{"id":"0x00000000000000000000000194a9d9ac8a22534e3faca9f4e7f2e2cf85d5e4c8","token":"0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8","symbol":"USDC","mode":"aave","decimals":6}"#.utf8)
        )
        let intent = try #require(SealDepositBridgeIntent.build(
            position: usdcAave,
            amountAtomic: "25000000",
            fundingAddress: "0x1111111111111111111111111111111111111111"
        ))
        #expect(intent.chainId == 11_155_111)
        #expect(intent.requiresErc20Approve)
        #expect(intent.disclosures.contains { $0.contains("public on Sepolia") })
        #expect(SealDepositBridgeIntent.build(position: usdcAave, amountAtomic: "0", fundingAddress: "0x1111111111111111111111111111111111111111") == nil)
        #expect(SealDepositBridgeIntent.build(position: usdcAave, amountAtomic: "100", fundingAddress: "not-an-address") == nil)

        // Network posture fail-closed matrix
        #expect(SealNetworkPosture.evaluate(isLocalOnly: true, offlineEnforced: false, torEnabled: true, torProxy: "socks5h://127.0.0.1:9050") == .blockedLocalOnly)
        #expect(SealNetworkPosture.evaluate(isLocalOnly: false, offlineEnforced: true, torEnabled: true, torProxy: "socks5h://127.0.0.1:9050") == .blockedOffline)
        #expect(SealNetworkPosture.evaluate(isLocalOnly: false, offlineEnforced: false, torEnabled: true, torProxy: nil) == .needsTor)
        #expect(SealNetworkPosture.evaluate(isLocalOnly: false, offlineEnforced: false, torEnabled: true, torProxy: "unix:/tmp/tor.sock").isAllowed)
    }

    @Test("SealPinnedBinary rejects symlinks, world-writable files, and SHA-256 mismatches; SealSandboxedRunner confines execution and caps output")
    func pinnedBinaryAndSandboxedRunnerEnforcement() throws {
        let fm = FileManager.default
        let dir = fm.temporaryDirectory.appending(path: "cloak-seal-test-\(UUID().uuidString)", directoryHint: .isDirectory)
        try fm.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? fm.removeItem(at: dir) }

        let script = dir.appending(path: "mock-seal")
        let body = Data("#!/bin/sh\necho '{\"schemaVersion\":1,\"ok\":true,\"data\":{\"status\":\"confined\"}}'\n".utf8)
        try body.write(to: script)
        try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
        let expectedSha = SHA256.hash(data: body).map { String(format: "%02x", $0) }.joined()

        let verified = try SealPinnedBinary.verify(at: script, expectedSha256Hex: expectedSha)
        #expect(verified.sha256Hex == expectedSha)

        // Wrong SHA-256 rejected
        #expect(throws: TacitBinaryError.self) {
            _ = try SealPinnedBinary.verify(at: script, expectedSha256Hex: String(repeating: "0", count: 64))
        }

        // Symlink rejected
        let link = dir.appending(path: "symlink-seal")
        try fm.createSymbolicLink(at: link, withDestinationURL: script)
        #expect(throws: TacitBinaryError.symlinkRejected) {
            _ = try SealPinnedBinary.verify(at: link, expectedSha256Hex: expectedSha)
        }

        // World-writable binary rejected
        let worldBin = dir.appending(path: "world-seal")
        try body.write(to: worldBin)
        try fm.setAttributes([.posixPermissions: 0o777], ofItemAtPath: worldBin.path)
        #expect(throws: TacitBinaryError.worldWritableRejected) {
            _ = try SealPinnedBinary.verify(at: worldBin, expectedSha256Hex: expectedSha)
        }

        // Real sandbox-exec run using Seatbelt profile from cloak-ffi
        let work = dir.appending(path: "work", directoryHint: .isDirectory)
        try fm.createDirectory(at: work, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        struct SyncPolicy: Encodable { let securityProfile: String; let offlineSessionEnforced: Bool }
        try CloakFFI.invokeVoid("models.sync_policy", params: SyncPolicy(securityProfile: "anonCloud", offlineSessionEnforced: false))
        struct Action: Encodable { let kind = "positions" }
        struct PlanParams: Encodable {
            let action: Action; let securityProfile: String; let offlineSessionEnforced: Bool
            let torSocksProxy, rpcUrl, configPath, dbPath, keyFile, workDir: String
        }
        let inv: SealCliInvocationDTO = try CloakFFI.invoke(
            "seal.plan_command",
            params: PlanParams(
                action: Action(), securityProfile: "anonCloud", offlineSessionEnforced: false,
                torSocksProxy: "socks5h://127.0.0.1:9050",
                rpcUrl: "https://ethereum-sepolia-rpc.publicnode.com",
                configPath: work.appending(path: "testnet-config.json").path,
                dbPath: work.appending(path: "seal-wallet.json").path,
                keyFile: work.appending(path: "signer.key").path,
                workDir: work.path
            )
        )
        let (code, stdout) = try SealSandboxedRunner.run(binary: verified, invocation: inv, workDirectory: work, timeoutSeconds: 10)
        #expect(code == 0)
        struct EnvParams: Encodable { let rawStdout: String }
        struct Parsed: Decodable { let status: String }
        let parsed: Parsed = try CloakFFI.invoke("seal.parse_envelope", params: EnvParams(rawStdout: String(decoding: stdout, as: UTF8.self)))
        #expect(parsed.status == "confined")

        // Encrypted 0600 atomic backup via FFI rejects placeholder/symlink and writes valid AES-256-GCM 0600 file
        let backupDest = work.appending(path: "seal-account-backup.json")
        let validBackupPayload = Data(#"{"format":"seal-account","stack":"hash-based","nonce":"AQIDBAUGBwgJCgsM","ciphertext":"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8="}"#.utf8)
        let placeholderBackup = Data(#"{"format":"seal-account","stack":"hash-based","nonce":"pending-cli-export","ciphertext":"require-staged-seal-cli"}"#.utf8)
        struct BackupParams: Encodable { let destPath, payloadBase64: String }

        do {
            let _: SealBackupReceiptDTO = try CloakFFI.invoke(
                "seal.write_backup",
                params: BackupParams(destPath: backupDest.path, payloadBase64: placeholderBackup.base64EncodedString())
            )
            Issue.record("Placeholder backup payload must be rejected fail-closed")
        } catch let err as CloakFFIError {
            #expect(err.code == "seal_invalid_backup")
        }

        let receipt: SealBackupReceiptDTO = try CloakFFI.invoke(
            "seal.write_backup",
            params: BackupParams(destPath: backupDest.path, payloadBase64: validBackupPayload.base64EncodedString())
        )
        #expect(receipt.modeOctal == "0600")
        let attrs = try fm.attributesOfItem(atPath: backupDest.path)
        let perms = (attrs[.posixPermissions] as? NSNumber)?.intValue ?? 0
        #expect((perms & 0o777) == 0o600)

        let symDest = work.appending(path: "sym-backup.json")
        try fm.createSymbolicLink(at: symDest, withDestinationURL: backupDest)
        do {
            let _: SealBackupReceiptDTO = try CloakFFI.invoke(
                "seal.write_backup",
                params: BackupParams(destPath: symDest.path, payloadBase64: validBackupPayload.base64EncodedString())
            )
            Issue.record("Symlink backup destination must be rejected")
        } catch let err as CloakFFIError {
            #expect(err.code == "seal_symlink_rejected")
        }

        // SealSandboxedRunner rejects symlinked workDirectory, symlinked ancestors, and loose 0755 existing directories
        let symWork = dir.appending(path: "sym-work")
        try fm.createSymbolicLink(at: symWork, withDestinationURL: work)
        #expect(throws: SealSandboxedRunner.RunnerError.self) {
            _ = try SealSandboxedRunner.run(binary: verified, invocation: inv, workDirectory: symWork, timeoutSeconds: 5)
        }

        let nestedUnderSym = symWork.appending(path: "nested-child", directoryHint: .isDirectory)
        #expect(throws: SealSandboxedRunner.RunnerError.self) {
            try SealSandboxedRunner.prepareOwnerOnlyWorkDirectory(nestedUnderSym)
        }

        let looseWork = dir.appending(path: "loose-work", directoryHint: .isDirectory)
        try fm.createDirectory(at: looseWork, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o755])
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: looseWork.path)
        #expect(throws: SealSandboxedRunner.RunnerError.self) {
            try SealSandboxedRunner.prepareOwnerOnlyWorkDirectory(looseWork)
        }

        // Freshly created directory is created owner-only (0700) via fchmod on O_NOFOLLOW FD
        let freshWork = dir.appending(path: "fresh-work", directoryHint: .isDirectory)
        try SealSandboxedRunner.prepareOwnerOnlyWorkDirectory(freshWork)
        let freshPerms = ((try fm.attributesOfItem(atPath: freshWork.path)[.posixPermissions] as? NSNumber)?.intValue ?? 0) & 0o777
        #expect(freshPerms == 0o700)

        // SealOpaqueEnvelopeDTO decodes arbitrary nested JSON objects returned by seal.parse_envelope
        let nestedStdout = #"{"schemaVersion":1,"ok":true,"data":{"action":"payment_send","execute":true,"review":{"shares":1000000,"nested":{"direct":false},"tags":["a","b"]}}}"#
        let _: SealOpaqueEnvelopeDTO = try CloakFFI.invoke(
            "seal.parse_envelope",
            params: EnvParams(rawStdout: nestedStdout)
        )
        let failedStdout = #"{"schemaVersion":1,"ok":false,"error":{"code":"command_failed","message":"export failed with SEAL_SENDER_PRIVATE_KEY=0xdeadbeef"}}"#
        do {
            let _: SealOpaqueEnvelopeDTO = try CloakFFI.invoke(
                "seal.parse_envelope",
                params: EnvParams(rawStdout: failedStdout)
            )
            Issue.record("ok:false envelope must fail with redacted seal_cli_error")
        } catch let err as CloakFFIError {
            #expect(err.code == "seal_cli_error")
            #expect(!err.message.contains("SEAL_SENDER_PRIVATE_KEY"))
        }

        // Proxy env propagates both upper- and lower-case HTTP/HTTPS/ALL proxy vars when configured
        let envWithProxy = SealSandboxedRunner.buildEnvironment(workDirectory: work, torProxyEnv: "socks5h://127.0.0.1:9050")
        for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
            #expect(envWithProxy[key] == "socks5h://127.0.0.1:9050")
        }
        let envOffline = SealSandboxedRunner.buildEnvironment(workDirectory: work, torProxyEnv: "")
        #expect(envOffline["HTTPS_PROXY"] == nil)
        #expect(envOffline["http_proxy"] == nil)

        // readOwnerFileNoFollow rejects symlinks and reads regular files cleanly
        #expect(try SealSandboxedRunner.readOwnerFileNoFollow(at: backupDest, maxBytes: 4_096) == validBackupPayload)
        #expect(throws: SealSandboxedRunner.RunnerError.self) {
            _ = try SealSandboxedRunner.readOwnerFileNoFollow(at: symDest, maxBytes: 4_096)
        }

        // Amount human preview helper prevents atomic-vs-human unit confusion
        #expect(SealAmountFormatter.humanPreview(atomic: "1000000", decimals: 6, symbol: "USDC") == "1 USDC")
        #expect(SealAmountFormatter.humanPreview(atomic: "250000", decimals: 6, symbol: "USDC") == "0.25 USDC")
        #expect(SealAmountFormatter.humanPreview(atomic: "10", decimals: 6, symbol: "USDC") == "0.00001 USDC")
        #expect(SealAmountFormatter.humanPreview(atomic: "1000000000000000000", decimals: 18, symbol: "ETH") == "1 ETH")
        #expect(SealAmountFormatter.humanPreview(atomic: "abc", decimals: 6, symbol: "USDC") == nil)
    }

    @Test("Worst-case Break-UI states: empty/huge balances, 1,758-char SEAL_..., missing backup, and prover/offline failures")
    func worstCaseBreakUIAndEnvelopeParsing() throws {
        // Huge + empty balance envelope parsing through FFI
        struct BalParams: Encodable { let rawStdout: String; let asBalances: Bool }
        let hugeStdout = #"{"schemaVersion":1,"ok":true,"data":{"block":"999999999999","blockHash":"0xabcd","balances":[{"position":{"id":"0x00","token":"0x00","symbol":"ETH","decimals":18,"mode":"idle"},"shares":"999999999999999999999999999","assets":"999999999999999999999999999"},{"position":{"id":"0x01","token":"0x94a9","symbol":"USDC","decimals":6,"mode":"aave"},"shares":"888888888888888888","assets":"912345678901234567"}],"notes":[{"reserved":true}],"payments":[{"direction":"outgoing","status":"pending","commitment":"0xff","position":"USDC:aave","shares":"999","source":"sent"}]}}"#
        let hugeSnap: SealBalanceSnapshotDTO = try CloakFFI.invoke("seal.parse_envelope", params: BalParams(rawStdout: hugeStdout, asBalances: true))
        #expect(hugeSnap.idleBalances.count == 1)
        #expect(hugeSnap.aaveEarnBalances.count == 1)
        #expect(hugeSnap.aaveEarnBalances[0].assets == "912345678901234567")
        #expect(hugeSnap.reservedNoteCount == 1)
        #expect(hugeSnap.payments.count == 1)

        let emptyStdout = #"{"schemaVersion":1,"ok":true,"data":{"block":"0","blockHash":"","balances":[],"notes":[],"payments":[]}}"#
        let emptySnap: SealBalanceSnapshotDTO = try CloakFFI.invoke("seal.parse_envelope", params: BalParams(rawStdout: emptyStdout, asBalances: true))
        #expect(emptySnap.idleBalances.isEmpty)
        #expect(emptySnap.aaveEarnBalances.isEmpty)

        // Low-RAM host fails prover headroom check cleanly
        struct RamParams: Encodable { let hostRamBytes: UInt64 }
        let lowRamReg: SealRegistryDTO = try CloakFFI.invoke("seal.registry", params: RamParams(hostRamBytes: 512 * 1_048_576))
        #expect(!lowRamReg.proverMemory.sufficient)

        // Output > 1 MiB from sandboxed worker triggers fail-closed SIGKILL and outputExceededLimit
        let fm = FileManager.default
        let dir = fm.temporaryDirectory.appending(path: "cloak-seal-overflow-\(UUID().uuidString)", directoryHint: .isDirectory)
        try fm.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? fm.removeItem(at: dir) }
        let spammer = dir.appending(path: "spam-seal")
        let spamBody = Data("#!/bin/sh\ndd if=/dev/zero bs=65536 count=32 2>/dev/null | tr '\\0' 'A'\n".utf8)
        try spamBody.write(to: spammer)
        try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: spammer.path)
        let sha = SHA256.hash(data: spamBody).map { String(format: "%02x", $0) }.joined()
        let bin = try SealPinnedBinary.verify(at: spammer, expectedSha256Hex: sha)
        let inv = try JSONDecoder().decode(
            SealCliInvocationDTO.self,
            from: Data(#"{"argv":[],"torProxyEnv":"socks5h://127.0.0.1:9050","seatbeltProfile":"(version 1)(allow default)(deny network*)","requiresTouchId":false,"executesOnChain":false,"proverMemory":{"requiredHeadroomBytes":786432000,"usableBudgetBytes":8589934592,"activeGovernorBytes":0,"availableHeadroomBytes":8589934592,"sufficient":true,"recommendUnloadLocalModels":false},"disclosures":[]}"#.utf8)
        )
        #expect(throws: SealSandboxedRunner.RunnerError.outputExceededLimit) {
            _ = try SealSandboxedRunner.run(binary: bin, invocation: inv, workDirectory: dir, timeoutSeconds: 10)
        }
    }
    #endif
}
