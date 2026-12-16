import CloakControl
import Foundation

/// Verified `zk.money` v6 + Oxide protocol constants (`aztec-labs-eng/zkmoney-public`, `prod-v6` / Aztec `6.0.0`, Oxide `dab3d38be`).
/// Used for read-only handle lookup, paylink/request CBOR inspection, Oxide Nitro Enclave PCR0 verification, and funding quotes.
/// Mainnet L2 signing remains strictly compile-locked behind `AztecNetwork.isMainnetEnabled`.
public enum ZkMoneyProfile {
    public static let profileId = "prod-v6"
    public static let profileVersion = "0.33.0"
    public static let l1ChainId: UInt64 = 1
    public static let rollupVersion: UInt64 = 2_070_860_440
    public static let ensDomain = "zk.money"
    public static let testnetEnsDomain = "oxidestaging.eth"
    public static let expectedEnsNodeHex = "0xf605999a299a7229da9f2a3c65acf5cb829ae965cfe467f053e1b97c50b0eec2"
    public static let paylinkDomain = "https://wallet.zk.money"
    public static let defaultMainnetL1RpcURL = "https://ethereum-rpc.publicnode.com"
    public static let profileURL = "https://cdn.zk.money/profiles/v6/current.json"
    public static let oxideManifestURL = "https://cdn.zk.money/manifest/v6/v6-prod/releases.json"
    public static let enclaveURL = "https://flt-v6.v6-prod.oxide.zk.money/rpc"

    // On-chain Oxide L1 registries & AWS Nitro Enclave verification
    public static let teeRegistry = "0x8b705c3519169f29850d156574ec377b686bd9cd"
    public static let nitroValidator = "0x13114c5c847a414d20755dbc2ecbe00cc98039df"
    public static let expectedPCR0Hex = "4d28e5b10f51d67b1383f1cf738b567fe9e19efa6043d8470a5dad299d2e30c9e76e7493c0df7bb5e9c2cc2156348b73"
    public static let nameRegistry = "0xa9863b8f573d62377d8987ccb9af6e0000f99d14a"
    public static let accountMetadataRegistry = "0xda79bae4485c40291363d885aae5b543d2d0efa9"
    public static let registrationController = "0xf456283cb012617053cb6d5ba699b1fac7152eab"
    public static let sipaResolver = "0x97b4f759e24343b208ddc0cce11eca4114f9d1e2"

    // Oxide DAI bridge & USDC/USDT auto-swap contracts
    public static let daiL1Address = "0x6b175474e89094c44da98b954eedeac495271d0f"
    public static let daiPortalAddress = "0xCB99C58Fe81Ae6b2cB4835e46F7b703745879042"
    public static let daiL2Address = "0x11d2bed21a36289fd6f6a6af93a546b5be7115caf957f0f700f42d56e25fe0a3"
    public static let usdcL1Address = "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48"
    public static let usdtL1Address = "0xdac17f958d2ee523a2206206994597c13d831ec7"
    public static let swapEscrowFactory = "0x8f4105a55c457d796adab90d5d9e649861e81625"
    public static let curveThreePool = "0xbebc44782c7db0a1a60cb6fe97d0b483032ff1c7"

    // Trustless emergency refund circuit L1 verifiers
    public static let frozenNotesRefundVerifier = "0x880f3c8356a930522896a7c539157d4c87f95377"
    public static let frozenDepositsRefundVerifier = "0xa460c3130d1701a94f76d1122362c0d127f1c6a3"
    public static let unprocessedDepositRefundVerifier = "0xf15780eb45c49a7cb4fb0bf178d3daf0f1d68c8a"

    // Published caps (early-launch guidance < $2,500; contract/policy cap $5,000; max note 5,166 OXDAI)
    public static let earlyLaunchCapUSD: UInt64 = 2_500
    public static let publicTxLimitUSD: UInt64 = 5_000
    public static let maxTagLength = 31

    public static var expectedPCR0HashHex: String {
        let raw = ZkMoneyHex.decode(expectedPCR0Hex) ?? Data()
        return "0x" + ZkMoneyHex.encode(ZkMoneyKeccak.hash(raw))
    }
}

public enum ZkMoneyHex {
    public static func encode(_ data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    public static func decode(_ hex: String) -> Data? {
        let s = hex.hasPrefix("0x") || hex.hasPrefix("0X") ? String(hex.dropFirst(2)) : hex
        guard s.count.isMultiple(of: 2) else { return nil }
        var out = Data()
        out.reserveCapacity(s.count / 2)
        var idx = s.startIndex
        while idx < s.endIndex {
            let next = s.index(idx, offsetBy: 2)
            guard let byte = UInt8(s[idx..<next], radix: 16) else { return nil }
            out.append(byte)
            idx = next
        }
        return out
    }
}

/// Pure Swift Keccak-256 (Ethereum / ENS `0x01` domain padding, NOT NIST SHA3-256).
public enum ZkMoneyKeccak {
    private static let rc: [UInt64] = [
        0x0000000000000001, 0x0000000000008082, 0x800000000000808a, 0x8000000080008000,
        0x000000000000808b, 0x0000000080000001, 0x8000000080008081, 0x8000000000008009,
        0x000000000000008a, 0x0000000000000088, 0x0000000080008009, 0x000000008000000a,
        0x000000008000808b, 0x800000000000008b, 0x8000000000008089, 0x8000000000008003,
        0x8000000000008002, 0x8000000000000080, 0x000000000000800a, 0x800000008000000a,
        0x8000000080008081, 0x8000000000008080, 0x0000000080000001, 0x8000000080008008,
    ]
    private static let rot: [Int] = [
        0, 1, 62, 28, 27, 36, 44, 6, 55, 20, 3, 10, 43, 25, 39, 41, 45, 15, 21, 8, 18, 2, 61, 56, 14,
    ]

    public static func hash(_ input: Data) -> Data {
        var state = [UInt64](repeating: 0, count: 25)
        let rate = 136
        var padded = [UInt8](input)
        padded.append(0x01)
        while padded.count % rate != rate - 1 { padded.append(0x00) }
        padded.append(0x80)
        for offset in stride(from: 0, to: padded.count, by: rate) {
            for i in 0..<(rate / 8) {
                var lane: UInt64 = 0
                for b in 0..<8 { lane |= UInt64(padded[offset + i * 8 + b]) << (b * 8) }
                state[i] ^= lane
            }
            keccakF1600(&state)
        }
        var out = Data(count: 32)
        for i in 0..<4 {
            let lane = state[i]
            for b in 0..<8 { out[i * 8 + b] = UInt8((lane >> (b * 8)) & 0xFF) }
        }
        return out
    }

    public static func hash(_ string: String) -> Data { hash(Data(string.utf8)) }

    public static func selectorHex(_ signature: String) -> String {
        ZkMoneyHex.encode(hash(signature).prefix(4))
    }

    private static func keccakF1600(_ a: inout [UInt64]) {
        var b = [UInt64](repeating: 0, count: 25)
        var c = [UInt64](repeating: 0, count: 5)
        var d = [UInt64](repeating: 0, count: 5)
        for round in 0..<24 {
            for x in 0..<5 { c[x] = a[x] ^ a[x + 5] ^ a[x + 10] ^ a[x + 15] ^ a[x + 20] }
            for x in 0..<5 {
                let r = c[(x + 1) % 5]
                d[x] = c[(x + 4) % 5] ^ ((r << 1) | (r >> 63))
            }
            for i in 0..<25 { a[i] ^= d[i % 5] }
            for x in 0..<5 {
                for y in 0..<5 {
                    let i = x + 5 * y
                    let r = rot[i]
                    let v = a[i]
                    b[y + 5 * ((2 * x + 3 * y) % 5)] = r == 0 ? v : ((v << r) | (v >> (64 - r)))
                }
            }
            for y in 0..<5 {
                let row = y * 5
                for x in 0..<5 {
                    a[row + x] = b[row + x] ^ (~b[row + ((x + 1) % 5)] & b[row + ((x + 2) % 5)])
                }
            }
            a[0] ^= rc[round]
        }
    }
}

/// Exact `yourname.zk.money` tag normalizer and ENS `namehash` composer matching `zkmoney-public`.
public enum ZkMoneyTagCodec {
    public static func normalize(_ input: String, domain: String = ZkMoneyProfile.ensDomain) -> String? {
        var tag = input.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if tag.hasPrefix("@") { tag.removeFirst() }
        for suffix in [".\(domain.lowercased())", ".zk.money", ".oxidestaging.eth"] where tag.hasSuffix(suffix) {
            tag = String(tag.dropLast(suffix.count))
            break
        }
        guard !tag.isEmpty, tag.count <= ZkMoneyProfile.maxTagLength else { return nil }
        let bytes = Array(tag.utf8)
        guard let first = bytes.first, let last = bytes.last, first != 0x2D, last != 0x2D else { return nil }
        // Reject punycode label prefix (`??--`) and underscores after non-underscore characters (ENSIP-15).
        if bytes.count >= 4 && bytes[2] == 0x2D && bytes[3] == 0x2D { return nil }
        var seenNonUnderscore = false
        for b in bytes {
            let isLower = (0x61...0x7A).contains(b)
            let isDigit = (0x30...0x39).contains(b)
            let isUnderscore = b == 0x5F
            let isHyphen = b == 0x2D
            guard isLower || isDigit || isUnderscore || isHyphen else { return nil }
            if isUnderscore && seenNonUnderscore { return nil }
            if !isUnderscore { seenNonUnderscore = true }
        }
        return tag
    }

    public static func displayHandle(_ bareTag: String, domain: String = ZkMoneyProfile.ensDomain) -> String {
        "\(bareTag).\(domain)"
    }

    public static func ensNameHash(_ fqdn: String) -> Data {
        var node = Data(repeating: 0, count: 32)
        let trimmed = fqdn.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !trimmed.isEmpty else { return node }
        for label in trimmed.split(separator: ".").reversed() {
            let labelHash = ZkMoneyKeccak.hash(String(label))
            var combined = Data(capacity: 64)
            combined.append(node)
            combined.append(labelHash)
            node = ZkMoneyKeccak.hash(combined)
        }
        return node
    }

    public static func composeWireNameHash(bareTag: String, domain: String = ZkMoneyProfile.ensDomain) -> Data? {
        guard let clean = normalize(bareTag, domain: domain) else { return nil }
        return ensNameHash("\(clean).\(domain.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())")
    }
}

public struct ZkMoneyPaymentRequest: Equatable, Sendable {
    public let format: Int
    public let requestIdHex: String
    public let requesterTag: String
    public let amountAtomic: String
    public let tokenSymbol: String?
    public let tokenDecimals: Int
    public let tokenAddress: String?
    public let requesterAddress: String?
    public let sipaAddress: String?
    public let sanitizedNote: String?
    public let expiresAtUnixMs: Int64?
    public let networkId: String
}

public struct ZkMoneyPaylinkInspection: Equatable, Sendable {
    public let paylinkType: String
    public let classIdHex: String
    public let chainId: UInt64
    public let rollupVersion: UInt64
    public let fallbackKeyHashHex: String
    public let hasEscrowTagSecret: Bool
    public let hasTerms: Bool
    public let hasSeed: Bool
    public let rollupMatchesV6: Bool
}

public enum ZkMoneyInspectedLink: Equatable, Sendable {
    case request(ZkMoneyPaymentRequest)
    case paylink(ZkMoneyPaylinkInspection)
}

/// Strict, bounded-size CBOR + Base64URL codec for `wallet.zk.money/request#...` and `wallet.zk.money/paylink#...`.
public enum ZkMoneyLinkCodec {
    private static let maxRequestBytes = 512
    private static let maxPaylinkBytes = 256

    public static func sanitizeNote(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let scalars = raw.unicodeScalars.filter { s in
            let v = s.value
            if v < 0x20 || v == 0x7F || (0x80...0x9F).contains(v) { return false }
            if (0x202A...0x202E).contains(v) || (0x2066...0x2069).contains(v) || v == 0x200E || v == 0x200F { return false }
            return true
        }
        let cleaned = String(String.UnicodeScalarView(scalars)).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return nil }
        return String(cleaned.prefix(256))
    }

    public static func inspect(urlString: String) -> ZkMoneyInspectedLink? {
        let trimmed = urlString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let comps = URLComponents(string: trimmed),
              let scheme = comps.scheme?.lowercased(), scheme == "https",
              let host = comps.host?.lowercased(), host == "wallet.zk.money" || host == "zk.money",
              let fragment = comps.fragment, !fragment.isEmpty else { return nil }
        let path = comps.path.lowercased()
        if path.hasPrefix("/request") {
            return decodeRequestFragment(fragment).map { .request($0) }
        }
        if path.hasPrefix("/paylink") || path.hasPrefix("/claim") {
            return decodePaylinkFragment(fragment).map { .paylink($0) }
        }
        return nil
    }

    public static func decodeRequestFragment(_ fragment: String) -> ZkMoneyPaymentRequest? {
        guard var raw = base64UrlDecode(fragment), !raw.isEmpty, raw.count <= maxRequestBytes else { return nil }
        defer { Places.zeroize(&raw) }
        guard let map = decodeIntMap(raw),
              case .uint(let fmtU64) = map[1], [1, 2, 3, 4].contains(fmtU64) else { return nil }
        let fmt = Int(fmtU64)
        let allowed: Set<Int> = fmt == 4
            ? [1, 2, 3, 4, 6, 7, 9, 11, 12, 14]
            : (fmt == 3 ? [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13] : [1, 2, 3, 4, 5, 6, 7, 8, 9])
        guard map.keys.allSatisfy({ allowed.contains($0) }) else { return nil }
        guard case .text(let tag) = map[3], ZkMoneyTagCodec.normalize(tag) != nil else { return nil }

        let reqId: String
        switch map[2] {
        case .bytes(let b) where (fmt == 3 && b.count == 32) || (fmt == 4 && b.count == 16):
            reqId = "0x" + ZkMoneyHex.encode(b)
        case .text(let t) where fmt <= 2 && !t.isEmpty && t.count <= 128:
            reqId = t
        default:
            return nil
        }

        let amountAtomic: String
        if let amtVal = map[4] {
            guard case .bytes(let b) = amtVal, !b.isEmpty, b.count <= 16 else { return nil }
            amountAtomic = decimalStringFromBigEndian(b)
        } else if fmt == 4 {
            amountAtomic = "0"
        } else {
            return nil
        }

        let decimals: Int
        if let dVal = map[9] {
            guard case .uint(let d) = dVal, d <= 36 else { return nil }
            decimals = Int(d)
        } else {
            decimals = 6
        }

        let symbol: String? = if case .text(let s) = map[5] { sanitizeNote(s) } else { nil }
        let note: String? = if case .text(let n) = map[6] { sanitizeNote(n) } else { nil }
        let expiresAt: Int64? = if case .uint(let e) = map[7], e <= UInt64(Int64.max) { Int64(e) } else { nil }
        let networkId: String
        if fmt == 4 {
            networkId = ""
        } else if case .text(let net) = map[8], !net.isEmpty {
            networkId = net
        } else {
            return nil
        }
        let tokenAddr: String? = if case .bytes(let b) = map[10], b.count == 32 { "0x" + ZkMoneyHex.encode(b) } else { nil }
        let reqAddr: String? = if case .bytes(let b) = map[11], b.count == 32 || b.count == 8 { "0x" + ZkMoneyHex.encode(b) } else { nil }
        let sipaAddr: String? = if case .bytes(let b) = map[12], b.count == 20 { "0x" + ZkMoneyHex.encode(b) } else { nil }

        return ZkMoneyPaymentRequest(
            format: fmt,
            requestIdHex: reqId,
            requesterTag: tag,
            amountAtomic: amountAtomic,
            tokenSymbol: symbol,
            tokenDecimals: decimals,
            tokenAddress: tokenAddr,
            requesterAddress: reqAddr,
            sipaAddress: sipaAddr,
            sanitizedNote: note,
            expiresAtUnixMs: expiresAt,
            networkId: networkId
        )
    }

    /// Guards CBOR field 11 (`requesterAddress`) so non-Mainnet L2 addresses never leak into Mainnet links.
    public static func safeMainnetRequesterAddress(
        accountAddress: String?,
        activeNetwork: AztecNetwork,
        mainnetEnabled: Bool = AztecNetwork.isMainnetEnabled
    ) -> String? {
        guard activeNetwork == .mainnet, mainnetEnabled else { return nil }
        return accountAddress
    }

    /// Verifies that a decoded `zk.money` request target network matches the active Aztec wallet network.
    public static func isTargetNetworkCompatible(
        requestNetworkId: String,
        activeNetwork: AztecNetwork,
        mainnetEnabled: Bool = AztecNetwork.isMainnetEnabled
    ) -> Bool {
        let normalized = requestNetworkId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if normalized == "mainnet" {
            return activeNetwork == .mainnet && mainnetEnabled
        }
        return normalized == activeNetwork.rawValue
    }

    /// `zk.money` L1 NameRegistry handles resolve to Aztec v6 Mainnet L2 addresses only.
    public static func isHandleSendCompatible(
        activeNetwork: AztecNetwork,
        mainnetEnabled: Bool = AztecNetwork.isMainnetEnabled
    ) -> Bool {
        activeNetwork == .mainnet && mainnetEnabled
    }

    /// Encodes a spec-compliant v3 `https://wallet.zk.money/request#<b64url>` link.
    public static func encodeV3RequestLink(
        requesterTag: String,
        amountAtomic: String,
        tokenDecimals: Int = 18,
        tokenSymbol: String = "DAI",
        tokenAddress: String = ZkMoneyProfile.daiL2Address,
        networkId: String = "mainnet",
        requesterAddress: String? = nil,
        note: String? = nil,
        requestIdBytes32: Data? = nil
    ) -> String? {
        guard let cleanTag = ZkMoneyTagCodec.normalize(requesterTag),
              let amount16 = bigEndian16FromDecimal(amountAtomic),
              let tokenBytes = ZkMoneyHex.decode(tokenAddress), tokenBytes.count == 32 else { return nil }
        var reqId = requestIdBytes32 ?? Data(count: 32)
        if requestIdBytes32 == nil {
            var bytes = [UInt8](repeating: 0, count: 32)
            defer { Places.zeroize(&bytes) }
            guard SecRandomCopyBytes(kSecRandomDefault, 32, &bytes) == errSecSuccess else { return nil }
            bytes[0] &= 0x1F // Guarantee < BN254 Fr modulus (~2^254)
            reqId = Data(bytes)
        }
        guard reqId.count == 32 else { return nil }
        var entries: [(Int, CBORVal)] = [
            (1, .uint(3)),
            (2, .bytes(reqId)),
            (3, .text(cleanTag)),
            (4, .bytes(amount16)),
            (5, .text(tokenSymbol)),
            (8, .text(networkId)),
            (9, .uint(UInt64(max(0, min(36, tokenDecimals))))),
            (10, .bytes(tokenBytes)),
        ]
        if let cleanNote = sanitizeNote(note) { entries.append((6, .text(cleanNote))) }
        if let reqAddr = requesterAddress, let addrBytes = ZkMoneyHex.decode(reqAddr), addrBytes.count == 32 {
            entries.append((11, .bytes(addrBytes)))
        }
        let encoded = encodeIntMap(entries)
        guard encoded.count <= maxRequestBytes else { return nil }
        return "\(ZkMoneyProfile.paylinkDomain)/request#\(base64UrlEncode(encoded))"
    }

    /// Decodes a `wallet.zk.money/paylink#<b64url>` fragment (format 2) without returning raw bearer secrets.
    public static func decodePaylinkFragment(_ fragment: String) -> ZkMoneyPaylinkInspection? {
        guard var raw = base64UrlDecode(fragment), !raw.isEmpty, raw.count <= maxPaylinkBytes else { return nil }
        defer { Places.zeroize(&raw) }
        guard var map = decodeIntMap(raw) else { return nil }
        var secretBuf = Data()
        var tagSecBuf = Data()
        var seedBuf = Data()
        defer {
            Places.zeroize(&secretBuf)
            Places.zeroize(&tagSecBuf)
            Places.zeroize(&seedBuf)
        }
        let allowed: Set<Int> = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
        guard map.keys.allSatisfy({ allowed.contains($0) }) else { return nil }
        if case .bytes(let b) = map.removeValue(forKey: 3) { secretBuf = b }
        let hasTagSec = map[6] != nil
        if case .bytes(let b) = map.removeValue(forKey: 6) { tagSecBuf = b }
        let hasSeed = map[9] != nil
        if case .bytes(let b) = map.removeValue(forKey: 9) { seedBuf = b }
        guard case .uint(2) = map[1],
              case .uint(let typeInt) = map[2], typeInt <= 1,
              secretBuf.count == 32,
              case .bytes(let classBytes) = map[4], classBytes.count == 32,
              case .uint(let chainId) = map[5], chainId > 0,
              case .bytes(let fallbackBytes) = map[7], fallbackBytes.count == 32,
              case .uint(let rollupVersion) = map[8], rollupVersion > 0 else { return nil }
        if hasTagSec { guard tagSecBuf.count == 64 else { return nil } }
        if hasSeed { guard seedBuf.count == 16 else { return nil } }
        if let terms = map[10] { guard case .bytes(let b) = terms, b.count == 32 else { return nil } }
        return ZkMoneyPaylinkInspection(
            paylinkType: typeInt == 0 ? "paylinkDirect" : "paylinkEmail",
            classIdHex: "0x" + ZkMoneyHex.encode(classBytes),
            chainId: chainId,
            rollupVersion: rollupVersion,
            fallbackKeyHashHex: "0x" + ZkMoneyHex.encode(fallbackBytes),
            hasEscrowTagSecret: hasTagSec,
            hasTerms: map[10] != nil,
            hasSeed: hasSeed,
            rollupMatchesV6: chainId == ZkMoneyProfile.l1ChainId && rollupVersion == ZkMoneyProfile.rollupVersion
        )
    }

    // MARK: - Minimal Strict CBOR (Integer-Keyed Maps)

    private enum CBORVal { case uint(UInt64), bytes(Data), text(String) }

    private static func decodeIntMap(_ data: Data) -> [Int: CBORVal]? {
        var idx = 0
        guard let (major, count) = readHeader(data, &idx), major == 5, count <= 32 else { return nil }
        var result: [Int: CBORVal] = [:]
        for _ in 0..<count {
            guard let (kMajor, kVal) = readHeader(data, &idx), kMajor == 0, kVal <= UInt64(Int.max) else { return nil }
            let key = Int(kVal)
            guard result[key] == nil, let val = readValue(data, &idx) else { return nil }
            result[key] = val
        }
        return idx == data.count ? result : nil
    }

    private static func readHeader(_ data: Data, _ idx: inout Int) -> (UInt8, UInt64)? {
        guard idx < data.count else { return nil }
        let b = data[idx]
        idx += 1
        let major = b >> 5
        let ai = b & 0x1F
        if ai < 24 { return (major, UInt64(ai)) }
        let extra: Int
        switch ai {
        case 24: extra = 1
        case 25: extra = 2
        case 26: extra = 4
        case 27: extra = 8
        default: return nil
        }
        guard idx + extra <= data.count else { return nil }
        var val: UInt64 = 0
        for _ in 0..<extra { val = (val << 8) | UInt64(data[idx]); idx += 1 }
        return (major, val)
    }

    private static func readValue(_ data: Data, _ idx: inout Int) -> CBORVal? {
        guard let (major, arg) = readHeader(data, &idx) else { return nil }
        switch major {
        case 0: return .uint(arg)
        case 2:
            guard arg <= 512, idx + Int(arg) <= data.count else { return nil }
            let slice = Data(data[idx..<(idx + Int(arg))])
            idx += Int(arg)
            return .bytes(slice)
        case 3:
            guard arg <= 512, idx + Int(arg) <= data.count else { return nil }
            let slice = data[idx..<(idx + Int(arg))]
            idx += Int(arg)
            guard let s = String(data: slice, encoding: .utf8) else { return nil }
            return .text(s)
        default: return nil
        }
    }

    private static func encodeIntMap(_ entries: [(Int, CBORVal)]) -> Data {
        var out = Data()
        appendHeader(&out, major: 5, arg: UInt64(entries.count))
        for (k, v) in entries {
            appendHeader(&out, major: 0, arg: UInt64(k))
            switch v {
            case .uint(let u): appendHeader(&out, major: 0, arg: u)
            case .bytes(let b): appendHeader(&out, major: 2, arg: UInt64(b.count)); out.append(b)
            case .text(let s):
                let utf8 = Data(s.utf8)
                appendHeader(&out, major: 3, arg: UInt64(utf8.count))
                out.append(utf8)
            }
        }
        return out
    }

    private static func appendHeader(_ out: inout Data, major: UInt8, arg: UInt64) {
        let prefix = major << 5
        if arg < 24 {
            out.append(prefix | UInt8(arg))
        } else if arg <= 0xFF {
            out.append(prefix | 24)
            out.append(UInt8(arg))
        } else if arg <= 0xFFFF {
            out.append(prefix | 25)
            out.append(UInt8((arg >> 8) & 0xFF))
            out.append(UInt8(arg & 0xFF))
        } else if arg <= 0xFFFF_FFFF {
            out.append(prefix | 26)
            for shift in stride(from: 24, through: 0, by: -8) { out.append(UInt8((arg >> shift) & 0xFF)) }
        } else {
            out.append(prefix | 27)
            for shift in stride(from: 56, through: 0, by: -8) { out.append(UInt8((arg >> shift) & 0xFF)) }
        }
    }

    public static func base64UrlDecode(_ input: String) -> Data? {
        var b64 = input.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        let rem = b64.count % 4
        if rem == 2 { b64 += "==" } else if rem == 3 { b64 += "=" } else if rem == 1 { return nil }
        return Data(base64Encoded: b64)
    }

    public static func base64UrlEncode(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    public static func decimalStringFromBigEndian(_ bytes: Data) -> String {
        var digits: [UInt8] = [0]
        for byte in bytes {
            var carry = Int(byte)
            for i in digits.indices {
                let v = Int(digits[i]) * 256 + carry
                digits[i] = UInt8(v % 10)
                carry = v / 10
            }
            while carry > 0 { digits.append(UInt8(carry % 10)); carry /= 10 }
        }
        return String(digits.reversed().map { Character(UnicodeScalar(48 + $0)) })
    }

    public static func bigEndian16FromDecimal(_ dec: String) -> Data? {
        let s = dec.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty, s.allSatisfy({ $0.isASCII && $0.isNumber }) else { return nil }
        var bytes = [UInt8](repeating: 0, count: 16)
        for ch in s.utf8 {
            var carry = Int(ch - 48)
            for i in stride(from: 15, through: 0, by: -1) {
                let v = Int(bytes[i]) * 10 + carry
                bytes[i] = UInt8(v & 0xFF)
                carry = v >> 8
            }
            if carry != 0 { return nil }
        }
        return Data(bytes)
    }
}

public enum ZkMoneyFundingAsset: String, CaseIterable, Identifiable, Sendable {
    case dai = "DAI"
    case usdc = "USDC"
    case usdt = "USDT"
    public var id: Self { self }
    public var decimals: Int { self == .dai ? 18 : 6 }
    public var l1Address: String {
        switch self {
        case .dai: ZkMoneyProfile.daiL1Address
        case .usdc: ZkMoneyProfile.usdcL1Address
        case .usdt: ZkMoneyProfile.usdtL1Address
        }
    }
    public var swapsToDai: Bool { self != .dai }
}

public struct ZkMoneyFundingQuote: Equatable, Sendable {
    public let asset: ZkMoneyFundingAsset
    public let amountAtomic: String
    public let withinEarlyLaunchCap: Bool
    public let withinPolicyLimit: Bool
    public let withinPortalCap: Bool?
    public let disclosure: String

    public static func evaluate(
        asset: ZkMoneyFundingAsset,
        amountDecimal: String,
        portalTxCapAtomic: String? = nil
    ) -> Self? {
        guard let atomic = AztecAmountFormatter.parseDecimalToAtomic(amountDecimal, decimals: asset.decimals) else { return nil }
        let scale = String(repeating: "0", count: asset.decimals)
        let withinEarly = compareUnsignedDecimal(atomic, "\(ZkMoneyProfile.earlyLaunchCapUSD)\(scale)") < 0
        let withinPolicy = compareUnsignedDecimal(atomic, "\(ZkMoneyProfile.publicTxLimitUSD)\(scale)") <= 0
        let withinPortal: Bool?
        if let cap = portalTxCapAtomic, asset == .dai {
            withinPortal = compareUnsignedDecimal(atomic, cap) <= 0
        } else {
            withinPortal = nil
        }
        let swapNote = asset.swapsToDai
            ? "\(asset.rawValue) is automatically swapped to private Oxide DAI (OXDAI) on Ethereum via Oxide SwapEscrowFactory + Curve 3Pool before entering Aztec."
            : "DAI enters the Oxide DAI portal (\(ZkMoneyProfile.daiPortalAddress)) as private Oxide DAI (OXDAI) notes on Aztec v6."
        let capNote = withinEarly
            ? "Within zk.money early-launch guidance (< $2,500) and policy limit ($5,000)."
            : (withinPolicy ? "Exceeds zk.money early-launch guidance (< $2,500); keep early deposits modest." : "Exceeds the $5,000 zk.money per-operation limit.")
        return Self(
            asset: asset,
            amountAtomic: atomic,
            withinEarlyLaunchCap: withinEarly,
            withinPolicyLimit: withinPolicy,
            withinPortalCap: withinPortal,
            disclosure: "\(swapNote) \(capNote) Oxide AWS Nitro Enclave independently verifies balance invariants alongside Aztec ZK proofs."
        )
    }

    private static func compareUnsignedDecimal(_ lhs: String, _ rhs: String) -> Int {
        let a = lhs.drop(while: { $0 == "0" })
        let b = rhs.drop(while: { $0 == "0" })
        if a.count != b.count { return a.count < b.count ? -1 : 1 }
        if a == b { return 0 }
        return a < b ? -1 : 1
    }
}

public enum ZkMoneyHandleLookup: Equatable, Sendable {
    case available(bareTag: String, handle: String, nameHashHex: String)
    case registeredPendingMetadata(
        bareTag: String,
        handle: String,
        l1OxideAccount: String,
        nameHashHex: String
    )
    case resolved(
        bareTag: String,
        handle: String,
        l1OxideAccount: String,
        l2Address: String,
        rollupVersion: UInt64,
        hasSipaStealthKey: Bool,
        isCurrentRollup: Bool
    )
}

public struct ZkMoneyOxideVerification: Equatable, Sendable {
    public let verifiedAtUnix: Int64
    public let pcr0MatchesOnChain: Bool
    public let onChainPCR0HashHex: String
    public let expectedPCR0HashHex: String
    public let portalRollupVersion: UInt64?
    public let portalTxCapAtomic: String?
    public let portalAvailableAtomic: String?
    public let portalGlobalLimitAtomic: String?

    public init(
        verifiedAtUnix: Int64,
        pcr0MatchesOnChain: Bool,
        onChainPCR0HashHex: String,
        expectedPCR0HashHex: String,
        portalRollupVersion: UInt64?,
        portalTxCapAtomic: String?,
        portalAvailableAtomic: String?,
        portalGlobalLimitAtomic: String?
    ) {
        self.verifiedAtUnix = verifiedAtUnix
        self.pcr0MatchesOnChain = pcr0MatchesOnChain
        self.onChainPCR0HashHex = onChainPCR0HashHex
        self.expectedPCR0HashHex = expectedPCR0HashHex
        self.portalRollupVersion = portalRollupVersion
        self.portalTxCapAtomic = portalTxCapAtomic
        self.portalAvailableAtomic = portalAvailableAtomic
        self.portalGlobalLimitAtomic = portalGlobalLimitAtomic
    }
}

/// Read-only L1 Ethereum verifier for `zk.money` handles (`NameRegistry` + `AccountMetadataRegistry`),
/// Oxide Nitro Enclave `TeeRegistry.PCR0_HASH()`, and `OxidePortal` live capacity — always routed over Tor.
public enum ZkMoneyL1Client {
    private static let selOwnerOf = ZkMoneyKeccak.selectorHex("ownerOf(bytes32)")
    private static let selHasUserRecord = ZkMoneyKeccak.selectorHex("hasUserRecord(address)")
    private static let selGetUserRecord = ZkMoneyKeccak.selectorHex("getUserRecord(address)")
    private static let selPCR0Hash = ZkMoneyKeccak.selectorHex("PCR0_HASH()")
    private static let selRollupVersion = ZkMoneyKeccak.selectorHex("ROLLUP_VERSION()")
    private static let selTxAmountCap = ZkMoneyKeccak.selectorHex("TX_AMOUNT_CAP()")
    private static let selGlobalLimit = ZkMoneyKeccak.selectorHex("GLOBAL_LIMIT()")
    private static let selCurrentAvailable = ZkMoneyKeccak.selectorHex("getCurrentAvailable()")

    public static func resolveHandle(
        _ rawInput: String,
        rpcURL: URL,
        session: URLSession,
        domain: String = ZkMoneyProfile.ensDomain
    ) async throws -> ZkMoneyHandleLookup {
        guard let bare = ZkMoneyTagCodec.normalize(rawInput, domain: domain),
              let nameHash = ZkMoneyTagCodec.composeWireNameHash(bareTag: bare, domain: domain) else {
            throw AztecWalletError.worker(
                code: "invalid_tag",
                message: "Enter a valid zk.money handle (letters, numbers, hyphen, 1–31 chars, e.g. alice.zk.money)."
            )
        }
        let handle = ZkMoneyTagCodec.displayHandle(bare, domain: domain)
        let nameHashHex = "0x" + ZkMoneyHex.encode(nameHash)
        let ownerRaw = try await ethCall(
            to: ZkMoneyProfile.nameRegistry,
            calldataHex: "0x\(selOwnerOf)\(ZkMoneyHex.encode(nameHash))",
            rpcURL: rpcURL,
            session: session
        )
        guard ownerRaw.count >= 32 else { throw AztecWalletError.unreadable }
        let ownerBytes = ownerRaw.subdata(in: 12..<32)
        if ownerBytes.allSatisfy({ $0 == 0 }) {
            return .available(bareTag: bare, handle: handle, nameHashHex: nameHashHex)
        }
        let ownerHex = "0x" + ZkMoneyHex.encode(ownerBytes)
        let paddedOwner = String(repeating: "0", count: 24) + ZkMoneyHex.encode(ownerBytes)
        let hasRaw = try await ethCall(
            to: ZkMoneyProfile.accountMetadataRegistry,
            calldataHex: "0x\(selHasUserRecord)\(paddedOwner)",
            rpcURL: rpcURL,
            session: session
        )
        guard hasRaw.count >= 32, hasRaw[31] != 0 else {
            return .registeredPendingMetadata(
                bareTag: bare,
                handle: handle,
                l1OxideAccount: ownerHex,
                nameHashHex: nameHashHex
            )
        }
        let recRaw = try await ethCall(
            to: ZkMoneyProfile.accountMetadataRegistry,
            calldataHex: "0x\(selGetUserRecord)\(paddedOwner)",
            rpcURL: rpcURL,
            session: session
        )
        // UserRecord ABI: (bytes32 l2Address, uint256 rollupVersion, uint256 pubKeyX, uint256 pubKeyY, address resolverOperator)
        guard recRaw.count >= 160 else { throw AztecWalletError.unreadable }
        let l2Hex = "0x" + ZkMoneyHex.encode(recRaw.subdata(in: 0..<32))
        let rollupDec = ZkMoneyLinkCodec.decimalStringFromBigEndian(recRaw.subdata(in: 32..<64))
        let rollupVer = UInt64(rollupDec) ?? 0
        let hasKey = !recRaw.subdata(in: 64..<96).allSatisfy({ $0 == 0 })
        return .resolved(
            bareTag: bare,
            handle: handle,
            l1OxideAccount: ownerHex,
            l2Address: l2Hex,
            rollupVersion: rollupVer,
            hasSipaStealthKey: hasKey,
            isCurrentRollup: rollupVer == ZkMoneyProfile.rollupVersion
        )
    }

    public static func verifyOxideEnclaveAndPortal(
        rpcURL: URL,
        session: URLSession
    ) async throws -> ZkMoneyOxideVerification {
        let pcrRaw = try await ethCall(to: ZkMoneyProfile.teeRegistry, calldataHex: "0x\(selPCR0Hash)", rpcURL: rpcURL, session: session)
        guard pcrRaw.count >= 32 else { throw AztecWalletError.unreadable }
        let onChainHash = "0x" + ZkMoneyHex.encode(pcrRaw.prefix(32))
        let expectedHash = ZkMoneyProfile.expectedPCR0HashHex

        let rollupRaw = try? await ethCall(to: ZkMoneyProfile.daiPortalAddress, calldataHex: "0x\(selRollupVersion)", rpcURL: rpcURL, session: session)
        let capRaw = try? await ethCall(to: ZkMoneyProfile.daiPortalAddress, calldataHex: "0x\(selTxAmountCap)", rpcURL: rpcURL, session: session)
        let availRaw = try? await ethCall(to: ZkMoneyProfile.daiPortalAddress, calldataHex: "0x\(selCurrentAvailable)", rpcURL: rpcURL, session: session)
        let limitRaw = try? await ethCall(to: ZkMoneyProfile.daiPortalAddress, calldataHex: "0x\(selGlobalLimit)", rpcURL: rpcURL, session: session)

        return ZkMoneyOxideVerification(
            verifiedAtUnix: Int64(Date().timeIntervalSince1970),
            pcr0MatchesOnChain: onChainHash.caseInsensitiveCompare(expectedHash) == .orderedSame,
            onChainPCR0HashHex: onChainHash,
            expectedPCR0HashHex: expectedHash,
            portalRollupVersion: rollupRaw.flatMap { $0.count >= 32 ? UInt64(ZkMoneyLinkCodec.decimalStringFromBigEndian($0.prefix(32))) : nil },
            portalTxCapAtomic: capRaw.flatMap { $0.count >= 32 ? ZkMoneyLinkCodec.decimalStringFromBigEndian($0.prefix(32)) : nil },
            portalAvailableAtomic: availRaw.flatMap { $0.count >= 32 ? ZkMoneyLinkCodec.decimalStringFromBigEndian($0.prefix(32)) : nil },
            portalGlobalLimitAtomic: limitRaw.flatMap { $0.count >= 32 ? ZkMoneyLinkCodec.decimalStringFromBigEndian($0.prefix(32)) : nil }
        )
    }

    private static func ethCall(
        to contract: String,
        calldataHex: String,
        rpcURL: URL,
        session: URLSession
    ) async throws -> Data {
        let bodyObj: [String: Any] = [
            "jsonrpc": "2.0",
            "id": 1,
            "method": "eth_call",
            "params": [["to": contract, "data": calldataHex], "latest"],
        ]
        let bodyData = try JSONSerialization.data(withJSONObject: bodyObj)
        let brokerReq = AztecBrokerRequest(
            type: "broker_http",
            id: 1,
            role: "aztec_l1_read",
            opId: "zkmoney-l1-read",
            method: "POST",
            url: rpcURL.absoluteString,
            headers: ["content-type": "application/json"],
            bodyBase64: bodyData.base64EncodedString()
        )
        let reply = await AztecBrokerHTTP.perform(brokerReq, url: rpcURL, session: session, maxBytes: 1 << 20)
        if let err = reply.error {
            throw AztecWalletError.worker(code: err.code, message: err.message)
        }
        guard let ok = reply.ok, ok.status == 200,
              let raw = Data(base64Encoded: ok.bodyBase64),
              let json = try? JSONSerialization.jsonObject(with: raw) as? [String: Any] else {
            throw AztecWalletError.unreadable
        }
        if let rpcErr = json["error"] as? [String: Any], let msg = rpcErr["message"] as? String {
            throw AztecWalletError.worker(code: "l1_rpc_error", message: msg)
        }
        guard let hex = json["result"] as? String, let decoded = ZkMoneyHex.decode(hex) else {
            throw AztecWalletError.unreadable
        }
        return decoded
    }
}
