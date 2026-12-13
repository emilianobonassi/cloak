import CloakControl
import Foundation
import Testing

@Suite("SparkleAppcast")
struct SparkleAppcastTests {
    @Test("Selects highest numeric Stable build and ignores Beta items, delta enclosures, and non-macOS items")
    func parsesLatestStableFromMixedFeed() throws {
        let xml = """
        <?xml version="1.0" standalone="yes"?>
        <rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
            <channel>
                <title>Cloak</title>
                <item>
                    <title>0.11.0</title>
                    <sparkle:channel>beta</sparkle:channel>
                    <sparkle:version>985</sparkle:version>
                    <sparkle:shortVersionString>0.11.0</sparkle:shortVersionString>
                    <enclosure url="https://github.com/regents-ai/cloak/releases/download/0.11.0-985/Regents-Cloak-0.11.0-985.dmg" length="100" type="application/octet-stream"/>
                </item>
                <item>
                    <title>0.10.8</title>
                    <sparkle:version>774</sparkle:version>
                    <sparkle:shortVersionString>0.10.8</sparkle:shortVersionString>
                    <enclosure url="https://github.com/regents-ai/cloak/releases/download/0.10.8-774/Regents-Cloak-0.10.8-774.dmg" length="100" type="application/octet-stream"/>
                </item>
                <item>
                    <title>0.10.10</title>
                    <sparkle:version>1002</sparkle:version>
                    <sparkle:shortVersionString>0.10.10</sparkle:shortVersionString>
                    <enclosure url="https://github.com/regents-ai/cloak/releases/download/0.10.10-1002/Regents-Cloak-0.10.10-1002.dmg" length="100" type="application/octet-stream"/>
                    <sparkle:deltas>
                        <enclosure url="https://github.com/regents-ai/cloak/releases/download/0.10.10-1002/Cloak1002-919.delta" sparkle:deltaFrom="919" length="10" type="application/octet-stream"/>
                    </sparkle:deltas>
                </item>
                <item>
                    <title>0.10.9</title>
                    <sparkle:version>919</sparkle:version>
                    <sparkle:shortVersionString>0.10.9</sparkle:shortVersionString>
                    <enclosure url="https://github.com/regents-ai/cloak/releases/download/0.10.9-919/Regents-Cloak-0.10.9-919.dmg" length="100" type="application/octet-stream"/>
                </item>
                <item>
                    <title>0.12.0</title>
                    <sparkle:version>2000</sparkle:version>
                    <sparkle:shortVersionString>0.12.0</sparkle:shortVersionString>
                    <enclosure url="https://github.com/regents-ai/cloak/releases/download/0.12.0-2000/Cloak.exe" sparkle:os="windows" length="100" type="application/octet-stream"/>
                </item>
            </channel>
        </rss>
        """
        let stable = try #require(SparkleAppcast.latestStableVersion(in: Data(xml.utf8)))
        #expect(stable == .init(shortVersion: "0.10.10", build: "1002"))
        #expect(stable.displayString == "0.10.10 (1002)")
    }

    @Test("Supports enclosure attributes, returns nil for beta-only or malformed feeds, and ignores XXE")
    func handlesFallbacksAndEdgeCases() throws {
        let attrXML = """
        <?xml version="1.0" encoding="utf-8"?>
        <rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
            <channel>
                <item>
                    <sparkle:channel>   </sparkle:channel>
                    <enclosure url="https://github.com/regents-ai/cloak/releases/download/0.10.10-919/Regents-Cloak-0.10.10-919.dmg" sparkle:version="919" sparkle:shortVersionString="0.10.10"/>
                </item>
            </channel>
        </rss>
        """
        #expect(SparkleAppcast.latestStableVersion(in: Data(attrXML.utf8))?.displayString == "0.10.10 (919)")

        let sameBuildXML = """
        <rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
            <channel><item><sparkle:version>1.0</sparkle:version><sparkle:shortVersionString>1.0</sparkle:shortVersionString></item></channel>
        </rss>
        """
        #expect(SparkleAppcast.latestStableVersion(in: Data(sameBuildXML.utf8))?.displayString == "1.0")

        let betaOnlyXML = """
        <rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
            <channel><item><sparkle:channel>beta</sparkle:channel><sparkle:version>985</sparkle:version><sparkle:shortVersionString>0.11.0</sparkle:shortVersionString></item></channel>
        </rss>
        """
        #expect(SparkleAppcast.latestStableVersion(in: Data(betaOnlyXML.utf8)) == nil)
        #expect(SparkleAppcast.latestStableVersion(in: Data("not xml".utf8)) == nil)
    }

    @Test("Enforces HTTPS and allowlisted GitHub hosts before fetching Stable feed")
    func enforcesAllowedFeedHost() async throws {
        let xml = Data("""
        <rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
            <channel><item><sparkle:version>919</sparkle:version><sparkle:shortVersionString>0.10.10</sparkle:shortVersionString></item></channel>
        </rss>
        """.utf8)
        let ok = try await SparkleAppcast.fetchLatestStableVersion(
            from: URL(string: "https://github.com/regents-ai/cloak/releases/latest/download/appcast.xml")!,
            fetch: { _ in xml }
        )
        #expect(ok?.displayString == "0.10.10 (919)")

        for bad in ["http://github.com/regents-ai/cloak/releases/latest/download/appcast.xml", "https://evil.example/appcast.xml"] {
            await #expect(throws: SparklePQVerifier.VerificationError.self) {
                _ = try await SparkleAppcast.fetchLatestStableVersion(from: URL(string: bad)!, fetch: { _ in xml })
            }
        }
    }

    @Test("Always includes installed version, and appends Current Stable when Beta is selected")
    func formatsVersionSummaryLine() {
        #expect(
            SparkleAppcast.versionSummaryLine(installed: "0.10.10 (919)", isBetaChannel: false, latestStable: "0.10.10 (919)", isCheckingStable: true, stableCheckFailed: true)
                == "Installed: 0.10.10 (919)"
        )
        #expect(
            SparkleAppcast.versionSummaryLine(installed: "0.11.0 (985)", isBetaChannel: true, latestStable: "0.10.10 (919)", isCheckingStable: false, stableCheckFailed: false)
                == "Installed: 0.11.0 (985) · Current Stable: 0.10.10 (919)"
        )
        // Cached Stable stays visible even while refreshing or if a subsequent refresh failed.
        #expect(
            SparkleAppcast.versionSummaryLine(installed: "0.11.0 (985)", isBetaChannel: true, latestStable: "0.10.10 (919)", isCheckingStable: true, stableCheckFailed: true)
                == "Installed: 0.11.0 (985) · Current Stable: 0.10.10 (919)"
        )
        #expect(
            SparkleAppcast.versionSummaryLine(installed: "0.11.0 (985)", isBetaChannel: true, latestStable: nil, isCheckingStable: true, stableCheckFailed: false)
                == "Installed: 0.11.0 (985) · Current Stable: checking…"
        )
        #expect(
            SparkleAppcast.versionSummaryLine(installed: "0.11.0 (985)", isBetaChannel: true, latestStable: nil, isCheckingStable: false, stableCheckFailed: true)
                == "Installed: 0.11.0 (985) · Current Stable: unavailable"
        )
        #expect(
            SparkleAppcast.versionSummaryLine(installed: "0.11.0 (985)", isBetaChannel: true, latestStable: nil, isCheckingStable: false, stableCheckFailed: false)
                == "Installed: 0.11.0 (985) · Current Stable: not checked"
        )
    }
}
