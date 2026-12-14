import CloakControl
import Foundation
import Testing

@Suite("Tour Route Stories")
struct TourViewStoriesTests {
    private static let forbiddenDevPreviewTokens = [
        "seal",
        "zama",
        "aztec",
        "tacit",
        "starfish",
    ]

    @Test("Live route catalog covers all 19 routes with unique IDs and targets")
    func coversAllLiveRoutesUniquely() {
        let examples = TourRouteExample.liveExamples
        #expect(!examples.isEmpty)
        #expect(examples.count == 19)
        #expect(examples.count == TourRouteTarget.allCases.count)

        let ids = Set(examples.map(\.id))
        #expect(ids.count == examples.count, "Every TourRouteExample must have a unique id")

        let targets = Set(examples.map(\.target))
        #expect(targets == Set(TourRouteTarget.allCases), "Every TourRouteTarget must map 1:1 to a live example")
    }

    @Test("All 6 spheres are represented and filtered helpers match order")
    func allSixSpheresRepresented() {
        let spheres = TourRouteSphere.allCases
        #expect(spheres.count == 6)

        var totalAcrossSpheres = 0
        for sphere in spheres {
            #expect(!sphere.title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            #expect(!sphere.symbol.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

            let filtered = TourRouteExample.examples(in: sphere)
            #expect(!filtered.isEmpty, "Sphere \(sphere.rawValue) must include at least one live route example")
            #expect(filtered.allSatisfy { $0.sphere == sphere })
            totalAcrossSpheres += filtered.count
        }
        #expect(totalAcrossSpheres == TourRouteExample.liveExamples.count)
    }

    @Test("Every card meets human-first copy, title length, demo steps, and CTA invariants")
    func humanFirstCopyAndCtaInvariants() {
        for example in TourRouteExample.liveExamples {
            let trimmedID = example.id.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedRoute = example.routeLabel.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedShort = example.shortLabel.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedSymbol = example.symbol.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedTitle = example.title.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedStory = example.story.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedHonesty = example.honestyNote.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedCTA = example.ctaLabel.trimmingCharacters(in: .whitespacesAndNewlines)

            #expect(!trimmedID.isEmpty)
            #expect(!trimmedRoute.isEmpty)
            #expect(trimmedRoute.contains(" → "), "Route label should show sphere → route: \(trimmedRoute)")
            #expect(!trimmedShort.isEmpty)
            #expect(!trimmedSymbol.isEmpty)
            #expect(!trimmedTitle.isEmpty)
            #expect(trimmedTitle.count <= 60, "Title exceeds 60 chars (\(trimmedTitle.count)): \(trimmedTitle)")

            #expect(!trimmedStory.isEmpty)
            let sentenceCount = trimmedStory.split(separator: ".").filter {
                !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            }.count
            #expect(sentenceCount >= 2, "Story for \(example.id) should have at least 2 calm sentences")

            #expect(example.demoSteps.count == 3, "Expected 3 live demo steps for \(example.id)")
            for step in example.demoSteps {
                #expect(!step.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }

            #expect(!trimmedHonesty.isEmpty)
            #expect(!trimmedCTA.isEmpty)
            #expect(trimmedCTA.hasPrefix("Open "), "CTA must be verb-first 'Open …' for \(example.id): \(trimmedCTA)")
        }
    }

    @Test("Default production Tour contains zero dev-gated preview strings")
    func zeroDevPreviewLeaksInDefaultProductionTour() {
        for example in TourRouteExample.liveExamples {
            let corpus = (
                [
                    example.id,
                    example.routeLabel,
                    example.shortLabel,
                    example.symbol,
                    example.title,
                    example.story,
                    example.honestyNote,
                    example.ctaLabel,
                ] + example.demoSteps
            ).joined(separator: "\n").lowercased()

            for forbidden in Self.forbiddenDevPreviewTokens {
                #expect(
                    !corpus.contains(forbidden),
                    "Default production Tour card '\(example.id)' leaked forbidden dev-preview token '\(forbidden)'"
                )
            }
        }
    }

    @Test("Every card carries a concrete 4-state honesty note")
    func fourStateHonestyInvariants() {
        let boundarySignals = [
            ";",
            "only",
            "not",
            "never",
            "unaudited",
            "follows",
            "beta",
            "macOS",
            "Windows",
            "local",
            "blocked",
            "unverified",
        ]
        for example in TourRouteExample.liveExamples {
            let note = example.honestyNote
            #expect(note.contains("Live"), "Honesty note for \(example.id) should state live status explicitly")
            #expect(note.contains("0.11.0-1188"), "Honesty note for \(example.id) should anchor 0.11.0-1188 Mac Beta")
            let lowered = note.lowercased()
            let hasBoundary = boundarySignals.contains { lowered.contains($0.lowercased()) }
            #expect(hasBoundary, "Honesty note for \(example.id) should include a concrete scope or parity caveat")
        }
    }

    @Test("Target-to-sphere mapping matches Cloak desktop navigation structure")
    func targetSphereMappingsAreValid() {
        let expectedSphere: [TourRouteTarget: TourRouteSphere] = [
            .appsAgentHome: .apps,
            .localModels: .local,
            .localSwarm: .local,
            .localSecretsAndSSH: .local,
            .cloudPrivacyShield: .cloud,
            .cloudWallets: .cloud,
            .walletsAllowances: .cloud,
            .privatePrivacyPools: .privateFunds,
            .workBio: .work,
            .workTaskmarket: .work,
            .workYukon: .work,
            .workArkhaiSCM: .work,
            .workPOIDH: .work,
            .workIMD: .work,
            .workAntseed: .work,
            .workMalibu: .work,
            .workPearl: .work,
            .workDarkbloom: .work,
            .regentsToday: .regents,
        ]

        #expect(expectedSphere.count == TourRouteTarget.allCases.count)
        for example in TourRouteExample.liveExamples {
            #expect(
                expectedSphere[example.target] == example.sphere,
                "Target \(example.target.rawValue) mapped to unexpected sphere \(example.sphere.rawValue)"
            )
        }
    }
}
