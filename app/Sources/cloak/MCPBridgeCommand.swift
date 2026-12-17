import ArgumentParser
import CloakControl
import CloakDoor
import Darwin
import Foundation

/// `cloak mcp-bridge`: stdio JSON-RPC 2.0 bridge to Cloak's Streamable HTTP MCP endpoint.
/// Keeps `stdout` strictly JSON-RPC 2.0; all diagnostics go to `stderr`.
struct MCPBridgeCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "mcp-bridge",
        abstract: "Bridge stdio MCP JSON-RPC 2.0 traffic to Cloak's Streamable HTTP MCP endpoint."
    )

    @Option(name: .long, help: "Connected app/tool ID (e.g. goose, zed, continue) whose owner-only API key is loaded for loopback URLs.")
    var app: String?

    @Option(name: .long, help: "Target Streamable HTTP MCP URL (defaults to http://127.0.0.1:<port>/v1/context/mcp).")
    var url: String?

    @Option(name: .long, help: "Local Cloak Incognito port when --url is omitted.")
    var port: UInt16 = 8742

    @Option(name: .long, help: "Explicit bearer token (overrides wired app key; prefer --api-key-env or --app).")
    var apiKey: String?

    @Option(name: .long, help: "Environment variable containing the Cloak API key or remote lease token (defaults to CLOAK_API_KEY).")
    var apiKeyEnv: String?

    @Option(name: .long, help: "Optional Taskmarket task ID forwarded as X-Cloak-Task-Id.")
    var task: String?

    @Option(name: .long, help: "Optional TaskGrant ID forwarded as X-Cloak-Grant-Id.")
    var grant: String?

    @Option(name: .long, help: "Optional path to a Cloak config.json overriding macOS UserDefaults SecurityProfile policy checks.")
    var config: String?

    @Flag(
        name: .long,
        help: "Explicitly allow forwarding to a non-loopback HTTPS URL when SecurityProfile is PrivateCloud and Offline Session is off."
    )
    var allowRemoteUrl = false

    func run() throws {
        let targetRaw = url ?? "http://127.0.0.1:\(port)/v1/context/mcp"
        let policyState: (securityProfile: String, offlineSessionEnforced: Bool)
        switch MCPBridgePolicy.readPolicyState(configPath: config) {
        case .success(let state):
            policyState = state
        case .failure(let err):
            fputs("\(err.localizedDescription)\n", stderr)
            throw ExitCode.failure
        }

        let isLoopback: Bool
        switch MCPBridgePolicy.validateTarget(
            url: targetRaw,
            allowRemoteURL: allowRemoteUrl,
            securityProfile: policyState.securityProfile,
            offlineSessionEnforced: policyState.offlineSessionEnforced
        ) {
        case .success(let loopback):
            isLoopback = loopback
        case .failure(let err):
            fputs("\(err.localizedDescription)\n", stderr)
            throw ExitCode.failure
        }

        guard let targetURL = URL(string: targetRaw.trimmingCharacters(in: .whitespacesAndNewlines)) else {
            fputs("cloak mcp-bridge: invalid MCP bridge URL '\(targetRaw)'.\n", stderr)
            throw ExitCode.failure
        }

        let token: String
        switch MCPBridgePolicy.resolveToken(
            isLoopback: isLoopback,
            explicitAPIKey: apiKey,
            apiKeyEnvName: apiKeyEnv,
            appID: app
        ) {
        case .success(let resolved):
            token = resolved
        case .failure(let err):
            fputs("\(err.localizedDescription)\n", stderr)
            throw ExitCode.failure
        }

        let env = ProcessInfo.processInfo.environment
        let resolvedTaskID = task ?? env["CLOAK_TASK_ID"]
        let resolvedGrantID = grant ?? env["CLOAK_GRANT_ID"]
        let session = URLSession.cloakEphemeralNoRedirect(
            requestTimeout: 60,
            resourceTimeout: 60,
            bypassProxies: isLoopback
        )
        defer { session.finishTasksAndInvalidate() }

        let writeStdoutLine: (Data) -> Void = { payload in
            var packet = payload
            if packet.last != 0x0A {
                packet.append(0x0A)
            }
            try? FileHandle.standardOutput.write(contentsOf: packet)
        }

        MCPFirewallEngine.pumpBoundedLines(
            from: FileHandle.standardInput,
            maxBytes: MCPBridgePolicy.maxLineBytes,
            onLine: { line in
                do {
                    if let response = try MCPBridgePolicy.forwardJSONRPC(
                        url: targetURL,
                        bearerToken: token,
                        line: line,
                        taskID: resolvedTaskID,
                        grantID: resolvedGrantID,
                        session: session
                    ) {
                        writeStdoutLine(response)
                    }
                } catch {
                    writeStdoutLine(
                        MCPBridgePolicy.jsonRPCErrorLine(
                            forRequestLine: line,
                            code: -32000,
                            message: error.localizedDescription
                        )
                    )
                }
            },
            onOversized: {
                writeStdoutLine(
                    MCPBridgePolicy.jsonRPCErrorLine(
                        forRequestLine: nil,
                        code: -32600,
                        message: "MCP JSON-RPC line exceeded 5 MiB limit"
                    )
                )
            }
        )
    }
}
