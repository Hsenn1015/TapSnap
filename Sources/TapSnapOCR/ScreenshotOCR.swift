import CoreGraphics
import Foundation
import Vision

/// OCR and pin selection use the same pixels and the same winning Vision candidate.
package struct ScreenshotOCR {
    package struct Line {
        let candidate: VNRecognizedText
        let transform: CGAffineTransform
        package let normalizedBounds: CGRect
        package var text: String { candidate.string }
        var confidence: Float { candidate.confidence }

        package func bounds(for range: Range<String.Index>) -> CGRect? {
            guard let box = try? candidate.boundingBox(for: range)?.boundingBox else { return nil }
            return box.applying(transform)
        }

        func matches(_ other: Line, allowFragment: Bool = false) -> Bool {
            let a = normalizedBounds, b = other.normalizedBounds
            let overlap = a.intersection(b)
            let span = allowFragment ? min(a.width, b.width) : max(a.width, b.width)
            return overlap.width > span * 0.85 && overlap.height > min(a.height, b.height) * 0.6
        }
    }

    let image: CGImage
    let languages: [String]
    let automatic: Bool

    package init(_ image: CGImage, languages: [String], automatic: Bool = false) {
        self.image = image
        self.languages = languages
        self.automatic = automatic
    }

    private var width: CGFloat { CGFloat(image.width) }
    private var height: CGFloat { CGFloat(image.height) }
    private var frame: CGRect { CGRect(x: 0, y: 0, width: width, height: height) }

    private func pixels(_ box: CGRect) -> CGRect {
        CGRect(x: box.minX * width, y: (1 - box.maxY) * height, width: box.width * width, height: box.height * height)
    }

    package func read() throws -> [Line] {
        // Keep native pixels on large captures. Overlap both sides of a cut so that
        // a line centred on it has context in at least one of the two reads.
        func spans(_ length: Int) -> [Range<Int>] {
            var spans: [Range<Int>] = []
            var start = 0
            while length - start > 1200 {
                spans.append(start..<start + 896)
                start += 896
            }
            return spans + [start..<length]
        }
        let columns = spans(image.width)
        var lines: [Line] = []
        var retries = 0
        for y in spans(image.height) {
            var band: [Line] = []
            for x in columns {
                let core = CGRect(x: x.lowerBound, y: y.lowerBound, width: x.count, height: y.count)
                let region = core.insetBy(dx: -64, dy: -64).intersection(frame)
                let readings = try autoreleasepool { try readPatch(region) }
                let previousCount = band.count
                for line in readings {
                    let rect = pixels(line.normalizedBounds)
                    guard rect.midY >= core.minY - 6, rect.midY < core.maxY + 6 else { continue }
                    if rect.minX < core.minX + 64, x.lowerBound > 0,
                       let index = band[..<previousCount].firstIndex(where: {
                           let other = pixels($0.normalizedBounds)
                           return abs(other.midY - rect.midY) < min(other.height, rect.height) * 0.4
                               && other.intersection(rect).width > min(other.height, rect.height) * 0.4
                       }), let joined = join(band[index], line) {
                        band[index] = joined
                    } else if rect.maxX <= core.minX || rect.minX >= core.maxX {
                        continue
                    } else if retries < 8, band.count > previousCount, let last = band.last,
                              contiguous(last, line) {
                        retries += 1
                        if let full = join(last, line), Self.preservesFragments(last.text + line.text, full.text) {
                            band[band.count - 1] = full
                        } else {
                            band.append(line)
                        }
                    } else {
                        band.append(line)
                    }
                }
            }
            let previous = lines.count
            for line in band {
                if y.lowerBound > 0, pixels(line.normalizedBounds).midY < CGFloat(y.lowerBound + 6),
                   let i = lines[..<previous].lastIndex(where: { $0.matches(line) }) {
                    if line.confidence > lines[i].confidence { lines[i] = line }
                } else {
                    lines.append(line)
                }
            }
        }
        if languages.contains("en-US") { refineRows(&lines) }
        return lines
    }

    // After joining tiles, re-read at most one suspect code row and one
    // mixed row per image. Keep Vision's text and selection bounds together.
    private func refineRows(_ lines: inout [Line]) {
        var codeRead = false, spacingRead = false
        for i in lines.indices {
            if codeRead && spacingRead { break }
            let row = lines[i], text = row.text
            let code = !codeRead && ((text.contains("[") && !text.contains("]"))
                || (text.contains("=") && text.contains(where: { "［］；".contains($0) })))
            let mixed = !spacingRead && row.confidence <= 0.5 &&
                text.range(of: #"\p{Han}[0-9A-Za-z]|[0-9A-Za-z]\p{Han}|\d{4}-\d\d-\d{4}:\d\d"#,
                           options: .regularExpression) != nil
            guard code || mixed else { continue }
            let rect = pixels(row.normalizedBounds).insetBy(dx: -4, dy: -3).integral.intersection(frame)
            guard rect.height <= 48, rect.width <= 1400, let crop = image.cropping(to: rect) else { continue }
            if code { codeRead = true } else { spacingRead = true }
            guard let focus = code ? OCRImageQuality.upscaled(crop, using: .code) : crop,
                  let result = try? recognize(focus, region: rect, latin: code), result.count == 1,
                  let other = result.first, row.matches(other), other.confidence >= row.confidence else { continue }
            if code ? Self.preferLatin(other.text, over: text) : Self.restoresSpacing(other.text, over: text) {
                lines[i] = other
            }
        }
    }

    private func contiguous(_ left: Line, _ right: Line) -> Bool {
        let a = pixels(left.normalizedBounds), b = pixels(right.normalizedBounds)
        let h = min(a.height, b.height)
        return abs(a.midY - b.midY) <= h * 0.35 && abs(a.maxX - b.minX) <= h * 0.3
            && (left.text.last?.isPunctuation == true || Self.isTechnical(left.text) || Self.isTechnical(right.text))
    }

    static func preservesFragments(_ original: String, _ candidate: String) -> Bool {
        guard candidate.hasPrefix(original.prefix(while: \.isWhitespace)),
              candidate.count(where: \.isWhitespace) >= original.count(where: \.isWhitespace) else { return false }
        let a = original.filter { !$0.isWhitespace }, b = candidate.filter { !$0.isWhitespace }
        return a == b || (isTechnical(a) && preferLatin(b, over: a))
    }

    private func join(_ left: Line, _ right: Line) -> Line? {
        let a = pixels(left.normalizedBounds), b = pixels(right.normalizedBounds)
        let wider = a.width >= b.width ? left : right
        let tolerance = min(a.height, b.height) * 0.15
        if a.intersection(b).width + tolerance >= min(a.width, b.width) { return wider }
        // Both ends may be clipped. Read the union once rather than concatenating overlapping text.
        let box = a.union(b).insetBy(dx: -4, dy: -3).integral.intersection(frame)
        guard let lines = try? readPatch(box), lines.count == 1, let full = lines.first,
              pixels(full.normalizedBounds).width >= a.union(b).width * 0.9 else { return nil }
        return full
    }

    private func recognize(_ input: CGImage, region: CGRect, latin: Bool = false, mixed: Bool = false) throws -> [Line] {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = !latin
        request.automaticallyDetectsLanguage = (automatic || mixed) && !latin
        if latin { request.recognitionLanguages = ["en-US"] }
        else if mixed { request.recognitionLanguages = ["en-US"] + languages.filter { $0 != "en-US" } }
        else if !languages.isEmpty { request.recognitionLanguages = languages }
        try VNImageRequestHandler(cgImage: input, options: [:]).perform([request])
        let transform = CGAffineTransform(a: region.width / width, b: 0, c: 0, d: region.height / height,
                                          tx: region.minX / width, ty: 1 - region.maxY / height)
        return (request.results ?? []).compactMap { observation in
            guard let candidate = observation.topCandidates(1).first,
                  !candidate.string.allSatisfy(\.isWhitespace) else { return nil }
            return Line(candidate: candidate, transform: transform, normalizedBounds: observation.boundingBox.applying(transform))
        }
    }

    private func readPatch(_ region: CGRect) throws -> [Line] {
        guard let patch = region == frame ? image : image.cropping(to: region) else { return [] }
        var input = patch
        let initial = try recognize(patch, region: region)
        var lines = initial
        let small = lines.filter { $0.normalizedBounds.height * height <= 12.5 && $0.confidence < 1 }
        let weak = small.contains { $0.confidence < 0.5 || $0.normalizedBounds.height * height < 10 }
        let shouldEnlarge = lines.isEmpty ? Self.hasContrast(patch) : weak && small.count * 2 >= lines.count
        let poor = lines.filter { $0.confidence < 0.5 }.count
        if shouldEnlarge, let enlarged = Self.enlarge(patch),
           let retry = try? recognize(enlarged, region: region), !retry.isEmpty, retry.count >= lines.count,
           lines.allSatisfy({ first in retry.contains { first.matches($0, allowFragment: true) } }) {
            input = enlarged
            // Upscaling can make a thin slash disappear even if it helps the next line.
            let originals = lines
            lines = retry.map { replacement in
                guard let first = originals.first(where: { $0.matches(replacement) }) else { return replacement }
                if first.confidence > replacement.confidence ||
                    (first.confidence == replacement.confidence && first.normalizedBounds.height * height >= 10) {
                    return first
                }
                return replacement
            }
        } else if let quality = OCRImageQuality(patch, weak: poor * 3 >= lines.count),
                  let strategy = quality.retry, let improved = quality.enhanced(patch, using: strategy),
                  let retry = try? recognize(improved, region: region,
                      mixed: strategy == .smooth && languages.contains("en-US")), !retry.isEmpty {
            let useful = strategy == .smooth ? retry.filter {
                // A row of chart bars can be reported as high-confidence digits
                // with a box taller than the entire source crop.
                Self.validSmoothedLine(height: $0.normalizedBounds.height * height, patchHeight: region.height)
                    && ($0.confidence >= 0.5 || $0.text.count >= 5)
            } : retry
            lines = combined(lines, with: useful, in: region)
            // A blurred Latin line may only become legible after sharpening.
            // Keep the numeric and punctuation safeguards from the first retry.
            if region == frame, strategy == .sharpen, languages.contains("en-US"),
               lines.contains(where: { $0.confidence < 0.5 && $0.text.utf8.allSatisfy { $0 < 128 } }),
               let mixed = try? recognize(improved, region: region, mixed: true) {
                for i in lines.indices where lines[i].confidence < 0.5 {
                    let first = lines[i]
                    if first.text.utf8.allSatisfy({ $0 < 128 }),
                       let other = mixed.first(where: { first.matches($0) }), other.confidence >= 0.9,
                       other.text.utf8.allSatisfy({ $0 < 128 }),
                       Self.preferEnhanced(other.text, confidence: other.confidence,
                                           over: first.text, originalConfidence: first.confidence) {
                        lines[i] = other
                    }
                }
            }
        }
        // Keep the Latin pass restricted to technical text. Check at most one
        // suspect address against a separate crop of the original pixels.
        if languages.contains("en-US"), lines.contains(where: { Self.isTechnical($0.text) }),
           let latin = try? recognize(input, region: region, latin: true) {
            if let first = initial.first(where: { $0.confidence <= 0.5 && Self.addressBody($0.text) != nil }),
               let i = lines.firstIndex(where: { first.matches($0) && $0.confidence <= 0.5 }),
               !latin.contains(where: { first.matches($0) && $0.text == lines[i].text }),
               let address = confirmedAddress(first, latin: latin) {
                lines[i] = address
            }
            for i in lines.indices where Self.isTechnical(lines[i].text) {
                let original = lines[i]
                if let match = latin.first(where: { original.matches($0) }), match.confidence >= original.confidence,
                   Self.preferLatin(match.text, over: original.text) {
                    lines[i] = match
                }
            }
        }
        return lines.map { withoutLeadingIcon($0) }
    }

    static func restoresSpacing(_ candidate: String, over original: String) -> Bool {
        guard candidate.count > original.count else { return false }
        if candidate.replacingOccurrences(of: #"(?<=\d{4}-\d\d-\d\d) (?=\d\d:\d\d)"#,
                                           with: "", options: .regularExpression) == original { return true }
        var remaining = original[...]
        var previous: Character?
        for c in candidate {
            if c == remaining.first {
                remaining = remaining.dropFirst()
            } else {
                guard c == " ", let left = previous, let right = remaining.first,
                      left.isASCII != right.isASCII, (left.isLetter || left.isNumber),
                      (right.isLetter || right.isNumber) else { return false }
            }
            previous = c
        }
        return remaining.isEmpty
    }

    static func validSmoothedLine(height: CGFloat, patchHeight: CGFloat) -> Bool {
        height > 0 && height <= patchHeight + 2
    }

    static func addressBody(_ text: String) -> Substring? {
        guard text.count >= 20, text.first?.isWhitespace == false,
              text.count(where: { $0 == "/" }) >= 2 else { return nil }
        if isAddress(text) { return text[...] }
        let parts = text.split(separator: " ", maxSplits: 1)
        guard parts.count == 2, parts[0].count <= 2, parts[0].allSatisfy({ $0.isASCII && $0.isLetter }),
              !["cd", "ls", "cp", "mv", "rm", "go"].contains(parts[0]),
              isAddress(String(parts[1])) else { return nil }
        return parts[1]
    }

    private func confirmedAddress(_ first: Line, latin: [Line]) -> Line? {
        let text = first.text
        guard let body = Self.addressBody(text),
              let box = first.bounds(for: body.startIndex..<text.endIndex) else { return nil }
        if body.startIndex != text.startIndex {
            let prefix = text[..<body.startIndex].prefix(while: { !$0.isWhitespace })
            guard let leading = first.bounds(for: prefix.startIndex..<prefix.endIndex) else { return nil }
            let rect = pixels(leading).integral.intersection(frame)
            guard let icon = image.cropping(to: rect), Self.hasIconGap(icon),
                  let symbols = try? recognize(icon, region: rect), symbols.isEmpty else { return nil }
        }
        let rect = pixels(box).insetBy(dx: -3, dy: -3).integral.intersection(frame)
        guard rect.width >= 8 * rect.height, rect.width <= 1400,
              let crop = image.cropping(to: rect),
              let smooth = OCRImageQuality.upscaled(crop, using: .smooth),
              let words = try? recognize(smooth, region: rect, latin: true), words.count == 1,
              let word = words.first, word.confidence >= 0.9, Self.isAddress(word.text),
              Self.preservesAddress(String(body), word.text, confidence: first.confidence) else { return nil }
        if latin.contains(where: { first.matches($0) && $0.confidence >= 0.9 &&
            ($0.text == word.text || $0.text.hasSuffix(" " + word.text)) }) { return word }
        guard let raw = try? recognize(crop, region: rect, latin: true), raw.count == 1,
              raw.first?.text == word.text, (raw.first?.confidence ?? 0) >= 0.9 else { return nil }
        return word
    }

    static func preservesAddress(_ original: String, _ candidate: String, confidence: Float) -> Bool {
        guard !candidate.contains(where: \.isWhitespace), candidate.utf8.allSatisfy({ $0 < 128 }),
              candidate.count * 5 >= original.count * 4,
              original.count(where: { $0 == "/" }) == candidate.count(where: { $0 == "/" }) else { return false }
        if original == candidate { return true }
        if confidence >= 0.5 {
            return preferEnhanced(candidate, confidence: 1, over: original, originalConfidence: confidence)
                || preferLatin(candidate, over: original)
        }
        // Two English reads can resolve a letter read as a single digit inside
        // a blurred word. Never change numeric fields or discard query separators.
        let source = original.replacingOccurrences(of: #"(?<=[a-zA-Z])[0-9](?=[a-zA-Z])"#,
                                                   with: "", options: .regularExpression)
        return (original.filter(\.isNumber) == candidate.filter(\.isNumber)
            || source.filter(\.isNumber) == candidate.filter(\.isNumber))
            && "?&=#%".allSatisfy { mark in original.count(where: { $0 == mark }) <= candidate.count(where: { $0 == mark }) }
    }

    private func combined(_ originals: [Line], with retry: [Line], in region: CGRect) -> [Line] {
        var result = originals
        for next in retry {
            if let i = originals.firstIndex(where: { $0.matches(next) }) {
                let first = result[i]
                if Self.preferEnhanced(next.text, confidence: next.confidence,
                                       over: first.text, originalConfidence: first.confidence) {
                    result[i] = next
                }
            } else if next.text.count > 1 || (next.confidence >= 0.5 && pixels(next.normalizedBounds).height >= region.height * 0.2),
                      !result.contains(where: {
                let a = $0.normalizedBounds, b = next.normalizedBounds
                let overlap = a.intersection(b)
                return overlap.width > min(a.width, b.width) * 0.25 && overlap.height > min(a.height, b.height) * 0.4
            }) {
                // A faint line may be completely absent from the first pass.
                result.append(next)
            }
        }
        return result
    }

    static func preferEnhanced(_ candidate: String, confidence: Float, over original: String,
                               originalConfidence: Float) -> Bool {
        guard candidate != original, confidence >= originalConfidence,
              candidate.count * 5 >= original.count * 4,
              candidate.hasPrefix(original.prefix(while: \.isWhitespace)) else { return false }
        if original.hasSuffix("|"), original.dropLast() == candidate {
            return !candidate.contains(where: \.isWhitespace) && isAddress(candidate)
        }
        // A contrast pass intended for pale body text can damage an already legible title.
        guard confidence > originalConfidence, originalConfidence < 0.5 || isTechnical(original),
              original.split(whereSeparator: { !$0.isNumber }) == candidate.split(whereSeparator: { !$0.isNumber })
        else { return false }
        // Accept a spacing repair on a legible URL only if it preserves the literal path.
        if originalConfidence >= 0.5, original.count(where: \.isWhitespace) != candidate.count(where: \.isWhitespace),
           isAddress(original) {
            return original.filter { !$0.isWhitespace } == candidate.filter { !$0.isWhitespace }
        }
        return "_./\\?&=#%:+-[]{}|".allSatisfy { mark in
            !original.contains(mark) || candidate.count(where: { $0 == mark }) >= original.count(where: { $0 == mark })
        }
    }

    static func isTechnical(_ text: String) -> Bool {
        let folded = text.folding(options: .widthInsensitive, locale: nil)
        if folded.contains("×"), folded.contains("="), isAddress(folded) { return true }
        guard folded.utf8.allSatisfy({ $0 < 128 }) else { return false }
        // Vision may use full-width punctuation even on otherwise Latin code.
        // Only ask for another observation here. preferLatin still verifies the literal.
        if folded != text, folded.range(of:
            #"^\s*(?:(?:def|func|while|for|if|else|class)\b.*[:{]$|(?:return\s+)?[A-Za-z_][\w.]*\(.*\);?$)"#,
            options: .regularExpression) != nil { return true }
        return folded.contains(where: { "/\\_={}[]".contains($0) })
            || (folded.contains(where: \.isNumber) && folded.contains(where: { ".:-".contains($0) }))
    }

    private static func isAddress(_ text: String) -> Bool {
        text.range(of: #"^(?:[a-zA-Z][a-zA-Z0-9+.-]*://|(?:[\w-]+\.)+[a-zA-Z]{2,}(?::\d+)?/)"#,
                   options: .regularExpression) != nil
    }

    static func preferLatin(_ b: String, over a: String) -> Bool {
        guard a != b, b.utf8.allSatisfy({ $0 < 128 }), b.count >= a.count - 1,
              b.hasPrefix(a.prefix(while: \.isWhitespace)) else { return false }
        let url = isAddress(a)
        let folded = a.folding(options: .widthInsensitive, locale: nil)
        if url, folded.count == b.count, folded.contains("×"), b.contains("?"), b.contains("="),
           zip(folded, b).allSatisfy({ $0 == $1 || ($0 == "×" && $1 == "x") }) { return true }
        if !b.contains(" "), a.filter({ !$0.isWhitespace }) == b,
           url || (isAddress(b) && a.prefix(while: { !$0.isWhitespace }).contains(".")) { return true }
        if b.count(where: \.isWhitespace) > a.count(where: \.isWhitespace) { return false }
        for mark in "_./\\?&=#%:+-[]{}" where a.contains(mark) {
            if b.filter({ $0 == mark }).count < a.filter({ $0 == mark }).count { return false }
        }
        // A language model must not decide that 0 is O or 1 is l in an ID.
        if a.filter(\.isNumber) != b.filter(\.isNumber) {
            return url && !a.contains("?") && b.contains("?") && b.contains("=")
                && a.count == b.count && zip(a, b).allSatisfy { $0 == $1 || $1 == "?" }
        }
        if url { return a.lowercased() == b.lowercased() }
        if folded == a {
            guard !a.contains("]"), b.count == a.count,
                  let open = b.firstIndex(of: "["), let close = b.firstIndex(of: "]"), open < close,
                  b.count(where: { $0 == "]" }) == 1 else { return false }
            return zip(a, b).allSatisfy { $0 == $1 || ($0 == "l" && $1 == "]") }
        }
        // Require the same code around a misread bracket. Don't accept a different key or literal.
        if folded == b { return true }
        let lhs = folded.lowercased().filter { !$0.isWhitespace }
        let rhs = b.lowercased().filter { !$0.isWhitespace }
        return rhs.contains("[") && lhs.count == rhs.count && zip(lhs, rhs).allSatisfy {
            $0 == $1 || ($0 == "l" && ($1 == "[" || $1 == "]"))
        }
    }

    private func withoutLeadingIcon(_ line: Line) -> Line {
        let text = line.text
        guard line.confidence <= 0.5, let first = text.first, !first.isWhitespace else { return line }
        let prefix = text.prefix(while: { !$0.isWhitespace })
        let joined = (first.isSymbol || (first.isASCII && first.isLetter))
            && text.range(of: #"^.\p{Han}"#, options: .regularExpression) != nil
        let count = joined ? 1 : prefix.count
        guard count <= 2, !prefix.allSatisfy(\.isNumber), !"-*+•>$%#".contains(first) else { return line }
        let body = text.dropFirst(count).drop(while: \.isWhitespace)
        let address = !body.contains(" ") && Self.isAddress(String(body))
        guard body.count >= 2, let leading = line.bounds(for: text.startIndex..<text.index(text.startIndex, offsetBy: count)),
              let rest = line.bounds(for: body.startIndex..<body.endIndex) else { return line }
        let iconRect = pixels(leading).integral.intersection(frame)
        guard iconRect.width < iconRect.height * 1.7, let icon = image.cropping(to: iconRect),
              (address && (prefix.contains(where: { !$0.isLetter }) || Self.hasIconGap(icon)))
                || (count == 1 && Self.isColorIcon(icon)),
              let symbols = try? recognize(icon, region: iconRect), symbols.isEmpty else { return line }
        let rect = pixels(rest).insetBy(dx: joined ? -3 : 0, dy: 0).integral.intersection(frame)
        guard let crop = image.cropping(to: rect), let words = try? recognize(crop, region: rect),
              words.count == 1, let word = words.first, word.text == body else { return line }
        return word
    }

    // A compressed toolbar button may resemble one or two letters. Require a
    // substantial blank gap before the independently verified URL.
    static func hasIconGap(_ image: CGImage) -> Bool {
        guard image.width >= image.height,
              let c = CGContext(data: nil, width: 32, height: 24, bitsPerComponent: 8, bytesPerRow: 32,
                                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0),
              let data = c.data?.assumingMemoryBound(to: UInt8.self) else { return false }
        c.draw(image, in: CGRect(x: 0, y: 0, width: 32, height: 24))
        let background = Int(data[24])
        var last = -1
        for x in 0..<32 where (0..<24).contains(where: { abs(Int(data[$0 * 32 + x]) - background) > 50 }) {
            last = x
        }
        return (7...20).contains(last)
    }

    private static func isColorIcon(_ image: CGImage) -> Bool {
        guard let c = CGContext(data: nil, width: 12, height: 12, bitsPerComponent: 8, bytesPerRow: 48,
                                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
              let data = c.data?.assumingMemoryBound(to: UInt8.self) else { return false }
        c.draw(image, in: CGRect(x: 0, y: 0, width: 12, height: 12))
        return stride(from: 0, to: 12 * 48, by: 4).count { i in
            max(data[i], data[i+1], data[i+2]) - min(data[i], data[i+1], data[i+2]) > 80
        } > 12
    }

    // Don't run a second Vision pass on the solid margins of a long screenshot.
    private static func hasContrast(_ image: CGImage) -> Bool {
        guard let c = CGContext(data: nil, width: 96, height: 96, bitsPerComponent: 8, bytesPerRow: 96,
                                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue),
              let data = c.data else { return true }
        c.interpolationQuality = .high
        c.draw(image, in: CGRect(x: 0, y: 0, width: 96, height: 96))
        let bytes = UnsafeRawBufferPointer(start: data, count: 96 * 96)
        return bytes.contains { abs(Int($0) - Int(bytes[0])) > 2 }
    }

    private static func enlarge(_ image: CGImage) -> CGImage? {
        guard image.width <= 1400, image.height <= 1400,
              let context = CGContext(data: nil, width: image.width * 2, height: image.height * 2, bitsPerComponent: 8,
                                      bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        context.interpolationQuality = .high
        context.draw(image, in: CGRect(x: 0, y: 0, width: context.width, height: context.height))
        return context.makeImage()
    }
}
