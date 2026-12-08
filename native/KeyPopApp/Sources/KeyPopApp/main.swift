import AppKit
import Carbon
import SwiftUI

/// Test hooks: KEYPOP_* values come from the process environment, or —
/// when the app is launched via LaunchServices (`open`), which drops env —
/// from /tmp/keypop-test-env (KEY=VALUE lines). Test setups only.
enum TestEnv {
    static func get(_ key: String) -> String? {
        if let v = ProcessInfo.processInfo.environment[key], !v.isEmpty { return v }
        if let raw = try? String(contentsOfFile: "/tmp/keypop-test-env", encoding: .utf8) {
            for line in raw.split(separator: "\n") {
                let parts = line.split(separator: "=", maxSplits: 1)
                if parts.count == 2, String(parts[0]) == key {
                    return String(parts[1])
                }
            }
        }
        return nil
    }
}

// MARK: - Model

final class PopupModel: ObservableObject {
    @Published var query: String = "" { didSet { refresh() } }
    @Published var accounts: [KPAccount] = []
    @Published var selected: Int = 0
    @Published var unlocked: Bool = false
    @Published var passwordInput: String = ""
    @Published var unlockError: String = ""
    @Published var flash: String = ""

    let client = KeyPopClient()
    var onHide: (() -> Void)?

    func tryUnlock() {
        let pw = passwordInput
        // Unlocking runs Argon2 in the server process; do it off the main thread.
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let ok = self.client.unlock(password: pw)
            DispatchQueue.main.async {
                self.unlocked = ok
                self.unlockError = ok ? "" : "Wrong password, or no vault yet (run: keypop init)"
                if ok {
                    self.passwordInput = ""
                    self.refresh()
                }
            }
        }
    }

    func refresh() {
        guard unlocked else { return }
        let q = query
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let results = self.client.search(q)
            DispatchQueue.main.async {
                self.accounts = results
                if self.selected >= results.count { self.selected = 0 }
            }
        }
    }

    func move(_ delta: Int) {
        guard !accounts.isEmpty else { return }
        selected = min(max(selected + delta, 0), accounts.count - 1)
    }

    func chooseSelected() {
        guard accounts.indices.contains(selected) else { return }
        choose(accounts[selected])
    }

    func choose(_ account: KPAccount) {
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let resp = self.client.code(for: account)
            DispatchQueue.main.async {
                if let resp {
                    self.flash = "Copied \(resp.code) — \(resp.issuer)"
                    // The Rust side already put the code on the pasteboard.
                    // Clear it after 20s if it is still the same code.
                    let code = resp.code
                    DispatchQueue.main.asyncAfter(deadline: .now() + 20) {
                        if NSPasteboard.general.string(forType: .string) == code {
                            NSPasteboard.general.clearContents()
                        }
                    }
                }
                self.onHide?()
            }
        }
    }
}

// MARK: - SwiftUI content (rendered over a real NSVisualEffectView)

struct ContentView: View {
    @ObservedObject var model: PopupModel
    @FocusState private var inputFocused: Bool

    var body: some View {
        VStack(spacing: 0) {
            if model.unlocked {
                searchField
                if !model.accounts.isEmpty {
                    Divider().opacity(0.35).padding(.horizontal, 14)
                    rows
                }
                footer
            } else {
                unlockView
            }
        }
        .frame(width: 480)
        .onAppear { inputFocused = true }
        .onKeyPress(.upArrow) { model.move(-1); return .handled }
        .onKeyPress(.downArrow) { model.move(1); return .handled }
        .onKeyPress(.escape) { model.onHide?(); return .handled }
    }

    private var searchField: some View {
        HStack(spacing: 10) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 17, weight: .medium))
                .foregroundStyle(.secondary)
            TextField("Search accounts", text: $model.query)
                .textFieldStyle(.plain)
                .font(.system(size: 19))
                .focused($inputFocused)
                .onSubmit { model.chooseSelected() }
            if !model.flash.isEmpty {
                Text(model.flash)
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
    }

    private var rows: some View {
        VStack(spacing: 2) {
            ForEach(Array(model.accounts.enumerated()), id: \.element.id) { index, account in
                HStack(spacing: 8) {
                    Text(account.issuer)
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(index == model.selected ? .white : .primary)
                    Text(account.account)
                        .font(.system(size: 13.5))
                        .foregroundStyle(index == model.selected ? .white.opacity(0.85) : .secondary)
                        .lineLimit(1)
                    Spacer()
                    if let secs = account.seconds_remaining {
                        Text("\(secs)s")
                            .font(.system(size: 12.5, design: .monospaced))
                            .foregroundStyle(index == model.selected ? .white.opacity(0.85) : .secondary)
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 7)
                .background(
                    RoundedRectangle(cornerRadius: 9)
                        .fill(index == model.selected
                              ? Color(nsColor: .selectedContentBackgroundColor)
                              : Color.clear)
                )
                .contentShape(Rectangle())
                .onTapGesture {
                    if model.selected == index {
                        model.choose(account)
                    } else {
                        model.selected = index
                    }
                }
            }
        }
        .padding(.horizontal, 8)
        .padding(.top, 6)
        .padding(.bottom, 2)
    }

    private var footer: some View {
        HStack(spacing: 12) {
            Text("↑↓ navigate").foregroundStyle(.tertiary)
            Text("↵ copy code").foregroundStyle(.tertiary)
            Text("esc close").foregroundStyle(.tertiary)
            Spacer()
            Text("KeyPop").foregroundStyle(.tertiary)
        }
        .font(.system(size: 11))
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
    }

    private var unlockView: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                Image(systemName: "lock.shield")
                    .font(.system(size: 20))
                    .foregroundStyle(.secondary)
                Text("Unlock KeyPop vault")
                    .font(.system(size: 17, weight: .semibold))
            }
            SecureField("Master password", text: $model.passwordInput)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 15))
                .focused($inputFocused)
                .onSubmit { model.tryUnlock() }
            if !model.unlockError.isEmpty {
                Text(model.unlockError)
                    .font(.system(size: 12))
                    .foregroundStyle(.red)
            }
            HStack {
                Spacer()
                Button("Unlock") { model.tryUnlock() }
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(18)
    }
}

// MARK: - Panel

final class KeyPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
    override func cancelOperation(_ sender: Any?) {
        (NSApp.delegate as? AppDelegate)?.hidePopup()
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    private var panel: KeyPanel!
    private let model = PopupModel()
    private var hotKeyRef: EventHotKeyRef?
    private var eventHandler: EventHandlerRef?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)

        panel = KeyPanel(
            contentRect: NSRect(x: 0, y: 0, width: 480, height: 120),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        panel.isFloatingPanel = true
        panel.level = .floating
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.hidesOnDeactivate = false
        panel.becomesKeyOnlyIfNeeded = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]

        // Real system glass: NSVisualEffectView with behind-window blending.
        let glass = NSVisualEffectView()
        glass.material = .hudWindow
        glass.blendingMode = .behindWindow
        glass.state = .active
        glass.isEmphasized = true
        glass.wantsLayer = true
        glass.layer?.cornerRadius = 22
        glass.layer?.masksToBounds = true
        glass.layer?.borderWidth = 0.75
        glass.layer?.borderColor = NSColor.white.withAlphaComponent(0.22).cgColor

        let hosting = NSHostingView(rootView: ContentView(model: model))
        hosting.translatesAutoresizingMaskIntoConstraints = false
        glass.addSubview(hosting)
        NSLayoutConstraint.activate([
            hosting.leadingAnchor.constraint(equalTo: glass.leadingAnchor),
            hosting.trailingAnchor.constraint(equalTo: glass.trailingAnchor),
            hosting.topAnchor.constraint(equalTo: glass.topAnchor),
            hosting.bottomAnchor.constraint(equalTo: glass.bottomAnchor),
        ])
        panel.contentView = glass

        model.onHide = { [weak self] in self?.hidePopup() }
        NotificationCenter.default.addObserver(
            self, selector: #selector(windowResignedKey),
            name: NSWindow.didResignKeyNotification, object: panel
        )

        registerHotKey()
        fitPanel()

        // Dev/test hooks: KEYPOP_SHOW=1 shows the popup at launch;
        // KEYPOP_PASSWORD unlocks without typing (test vaults only).
        if let pw = TestEnv.get("KEYPOP_PASSWORD") {
            model.passwordInput = pw
            model.tryUnlock()
        }
        if TestEnv.get("KEYPOP_SHOW") == "1" {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) { [weak self] in
                self?.showPopup()
            }
        }
        if TestEnv.get("KEYPOP_SELFTEST") == "1" {
            DispatchQueue.main.asyncAfter(deadline: .now() + 2.5) { [weak self] in
                guard let self, let view = self.panel.contentView,
                      let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds)
                else { return }
                view.cacheDisplay(in: view.bounds, to: rep)
                if let data = rep.representation(using: .png, properties: [:]) {
                    try? data.write(to: URL(fileURLWithPath: "/tmp/keypop-selftest.png"))
                }
                Self.dbg("selftest captured bounds=\(view.bounds)")
            }
        }
    }

    @objc private func windowResignedKey() {
        if TestEnv.get("KEYPOP_STICKY") == "1" { return }
        hidePopup()
    }

    static func dbg(_ message: String) {
        let line = "\(Date()) \(message)\n"
        let url = URL(fileURLWithPath: "/tmp/kp-state.log")
        if let handle = try? FileHandle(forWritingTo: url) {
            handle.seekToEndOfFile()
            handle.write(line.data(using: .utf8)!)
            try? handle.close()
        } else {
            try? line.write(to: url, atomically: true, encoding: .utf8)
        }
    }

    private func fitPanel() {
        guard let content = panel.contentView else { return }
        content.layoutSubtreeIfNeeded()
        let size = content.fittingSize
        if size.height > 10 {
            panel.setContentSize(NSSize(width: 480, height: size.height))
        }
    }

    func showPopup() {
        fitPanel()
        positionPanel()
        model.query = ""
        model.flash = ""
        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)
        Self.dbg("showPopup frame=\(panel.frame) visible=\(panel.isVisible) key=\(panel.isKeyWindow) unlocked=\(model.unlocked) accounts=\(model.accounts.count)")
        // Refit after SwiftUI lays out the (possibly changed) content.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in
            self?.fitPanel()
            if let screen = NSScreen.main {
                self?.positionPanel(on: screen)
            }
        }
    }

    func hidePopup() {
        panel.orderOut(nil)
    }

    private func positionPanel() {
        if let screen = NSScreen.main { positionPanel(on: screen) }
    }

    private func positionPanel(on screen: NSScreen) {
        let frame = panel.frame
        let visible = screen.visibleFrame
        let x = visible.midX - frame.width / 2
        let y = visible.maxY - frame.height - visible.height * 0.28
        panel.setFrameOrigin(NSPoint(x: x, y: y))
    }

    // MARK: Global hotkey (Carbon) — parsed from ~/.keypop/config.toml

    private func registerHotKey() {
        var eventType = EventTypeSpec(
            eventClass: OSType(kEventClassKeyboard),
            eventKind: UInt32(kEventHotKeyPressed)
        )
        let selfPtr = Unmanaged.passUnretained(self).toOpaque()
        InstallEventHandler(GetApplicationEventTarget(), { _, event, userData in
            guard let event, let userData else { return noErr }
            var hkID = EventHotKeyID()
            GetEventParameter(event, EventParamName(kEventParamDirectObject),
                              EventParamType(typeEventHotKeyID), nil,
                              MemoryLayout<EventHotKeyID>.size, nil, &hkID)
            if hkID.id == 1 {
                let delegate = Unmanaged<AppDelegate>.fromOpaque(userData).takeUnretainedValue()
                DispatchQueue.main.async { delegate.togglePopup() }
            }
            return noErr
        }, 1, &eventType, selfPtr, &eventHandler)

        let (modifiers, keyCode) = Self.parseHotkeyConfig()
        let hotKeyID = EventHotKeyID(signature: OSType(0x4B504F50), id: 1) // 'KPOP'
        RegisterEventHotKey(keyCode, modifiers, hotKeyID,
                            GetApplicationEventTarget(), 0, &hotKeyRef)
    }

    private func togglePopup() {
        if panel.isVisible {
            hidePopup()
        } else {
            showPopup()
        }
    }

    /// Parse "cmd+k" / "shift+k" / "cmd+shift+k" from ~/.keypop/config.toml.
    static func parseHotkeyConfig() -> (modifiers: UInt32, keyCode: UInt32) {
        var text = "cmd+k"
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        if let raw = try? String(contentsOfFile: "\(home)/.keypop/config.toml", encoding: .utf8) {
            for line in raw.split(separator: "\n") {
                let parts = line.split(separator: "=", maxSplits: 1)
                if parts.count == 2, parts[0].trimmingCharacters(in: .whitespaces) == "hotkey" {
                    text = parts[1].trimmingCharacters(in: .whitespaces)
                        .trimmingCharacters(in: CharacterSet(charactersIn: "\""))
                }
            }
        }
        var mods: UInt32 = 0
        var key: UInt32 = 40 // kVK_ANSI_K
        let keyCodes: [String: UInt32] = [
            "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7,
            "c": 8, "v": 9, "b": 11, "q": 12, "w": 13, "e": 14, "r": 15,
            "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21, "6": 22,
            "5": 23, "=": 24, "9": 25, "7": 26, "-": 27, "8": 28, "0": 29,
            "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "l": 37,
            "j": 38, "k": 40, "n": 45, "m": 46, "space": 49,
        ]
        for part in text.lowercased().split(separator: "+") {
            switch part.trimmingCharacters(in: .whitespaces) {
            case "cmd", "command", "super", "meta": mods |= UInt32(cmdKey)
            case "ctrl", "control": mods |= UInt32(controlKey)
            case "alt", "option": mods |= UInt32(optionKey)
            case "shift": mods |= UInt32(shiftKey)
            case let other: if let code = keyCodes[other] { key = code }
            }
        }
        return (mods, key)
    }
}

let delegate = AppDelegate()
NSApplication.shared.delegate = delegate
NSApplication.shared.run()
