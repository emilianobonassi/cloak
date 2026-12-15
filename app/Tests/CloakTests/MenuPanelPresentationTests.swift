import CloakChat
import Testing

@Suite("Menu Bar Incognito Redesign Presentation")
struct MenuPanelPresentationTests {
    @Test("Incognito hero renders clean localhost:<port> and single authoritative state")
    func incognitoHeroStates() {
        let onLocal = CloakMenuPanelPresentation.incognitoHero(doorPaused: false, doorState: .open, port: 8742, torRunning: false)
        #expect(onLocal.isOn)
        #expect(onLocal.statusLabel == "On")
        #expect(onLocal.tone == .ready)
        #expect(onLocal.hostDisplay == "localhost:8742")

        let onTor = CloakMenuPanelPresentation.incognitoHero(doorPaused: false, doorState: .open, port: 18742, torRunning: true)
        #expect(onTor.isOn)
        #expect(onTor.statusLabel == "On · Tor")
        #expect(onTor.tone == .ready)
        #expect(onTor.hostDisplay == "localhost:18742")

        let paused = CloakMenuPanelPresentation.incognitoHero(doorPaused: true, doorState: .open, port: 8742, torRunning: true)
        #expect(!paused.isOn)
        #expect(paused.statusLabel == "Paused")
        #expect(paused.tone == .attention)
        #expect(paused.hostDisplay == "localhost:8742")

        let conflict = CloakMenuPanelPresentation.incognitoHero(doorPaused: false, doorState: .refused("Port 8742 in use"), port: 8742, torRunning: false)
        #expect(conflict.isOn)
        #expect(conflict.statusLabel == "Port 8742 in use")
        #expect(conflict.tone == .attention)

        let torStarting = CloakMenuPanelPresentation.incognitoHero(doorPaused: false, doorState: .open, port: 8742, torRunning: false, torStarting: true)
        #expect(torStarting.statusLabel == "Starting Tor…")
        #expect(torStarting.tone == .working)

        let closed = CloakMenuPanelPresentation.incognitoHero(doorPaused: false, doorState: .closed, port: 8742, torRunning: false)
        #expect(closed.isOn)
        #expect(closed.statusLabel == "Standby")
        #expect(closed.tone == .off)
    }

    @Test("Local model slot hides dead Off state when idle, shows CTA only when zero models installed")
    func localModelSlotStates() {
        let idleInstalled = CloakMenuPanelPresentation.localModelSlot(
            loadingModelName: nil, loadedModelName: nil, loadedMemoryDetail: nil,
            knownLocalModelCount: 5, installedLocalModelCount: 2, hasActiveTransfer: false, hasExternalLocalServer: false)
        #expect(idleInstalled == .idleHidden)

        let needsFirst = CloakMenuPanelPresentation.localModelSlot(
            loadingModelName: nil, loadedModelName: nil, loadedMemoryDetail: nil,
            knownLocalModelCount: 5, installedLocalModelCount: 0, hasActiveTransfer: false, hasExternalLocalServer: false)
        #expect(needsFirst == .emptyNeedsFirstModel)

        let downloadingFirst = CloakMenuPanelPresentation.localModelSlot(
            loadingModelName: nil, loadedModelName: nil, loadedMemoryDetail: nil,
            knownLocalModelCount: 5, installedLocalModelCount: 0, hasActiveTransfer: true, hasExternalLocalServer: false)
        #expect(downloadingFirst == .idleHidden)

        let externalServer = CloakMenuPanelPresentation.localModelSlot(
            loadingModelName: nil, loadedModelName: nil, loadedMemoryDetail: nil,
            knownLocalModelCount: 5, installedLocalModelCount: 0, hasActiveTransfer: false, hasExternalLocalServer: true)
        #expect(externalServer == .idleHidden)

        let loading = CloakMenuPanelPresentation.localModelSlot(
            loadingModelName: "Qwen3 8B", loadedModelName: "Other", loadedMemoryDetail: "~5 GB",
            knownLocalModelCount: 5, installedLocalModelCount: 1, hasActiveTransfer: false, hasExternalLocalServer: false)
        #expect(loading == .loading(name: "Qwen3 8B"))

        let loaded = CloakMenuPanelPresentation.localModelSlot(
            loadingModelName: nil, loadedModelName: "Qwen3 8B", loadedMemoryDetail: "~5.4 GB in memory",
            knownLocalModelCount: 5, installedLocalModelCount: 1, hasActiveTransfer: false, hasExternalLocalServer: false)
        #expect(loaded == .loaded(name: "Qwen3 8B", detail: "~5.4 GB in memory"))
    }

    @Test("External Apps row never renders a duplicate Paused pill")
    func externalAppsPillEliminatesDuplicatePaused() {
        #expect(CloakMenuPanelPresentation.externalAppsPill(doorPaused: true, liveGrantCount: 0) == nil)
        #expect(CloakMenuPanelPresentation.externalAppsPill(doorPaused: true, liveGrantCount: 3) == nil)
        #expect(CloakMenuPanelPresentation.externalAppsPill(doorPaused: false, liveGrantCount: 0) == nil)
        let single = CloakMenuPanelPresentation.externalAppsPill(doorPaused: false, liveGrantCount: 1)
        #expect(single?.0 == "1 grant" && single?.1 == .ready)
        let multi = CloakMenuPanelPresentation.externalAppsPill(doorPaused: false, liveGrantCount: 4)
        #expect(multi?.0 == "4 grants" && multi?.1 == .ready)
    }
}
