import Foundation

public enum Ether {
    private static let numberFormat = Decimal.FormatStyle.number.precision(.fractionLength(0...6))

    public static func text(wei: String) -> String? {
        guard let wei = Decimal(string: wei, locale: Locale(identifier: "en_US_POSIX")) else { return nil }
        return text(Decimal(sign: .plus, exponent: -18, significand: wei))
    }

    public static func text(gwei: UInt64) -> String {
        text(Decimal(sign: .plus, exponent: -9, significand: Decimal(gwei)))
    }

    public static func exact(wei: String) -> String? {
        guard wei.wholeMatch(of: /[0-9]+/) != nil else { return nil }
        let digits = String(repeating: "0", count: max(0, 19 - wei.count)) + wei
        let whole = digits.dropLast(18).drop { $0 == "0" }
        let fraction = String(digits.suffix(18)).replacing(/0+$/, with: "")
        return (whole.isEmpty ? "0" : String(whole)) + (fraction.isEmpty ? "" : "." + fraction)
    }

    public static func wei(eth typed: String) -> String? {
        guard let match = typed.wholeMatch(of: /([0-9]*)(?:\.([0-9]{0,18}))?/) else { return nil }
        let fraction = String(match.2 ?? "")
        let digits = (match.1 + fraction + String(repeating: "0", count: 18 - fraction.count)).drop { $0 == "0" }
        return digits.isEmpty ? nil : String(digits)
    }

    public static func text(_ eth: Decimal, up: Bool = false) -> String {
        "\(eth.formatted(up ? numberFormat.rounded(rule: .up) : numberFormat)) ETH"
    }
}
