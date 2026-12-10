import Foundation

struct KPAccount: Codable, Identifiable, Equatable {
    let id: String
    let issuer: String
    let account: String
    var seconds_remaining: Int?
}

struct SearchResponse: Codable { let accounts: [KPAccount]; let total: Int? }
struct CodeResponse: Codable {
    let code: String
    let account_id: String
    let issuer: String
    let account: String
    let seconds_remaining: Int
    let copied: Bool
}
struct PeekResponse: Codable {
    let code: String
    let issuer: String
    let account: String
    let seconds_remaining: Int
}
struct DisplayResponse: Codable {
    let code: String
    let account_id: String
    let seconds_remaining: Int
}

/// Talks to a resident `keypop serve` process (JSON lines over pipes).
/// The vault is unlocked once inside that Rust process — Argon2 does not
/// run per keystroke. Secrets never enter this process; it only ever
/// receives account metadata and 6-digit codes.
final class KeyPopClient {
    private var proc: Process?
    private var stdinHandle: FileHandle?
    private var stdoutHandle: FileHandle?
    private let lock = NSLock()

    private var binary: String {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let candidate = "\(home)/.local/bin/keypop"
        return FileManager.default.isExecutableFile(atPath: candidate) ? candidate : "/usr/local/bin/keypop"
    }

    /// Start (or restart) the server with the given master password.
    /// Returns true when the server answers a ping (i.e. password correct).
    func unlock(password: String) -> Bool {
        stop()
        let p = Process()
        p.executableURL = URL(fileURLWithPath: binary)
        p.arguments = ["serve"]
        var env = ProcessInfo.processInfo.environment
        env["KEYPOP_PASSWORD"] = password
        if env["KEYPOP_HOME"] == nil,
           let raw = try? String(contentsOfFile: "/tmp/keypop-test-env", encoding: .utf8) {
            for line in raw.split(separator: "\n") {
                let parts = line.split(separator: "=", maxSplits: 1)
                if parts.count == 2, parts[0] == "KEYPOP_HOME" {
                    env["KEYPOP_HOME"] = String(parts[1])
                }
            }
        }
        p.environment = env
        let inPipe = Pipe()
        let outPipe = Pipe()
        p.standardInput = inPipe
        p.standardOutput = outPipe
        p.standardError = Pipe()
        do { try p.run() } catch { return false }
        proc = p
        stdinHandle = inPipe.fileHandleForWriting
        stdoutHandle = outPipe.fileHandleForReading
        let resp = request(["cmd": "ping"])
        return resp != nil
    }

    func stop() {
        lock.lock()
        defer { lock.unlock() }
        if let p = proc, p.isRunning { p.terminate() }
        proc = nil
        stdinHandle = nil
        stdoutHandle = nil
    }

    var isUnlocked: Bool { proc?.isRunning == true }

    /// Send one JSON request line, read one JSON response line.
    private func request(_ obj: [String: Any]) -> [String: Any]? {
        lock.lock()
        defer { lock.unlock() }
        guard let stdinHandle, let stdoutHandle,
              let data = try? JSONSerialization.data(withJSONObject: obj)
        else { return nil }
        var line = data
        line.append(0x0A)
        do { try stdinHandle.write(contentsOf: line) } catch { return nil }
        // Read byte-by-byte until newline (responses are small).
        var buf = Data()
        while true {
            let chunk = stdoutHandle.readData(ofLength: 1)
            if chunk.isEmpty { return nil }
            if chunk[0] == 0x0A { break }
            buf.append(chunk)
        }
        return (try? JSONSerialization.jsonObject(with: buf)) as? [String: Any]
    }

    func search(_ query: String) -> (accounts: [KPAccount], total: Int) {
        guard let resp = request(["cmd": "search", "query": query]),
              let data = try? JSONSerialization.data(withJSONObject: resp),
              let decoded = try? JSONDecoder().decode(SearchResponse.self, from: data)
        else { return ([], 0) }
        return (decoded.accounts, decoded.total ?? decoded.accounts.count)
    }

    /// Current code for DISPLAY in the list (no history/audit/clipboard).
    func displayCode(for account: KPAccount) -> DisplayResponse? {
        guard let resp = request(["cmd": "display", "id": account.id]),
              resp["error"] == nil,
              let data = try? JSONSerialization.data(withJSONObject: resp)
        else { return nil }
        return try? JSONDecoder().decode(DisplayResponse.self, from: data)
    }

    func code(for account: KPAccount) -> CodeResponse? {
        guard let resp = request(["cmd": "code", "id": account.id]),
              let data = try? JSONSerialization.data(withJSONObject: resp)
        else { return nil }
        return try? JSONDecoder().decode(CodeResponse.self, from: data)
    }

    /// Create or update an account. Empty secret on update keeps the old one.
    /// Returns an error message, or nil on success.
    func save(id: String?, issuer: String, account: String, secret: String) -> String? {
        var req: [String: Any] = ["cmd": "save", "issuer": issuer, "account": account, "secret": secret]
        if let id { req["id"] = id }
        guard let resp = request(req) else { return "server not responding" }
        if resp["ok"] as? Bool == true { return nil }
        return (resp["error"] as? String) ?? "save failed"
    }

    /// Delete an account by id. Returns an error message, or nil on success.
    func remove(id: String) -> String? {
        guard let resp = request(["cmd": "remove", "id": id]) else { return "server not responding" }
        if resp["ok"] as? Bool == true { return nil }
        return (resp["error"] as? String) ?? "delete failed"
    }

    /// Quick mode: code for a pasted secret / otpauth URI. Nothing is saved.
    func peek(input: String) -> (PeekResponse?, String?) {
        guard let resp = request(["cmd": "peek", "input": input]) else {
            return (nil, "server not responding")
        }
        if let err = resp["error"] as? String { return (nil, err) }
        guard let data = try? JSONSerialization.data(withJSONObject: resp),
              let decoded = try? JSONDecoder().decode(PeekResponse.self, from: data)
        else { return (nil, "bad response") }
        return (decoded, nil)
    }
}
