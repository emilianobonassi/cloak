import CloakChat
import CloakSupervisor
import SwiftUI

/// Chooses a model from the route already selected in Chat.
struct ChatProviderModelPicker: View {
    let chat: Chat
    let kind: Chat.Kind
    let showLlamaSettings: () -> Void
    @State private var showingModels = false
    @State private var serverModels: [DiscoveredLocalModel]?
    @State private var searchQuery = ""

    private var activeProvider: String? { chat.activeProviderName(for: kind, conversation: chat.selected) }
    private var activePay: PayProvider { chat.activePayProvider(for: chat.selected) }
    private var cloudProvider: CloudPickerProvider? { CloudPickerProvider.from(kind: kind, payProvider: activePay) }

    private var providerName: String {
        switch kind {
        case .near: "NEAR"
        case .token: activePay.shortTitle
        case .v: Chat.Kind.v.name
        case .llama: chat.settings.externalLocalSelection?.serverName ?? "This Mac"
        }
    }

    var body: some View {
        Button {
            serverModels = nil
            showingModels.toggle()
        } label: {
            Label("Models", systemImage: "square.stack").labelStyle(.iconOnly).frame(width: 26, height: 26)
        }
        .buttonStyle(.tactile(cornerRadius: 6, pressScale: 0.93))
        .disabled(!chat.isOpen)
        .accessibilityLabel("Choose \(providerName) model")
        .tip("Choose a model on \(providerName)")
        .popover(isPresented: $showingModels, arrowEdge: .bottom) {
            VStack(alignment: .leading, spacing: 8) {
                Text("Models").font(.headline)
                if kind != .llama, chat.selected?.turns.isEmpty == false {
                    Text("Choosing a different model starts a new chat with \(providerName).")
                        .font(.caption).foregroundStyle(.secondary)
                }
                if kind == .v || (kind == .token && activePay != .venice && activePay != .surplus) {
                    Text("This also sets the default model for future \(providerName) messages.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                if let cloud = cloudProvider,
                   cloud == .surplus || (activePay.isCompat && (chat.compatModels[activePay]?.count ?? 0) > 6)
                {
                    TextField("Filter \(providerName) models…", text: $searchQuery)
                        .textFieldStyle(.roundedBorder)
                        .controlSize(.small)
                }
                ScrollView {
                    VStack(alignment: .leading, spacing: 4) {
                        if let cloud = cloudProvider {
                            cloudModels(for: cloud)
                        } else if let server = chat.settings.externalLocalSelection {
                            externalModels(server)
                        } else {
                            builtInModels
                        }
                    }
                }
                .frame(minHeight: 190, maxHeight: 440)
            }
            .padding(12)
            .frame(width: 368)
            .task { await loadModels() }
        }
    }

    @ViewBuilder
    private func cloudModels(for provider: CloudPickerProvider) -> some View {
        let entries = provider.modelEntries(chat: chat, conversation: chat.selected, isActive: true)
        let query = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let filtered = Array((query.isEmpty ? entries : entries.filter {
            $0.id.lowercased().contains(query)
                || $0.name.lowercased().contains(query)
                || $0.detail.lowercased().contains(query)
        }).prefix(80))

        if entries.isEmpty && provider.isLoadingModels(chat: chat) {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Loading \(provider.title) models…").font(.callout).foregroundStyle(.secondary)
            }.padding(8)
        } else if filtered.isEmpty {
            status(provider.emptyModelHint(chat: chat, filter: searchQuery))
        } else {
            ForEach(Array(filtered.enumerated()), id: \.element.id) { index, item in
                let prevSection = index > 0 ? filtered[index - 1].section : nil
                if let section = item.section, section != prevSection {
                    Divider()
                    if !section.isEmpty {
                        Text(section).font(.caption.weight(.semibold)).foregroundStyle(.secondary).padding(.horizontal, 8)
                    }
                }
                row(item.name, detail: item.detail, selected: item.selected) {
                    provider.applyModelChoice(id: item.id, displayName: item.name, chat: chat)
                }
            }
        }
        if provider == .near, let error = chat.nearMode.modelsError {
            status(error)
        }
    }

    @ViewBuilder
    private var builtInModels: some View {
        let models = chat.downloads.filter { !$0.rewords && $0.fits }
        if models.isEmpty { status("No built-in chat models fit this Mac.") }
        ForEach(models, id: \.model.name) { download in
            let installed = download.state == .installed
            let selected = chat.answerDownload === download
            let status = download.chatStatus(chat.supervisor, unfiltered: chat.settings.unfilteredLocal)
            RoutePickerRow(
                symbol: kind.symbol,
                tint: kind.tint,
                title: download.model.label,
                subtitle: installed ? "" : "Manage in Local Models",
                selected: selected,
                state: status,
                titleLineLimit: nil
            ) {
                showingModels = false
                if !selected { chat.chooseLocalModel(download) }
                if download.state != .installed { showLlamaSettings() }
            }
            .help(download.model.label)
        }
    }

    @ViewBuilder
    private func externalModels(_ server: AppSettings.ExternalLocalSelection) -> some View {
        let models = (serverModels ?? []).filter { $0.baseURL == server.baseURL }
        if serverModels == nil {
            status("Looking for models on \(server.serverName)…")
        } else if models.isEmpty {
            status("Cloak couldn't find any models on \(server.serverName).")
        }
        ForEach(models) { model in
            row(model.displayName, detail: "\(server.serverName) · another app", selected: model.modelID == server.modelID) {
                chat.settings.selectExternalLocal(model)
            }
        }
    }

    private func row(
        _ title: String,
        detail: String,
        state: (text: String, tone: Tone)? = nil,
        selected: Bool,
        choose: @escaping () -> Void
    ) -> some View {
        RoutePickerRow(
            symbol: kind.symbol,
            tint: kind.tint,
            providerLogo: CloudProviderLogo.forChat(kind: kind, providerName: activeProvider),
            title: title,
            subtitle: detail,
            selected: selected,
            state: state
        ) {
            showingModels = false
            if !selected {
                if kind != .llama { chat.startChatForModelChange(in: kind) }
                choose()
            }
        }
        .accessibilityAddTraits(selected ? .isSelected : [])
        .help(title)
    }

    private func status(_ text: String) -> some View {
        Text(text).font(.callout).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading).padding(8)
    }

    private func loadModels() async {
        if let cloud = cloudProvider {
            await cloud.loadModels(chat: chat)
        } else if chat.settings.externalLocalSelection != nil {
            serverModels = await LocalServerDiscovery.discover()
        }
    }
}
