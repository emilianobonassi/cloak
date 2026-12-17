import AppKit
import Carbon.HIToolbox

// The menu process sees only counters and short-lived operation identifiers.
// Text, paths, model input and credentials never travel through this pipe.
private struct Summary: Decodable, Sendable {
    let menu: Bool
    let key: String
    let wheel: Bool
    let attempt: UInt32
    let paused: Bool
    let model: String
    let tor: String
    let privacy: String
    let replies: Int
    let reply: String?
    let audio: String?
    let recording: Bool
    let server: Bool
    let installing: Bool
}

@MainActor
private final class Controls: NSObject, NSMenuDelegate {
    private var status: NSStatusItem?
    private var summary: Summary?
    private var key: EventHotKeyRef?
    private var wheelKey: EventHotKeyRef?
    private var handler: EventHandlerRef?
    private var signature: UInt32 = 0x436C4454
    private var serial: UInt32 = 0
    private var keyName = ""
    private var keyUnavailable = false

    func start() {
        let types = [kEventHotKeyPressed, kEventHotKeyReleased].map {
            EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32($0))
        }
        let target = Unmanaged.passUnretained(self).toOpaque()
        InstallEventHandler(GetApplicationEventTarget(), { _, event, context in
            guard let event, let context else { return OSStatus(eventNotHandledErr) }
            var id = EventHotKeyID()
            let result = GetEventParameter(event, EventParamName(kEventParamDirectObject),
                                           EventParamType(typeEventHotKeyID), nil,
                                           MemoryLayout<EventHotKeyID>.size, nil, &id)
            guard result == noErr else { return result }
            let controls = Unmanaged<Controls>.fromOpaque(context).takeUnretainedValue()
            return MainActor.assumeIsolated {
                if id.signature == controls.signature, id.id == 0, controls.wheelKey != nil {
                    controls.emit(GetEventKind(event) == kEventHotKeyPressed ? "wheel" : "wheelUp")
                    return noErr
                }
                guard id.signature == controls.signature, id.id == controls.serial, controls.key != nil else {
                    return OSStatus(eventNotHandledErr)
                }
                if GetEventKind(event) == kEventHotKeyPressed { controls.emit("quick") }
                return noErr
            }
        }, types.count, types, target, &handler)
    }

    func stop() {
        if let status { NSStatusBar.system.removeStatusItem(status) }
        if let key { UnregisterEventHotKey(key) }
        if let wheelKey { UnregisterEventHotKey(wheelKey) }
        if let handler { RemoveEventHandler(handler) }
        NSApp.stop(nil)
        if let wake = NSEvent.otherEvent(with: .applicationDefined, location: .zero,
                                         modifierFlags: [], timestamp: 0, windowNumber: 0,
                                         context: nil, subtype: 0, data1: 0, data2: 0) {
            NSApp.postEvent(wake, atStart: true)
        }
    }

    private func emit(_ name: String, _ token: String = "") {
        do { try Event(state: name, text: token).send() } catch { stop() }
    }

    private func register(_ name: String) {
        if let key { UnregisterEventHotKey(key) }
        key = nil
        keyName = ""
        keyUnavailable = false
        let code: Int
        let flags: Int
        switch name {
        case "optionSpace": code = kVK_Space; flags = optionKey; keyName = "⌥ Space"
        case "controlOptionK": code = kVK_ANSI_K; flags = controlKey | optionKey; keyName = "⌃⌥ K"
        case "commandShiftK": code = kVK_ANSI_K; flags = cmdKey | shiftKey; keyName = "⇧⌘ K"
        default: return
        }
        serial &+= 1
        let id = EventHotKeyID(signature: signature, id: serial)
        if handler == nil || RegisterEventHotKey(UInt32(code), UInt32(flags), id, GetApplicationEventTarget(), UInt32(kEventHotKeyExclusive), &key) != noErr {
            keyUnavailable = true
            keyName = ""
        }
    }

    func update(_ next: Summary) {
        let retry = next.attempt != summary?.attempt
        if next.key != summary?.key || (retry && keyUnavailable) { register(next.key) }
        if next.wheel != summary?.wheel || (retry && wheelKey == nil) {
            if let wheelKey { UnregisterEventHotKey(wheelKey) }
            wheelKey = nil
            if next.wheel, handler != nil {
                let id = EventHotKeyID(signature: signature, id: 0)
                if RegisterEventHotKey(UInt32(kVK_Space), UInt32(optionKey | shiftKey), id,
                                       GetApplicationEventTarget(), UInt32(kEventHotKeyExclusive), &wheelKey) != noErr {
                    wheelKey = nil
                }
            }
            emit(next.wheel && wheelKey == nil ? "wheelBusy" : "wheelReady")
        }
        summary = next
        if next.menu && status == nil {
            let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
            let menu = NSMenu(title: "Cloak Dev T")
            menu.delegate = self
            item.menu = menu
            status = item
        } else if !next.menu, let item = status {
            NSStatusBar.system.removeStatusItem(item)
            status = nil
        }
        if let button = status?.button {
            let name = next.recording ? "mic.fill" : (next.replies > 0 ? "bubble.left.and.text.bubble.right.fill" : "crown.fill")
            button.image = NSImage(systemSymbolName: name, accessibilityDescription: "Cloak Dev T")
            button.imagePosition = .imageLeading
            button.title = " T"
            button.toolTip = "Cloak Dev T · \(next.privacy)"
            button.setAccessibilityLabel("Cloak Dev T, \(next.privacy)")
        }
        emit(keyUnavailable ? "busy" : "ready", next.key)
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        guard let s = summary else { return }
        menu.removeAllItems()
        menu.autoenablesItems = false
        func item(_ label: String, _ action: String = "", _ token: String = "") {
            let entry = NSMenuItem(title: label, action: #selector(chosen(_:)), keyEquivalent: "")
            entry.target = self
            entry.isEnabled = !action.isEmpty
            entry.representedObject = [action, token]
            menu.addItem(entry)
        }
        item("Cloak Dev T  ·  \(s.privacy)")
        item(s.installing ? "Local model  ·  Installing" : "Local model  ·  \(s.model)", "models")
        item("Tor  ·  \(s.tor)", "cloud")
        item(s.paused ? "Connected Apps  ·  Paused" : (s.server ? "Connected Apps  ·  On" : "Connected Apps  ·  Off"), "apps")
        if !s.paused { item("Pause Connected Apps", "pause") }
        menu.addItem(.separator())
        item("Open Cloak", "home")
        item(keyName.isEmpty ? "Quick Bar" : "Quick Bar     \(keyName)", "quick")
        item("New Local Chat", "new")
        item(wheelKey == nil ? "Apps Wheel" : "Apps Wheel     ⌥⇧ Space", "wheel")
        item("Private Inbox", "inbox")
        item("Voice Notes", "voice")
        if let identifier = s.reply {
            menu.addItem(.separator())
            item(s.replies == 1 ? "Show Active Reply" : "Show Latest of \(s.replies) Replies", "show", identifier)
            item("Stop This Reply", "stop", identifier)
        }
        if let identifier = s.audio {
            menu.addItem(.separator())
            if s.recording { item("Finish Dictation", "finish", identifier) }
            item("Cancel Audio", "cancel", identifier)
        }
        menu.addItem(.separator())
        item("Settings…", "settings")
        item("Quit Cloak Dev T", "quit")
    }

    @objc private func chosen(_ sender: NSMenuItem) {
        if let pair = sender.representedObject as? [String], pair.count == 2 { emit(pair[0], pair[1]) }
    }
}

extension Platform {
    @MainActor static func controls() {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let controller = Controls()
        controller.start()
        let reader = Task.detached {
            while let line = readLine(), let value = try? JSONDecoder().decode(Summary.self, from: Data(line.utf8)) {
                await controller.update(value)
            }
            await controller.stop()
        }
        app.run()
        reader.cancel()
    }
}
