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
    enum Mode { case accounts, quick }

    @Published var query: String = "" { didSet { refresh() } }
    @Published var accounts: [KPAccount] = []
    // Total matches for the current query (accounts holds all of them;
    // the list shows 8 rows and scrolls through the rest).
    @Published var totalMatches: Int = 0
    @Published var selected: Int = 0 { didSet { fetchSelectedCode() } }
    // Live code of the selected account, shown in its row. Display-only
    // fetch (the Rust `display` command records nothing).
    @Published var selectedCode: String = ""
    @Published var selectedSeconds: Int = 0
    private var selectedCodeId: String = ""
    @Published var unlocked: Bool = false
    @Published var passwordInput: String = ""
    @Published var unlockError: String = ""
    @Published var flash: String = ""
    @Published var mode: Mode = .accounts

    // Quick mode: paste a secret, get a code. The pasted secret lives ONLY
    // in this model's memory — never on disk — and survives hide/show for
    // as long as the app stays resident. Clear wipes it.
    @Published var quickInput: String = "" { didSet { quickSubmit() } }
    @Published var quickCode: String = ""
    @Published var quickLabel: String = ""
    @Published var quickError: String = ""
    @Published var quickSeconds: Int = 0

    // Add / edit form (accounts mode).
    @Published var showingForm: Bool = false
    @Published var formId: String? = nil
    @Published var formIssuer: String = ""
    @Published var formAccount: String = ""
    @Published var formSecret: String = ""
    @Published var formError: String = ""
    @Published var confirmDelete: KPAccount? = nil

    let client = KeyPopClient()
    var onHide: (() -> Void)?
    private var tickTimer: Timer?

    init() {
        tickTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            guard let self else { return }
            if self.quickSeconds > 0 {
                self.quickSeconds -= 1
                if self.quickSeconds == 0, !self.quickInput.isEmpty {
                    self.quickSubmit()
                }
            }
            if self.selectedSeconds > 0 {
                self.selectedSeconds -= 1
                if self.selectedSeconds == 0 {
                    self.fetchSelectedCode(force: true)
                }
            }
        }
    }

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
            let (results, total) = self.client.search(q)
            DispatchQueue.main.async {
                self.accounts = results
                self.totalMatches = total
                if self.selected >= results.count { self.selected = 0 }
                if results.isEmpty {
                    self.selectedCode = ""
                    self.selectedCodeId = ""
                    self.selectedSeconds = 0
                } else {
                    self.fetchSelectedCode()
                }
            }
        }
    }

    func move(_ delta: Int) {
        guard !accounts.isEmpty else { return }
        selected = min(max(selected + delta, 0), accounts.count - 1)
    }

    /// Fetch the selected account's live code for display in its row.
    /// Skips the round trip when the code on screen already belongs to the
    /// selected account and has not rolled over (the tick forces a refetch
    /// at 0).
    func fetchSelectedCode(force: Bool = false) {
        guard unlocked, accounts.indices.contains(selected) else { return }
        let account = accounts[selected]
        if !force, account.id == selectedCodeId, !selectedCode.isEmpty { return }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let resp = self.client.displayCode(for: account)
            DispatchQueue.main.async {
                // Drop stale answers if the selection moved meanwhile.
                guard self.accounts.indices.contains(self.selected),
                      self.accounts[self.selected].id == account.id else { return }
                if let resp {
                    self.selectedCode = resp.code
                    self.selectedSeconds = resp.seconds_remaining
                    self.selectedCodeId = account.id
                }
            }
        }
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
                    Self.clearClipboardLater(code: resp.code)
                }
                self.onHide?()
            }
        }
    }

    static func clearClipboardLater(code: String) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 20) {
            if NSPasteboard.general.string(forType: .string) == code {
                NSPasteboard.general.clearContents()
            }
        }
    }

    // MARK: Quick mode

    func quickSubmit() {
        let input = quickInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard unlocked, !input.isEmpty else {
            quickCode = ""
            quickLabel = ""
            quickError = ""
            quickSeconds = 0
            return
        }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let (resp, err) = self.client.peek(input: input)
            DispatchQueue.main.async {
                // Ignore stale answers if the field changed meanwhile.
                guard self.quickInput.trimmingCharacters(in: .whitespacesAndNewlines) == input else { return }
                if let resp {
                    self.quickCode = resp.code
                    self.quickSeconds = resp.seconds_remaining
                    self.quickError = ""
                    self.quickLabel = resp.issuer.isEmpty
                        ? resp.account
                        : (resp.account.isEmpty ? resp.issuer : "\(resp.issuer) · \(resp.account)")
                } else {
                    self.quickCode = ""
                    self.quickLabel = ""
                    self.quickSeconds = 0
                    self.quickError = err ?? "invalid secret"
                }
            }
        }
    }

    func quickCopy() {
        guard !quickCode.isEmpty else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(quickCode, forType: .string)
        Self.clearClipboardLater(code: quickCode)
        flash = "Copied \(quickCode)"
    }

    func quickClear() {
        quickInput = "" // didSet clears code/label/error via quickSubmit
        quickCode = ""
        quickLabel = ""
        quickError = ""
        quickSeconds = 0
    }

    /// Called when the popup is shown again: a restored quick session must
    /// display the code for the CURRENT window, not a stale one.
    func onShown() {
        if mode == .quick, !quickInput.isEmpty {
            quickSubmit()
        }
        if mode == .accounts {
            fetchSelectedCode(force: true)
        }
    }

    // MARK: Add / edit / delete

    func openAdd() {
        formId = nil
        formIssuer = ""
        formAccount = ""
        formSecret = ""
        formError = ""
        showingForm = true
    }

    func openEdit(_ account: KPAccount) {
        formId = account.id
        formIssuer = account.issuer
        formAccount = account.account
        formSecret = ""
        formError = ""
        showingForm = true
    }

    func submitForm() {
        let id = formId
        let issuer = formIssuer
        let account = formAccount
        let secret = formSecret
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let err = self.client.save(id: id, issuer: issuer, account: account, secret: secret)
            DispatchQueue.main.async {
                if let err {
                    self.formError = err
                } else {
                    self.showingForm = false
                    self.formSecret = ""
                    self.refresh()
                }
            }
        }
    }

    func deleteConfirmed() {
        guard let target = confirmDelete else { return }
        confirmDelete = nil
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            _ = self.client.remove(id: target.id)
            DispatchQueue.main.async { self.refresh() }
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
                if model.showingForm {
                    formView
                } else {
                    modeBar
                    if model.mode == .accounts {
                        searchField
                        if let target = model.confirmDelete {
                            deleteBar(target)
                        } else if !model.accounts.isEmpty {
                            Divider().opacity(0.35).padding(.horizontal, 14)
                            rows
                        }
                    } else {
                        quickView
                    }
                    footer
                }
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

    private var modeBar: some View {
        HStack(spacing: 6) {
            modePill("Accounts", icon: "key.fill", active: model.mode == .accounts) {
                model.mode = .accounts
            }
            modePill("Quick code", icon: "bolt.fill", active: model.mode == .quick) {
                model.mode = .quick
            }
            Spacer()
            if model.mode == .accounts {
                Button { model.openAdd() } label: {
                    Image(systemName: "plus")
                        .font(.system(size: 13, weight: .semibold))
                }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .help("Add account")
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, 12)
    }

    private func modePill(_ title: String, icon: String, active: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: icon).font(.system(size: 11, weight: .semibold))
                Text(title).font(.system(size: 12.5, weight: .semibold))
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(
                Capsule().fill(active ? Color(nsColor: .selectedContentBackgroundColor) : Color.primary.opacity(0.08))
            )
            .foregroundStyle(active ? .white : .secondary)
        }
        .buttonStyle(.plain)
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

    // Every matching account is reachable: 8 rows visible, the rest by
    // scrolling (trackpad/wheel) or holding ↑/↓ — the selection is always
    // scrolled into view. Row pitch is fixed (34pt + 2pt spacing) so the
    // list height is exact and the panel never grows past 8 rows.
    private var rows: some View {
        let visible = min(model.accounts.count, 8)
        return ScrollViewReader { proxy in
            ScrollView(.vertical) {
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
                    if index == model.selected, !model.selectedCode.isEmpty {
                        Text(model.selectedCode)
                            .font(.system(size: 17, weight: .bold, design: .monospaced))
                            .foregroundStyle(.white)
                        Text("\(model.selectedSeconds)s")
                            .font(.system(size: 12.5, design: .monospaced))
                            .foregroundStyle(.white.opacity(0.85))
                    } else if let secs = account.seconds_remaining {
                        Text("\(secs)s")
                            .font(.system(size: 12.5, design: .monospaced))
                            .foregroundStyle(.secondary)
                    }
                    if index == model.selected {
                        Button { model.openEdit(account) } label: {
                            Image(systemName: "pencil").font(.system(size: 11.5, weight: .semibold))
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(.white.opacity(0.9))
                        .help("Edit")
                        Button { model.confirmDelete = account } label: {
                            Image(systemName: "trash").font(.system(size: 11.5, weight: .semibold))
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(.white.opacity(0.9))
                        .help("Delete")
                    }
                }
                .padding(.horizontal, 12)
                .frame(height: 34)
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
                .id(account.id)
                    }
                }
                .padding(.horizontal, 8)
                .padding(.top, 6)
                .padding(.bottom, 2)
            }
            .frame(height: CGFloat(visible) * 36 + 6)
            .onChange(of: model.selected) { _, idx in
                guard model.accounts.indices.contains(idx) else { return }
                withAnimation(.easeOut(duration: 0.15)) {
                    proxy.scrollTo(model.accounts[idx].id, anchor: .center)
                }
            }
            .onAppear {
                if model.accounts.indices.contains(model.selected) {
                    proxy.scrollTo(model.accounts[model.selected].id, anchor: .center)
                }
            }
        }
    }

    private func deleteBar(_ target: KPAccount) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
            Text("Delete \(target.issuer) — \(target.account)?")
                .font(.system(size: 13))
                .lineLimit(1)
            Spacer()
            Button("Delete") { model.deleteConfirmed() }
                .buttonStyle(.borderedProminent)
                .tint(.red)
                .controlSize(.small)
            Button("Cancel") { model.confirmDelete = nil }
                .buttonStyle(.bordered)
                .controlSize(.small)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
    }

    private var quickView: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                Image(systemName: "doc.on.clipboard")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(.secondary)
                TextField("Paste secret key or otpauth:// link", text: $model.quickInput)
                    .textFieldStyle(.plain)
                    .font(.system(size: 15))
                    .focused($inputFocused)
                    .onSubmit { model.quickCopy(); model.onHide?() }
                if !model.quickInput.isEmpty {
                    Button { model.quickClear() } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 15))
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                    .help("Clear")
                }
            }
            if !model.quickError.isEmpty {
                Text(model.quickError)
                    .font(.system(size: 12))
                    .foregroundStyle(.red)
            } else if !model.quickCode.isEmpty {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text(model.quickCode)
                        .font(.system(size: 34, weight: .semibold, design: .monospaced))
                        .tracking(2)
                    Text("\(model.quickSeconds)s")
                        .font(.system(size: 13, design: .monospaced))
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button { model.quickCopy() } label: {
                        Label("Copy", systemImage: "doc.on.doc")
                            .font(.system(size: 12.5, weight: .semibold))
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                    Button { model.quickClear() } label: {
                        Text("Clear").font(.system(size: 12.5, weight: .semibold))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                }
                if !model.quickLabel.isEmpty {
                    Text(model.quickLabel)
                        .font(.system(size: 12.5))
                        .foregroundStyle(.secondary)
                }
                Text("Not saved — kept in memory until you clear it or quit KeyPop.")
                    .font(.system(size: 11))
                    .foregroundStyle(.tertiary)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
    }

    private var formView: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                Image(systemName: model.formId == nil ? "plus.circle" : "pencil.circle")
                    .font(.system(size: 18))
                    .foregroundStyle(.secondary)
                Text(model.formId == nil ? "Add account" : "Edit account")
                    .font(.system(size: 16, weight: .semibold))
            }
            TextField("Issuer (e.g. GitHub)", text: $model.formIssuer)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 14))
                .focused($inputFocused)
            TextField("Account (e.g. you@mail.com)", text: $model.formAccount)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 14))
            TextField(model.formId == nil ? "Secret key or otpauth:// link" : "New secret (blank = keep current)", text: $model.formSecret)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 14))
            if !model.formError.isEmpty {
                Text(model.formError)
                    .font(.system(size: 12))
                    .foregroundStyle(.red)
            }
            HStack {
                Spacer()
                Button("Cancel") {
                    model.showingForm = false
                    model.formSecret = ""
                }
                .buttonStyle(.bordered)
                Button("Save") { model.submitForm() }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(18)
    }

    private var footer: some View {
        HStack(spacing: 12) {
            if model.mode == .accounts {
                Text("↑↓ navigate").foregroundStyle(.tertiary)
                Text("↵ copy code").foregroundStyle(.tertiary)
            } else {
                Text("paste a secret — code appears instantly").foregroundStyle(.tertiary)
                Text("↵ copy + close").foregroundStyle(.tertiary)
            }
            Text("esc close").foregroundStyle(.tertiary)
            Spacer()
            if model.mode == .accounts, model.totalMatches > 8 {
                // Long list: show where the selection sits in the whole.
                Text("\(model.selected + 1) of \(model.totalMatches) · scroll")
                    .foregroundStyle(.tertiary)
            } else {
                Text("KeyPop").foregroundStyle(.tertiary)
            }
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

    /// Cmd+V / Cmd+C / Cmd+X / Cmd+A reach text fields through the main
    /// menu's key equivalents. This app is built without a storyboard, so
    /// without an explicit Edit menu the shortcuts never fire and only the
    /// right-click menu can paste. Install a minimal menu at launch.
    private func installMainMenu() {
        let mainMenu = NSMenu()

        let appItem = NSMenuItem()
        mainMenu.addItem(appItem)
        let appMenu = NSMenu()
        appMenu.addItem(NSMenuItem(title: "Quit KeyPop",
                                   action: #selector(NSApplication.terminate(_:)),
                                   keyEquivalent: "q"))
        appItem.submenu = appMenu

        let editItem = NSMenuItem()
        mainMenu.addItem(editItem)
        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(NSMenuItem(title: "Undo",
                                    action: Selector(("undo:")), keyEquivalent: "z"))
        editMenu.addItem(NSMenuItem(title: "Cut",
                                    action: #selector(NSText.cut(_:)), keyEquivalent: "x"))
        editMenu.addItem(NSMenuItem(title: "Copy",
                                    action: #selector(NSText.copy(_:)), keyEquivalent: "c"))
        editMenu.addItem(NSMenuItem(title: "Paste",
                                    action: #selector(NSText.paste(_:)), keyEquivalent: "v"))
        editMenu.addItem(NSMenuItem(title: "Select All",
                                    action: #selector(NSText.selectAll(_:)), keyEquivalent: "a"))
        editItem.submenu = editMenu

        NSApp.mainMenu = mainMenu
        Self.dbg("main menu installed items=\(mainMenu.items.count)")
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
        installMainMenu()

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

        // Rounded-corner clipping must happen on a plain container layer:
        // NSVisualEffectView's own layer mask rounds the material but does
        // NOT clip subviews, so the hosting view's square (white) corners
        // poked out past the rounded card on screen. Clip at the container
        // and again on the hosting layer, and keep both backgrounds clear.
        let container = NSView()
        container.wantsLayer = true
        container.layer?.cornerRadius = 22
        container.layer?.masksToBounds = true
        container.layer?.backgroundColor = NSColor.clear.cgColor

        glass.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(glass)
        NSLayoutConstraint.activate([
            glass.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            glass.topAnchor.constraint(equalTo: container.topAnchor),
            glass.bottomAnchor.constraint(equalTo: container.bottomAnchor),
        ])

        let hosting = NSHostingView(rootView: ContentView(model: model))
        hosting.translatesAutoresizingMaskIntoConstraints = false
        hosting.wantsLayer = true
        hosting.layer?.cornerRadius = 22
        hosting.layer?.masksToBounds = true
        hosting.layer?.backgroundColor = NSColor.clear.cgColor
        glass.addSubview(hosting)
        NSLayoutConstraint.activate([
            hosting.leadingAnchor.constraint(equalTo: glass.leadingAnchor),
            hosting.trailingAnchor.constraint(equalTo: glass.trailingAnchor),
            hosting.topAnchor.constraint(equalTo: glass.topAnchor),
            hosting.bottomAnchor.constraint(equalTo: glass.bottomAnchor),
        ])
        panel.contentView = container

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
            // Paste-routing check: put text on the pasteboard and fire the
            // same paste action the Edit menu's Cmd+V sends; the focused
            // field must receive it (regression test for the
            // missing-main-menu bug).
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.8) { [weak self] in
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString("github", forType: .string)
                NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: nil)
                Self.dbg("paste-test fired")
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 2.3) { [weak self] in
                // The popup now opens on Quick code by default, so the
                // pasted text must land in the quick field.
                Self.dbg("paste-test quick=\(self?.model.quickInput ?? "<nil>") query=\(self?.model.query ?? "<nil>")")
                self?.model.quickInput = ""
                self?.model.query = ""
                // Switch to Accounts for the list capture; the selected
                // row must show its live code.
                self?.model.mode = .accounts
                self?.model.fetchSelectedCode(force: true)
            }
            // Capture three screens: accounts list (selected row shows its
            // live code), quick mode with a live code, and the add form.
            DispatchQueue.main.asyncAfter(deadline: .now() + 3.2) { [weak self] in
                Self.dbg("accounts-capture selectedCode=\(self?.model.selectedCode ?? "<nil>")")
                self?.captureSelftest("/tmp/keypop-selftest.png")
                self?.captureWindowComposited("/tmp/keypop-window.png")
                self?.model.mode = .quick
                self?.model.quickInput = "JBSWY3DPEHPK3PXP"
            }
            // Optional scroll check (many-account vault): jump the
            // selection deep into the list; the capture must show it
            // scrolled into view with the position footer.
            if TestEnv.get("KEYPOP_SELFTEST_SCROLL") == "1" {
                DispatchQueue.main.asyncAfter(deadline: .now() + 3.8) { [weak self] in
                    self?.model.mode = .accounts
                    self?.model.move(20)
                }
                DispatchQueue.main.asyncAfter(deadline: .now() + 4.6) { [weak self] in
                    self?.fitPanel()
                    Self.dbg("scroll-capture selected=\(self?.model.selected ?? -1) count=\(self?.model.accounts.count ?? -1) total=\(self?.model.totalMatches ?? -1)")
                    self?.captureWindowComposited("/tmp/keypop-window-scroll.png")
                }
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 5.2) { [weak self] in
                self?.fitPanel()
                self?.captureSelftest("/tmp/keypop-selftest-quick.png")
                self?.captureWindowComposited("/tmp/keypop-window-quick.png")
                self?.model.mode = .accounts
                self?.model.openAdd()
                self?.model.formIssuer = "GitHub"
                self?.model.formAccount = "kien@example.com"
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 7.2) { [weak self] in
                self?.fitPanel()
                self?.captureSelftest("/tmp/keypop-selftest-form.png")
                Self.dbg("selftest sequence done")
            }
        }
    }

    /// Capture the window as the window server composites it on screen
    /// (unlike cacheDisplay, this shows layer-clipping defects such as
    /// square corners poking out of the rounded card).
    private func captureWindowComposited(_ path: String) {
        let wid = CGWindowID(panel.windowNumber)
        guard wid != 0,
              let img = CGWindowListCreateImage(.null, .optionIncludingWindow, wid, [.boundsIgnoreFraming])
        else { return }
        let rep = NSBitmapImageRep(cgImage: img)
        if let data = rep.representation(using: .png, properties: [:]) {
            try? data.write(to: URL(fileURLWithPath: path))
        }
        Self.dbg("window captured \(path) size=\(img.width)x\(img.height)")
    }

    private func captureSelftest(_ path: String) {
        guard let view = panel.contentView,
              let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds)
        else { return }
        view.cacheDisplay(in: view.bounds, to: rep)
        if let data = rep.representation(using: .png, properties: [:]) {
            try? data.write(to: URL(fileURLWithPath: path))
        }
        Self.dbg("selftest captured \(path) bounds=\(view.bounds)")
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
        // The shortcut always lands on Quick code (Kien's default flow);
        // the Accounts list is one click away on the mode bar. Any form or
        // delete confirmation left open when the popup hid is discarded;
        // the quick input itself is kept, so a restored session still
        // shows its code.
        model.mode = .quick
        model.showingForm = false
        model.confirmDelete = nil
        fitPanel()
        positionPanel()
        model.query = ""
        model.flash = ""
        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)
        model.onShown()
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
