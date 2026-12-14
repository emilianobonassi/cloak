import AppKit
import CloakChat
import SwiftUI

struct AnswerText: View {
    let text: String; @State private var memo = Memo()
    var body: some View {
        SegmentsView(segments: memo.segments(text))
            .padding(.vertical, 2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .textSelection(.enabled)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Answer")
    }
    private static let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace, failurePolicy: .returnPartiallyParsedIfPossible)
    private static let markdownSpecials = CharacterSet(charactersIn: "*_`[~\\<")
    fileprivate static func spans(_ markdown: String) -> AttributedString {
        guard markdown.contains("$") || markdown.contains("\\(") else { return markdownSpans(markdown) }
        var result = AttributedString()
        for part in LatexMath.splitInline(markdown) {
            switch part { case .markdown(let chunk): result.append(markdownSpans(chunk)); case .math(let latex, _): result.append(inlineMathSpans(latex)) }
        }
        return result
    }
    private static func markdownSpans(_ markdown: String) -> AttributedString {
        guard markdown.rangeOfCharacter(from: markdownSpecials) != nil else { return AttributedString(markdown) }
        let parsed = (try? AttributedString(markdown: markdown, options: options)) ?? AttributedString(markdown)
        var spans = AttributedString()
        for (link, image, range) in parsed.runs[\.link, \.imageURL] {
            let hasURL = (link ?? image) != nil
            for run in parsed[range].runs {
                var piece = AttributedString(parsed[run.range])
                piece.link = nil
                piece.imageURL = nil
                if run.inlinePresentationIntent?.contains(.code) == true {
                    piece.swiftUI.font = .system(size: 13, design: .monospaced)
                    piece.swiftUI.backgroundColor = Color.primary.opacity(0.09)
                }
                if hasURL {
                    piece.swiftUI.underlineStyle = .single
                }
                spans.append(piece)
            }
            if let url = link ?? image {
                let words = String(parsed[range].characters), address = url.absoluteString; guard words != address else { continue }
                var shown = AttributedString(words.isEmpty ? address : " (\(address))"); shown.swiftUI.foregroundColor = .secondary; spans.append(shown)
            }
        }
        return spans
    }
    private static func inlineMathSpans(_ latex: String) -> AttributedString {
        let runs = LatexMath.inlineRuns(latex); guard !runs.isEmpty else { return AttributedString(latex) }
        if runs.count == 1, runs[0].text == latex, !runs[0].italic, !runs[0].bold, !runs[0].monospaced, runs[0].role == .normal { return AttributedString(latex) }
        var out = AttributedString(); let scale = NSFont.preferredFont(forTextStyle: .body).pointSize / 13
        for run in runs {
            var piece = AttributedString(run.text); let size: CGFloat = (run.role == .normal ? 14 : 10) * scale
            var font: Font = run.monospaced ? .system(size: size * 0.92, design: .monospaced) : .system(size: size, weight: run.bold ? .semibold : .regular, design: .serif)
            if run.italic && !run.monospaced { font = font.italic() }
            piece.swiftUI.font = font
            if run.role == .sub { piece.swiftUI.baselineOffset = -3 } else if run.role == .sup { piece.swiftUI.baselineOffset = 4.5 }
            out.append(piece)
        }
        return out
    }
    fileprivate static func buildSegments(_ blocks: [Markdown.Block<AttributedString>]) -> [Segment] {
        var result: [Segment] = [], pendingProse = AttributedString()
        func appendBreak() { if !pendingProse.characters.isEmpty { pendingProse.append(AttributedString("\n\n")) } }
        func flushProse() { guard !pendingProse.characters.isEmpty else { return }; result.append(.prose(pendingProse)); pendingProse = AttributedString() }
        for block in blocks {
            switch block {
            case .paragraph(let text): appendBreak(); pendingProse.append(text)
            case .heading(let level, let text):
                flushProse()
                result.append(.heading(level: level, text: text))
            case .list(let items):
                appendBreak()
                for (index, item) in items.enumerated() {
                    if index > 0 { pendingProse.append(AttributedString("\n")) }
                    let indent = String(repeating: "    ", count: max(0, item.depth)), marker = item.number.map { "\($0). " } ?? (item.depth == 0 ? "• " : "◦ ")
                    var prefix = AttributedString(indent + marker); prefix.swiftUI.foregroundColor = .secondary; pendingProse.append(prefix); pendingProse.append(item.text)
                }
            case .code(let code): flushProse(); result.append(.code(code))
            case .math(let latex): flushProse(); result.append(.math(latex))
            case .quote(let inner): flushProse(); result.append(.quote(buildSegments(inner)))
            case .rule: flushProse(); result.append(.rule)
            case .table(let header, let rows): flushProse(); result.append(.table(header: header, rows: rows))
            }
        }
        flushProse(); return result
    }
    @MainActor private enum GlobalCache {
        private static var store: [String: [Segment]] = [:]
        static func get(_ text: String) -> [Segment]? { store[text] }
        static func put(_ text: String, segments: [Segment]) { if store.count >= 256 { store.removeAll(keepingCapacity: true) }; store[text] = segments }
    }
    @MainActor private final class Memo {
        private var text: String?; private var cached: [Segment] = []; private var frozenPrefix = ""; private var frozenUTF8Count = 0; private var frozenSegments: [Segment] = []
        func segments(_ text: String) -> [Segment] {
            if text == self.text { return cached }
            if let hit = GlobalCache.get(text) { self.text = text; self.cached = hit; self.frozenPrefix = ""; self.frozenUTF8Count = 0; self.frozenSegments = []; return hit }
            if let prev = self.text, text.utf8.count > prev.utf8.count, text.utf8.starts(with: prev.utf8) {
                if frozenUTF8Count > 0, text.utf8.starts(with: frozenPrefix.utf8), let start = text.utf8.index(text.utf8.startIndex, offsetBy: frozenUTF8Count, limitedBy: text.utf8.endIndex) {
                    let tail = String(text[start...])
                    if let split = Self.safeParagraphSplit(in: tail) {
                        let newlyFrozen = String(tail[..<split]); frozenSegments.append(contentsOf: Self.parse(newlyFrozen)); frozenPrefix.append(newlyFrozen); frozenUTF8Count += newlyFrozen.utf8.count
                        cached = frozenSegments + Self.parse(String(tail[split...]))
                    } else { cached = frozenSegments + Self.parse(tail) }
                    self.text = text; return cached
                } else if let split = Self.safeParagraphSplit(in: text) {
                    frozenPrefix = String(text[..<split]); frozenUTF8Count = frozenPrefix.utf8.count; frozenSegments = Self.parse(frozenPrefix); cached = frozenSegments + Self.parse(String(text[split...]))
                    self.text = text; return cached
                }
            }
            let parsed = Self.parse(text); self.text = text; self.cached = parsed; self.frozenPrefix = ""; self.frozenUTF8Count = 0; self.frozenSegments = []
            GlobalCache.put(text, segments: parsed); return parsed
        }
        private static func parse(_ raw: String) -> [Segment] { guard !raw.isEmpty else { return [] }; return AnswerText.buildSegments(Markdown.blocks(raw).map { $0.map(AnswerText.spans) }) }
        private static func safeParagraphSplit(in text: String) -> String.Index? {
            var fenceChar: Character? = nil, fenceLen = 0, inDollarMath = false, inBracketMath = false, mathEnvDepth = 0
            var lastSafeSplit: String.Index? = nil, lineStart = text.startIndex
            while lineStart < text.endIndex {
                let lineEnd = text[lineStart...].firstIndex(of: "\n") ?? text.endIndex, line = text[lineStart..<lineEnd].trimmingCharacters(in: .whitespaces)
                if let fc = fenceChar {
                    if line.allSatisfy({ $0 == fc }), line.count >= fenceLen { fenceChar = nil; fenceLen = 0 }
                } else if let first = line.first, first == "`" || first == "~", line.prefix(while: { $0 == first }).count >= 3 {
                    let run = line.prefix(while: { $0 == first }).count
                    if first == "~" || !line.dropFirst(run).contains("`") { fenceChar = first; fenceLen = run }
                } else if line == "$$" { inDollarMath.toggle() }
                else if !inDollarMath, line == "\\[" { inBracketMath = true }
                else if !inDollarMath, inBracketMath, line == "\\]" { inBracketMath = false }
                else if !inDollarMath, !inBracketMath {
                    if line.hasPrefix("\\begin{"), !line.contains("\\end{") { mathEnvDepth += 1 }
                    else if mathEnvDepth > 0, line.hasPrefix("\\end{") { mathEnvDepth -= 1 }
                    else if mathEnvDepth == 0, line.isEmpty, lineEnd < text.endIndex {
                        let nextStart = text.index(after: lineEnd); if nextStart < text.endIndex { lastSafeSplit = nextStart }
                    }
                }
                if lineEnd == text.endIndex { break }; lineStart = text.index(after: lineEnd)
            }
            return lastSafeSplit
        }
    }
}

private enum Segment {
    case prose(AttributedString)
    case heading(level: Int, text: AttributedString)
    case code(String)
    case math(String)
    case quote([Segment])
    case rule
    case table(header: [AttributedString], rows: [[AttributedString]])
}

private struct SegmentsView: View {
    let segments: [Segment]

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            ForEach(segments.indices, id: \.self) { index in
                SegmentView(segment: segments[index], isFirst: index == 0)
            }
        }
    }
}

private struct SegmentView: View {
    let segment: Segment
    var isFirst = false
    @ScaledMetric(relativeTo: .body) private var bodySize: CGFloat = 14.5

    var body: some View {
        switch segment {
        case .prose(let text):
            Text(text)
                .font(.system(size: bodySize))
                .foregroundStyle(.primary.opacity(0.92))
                .lineSpacing(5.5)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        case .heading(let level, let text):
            let headingSize: CGFloat = switch level {
            case 1: bodySize + 5.5
            case 2: bodySize + 3.0
            default: bodySize + 1.0
            }
            Text(text)
                .font(.system(size: headingSize, weight: .semibold))
                .tracking(level <= 2 ? -0.25 : -0.1)
                .foregroundStyle(.primary)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, isFirst ? 0 : (level <= 2 ? 12 : 6))
                .padding(.bottom, -4)
        case .code(let code):
            CodeBlock(code: code)
        case .math(let latex):
            MathBlock(latex: latex)
        case .quote(let inner):
            SegmentsView(segments: inner)
                .foregroundStyle(.secondary)
                .padding(.leading, 14)
                .overlay(alignment: .leading) {
                    RoundedRectangle(cornerRadius: 1.5)
                        .fill(Color.primary.opacity(0.20))
                        .frame(width: 2.5)
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Quote")
        case .rule:
            Rectangle()
                .fill(Color.primary.opacity(0.10))
                .frame(height: 1)
                .padding(.vertical, 6)
                .accessibilityHidden(true)
        case .table(let header, let rows):
            TableBlock(header: header, rows: rows)
        }
    }
}

struct FloatingCopyPill: View {
    let text, label, copiedTip: String; let hovering: Bool; var idleOpacity: Double = 0.28
    @State private var copied = false; @State private var resetTask: Task<Void, Never>?; @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var body: some View {
        Button {
            Clipboard.copy(text); copied = true; resetTask?.cancel()
            resetTask = Task { try? await Task.sleep(for: .milliseconds(1500)); guard !Task.isCancelled else { return }; copied = false }
        } label: {
            HStack(spacing: 4) {
                Image(systemName: copied ? "checkmark" : "doc.on.doc").font(.caption2.weight(.semibold)).foregroundStyle(copied ? .green : .secondary).contentTransition(reduceMotion ? .identity : .symbolEffect(.replace))
                if copied { Text("Copied").font(.caption2.weight(.medium)).foregroundStyle(.green) }
            }.padding(.horizontal, 7).padding(.vertical, 4).background(.regularMaterial, in: Capsule()).overlay(Capsule().strokeBorder(Color.primary.opacity(0.10), lineWidth: 0.75)).contentShape(.capsule)
        }.buttonStyle(.plain).padding(6).opacity(hovering || copied ? 1 : idleOpacity).animation(reduceMotion ? nil : .easeOut(duration: 0.14), value: hovering).animation(reduceMotion ? nil : .snappy(duration: 0.18), value: copied).tip(copied ? copiedTip : label).accessibilityLabel(label).onDisappear { resetTask?.cancel() }
    }
}

private struct CodeBlock: View {
    let code: String
    @State private var hovering = false

    var body: some View {
        ZStack(alignment: .topTrailing) {
            ScrollView(.horizontal) {
                Text(verbatim: code)
                    .font(.system(size: 13, design: .monospaced))
                    .lineSpacing(3)
                    .fixedSize()
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                    .padding(.trailing, 34)
            }
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .frame(maxWidth: .infinity, alignment: .leading)
            FloatingCopyPill(text: code, label: "Copy code", copiedTip: "Copied", hovering: hovering)
        }
        .background(Color.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
        .onHover { hovering = $0 }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Code")
    }
}

/// Editorial borderless table with clean horizontal hairline rules matching modern chat prose.
private struct TableBlock: View {
    let header: [AttributedString]
    let rows: [[AttributedString]]
    @ScaledMetric(relativeTo: .body) private var cellSize: CGFloat = 14

    private var isWideTable: Bool { header.count > 4 }

    var body: some View {
        Group {
            if isWideTable {
                ScrollView(.horizontal, showsIndicators: true) {
                    tableGrid(wide: true)
                }
                .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            } else {
                tableGrid(wide: false)
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Table")
    }

    private func tableGrid(wide: Bool) -> some View {
        Grid(alignment: .topLeading, horizontalSpacing: 24, verticalSpacing: 0) {
            GridRow {
                ForEach(header.indices, id: \.self) { col in
                    headerCell(header[col], wide: wide)
                }
            }
            Rectangle()
                .fill(Color.primary.opacity(0.14))
                .frame(height: 1)
                .gridCellUnsizedAxes(.horizontal)
            ForEach(rows.indices, id: \.self) { row in
                if row > 0 {
                    Rectangle()
                        .fill(Color.primary.opacity(0.07))
                        .frame(height: 0.75)
                        .gridCellUnsizedAxes(.horizontal)
                }
                GridRow {
                    ForEach(rows[row].indices, id: \.self) { col in
                        bodyCell(rows[row][col], wide: wide)
                    }
                }
            }
        }
        .frame(maxWidth: wide ? nil : .infinity, alignment: .leading)
    }

    private func headerCell(_ text: AttributedString, wide: Bool) -> some View {
        Text(text)
            .font(.system(size: cellSize - 0.5, weight: .semibold))
            .foregroundStyle(.primary)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: wide ? 280 : .infinity, alignment: .leading)
            .padding(.vertical, 10)
    }

    private func bodyCell(_ text: AttributedString, wide: Bool) -> some View {
        Text(text)
            .font(.system(size: cellSize))
            .foregroundStyle(.primary.opacity(0.90))
            .lineSpacing(3)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: wide ? 280 : .infinity, alignment: .leading)
            .padding(.vertical, 11)
    }
}
