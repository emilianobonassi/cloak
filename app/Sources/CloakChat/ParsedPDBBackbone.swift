import Darwin
import Foundation
import simd

public enum BioTrajectoryPreset: String, CaseIterable, Identifiable, Sendable {
    case ubiquitin = "Ubiquitin (1UBQ · 20 conf.)"
    case adenylateKinase = "Adenylate Kinase (50 µs)"
    public var id: Self { self }

    public var residueCount: Int { self == .ubiquitin ? 76 : 112 }
    public var frameCount: Int { self == .ubiquitin ? 20 : 50 }
    public var benchmarkCaption: String {
        switch self {
        case .ubiquitin: "20 conformations · upstream BioEmu2-MLX ref: 12.7 s on MacBook"
        case .adenylateKinase: "50 µs open↔closed lid trajectory · upstream ref: 64 min on MacBook"
        }
    }
    public var unitSuffix: String { self == .ubiquitin ? "conf" : "µs" }
}

public enum PDBParseError: Error, Sendable, Equatable {
    case notRegularFile
    case tooLarge(limitBytes: Int)
    case unreadable
    case insufficientAtoms

    public func message(fileName: String) -> String {
        switch self {
        case .notRegularFile:
            "Refused \(fileName): only regular local files (no symlinks or devices) are allowed."
        case .tooLarge(let limitBytes):
            "Refused \(fileName): exceeds the \(max(1, limitBytes / (1024 * 1024))) MiB local PDB viewer cap (use marimo for large multi-frame trajectories)."
        case .unreadable:
            "Could not read \(fileName) as UTF-8 text."
        case .insufficientAtoms:
            "Could not parse at least 4 Cα ATOM coordinates from \(fileName)."
        }
    }
}

public struct ParsedPDBBackbone: Sendable, Equatable {
    public static let defaultMaxBytes = 16 * 1024 * 1024
    public let fileName: String
    public let coords: [SIMD3<Float>]
    public let secondaryKind: [UInt8] // 0 = loop, 1 = helix, 2 = sheet

    public init(fileName: String, coords: [SIMD3<Float>], secondaryKind: [UInt8]) {
        self.fileName = fileName
        self.coords = coords
        self.secondaryKind = secondaryKind
    }

    public static func parse(url: URL, maxBytes: Int = defaultMaxBytes) -> Result<ParsedPDBBackbone, PDBParseError> {
        guard maxBytes > 0 else { return .failure(.tooLarge(limitBytes: 0)) }
        let fd = Darwin.open(url.path, O_RDONLY | O_NOFOLLOW)
        guard fd >= 0 else { return .failure(.notRegularFile) }
        var st = stat()
        guard Darwin.fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG else {
            Darwin.close(fd)
            return .failure(.notRegularFile)
        }
        if st.st_size > Int64(maxBytes) {
            Darwin.close(fd)
            return .failure(.tooLarge(limitBytes: maxBytes))
        }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        guard let data = try? handle.read(upToCount: maxBytes + 1) else { return .failure(.unreadable) }
        if data.count > maxBytes { return .failure(.tooLarge(limitBytes: maxBytes)) }
        guard let raw = String(data: data, encoding: .utf8) else { return .failure(.unreadable) }
        var pts: [SIMD3<Float>] = []
        pts.reserveCapacity(256)
        for line in raw.split(whereSeparator: \.isNewline) {
            if pts.count >= 600 { break }
            guard line.hasPrefix("ATOM  ") || line.hasPrefix("HETATM"), line.count >= 54 else { continue }
            let chars = Array(line)
            let atomName = String(chars[12..<16]).trimmingCharacters(in: .whitespaces)
            guard atomName == "CA" else { continue }
            guard let x = Float(String(chars[30..<38]).trimmingCharacters(in: .whitespaces)),
                  let y = Float(String(chars[38..<46]).trimmingCharacters(in: .whitespaces)),
                  let z = Float(String(chars[46..<54]).trimmingCharacters(in: .whitespaces)),
                  x.isFinite, y.isFinite, z.isFinite else { continue }
            pts.append(SIMD3<Float>(x, y, z))
        }
        guard pts.count >= 4 else { return .failure(.insufficientAtoms) }
        let center = pts.reduce(SIMD3<Float>.zero, +) / Float(pts.count)
        let centered = pts.map { $0 - center }
        let maxR = max(1.0, centered.map { simd_length($0) }.max() ?? 1.0)
        let norm = centered.map { $0 * (8.5 / maxR) }
        var kinds = [UInt8](repeating: 0, count: norm.count)
        for i in 1..<(norm.count - 1) {
            let v1 = simd_normalize(norm[i] - norm[i - 1])
            let v2 = simd_normalize(norm[i + 1] - norm[i])
            let dot = simd_dot(v1, v2)
            if dot > 0.65 { kinds[i] = 2 } else if dot > 0.15 { kinds[i] = 1 } else { kinds[i] = 0 }
        }
        return .success(ParsedPDBBackbone(fileName: url.lastPathComponent, coords: norm, secondaryKind: kinds))
    }

    public static func synthetic(preset: BioTrajectoryPreset, progress: Double) -> ([SIMD3<Float>], [UInt8]) {
        let n = preset.residueCount
        let t = Float(progress)
        let phase = t * Float.pi * 2.0
        var pts: [SIMD3<Float>] = []
        var kinds: [UInt8] = []
        pts.reserveCapacity(n)
        kinds.reserveCapacity(n)
        for i in 0..<n {
            let u = Float(i) / Float(max(1, n - 1))
            let a = u * Float.pi * (preset == .ubiquitin ? 6.5 : 9.0)
            let isHelix = (i % 24) < 10
            let isSheet = !isHelix && (i % 24) < 18
            let hinge = preset == .adenylateKinase && i > n / 2
                ? sin(phase * 0.5) * 2.4 * ((u - 0.5) * 2.0)
                : sin(phase + u * 4.0) * 0.55
            let r: Float = isHelix ? 2.4 : (isSheet ? 4.2 : 3.1)
            let x = cos(a) * r + hinge
            let y = (u - 0.5) * 14.0 + (isSheet ? sin(u * 18.0) * 0.45 : 0)
            let z = sin(a) * r + cos(phase + u * 3.0) * (isHelix ? 0.25 : 0.75)
            pts.append(SIMD3<Float>(x, y, z))
            kinds.append(isHelix ? 1 : (isSheet ? 2 : 0))
        }
        return (pts, kinds)
    }
}
