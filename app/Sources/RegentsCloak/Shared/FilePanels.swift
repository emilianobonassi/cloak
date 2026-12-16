import AppKit
import UniformTypeIdentifiers

@MainActor
enum CloakFilePanel {
    static func open(
        title: String? = nil,
        message: String? = nil,
        prompt: String? = nil,
        directories: Bool = false,
        canCreateDirectories: Bool = false,
        multiple: Bool = false,
        types: [UTType] = []
    ) -> NSOpenPanel {
        let panel = NSOpenPanel()
        if let title { panel.title = title }
        if let message { panel.message = message }
        if let prompt { panel.prompt = prompt }
        panel.canChooseFiles = !directories
        panel.canChooseDirectories = directories
        panel.canCreateDirectories = canCreateDirectories
        panel.allowsMultipleSelection = multiple
        if !types.isEmpty { panel.allowedContentTypes = types }
        return panel
    }

    static func save(
        title: String? = nil,
        name: String? = nil,
        canCreateDirectories: Bool = true,
        isExtensionHidden: Bool? = nil,
        types: [UTType] = []
    ) -> NSSavePanel {
        let panel = NSSavePanel()
        if let title { panel.title = title }
        if let name { panel.nameFieldStringValue = name }
        panel.canCreateDirectories = canCreateDirectories
        if let isExtensionHidden { panel.isExtensionHidden = isExtensionHidden }
        if !types.isEmpty { panel.allowedContentTypes = types }
        return panel
    }

    static func pickModal(_ panel: NSOpenPanel) -> URL? {
        panel.runModal() == .OK ? panel.url : nil
    }

    static func pickAsync(_ panel: NSSavePanel) async -> URL? {
        await panel.presentAsync() == .OK ? panel.url : nil
    }
}
