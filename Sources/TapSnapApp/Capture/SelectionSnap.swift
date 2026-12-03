import CoreGraphics

struct SelectionSnapRegion: Sendable {
    let bounds: CGRect
    let confidence: Float
}

enum SelectionSnap {
    static func target(at point: CGPoint, in bounds: CGRect, windows: [CGRect],
                       detected: [SelectionSnapRegion]) -> CGRect? {
        guard bounds.contains(point) else { return nil }
        let window = windows.first { $0.contains(point) }?.intersection(bounds)
        guard windows.isEmpty || window != nil else { return nil }
        let container = window ?? bounds
        let limit = container.insetBy(dx: -2, dy: -2)

        let candidates = detected.compactMap { region -> SelectionSnapRegion? in
            let frame = region.bounds
            guard region.confidence >= 0.65, frame.contains(point), limit.contains(frame) else { return nil }
            let clipped = frame.intersection(container)
            guard clipped.width >= 20, clipped.height >= 14,
                  area(clipped) < area(container) * 0.92 else { return nil }
            return SelectionSnapRegion(bounds: clipped, confidence: region.confidence)
        }
        let bestConfidence = candidates.map(\.confidence).max() ?? 0
        // 先排除置信度明显偏低的候选，再在可信的嵌套区域里选最具体的一个。
        return candidates.filter { $0.confidence >= bestConfidence - 0.10 }
            .min { area($0.bounds) < area($1.bounds) }?.bounds ?? window
    }

    /// 合并辅助功能元素链、视觉候选框、所在窗口与当前全屏，按面积从小到大去重，供滚轮缩放选中范围。
    static func hierarchy(at point: CGPoint, in bounds: CGRect, windows: [CGRect],
                          detected: [SelectionSnapRegion], accessibilityFrames: [CGRect]) -> [CGRect] {
        guard bounds.contains(point) else { return [] }
        let window = windows.first { $0.contains(point) }?.intersection(bounds)
        let container = window ?? bounds
        let limit = container.insetBy(dx: -2, dy: -2)

        var raw: [CGRect] = []
        for frame in accessibilityFrames where frame.contains(point) {
            let clipped = frame.intersection(container)
            if clipped.width >= 12, clipped.height >= 12 { raw.append(clipped) }
        }
        for region in detected where region.confidence >= 0.65 && region.bounds.contains(point) && limit.contains(region.bounds) {
            let clipped = region.bounds.intersection(container)
            if clipped.width >= 20, clipped.height >= 14, area(clipped) < area(container) * 0.92 {
                raw.append(clipped)
            }
        }
        if let window, window.width >= 8, window.height >= 8 {
            raw.append(window)
        }
        if bounds.width >= 8, bounds.height >= 8 {
            raw.append(bounds)
        }

        var deduped: [CGRect] = []
        for rect in raw where !deduped.contains(where: { nearEqual($0, rect) }) {
            deduped.append(rect)
        }
        deduped.sort { area($0) < area($1) }
        return deduped
    }

    static func step(index: Int, count: Int, deltaY: CGFloat) -> Int {
        guard count > 0 else { return -1 }
        let clamped = min(max(0, index), count - 1)
        if deltaY > 0 { return min(count - 1, clamped + 1) }
        if deltaY < 0 { return max(0, clamped - 1) }
        return clamped
    }

    private static func nearEqual(_ a: CGRect, _ b: CGRect) -> Bool {
        abs(a.minX - b.minX) <= 4 && abs(a.minY - b.minY) <= 4 &&
        abs(a.maxX - b.maxX) <= 4 && abs(a.maxY - b.maxY) <= 4
    }

    private static func area(_ rect: CGRect) -> CGFloat { rect.width * rect.height }
}
