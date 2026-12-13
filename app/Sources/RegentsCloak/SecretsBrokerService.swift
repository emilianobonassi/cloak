// Cloak Secrets & SSH Broker service — native macOS host controller for `SecretsBroker`.
// Built on the design, security model, and wire protocol of nearai/op-broker (MIT License).
// Credit: https://github.com/nearai/op-broker (Copyright (c) 2026 op-broker contributors).

import AppKit
import CloakChat
import CloakControl
import Foundation
import LocalAuthentication
import Observation

@MainActor @Observable
final class SecretsBrokerService {
    private static var _shared: SecretsBrokerService?
    static var ifInitialized: SecretsBrokerService? { _shared }
    static var shared: SecretsBrokerService {
        if let existing = _shared { return existing }
        let created = SecretsBrokerService()
        _shared = created
        return created
    }

    enum TunnelState: Equatable {
        case stopped, connecting(String), running(host: String, id: String), retrying(host: String, detail: String), error(String)
        var isActive: Bool { switch self { case .connecting, .running, .retrying: true; case .stopped, .error: false } }
        var badgeTitle: String { switch self { case .stopped: "Stopped"; case .connecting: "Connecting…"; case .running: "SSH running"; case .retrying: "Reconnecting…"; case .error: "Error" } }
        var badgeTone: Tone { switch self { case .stopped: .off; case .connecting, .retrying, .running: .working; case .error: .attention } }
    }

    private static let remoteHostKey = "sh.regents.cloak.secretsBroker.remoteHost"
    private nonisolated static let sshSafeOpts = ["-T", "-a", "-x", "-o", "BatchMode=yes", "-o", "ForwardAgent=no", "-o", "ForwardX11=no", "-o", "ControlMaster=no", "-o", "ControlPath=none", "-o", "ControlPersist=no", "-o", "PermitLocalCommand=no", "-o", "ConnectTimeout=15"]

    let broker: SecretsBroker
    var isRunning = false; var policy: SecretsBrokerPolicy = .failClosedDefault; var knownHosts: [SecretsBrokerKnownHost] = []
    var activeApprovals: [SecretsBrokerApprovalSnapshot] = []; var recentAudit: [SecretsBrokerAuditEntry] = []
    var opCLIPath: String?; var onePasswordAgentAvailable = false; var biometricsLabel = "Touch ID / Password"; var localCLIInstalled = false
    var remoteHost: String { didSet { UserDefaults.standard.set(remoteHost, forKey: Self.remoteHostKey) } }
    var tunnelState: TunnelState = .stopped; var busyMessage: String?; var statusMessage: String?; var errorMessage: String?
    private var tunnelTask: Task<Void, Never>?; private var tunnelProcess: Process?; private var profileWatcherTask: Task<Void, Never>?

    private init() {
        self.remoteHost = UserDefaults.standard.string(forKey: Self.remoteHostKey) ?? ""
        self.broker = SecretsBroker(approver: Self.nativeBiometricApprove, onStateChange: { Task { @MainActor in SecretsBrokerService.ifInitialized?.refresh() } })
        Task { @MainActor [weak self] in self?.refresh() }
        NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { _ in MainActor.assumeIsolated { SecretsBrokerService.ifInitialized?.shutdownAll() } }
        profileWatcherTask = Task { [weak self] in
            for await allowsCloud in Observations({ AppSettings.standard.securityProfile.allowsAnyCloud }) {
                if !allowsCloud, let self, self.tunnelState.isActive {
                    self.stopTunnel(); self.statusMessage = "Remote SSH tunnel stopped because Security Profile switched to Local-only."
                }
            }
        }
    }

    func refresh() {
        isRunning = broker.isRunning
        policy = FileManager.default.fileExists(atPath: broker.policyURL.path) ? broker.loadPolicy() : .starter(hostLabel: remoteHost.isEmpty ? "devbox" : remoteHost)
        knownHosts = broker.listKnownHosts(); activeApprovals = broker.activeTimedApprovals(); recentAudit = broker.recentAuditEntries(limit: 16)
        opCLIPath = SecretsBroker.resolveOpPath(configured: policy.opPath)
        onePasswordAgentAvailable = FileManager.default.fileExists(atPath: broker.upstreamAgentPath)
        let home = FileManager.default.homeDirectoryForCurrentUser
        localCLIInstalled = FileManager.default.isExecutableFile(atPath: home.appending(path: ".local/bin/op-remote").path) && FileManager.default.isExecutableFile(atPath: home.appending(path: ".local/bin/git-ssh-sign").path)
        let ctx = LAContext(); var err: NSError?
        if ctx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &err) { biometricsLabel = ctx.biometryType == .touchID ? "Touch ID" : "Biometrics" }
        else if ctx.canEvaluatePolicy(.deviceOwnerAuthentication, error: &err) { biometricsLabel = "Login Password" }
        else { biometricsLabel = "Unavailable" }
    }

    func startBroker() {
        errorMessage = nil; statusMessage = nil
        do {
            try broker.start(starterHostLabel: remoteHost.isEmpty ? "devbox" : remoteHost); linkLocalCompatSockets()
            statusMessage = "Broker listening on \(broker.secretsSocketURL.lastPathComponent) & \(broker.agentSocketURL.lastPathComponent)."; refresh()
        } catch { errorMessage = error.localizedDescription }
    }
    func stopBroker() { stopTunnel(); broker.stop(); statusMessage = "Broker stopped and all in-memory approvals cleared."; refresh() }
    func shutdownAll() { stopTunnel(); broker.stop() }
    func savePolicy(_ next: SecretsBrokerPolicy) { errorMessage = nil; do { try broker.savePolicy(next); refresh() } catch { errorMessage = error.localizedDescription } }
    func revokeAllApprovals() { broker.revokeAllApprovals(); statusMessage = "Revoked all active approvals."; refresh() }
    func revokeApproval(id: String) { _ = broker.revokeApproval(id: id); refresh() }
    func openPolicyInEditor() { try? broker.ensureStateFiles(starterHostLabel: remoteHost.isEmpty ? "devbox" : remoteHost); NSWorkspace.shared.open(broker.policyURL) }
    func openAuditLog() { try? broker.ensureStateFiles(starterHostLabel: remoteHost.isEmpty ? "devbox" : remoteHost); NSWorkspace.shared.open(broker.auditURL) }

    private func linkLocalCompatSockets() {
        let fm = FileManager.default, opBrokerDir = fm.homeDirectoryForCurrentUser.appending(path: ".op-broker", directoryHint: .isDirectory)
        try? fm.createDirectory(at: opBrokerDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700]); _ = chmod(opBrokerDir.path, 0o700)
        for (linkName, target) in [("secrets.sock", broker.secretsSocketURL.path), ("ssh-agent.sock", broker.agentSocketURL.path)] {
            let linkURL = opBrokerDir.appending(path: linkName); try? fm.removeItem(at: linkURL); try? fm.createSymbolicLink(atPath: linkURL.path, withDestinationPath: target)
        }
    }

    func installLocalCLI() {
        errorMessage = nil; statusMessage = nil
        do {
            let fm = FileManager.default, binDir = fm.homeDirectoryForCurrentUser.appending(path: ".local/bin", directoryHint: .isDirectory)
            try fm.createDirectory(at: binDir, withIntermediateDirectories: true)
            let scripts = try SecretsBroker.clientScripts()
            try Self.writeExecutable(scripts.opRemote, to: binDir.appending(path: "op-remote"))
            try Self.writeExecutable(scripts.gitSshSign, to: binDir.appending(path: "git-ssh-sign"))
            linkLocalCompatSockets(); statusMessage = "Installed op-remote & git-ssh-sign into ~/.local/bin and linked ~/.op-broker sockets for local agents."; refresh()
        } catch { errorMessage = "Local install failed: \(error.localizedDescription)" }
    }

    func installOnRemoteHost(_ rawHost: String) {
        guard AppSettings.standard.securityProfile.allowsAnyCloud else { errorMessage = "Remote host install is disabled in Local-only mode."; return }
        let host = rawHost.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !host.isEmpty, !host.hasPrefix("-") else { errorMessage = "Enter a valid SSH host alias from ~/.ssh/config."; return }
        let scripts: SecretsBroker.ClientScripts
        do { scripts = try SecretsBroker.clientScripts() }
        catch { errorMessage = "Remote install aborted: \(error.localizedDescription)"; return }
        errorMessage = nil; statusMessage = nil; busyMessage = "Installing op-remote on \(host)…"
        let opRemoteB64 = Data(scripts.opRemote.utf8).base64EncodedString(), gitSignB64 = Data(scripts.gitSshSign.utf8).base64EncodedString()
        Task.detached(priority: .userInitiated) {
            let remoteScript = """
            set -eu
            mkdir -p "$HOME/.local/bin" "$HOME/.op-broker"
            chmod 700 "$HOME/.op-broker"
            printf '%s' '\(opRemoteB64)' | base64 -d > "$HOME/.local/bin/op-remote"
            printf '%s' '\(gitSignB64)' | base64 -d > "$HOME/.local/bin/git-ssh-sign"
            chmod 755 "$HOME/.local/bin/op-remote" "$HOME/.local/bin/git-ssh-sign"
            if [ ! -e "$HOME/.local/bin/op" ] || [ -L "$HOME/.local/bin/op" ]; then ln -sfn op-remote "$HOME/.local/bin/op"; fi
            echo "Installed op-remote & git-ssh-sign in $HOME/.local/bin"
            """
            let res = Self.runCommand("/usr/bin/ssh", args: Self.sshSafeOpts + [host, remoteScript], env: Self.tunnelEnv())
            await MainActor.run {
                self.busyMessage = nil
                if res.code == 0 { self.statusMessage = res.stdout.isEmpty ? "Installed op-remote & git-ssh-sign on \(host)." : res.stdout }
                else { self.errorMessage = "Remote install on \(host) failed: \(res.stderr.isEmpty ? "ssh exit \(res.code)" : res.stderr)" }
            }
        }
    }

    func addKnownHost(alias rawAlias: String, address rawAddr: String, port rawPort: String, replace: Bool) {
        guard AppSettings.standard.securityProfile.allowsAnyCloud || rawAddr == "127.0.0.1" || rawAddr == "localhost" else {
            errorMessage = "Scanning remote SSH host keys is disabled in Local-only mode."; return
        }
        let alias = rawAlias.trimmingCharacters(in: .whitespacesAndNewlines), addr = rawAddr.trimmingCharacters(in: .whitespacesAndNewlines), port = rawPort.trimmingCharacters(in: .whitespacesAndNewlines)
        guard alias.range(of: #"^[A-Za-z0-9][A-Za-z0-9._-]*$"#, options: .regularExpression) != nil, !addr.isEmpty, !addr.hasPrefix("-") else {
            errorMessage = "Enter a valid host alias (letters/digits/._-) and address."; return
        }
        if !replace, knownHosts.contains(where: { $0.allNames.contains(alias) }) { errorMessage = "'\(alias)' is already pinned. Delete it first or enable Replace."; return }
        errorMessage = nil; statusMessage = nil; busyMessage = "Scanning ED25519 host key for \(alias)…"
        let knownHostsURL = broker.knownHostsURL, baseDir = broker.baseDir
        Task.detached(priority: .userInitiated) {
            var args = ["-t", "ed25519"]; if !port.isEmpty, let p = Int(port), (1...65535).contains(p) { args += ["-p", "\(p)"] }; args.append(addr)
            let res = Self.runCommand("/usr/bin/ssh-keyscan", args: args, env: nil)
            let matchLine = res.stdout.split(separator: "\n").compactMap { raw -> String? in
                let parts = raw.split(whereSeparator: \.isWhitespace)
                return (parts.count >= 3 && !parts[0].hasPrefix("#")) ? ([alias] + parts.dropFirst().map(String.init)).joined(separator: " ") : nil
            }.first
            guard let line = matchLine, let keyBlob = Data(base64Encoded: String(line.split(whereSeparator: \.isWhitespace)[2])) else {
                await MainActor.run { self.busyMessage = nil; self.errorMessage = "Could not fetch an ssh-ed25519 host key from \(addr)." }; return
            }
            let fp = SecretsBroker.fingerprint(keyBlob)
            do {
                try FileManager.default.createDirectory(at: baseDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
                var lines = ((try? String(contentsOf: knownHostsURL, encoding: .utf8)) ?? "").split(separator: "\n").map(String.init)
                if replace { lines.removeAll { l in let p = l.split(whereSeparator: \.isWhitespace); return p.count >= 3 && !p[0].hasPrefix("#") && p[0].split(separator: ",").contains { String($0) == alias } } }
                lines.append(line)
                let tmp = baseDir.appending(path: "known_hosts.tmp.\(UUID().uuidString)"), fd = Darwin.open(tmp.path, O_WRONLY | O_CREAT | O_TRUNC, 0o600)
                guard fd >= 0 else { throw SecretsBroker.SecretsBrokerError("Could not write known_hosts") }
                let bytes = Data((lines.joined(separator: "\n") + "\n").utf8)
                _ = bytes.withUnsafeBytes { Darwin.write(fd, $0.baseAddress, $0.count) }; Darwin.close(fd); _ = rename(tmp.path, knownHostsURL.path)
                await MainActor.run { self.busyMessage = nil; self.statusMessage = "Pinned \(alias) (\(fp)). Verify this fingerprint against the host."; self.refresh() }
            } catch { await MainActor.run { self.busyMessage = nil; self.errorMessage = error.localizedDescription } }
        }
    }

    func removeKnownHost(alias: String) { errorMessage = nil; do { try broker.removeKnownHost(alias: alias); refresh() } catch { errorMessage = error.localizedDescription } }

    func startTunnel() {
        guard AppSettings.standard.securityProfile.allowsAnyCloud else { errorMessage = "Remote SSH tunnels are disabled in Local-only mode."; return }
        let host = remoteHost.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !host.isEmpty, !host.hasPrefix("-") else { errorMessage = "Enter a remote SSH host alias from ~/.ssh/config first."; return }
        if !broker.isRunning { startBroker() }
        guard broker.isRunning else { return }
        stopTunnel(); errorMessage = nil; statusMessage = nil; tunnelState = .connecting(host)
        let secretsSock = broker.secretsSocketURL.path, agentSock = broker.agentSocketURL.path
        tunnelTask = Task { [weak self] in
            var backoff: UInt64 = 5, resolvedRDir: String?
            while !Task.isCancelled {
                guard let self else { break }
                if resolvedRDir == nil {
                    let r = await Task.detached(priority: .utility) { Self.runCommand("/usr/bin/ssh", args: Self.sshSafeOpts + [host, #"mkdir -p "$HOME/.op-broker" && chmod 700 "$HOME/.op-broker" && printf "%s/.op-broker\n" "$HOME""#], env: Self.tunnelEnv()) }.value
                    if Task.isCancelled { break }
                    let dir = r.stdout.trimmingCharacters(in: .whitespacesAndNewlines)
                    if r.code != 0 || dir.isEmpty || !dir.hasPrefix("/") {
                        self.tunnelState = .retrying(host: host, detail: "Cannot reach \(host); retrying in \(backoff)s")
                        try? await Task.sleep(for: .seconds(backoff)); backoff = min(backoff * 2, 300); continue
                    }
                    resolvedRDir = dir
                }
                guard let rdir = resolvedRDir else { break }
                let id = "\(Int(Date().timeIntervalSince1970))-\(ProcessInfo.processInfo.processIdentifier)", qRdir = Self.shellQuote(rdir)
                let remoteCmd = "cd -- \(qRdir) && ln -sfn 'secrets-\(id).sock' secrets.sock && ln -sfn 'agent-\(id).sock' ssh-agent.sock && find . -maxdepth 1 -type s ! -name '*-\(id).sock' -delete && { exec sleep infinity 2>/dev/null || while :; do sleep 3600; done; }"
                let args = Self.sshSafeOpts + ["-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "-R", "\(rdir)/secrets-\(id).sock:\(secretsSock)", "-R", "\(rdir)/agent-\(id).sock:\(agentSock)", host, remoteCmd]
                let startTime = Date(), proc = Process(), errPipe = Pipe()
                proc.executableURL = URL(filePath: "/usr/bin/ssh"); proc.arguments = args; proc.environment = Self.tunnelEnv(); proc.standardOutput = FileHandle.nullDevice; proc.standardError = errPipe
                do {
                    try proc.run(); self.tunnelProcess = proc; self.tunnelState = .running(host: host, id: id)
                    let exitCode: Int32 = await Task.detached(priority: .utility) { proc.waitUntilExit(); return proc.terminationStatus }.value
                    if Task.isCancelled || self.tunnelProcess !== proc { break }
                    self.tunnelProcess = nil
                    backoff = Date().timeIntervalSince(startTime) > 120 ? 5 : min(backoff * 2, 300)
                    let errStr = String(decoding: errPipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
                    self.tunnelState = .retrying(host: host, detail: "\(errStr.split(separator: "\n").last.map(String.init) ?? "exit \(exitCode)") · retry in \(backoff)s")
                    try? await Task.sleep(for: .seconds(backoff))
                } catch {
                    guard !Task.isCancelled else { break }
                    self.tunnelProcess = nil; self.tunnelState = .error("Failed to launch ssh: \(error.localizedDescription)"); break
                }
            }
        }
    }

    func stopTunnel() { tunnelTask?.cancel(); tunnelTask = nil; if let proc = tunnelProcess, proc.isRunning { proc.terminate() }; tunnelProcess = nil; tunnelState = .stopped }

    private nonisolated static func nativeBiometricApprove(reason: String, timeoutSeconds: Int) -> (Bool, String) {
        let ctx = LAContext(); ctx.localizedCancelTitle = "Deny"; var canErr: NSError?
        guard ctx.canEvaluatePolicy(.deviceOwnerAuthentication, error: &canErr) else { return (false, "auth unavailable: \(canErr?.localizedDescription ?? "unknown")") }
        let sem = DispatchSemaphore(value: 0)
        final class Box: @unchecked Sendable {
            let lock = NSLock(); var finished = false, ok = false, detail = "denied"
            func finish(ok: Bool, detail: String) -> Bool { lock.lock(); defer { lock.unlock() }; guard !finished else { return false }; finished = true; self.ok = ok; self.detail = detail; return true }
        }
        let box = Box()
        ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { ok, err in if box.finish(ok: ok, detail: ok ? "approved" : (err?.localizedDescription ?? "denied")) { sem.signal() } }
        if sem.wait(timeout: .now() + .seconds(max(5, timeoutSeconds))) == .timedOut { ctx.invalidate(); _ = box.finish(ok: false, detail: "timeout") }
        box.lock.lock(); defer { box.lock.unlock() }; return (box.ok, box.detail)
    }

    private nonisolated static func tunnelEnv() -> [String: String] {
        var env = ProcessInfo.processInfo.environment
        if FileManager.default.fileExists(atPath: SecretsBroker.defaultUpstreamAgentPath) { env["SSH_AUTH_SOCK"] = SecretsBroker.defaultUpstreamAgentPath }
        return env
    }
    private nonisolated static func shellQuote(_ s: String) -> String { "'" + s.replacingOccurrences(of: "'", with: "'\\''") + "'" }
    private nonisolated static func runCommand(_ path: String, args: [String], env: [String: String]?) -> (code: Int32, stdout: String, stderr: String) {
        let p = Process(); p.executableURL = URL(filePath: path); p.arguments = args; if let env { p.environment = env }
        let out = Pipe(), err = Pipe(); p.standardOutput = out; p.standardError = err
        do { try p.run() } catch { return (-1, "", error.localizedDescription) }
        let od = out.fileHandleForReading.readDataToEndOfFile(), ed = err.fileHandleForReading.readDataToEndOfFile(); p.waitUntilExit()
        return (p.terminationStatus, String(decoding: od, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines), String(decoding: ed, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines))
    }
    private static func writeExecutable(_ content: String, to url: URL) throws { try Data(content.utf8).write(to: url, options: .atomic); _ = chmod(url.path, 0o755) }

    // MARK: - Single-Source Client Scripts (loaded from `cloak-core` via FFI)

    nonisolated static var agentInstructionsSnippet: String { (try? SecretsBroker.clientScripts())?.agentInstructions ?? "" }
}
