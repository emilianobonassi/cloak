import CoreGraphics
import Testing
@testable import CloakChat

@Suite("6-Sector Apps Radial Command Wheel Geometry & Model")
struct CommandWheelTests {
    @Test("Center hub acts as a dead zone for cancel")
    func centerDeadZone() {
        #expect(CommandWheelGeometry.hitTest(offset: .zero, activeSector: nil) == .center)
        #expect(CommandWheelGeometry.hitTest(offset: CGVector(dx: 20, dy: -30), activeSector: .ask) == .center)
        #expect(CommandWheelGeometry.hitTest(offset: CGVector(dx: 59, dy: 0), activeSector: .cloud) == .center)
    }

    @Test("Ring 1 maps all six 60-degree sectors cleanly including ±180° wrap-around")
    func ring1SixSectors() {
        let r = 100.0
        for sector in CommandWheelSector.allCases {
            let rad = sector.centerDegrees * .pi / 180.0
            let hit = CommandWheelGeometry.hitTest(
                offset: CGVector(dx: r * cos(rad), dy: r * sin(rad)),
                activeSector: nil
            )
            #expect(hit == .ring1(sector))
        }
        // Check exact ±180° boundary between Work (+120..+180) and Regents (-180..-120).
        #expect(CommandWheelGeometry.sector(forDegrees: 179.5) == .work)
        #expect(CommandWheelGeometry.sector(forDegrees: -179.5) == .regents)
        #expect(CommandWheelGeometry.sector(forDegrees: -180.0) == .regents)
        #expect(CommandWheelGeometry.sector(forDegrees: 180.0) == .regents)
    }

    @Test("Ring 2 preserves natural reading order for bottom (Private) and left (Work/Regents) arcs")
    func ring2ReadingOrder() {
        let r = 190.0
        // Private (+90°): 5 slices span 170° (+5° .. +175°), reversed so index 0 is bottom-left (+160°) and index 4 is bottom-right (+20°).
        let bottomLeft = CGVector(dx: r * cos(160 * .pi / 180), dy: r * sin(160 * .pi / 180))
        let bottomRight = CGVector(dx: r * cos(20 * .pi / 180), dy: r * sin(20 * .pi / 180))
        #expect(CommandWheelGeometry.hitTest(offset: bottomLeft, activeSector: .private, sliceCount: { _ in 5 }) == .ring2(.private, 0))
        #expect(CommandWheelGeometry.hitTest(offset: bottomRight, activeSector: .private, sliceCount: { _ in 5 }) == .ring2(.private, 4))

        // Ask (-90°): 4 slices span 136° (-158° .. -22°), non-reversed so index 0 is top-left (-145°) and index 3 is top-right (-35°).
        let topLeft = CGVector(dx: r * cos(-145 * .pi / 180), dy: r * sin(-145 * .pi / 180))
        let topRight = CGVector(dx: r * cos(-35 * .pi / 180), dy: r * sin(-35 * .pi / 180))
        #expect(CommandWheelGeometry.hitTest(offset: topLeft, activeSector: .ask, sliceCount: { _ in 4 }) == .ring2(.ask, 0))
        #expect(CommandWheelGeometry.hitTest(offset: topRight, activeSector: .ask, sliceCount: { _ in 4 }) == .ring2(.ask, 3))
    }

    @Test("Ring 2 hysteresis keeps active sector locked during outward diagonal flicks")
    func ring2Hysteresis() {
        // Angle +2° is normally Cloud (0..60°), but with activeSector == .private (+90°, 5 slices -> ±85° + 8° hysteresis),
        // delta is 88° <= 93°, so it stays locked on Private's rightmost slice (index 4).
        let r = 190.0
        let diagonal = CGVector(dx: r * cos(2 * .pi / 180), dy: r * sin(2 * .pi / 180))
        let hit = CommandWheelGeometry.hitTest(offset: diagonal, activeSector: .private, sliceCount: { _ in 5 })
        #expect(hit == .ring2(.private, 4))
    }

    @Test("Multi-monitor clamping keeps 504pt panel fully inside visibleFrame")
    func multiMonitorClamping() {
        let visible = CGRect(x: 1728, y: 0, width: 2560, height: 1415)
        let size = CGSize(width: CommandWheelGeometry.panelDiameter, height: CommandWheelGeometry.panelDiameter)
        let nearEdge = CGPoint(x: 1735, y: 1410)
        let origin = CommandWheelGeometry.clampedPanelOrigin(
            cursor: nearEdge,
            panelSize: size,
            visibleFrame: visible,
            margin: 12
        )
        #expect(origin.x >= visible.minX + 12)
        #expect(origin.y + size.height <= visible.maxY - 12)
    }

    @Test("All six sectors have unique mnemonics and wrap cleanly when stepped")
    func sectorSteppingAndMnemonics() {
        let mnemonics = Set(CommandWheelSector.allCases.map(\.keyboardMnemonic))
        #expect(mnemonics.count == CommandWheelSector.allCases.count)
        #expect(CommandWheelSector.ask.stepped(by: -1) == .regents)
        #expect(CommandWheelSector.regents.stepped(by: 1) == .ask)
        #expect(CommandWheelSector.regents.usesRegentsLogo == true)
        #expect(CommandWheelSector.work.usesRegentsLogo == false)
    }

    @Test("Snapshot covers Local, Cloud, Private, Work, and Regents apps and removes legacy Test Secret Block")
    func snapshotAppsSystemAndPosture() {
        let localSnap = CommandWheelSnapshot.build(
            CommandWheelContext(
                profile: .localOnly,
                localReady: true,
                connectedAppsCount: 2,
                appsPaused: true
            )
        )
        #expect(localSnap.hubTitle == "Local only")
        #expect(localSnap.hubTint == .green)
        #expect(localSnap.hubSubtitle.contains("Apps paused"))
        #expect(localSnap.findItem(.newCloudChat)?.isEnabled == false)
        #expect(localSnap.findItem(.profileLocalOnly)?.isActive == true)
        #expect(localSnap.findItem(.togglePauseApps)?.title == "Resume Apps")
        #expect(localSnap.findItem(.localModels)?.isActive == true)
        #expect(localSnap.findItem(.privateWallet)?.isEnabled == true)
        #expect(localSnap.findItem(.workOverview)?.isEnabled == true)
        #expect(localSnap.findItem(.regentsHome)?.isEnabled == true)
        // Legacy Test Secret Block must no longer exist anywhere in the wheel.
        let allTitles = CommandWheelSector.allCases.flatMap { localSnap.items[$0] ?? [] }.map(\.title)
        #expect(!allTitles.contains(where: { $0.localizedCaseInsensitiveContains("Test Secret") }))

        let offlineSnap = CommandWheelSnapshot.build(
            CommandWheelContext(
                profile: .privateCloud,
                offlineSessionEnforced: true,
                localReady: true,
                connectedAppsCount: 1,
                appsPaused: false,
                balanceSummary: "$9.50"
            )
        )
        #expect(offlineSnap.hubTitle == "Offline")
        #expect(offlineSnap.hubTint == .amber)
        #expect(!offlineSnap.hubSubtitle.contains("$9.50"))
        #expect(offlineSnap.findItem(.newCloudChat)?.isEnabled == false)
        #expect(offlineSnap.findItem(.profileAnonOnly)?.isEnabled == false)
        #expect(offlineSnap.findItem(.profileAllModes)?.isEnabled == false)
        #expect(offlineSnap.findItem(.profileLocalOnly)?.isActive == true)
    }

    @Test("Pinned Work and Regents apps surface first in their outer arcs and respect hidden sidebar spheres")
    func pinnedAppsAndHiddenSpheres() {
        let snap = CommandWheelSnapshot.build(
            CommandWheelContext(
                profile: .privateCloud,
                localReady: true,
                connectedAppsCount: 1,
                appsPaused: false,
                balanceSummary: "$3.72",
                privateVisible: false,
                pinnedSphereApps: ["work.poidh", "work.arkhai scm", "regents.techtree", "regents.defend"],
                darkbloomAvailable: true
            )
        )
        #expect(snap.hubSubtitle.contains("$3.72"))
        // Pinned Work apps (POIDH + Arkhai) appear immediately after All Work.
        let workIDs = (snap.items[.work] ?? []).map(\.id)
        #expect(workIDs.first == .workOverview)
        #expect(workIDs.contains(.workApp("poidh")))
        #expect(workIDs.contains(.workApp("arkhai")))
        #expect(workIDs.count == 5)
        #expect(snap.findItem(.workApp("poidh"))?.isActive == true)
        #expect(snap.findItem(.workApp("arkhai"))?.isActive == true)

        // Pinned Regents apps (Techtree + Defend) appear immediately after All Apps.
        let regentsIDs = (snap.items[.regents] ?? []).map(\.id)
        #expect(regentsIDs.first == .regentsHome)
        #expect(regentsIDs.contains(.regentsApp("techtree")))
        #expect(regentsIDs.contains(.regentsApp("defend")))
        #expect(regentsIDs.count == 5)
        #expect(snap.findItem(.regentsApp("techtree"))?.isActive == true)

        // Hidden Private sphere disables Private Wallet while keeping Security Posture & Scrub Clipboard usable.
        #expect(snap.findItem(.privateWallet)?.isEnabled == false)
        #expect(snap.findItem(.privateWallet)?.disabledReason == "Hidden in Sidebar")
        #expect(snap.findItem(.scrubClipboard)?.isEnabled == true)
        #expect(snap.findItem(.profileLocalOnly)?.isEnabled == true)
    }
}
