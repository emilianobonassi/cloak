import CloakControl
import Foundation
import Testing

@Suite("Arkhai SCM State Machines")
struct ArkhaiTests {
    private static let now = ISO8601DateFormatter().date(from: "2026-12-13T12:00:00Z")!

    @Test("Decode, length, and edit state transitions preserve invariants and fail closed")
    func storageAndEditTransitions() throws {
        #expect(ArkhaiDraft.decodeValidated(nil) == .empty)
        for bad in [Data("{bad".utf8), Data("null".utf8)] {
            #expect(ArkhaiDraft.decodeValidated(bad) == .corrupt)
        }
        var outOfRange = ArkhaiDraft()
        outOfRange.review = 4
        #expect(ArkhaiDraft.decodeValidated(try JSONEncoder().encode(outOfRange)) == .corrupt)

        var longField = ArkhaiDraft()
        longField.hours = String(repeating: "1", count: 17)
        #expect(ArkhaiDraft.decodeValidated(try JSONEncoder().encode(longField)) == .corrupt)

        // Pure tab browsing does not mark an empty draft as user content.
        var tabOnly = ArkhaiDraft()
        tabOnly.tab = .sell
        #expect(!tabOnly.hasUserContent)

        // Paste >4096 B and numeric field >16 UTF-8 bytes reject cleanly without clearing review.
        let base = ArkhaiDraft(
            count: "1",
            hours: "2",
            ceiling: "10.00",
            quotes: "A | H200 | 1 | 2 | USD | 3 | 0 | 2027-01-01T00:00Z",
            review: 1
        )
        var overPaste = base
        overPaste.quotes = String(repeating: "x", count: 4097)
        #expect(base.applyingEdit(overPaste) == .rejectedPaste)

        var overUtf8 = base
        overUtf8.hours = "一二三四五六" // 6 chars = 18 UTF-8 bytes
        #expect(base.applyingEdit(overUtf8) == .rejectedField)

        // Editing Sell fields preserves review; editing Market terms clears review.
        var sellEdit = base
        sellEdit.floor = "4.50"
        #expect(base.applyingEdit(sellEdit) == .saved(sellEdit, reviewCleared: false))

        var marketEdit = base
        marketEdit.hours = "3"
        var cleared = marketEdit
        cleared.review = nil
        #expect(base.applyingEdit(marketEdit) == .saved(cleared, reviewCleared: true))
    }

    @Test("Quote comparison enforces BOM trim, NFC dedup, expiry schedule, overflow guard, and sanitized brief")
    func compareExpiryReviewAndBrief() throws {
        let base = ArkhaiDraft(gpu: .H200, count: " 2 ", hours: "\u{FEFF}4 ", ceiling: " 50.00 ")
        #expect(base.requestIssue == nil)
        #expect(ArkhaiDraft(floor: "99999999.99", sellHours: "9999").gross == ArkhaiDraft.usd(99_989_999_990_001))
        #expect(ArkhaiDraft.grouped(9999) == "9,999")

        // >3 rows returns sentinel id=0 without comparing any row.
        let four = (1...4)
            .map { "V\($0) | H200 | 2 | 4 | USD | 5 | 0 | 2027-01-01T00:00Z" }
            .joined(separator: "\n")
        let res4 = ArkhaiDraft(gpu: .H200, count: "2", hours: "4", ceiling: "50", quotes: four).compare(at: Self.now)
        #expect(res4.count == 1)
        #expect(res4[0].id == 0)
        #expect(res4[0].reason?.contains("up to three") == true)

        // BOM trim + NFC duplicate + bidi/control + Feb 30 + exact expiry boundary.
        let bad = [
            "\u{FEFF}Bad\u{202E}Ref | H200 | 2 | 4 | USD | 5 | 0 | 2027-01-01T00:00Z",
            "Feb30 | H200 | 2 | 4 | USD | 5 | 0 | 2026-02-30T00:00Z",
            "Expired | H200 | 2 | 4 | USD | 5 | 0 | 2026-12-13T12:00Z",
        ].joined(separator: "\n")
        let resBad = ArkhaiDraft(gpu: .H200, count: "2", hours: "4", ceiling: "50", quotes: bad).compare(at: Self.now)
        #expect(resBad.allSatisfy { $0.reason != nil })
        #expect(resBad[1].reason?.contains("UTC expiry") == true)
        #expect(resBad[2].reason?.contains("Expired") == true)

        let mixed = [
            "Cafe\u{0301} | H200 | 2 | 4 | USD | 10 | 0 | 2026-12-13T12:05Z",
            "Caf\u{00E9} | H200 | 2 | 4 | USD | 8 | 0 | 2026-12-13T12:05Z",
            "\u{FEFF}SecretSeller | H200 | 2 | 4 | USD | 10.00 | 5.00 | 2026-12-13T12:01Z",
        ].joined(separator: "\n")
        var draft = base
        draft.quotes = mixed
        let rows = draft.compare(at: Self.now)
        #expect(rows[0].reference == "SecretSeller")
        #expect(rows[0].total == 4500)
        #expect(rows[0].reason == nil)
        #expect(rows[1].reason == "Duplicate reference.")
        #expect(rows[2].reason == "Duplicate reference.")
        #expect(draft.nextExpiry(after: Self.now) == ISO8601DateFormatter().date(from: "2026-12-13T12:01:00Z"))

        // Review selection, exact expiry invalidation, orphaned review, and brief verification.
        let selected = try #require(draft.selectReview(3, at: Self.now))
        #expect(selected.review == 3)
        #expect(selected.tab == .deals)
        #expect(selected.reviewState(in: rows) == .active(rows[0]))

        let atExpiry = ISO8601DateFormatter().date(from: "2026-12-13T12:01:00Z")!
        #expect(draft.selectReview(3, at: atExpiry) == nil)

        let brief = try #require(selected.brief(rows))
        #expect(brief.contains("Row 3 (under review) · \(ArkhaiDraft.usd(4500)) total"))
        #expect(!brief.contains("SecretSeller"))
        #expect(selected.verifiedBrief(displayed: brief, at: Self.now) == brief)
        #expect(selected.verifiedBrief(displayed: brief, at: atExpiry) == nil)
        #expect(ArkhaiDraft(review: 2).reviewState(in: []) == .orphaned(2))

        // CloakReturnLink preserves localWorkTabRaw across Work -> Chat -> Back.
        var nav = CloakNavigationState(sphere: .localWork)
        nav.openChat(returnTo: CloakReturnLink(sphere: .localWork, localWorkTabRaw: "Arkhai SCM", label: "Arkhai SCM"))
        #expect(nav.followReturnLink()?.localWorkTabRaw == "Arkhai SCM")
    }

    @Test("Break-UI worst-case dataset handles unbreakable emails, RTL+ZWJ+diacritics, XSS literals, max USD, and 1-char refs")
    func breakUIWorstCaseDatasetInvariants() throws {
        let worstQuotes = [
            "bartholomew.fitzgerald@northwind-industries-holdings.example.com | H200 | 999 | 9999 | USD | 9999.99 | 10000.00 | 2028-02-29T23:59Z",
            "نور الهدى · 👩🏽‍💻 Priya · Đặng Thị Ngọc Hân <script>alert(1)</script> | H200 | 999 | 9999 | USD | 99999999.99 | 99999999.99 | 2028-12-31T23:59Z",
            "J | H200 | 999 | 9999 | USD | 1.00 | 0 | 2025-12-31T23:59Z",
        ].joined(separator: "\n")
        let worst = ArkhaiDraft(
            count: "999",
            hours: "9999",
            ceiling: "99999999.99",
            quotes: worstQuotes,
            review: 1,
            floor: "99999999.99",
            sellHours: "9999"
        )
        #expect(worst.validLength)
        let rows = worst.compare(at: Self.now)
        #expect(rows.count == 3)
        #expect(rows[0].id == 1 && rows[0].reason == nil && rows[0].total == 9_999_990_001)
        #expect(rows[1].id == 2 && rows[1].reason == "Over budget." && rows[1].total == 99_999_999_990_000)
        #expect(rows[2].id == 3 && rows[2].reason == "Expired. Get a fresh quote.")
        let brief = try #require(worst.brief(rows))
        #expect(!brief.contains("bartholomew"))
        #expect(!brief.contains("<script>"))
        #expect(brief.contains("9,999 h"))
    }
}
