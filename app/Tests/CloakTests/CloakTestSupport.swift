import CryptoKit
import Darwin
import Foundation
import Testing

func makeCloakTestTempDir(_ prefix: String = "cloak-test") throws -> URL {
    let dir = FileManager.default.temporaryDirectory
        .appending(path: "\(prefix)-\(UUID().uuidString.prefix(8))", directoryHint: .isDirectory)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir
}

func cloakTestSHA256Hex(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}

func cloakTestMakeTarGz(files: [(relPath: String, data: Data)], root: URL, tarArgs: [String]? = nil) throws -> Data {
    let stage = root.appending(path: "stage-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: stage, withIntermediateDirectories: true)
    for (relPath, data) in files {
        let url = stage.appending(path: relPath)
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try data.write(to: url)
    }
    let archive = root.appending(path: "archive-\(UUID().uuidString).tar.gz"), proc = Process()
    proc.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
    proc.arguments = ["-czf", archive.path, "-C", stage.path] + (tarArgs ?? files.map(\.relPath))
    var env = ProcessInfo.processInfo.environment; env["COPYFILE_DISABLE"] = "1"; proc.environment = env
    try proc.run(); proc.waitUntilExit(); #expect(proc.terminationStatus == 0)
    return try Data(contentsOf: archive)
}

func cloakTestSendHTTP(method: String, url urlString: String, apiKey: String?, body: Data? = nil, extraHeaders: [String: String] = [:]) async throws -> (status: Int, data: Data) {
    var req = URLRequest(url: try #require(URL(string: urlString)))
    req.httpMethod = method; req.timeoutInterval = 10
    if let apiKey { req.setValue("Bearer \(apiKey)", forHTTPHeaderField: "Authorization") }
    if let body { req.httpBody = body; req.setValue("application/json", forHTTPHeaderField: "Content-Type") }
    for (k, v) in extraHeaders { req.setValue(v, forHTTPHeaderField: k) }
    let cfg = URLSessionConfiguration.ephemeral; cfg.connectionProxyDictionary = [:]
    let session = URLSession(configuration: cfg); defer { session.invalidateAndCancel() }
    let (data, response) = try await session.data(for: req)
    return (try #require(response as? HTTPURLResponse).statusCode, data)
}

func cloakTestHTTPPost(port: UInt16, path: String, apiKeyHeader: String, extraHeaders: [String: String] = [:], body: String) async throws -> (status: Int, headers: [String: String], body: String) {
    var req = URLRequest(url: URL(string: "http://127.0.0.1:\(port)\(path)")!)
    req.httpMethod = "POST"; req.setValue("application/json", forHTTPHeaderField: "Content-Type")
    let parts = apiKeyHeader.split(separator: ":", maxSplits: 1)
    req.setValue(String(parts[1]).trimmingCharacters(in: .whitespaces), forHTTPHeaderField: String(parts[0]))
    for (k, v) in extraHeaders { req.setValue(v, forHTTPHeaderField: k) }
    req.httpBody = Data(body.utf8)
    let cfg = URLSessionConfiguration.ephemeral; cfg.connectionProxyDictionary = [:]
    let session = URLSession(configuration: cfg); defer { session.invalidateAndCancel() }
    let (data, response) = try await session.data(for: req)
    let http = response as? HTTPURLResponse
    let lowerHeaders = Dictionary(uniqueKeysWithValues: (http?.allHeaderFields ?? [:]).map { (String(describing: $0.key).lowercased(), String(describing: $0.value)) })
    return (http?.statusCode ?? 0, lowerHeaders, String(decoding: data, as: UTF8.self))
}

func cloakTestHTTPPostAuth(port: UInt16, path: String, auth: String, useAnthropicHeader: Bool = false, body: String) async throws -> (status: Int, body: String) {
    let hdr = "\(useAnthropicHeader ? "x-api-key" : "Authorization"): \(auth)"
    let res = try await cloakTestHTTPPost(port: port, path: path, apiKeyHeader: hdr, body: body)
    return (res.status, res.body)
}

func locateCompiledWalletBinary() -> URL? {
    var candidates: [String] = []
    if let envTarget = ProcessInfo.processInfo.environment["CARGO_TARGET_DIR"] { candidates.append("\(envTarget)/release/cloak-wallet") }
    candidates.append("\(FileManager.default.homeDirectoryForCurrentUser.path)/.cache/cloak-wallet-target/release/cloak-wallet")
    return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }.map(URL.init(fileURLWithPath:))
}

enum TestSocks5Mode: String, Sendable {
    case echo, rejectAuth, dropAfterGreeting, dropAfterAuth, connectRefusedReply, dropMidStreamAfterConnect
}

struct TestSocks5Record: Sendable {
    let greeting: [UInt8]; let username, password, host: String; let atyp: UInt8; let port: UInt16
}

final class TestUnixSocks5Server: @unchecked Sendable {
    let socketPath: String
    private let listenFD: Int32, mode: TestSocks5Mode, lock = NSLock()
    private var records: [TestSocks5Record] = []

    init(mode: TestSocks5Mode) throws {
        self.mode = mode; self.socketPath = "/tmp/csw-\(UUID().uuidString.prefix(12)).sock"; _ = unlink(socketPath)
        let fd = socket(AF_UNIX, SOCK_STREAM, 0); guard fd >= 0 else { throw POSIXError(.EIO) }
        var addr = sockaddr_un(); addr.sun_family = sa_family_t(AF_UNIX); let pathBytes = Array(socketPath.utf8)
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in for (i, b) in pathBytes.enumerated() where i < raw.count - 1 { raw[i] = b } }
        let rc = withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
        guard rc == 0, Darwin.listen(fd, 16) == 0 else { Darwin.close(fd); throw POSIXError(.EADDRINUSE) }
        self.listenFD = fd; Thread { [weak self] in self?.acceptLoop() }.start()
    }

    func snapshotRecords() -> [TestSocks5Record] { lock.lock(); defer { lock.unlock() }; return records }
    func stop() { Darwin.shutdown(listenFD, SHUT_RDWR); Darwin.close(listenFD); _ = unlink(socketPath) }
    private func acceptLoop() { while true { let cfd = Darwin.accept(listenFD, nil, nil); if cfd < 0 { break }; handleClient(cfd); Darwin.close(cfd) } }

    private func handleClient(_ fd: Int32) {
        guard let greeting = readExact(fd, count: 3) else { return }
        if mode == .dropAfterGreeting { return }
        writeAll(fd, [0x05, 0x02])
        guard let authHead = readExact(fd, count: 2), authHead[0] == 0x01, let userBytes = readExact(fd, count: Int(authHead[1])),
              let passLen = readExact(fd, count: 1), let passBytes = readExact(fd, count: Int(passLen[0])) else { return }
        if mode == .dropAfterAuth { return }
        if mode == .rejectAuth { writeAll(fd, [0x01, 0xFF]); return }
        writeAll(fd, [0x01, 0x00])
        guard let reqHead = readExact(fd, count: 4), reqHead[3] == 0x03, let hostLen = readExact(fd, count: 1),
              let hostBytes = readExact(fd, count: Int(hostLen[0])), let portBytes = readExact(fd, count: 2) else { return }
        if mode == .connectRefusedReply { writeAll(fd, [0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]); return }
        let rec = TestSocks5Record(greeting: greeting, username: String(decoding: userBytes, as: UTF8.self), password: String(decoding: passBytes, as: UTF8.self), host: String(decoding: hostBytes, as: UTF8.self), atyp: reqHead[3], port: (UInt16(portBytes[0]) << 8) | UInt16(portBytes[1]))
        lock.lock(); records.append(rec); lock.unlock()
        writeAll(fd, [0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        var buf = [UInt8](repeating: 0, count: 1024); let n = Darwin.read(fd, &buf, buf.count)
        if mode == .echo, n > 0 { writeAll(fd, Array("echo:".utf8) + buf[0..<n]) }
    }

    private func readExact(_ fd: Int32, count: Int) -> [UInt8]? {
        var out = [UInt8](repeating: 0, count: count), offset = 0
        while offset < count { let n = out.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress!.advanced(by: offset), count - offset) }; if n <= 0 { return nil }; offset += n }
        return out
    }

    private func writeAll(_ fd: Int32, _ bytes: [UInt8]) {
        bytes.withUnsafeBytes { ptr in var sent = 0; while sent < bytes.count { let n = Darwin.write(fd, ptr.baseAddress!.advanced(by: sent), bytes.count - sent); if n <= 0 { break }; sent += n } }
    }
}

func testSendLoopbackConnect(port: UInt16, request: String, payload: String? = nil) throws -> (header: String, body: String) {
    let fd = socket(AF_INET, SOCK_STREAM, 0); guard fd >= 0 else { throw POSIXError(.EIO) }; defer { Darwin.close(fd) }
    var tv = timeval(tv_sec: 5, tv_usec: 0)
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
    var addr = sockaddr_in(); addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size); addr.sin_family = sa_family_t(AF_INET); addr.sin_port = port.bigEndian; addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
    let rc = withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) } }
    guard rc == 0 else { throw POSIXError(.ECONNREFUSED) }
    let reqBytes = Array(request.utf8); _ = reqBytes.withUnsafeBytes { Darwin.write(fd, $0.baseAddress!, reqBytes.count) }
    var headBuf = Data(), byte = [UInt8](repeating: 0, count: 1); let sep = Data("\r\n\r\n".utf8)
    while headBuf.range(of: sep) == nil { let n = Darwin.read(fd, &byte, 1); if n <= 0 { break }; headBuf.append(byte[0]) }
    let header = String(decoding: headBuf, as: UTF8.self)
    guard let payload, header.contains("200 Connection established") else { return (header, "") }
    let payBytes = Array(payload.utf8); _ = payBytes.withUnsafeBytes { Darwin.write(fd, $0.baseAddress!, payBytes.count) }
    var bodyBuf = [UInt8](repeating: 0, count: 1024); let n = Darwin.read(fd, &bodyBuf, bodyBuf.count)
    return (header, n > 0 ? String(decoding: bodyBuf[0..<n], as: UTF8.self) : "")
}
