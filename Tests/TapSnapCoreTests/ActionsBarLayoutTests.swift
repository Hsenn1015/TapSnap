import AppKit
import SwiftUI
import XCTest
import TapSnapActionsBar
import TapSnapConfig

@MainActor
final class ActionsBarLayoutTests: XCTestCase {
    func testDockFitsEditorWidthsWithoutLosingActions() {
        let model = ActionsBarModel()
        let configured = Set(model.annotationTools + model.outputActions + model.overflow)
        for width: CGFloat in [304, 360, 480, 600, 740, 1000] {
            let layout = model.layout(availableWidth: width)
            XCTAssertLessThanOrEqual(layout.width, width, "Dock must fit a \(width)-point viewport")
            let actions = layout.annotationTools + layout.outputActions + layout.overflow
            XCTAssertEqual(Set(actions), configured)
            XCTAssertEqual(actions.count, configured.count, "Every action should appear exactly once")
            XCTAssertFalse(layout.annotationTools.isEmpty, "Even narrow editors retain a drawing tool")
        }
    }

    func testWideDockRetainsConfiguredOrderAndNarrowDockOffersHiddenToolsInMore() {
        let model = ActionsBarModel()
        let wide = model.layout(availableWidth: 1000)
        XCTAssertEqual(wide.annotationTools, model.annotationTools)
        XCTAssertEqual(wide.outputActions, model.outputActions)
        XCTAssertEqual(wide.overflow, model.overflow)
        let narrow = model.layout(availableWidth: 275)
        XCTAssertTrue(narrow.overflow.contains(.serialNumber))
        XCTAssertTrue(narrow.overflow.contains(.copy))
        XCTAssertTrue(narrow.overflow.contains(.save))
        XCTAssertTrue(narrow.overflow.contains(.formula))
        XCTAssertEqual(narrow.annotationTools, Array(model.annotationTools.prefix(narrow.annotationTools.count)))
    }

    func testCriticalControlsHaveReservedSpaceEvenWhenAllConfiguredActionsCollapse() {
        let model = ActionsBarModel()
        let compact = model.layout(availableWidth: 182)
        XCTAssertTrue(compact.annotationTools.isEmpty)
        XCTAssertTrue(compact.outputActions.isEmpty)
        XCTAssertFalse(compact.overflow.isEmpty)
        // Four fixed action buttons and More still have their full 28-point hit targets.
        XCTAssertEqual(compact.width, 182)
        XCTAssertFalse(compact.overflow.contains(.cancel))
        XCTAssertFalse(compact.overflow.contains(.confirm))
        XCTAssertFalse(compact.overflow.contains(.undo))
        XCTAssertFalse(compact.overflow.contains(.redo))
    }
    func testActualDockFitsNarrowWindowsAndHasNoScrollView() {
        _ = NSApplication.shared
        for width: CGFloat in [304, 480, 740, 1000] {
            let host = NSHostingView(rootView: ActionsBarView(
                selectedTool: .serialNumber,
                annotationOptions: { _ in AnyView(Text("样式")) },
                availableWidth: width,
                onSelect: { _ in }
            ))
            host.frame = CGRect(x: 0, y: 0, width: width, height: 44)
            host.layoutSubtreeIfNeeded()
            XCTAssertLessThanOrEqual(host.fittingSize.width, width)
            XCTAssertEqual(host.fittingSize.height, 44, accuracy: 1)
            func hasScrollView(_ view: NSView) -> Bool {
                view is NSScrollView || view.subviews.contains(where: hasScrollView)
            }
            XCTAssertFalse(hasScrollView(host), "Dock must not create native scroll bars")
        }
    }

    func testAllFiveStylesFitViewportsAndExposeAccurateHitSlots() {
        _ = NSApplication.shared
        let model = ActionsBarModel()
        let configured = Set(model.annotationTools + model.outputActions + model.overflow)

        for style in ActionsBarStyle.allCases {
            for width: CGFloat in [340, 520, 860] {
                let layout = model.layout(availableWidth: width, style: style)
                XCTAssertEqual(layout.style, style)
                XCTAssertLessThanOrEqual(layout.width, width, "\(style) must fit width \(width)")
                XCTAssertEqual(layout.height, style.barHeight, "\(style) height should match barHeight")
                let actions = layout.annotationTools + layout.outputActions + layout.overflow
                XCTAssertEqual(Set(actions), configured, "\(style) must not drop or duplicate actions")
                XCTAssertTrue(layout.slots.contains { $0.target == .action(.confirm) })
                XCTAssertTrue(layout.slots.contains { $0.target == .action(.cancel) })

                // Validate non-overlapping hit slots inside toolbar bounds
                let bounds = CGRect(x: 0, y: 0, width: layout.width, height: layout.height)
                for (index, slot) in layout.slots.enumerated() {
                    XCTAssertTrue(bounds.contains(slot.frame), "\(style) slot \(slot.target) outside bounds")
                    for other in layout.slots.dropFirst(index + 1) {
                        XCTAssertFalse(slot.frame.intersects(other.frame), "\(style) slots overlap")
                    }
                }

                let host = NSHostingView(rootView: ActionsBarView(
                    style: style,
                    selectedTool: .arrow,
                    resolvedLayout: layout,
                    confirmationTitle: "复制 ⏎",
                    onSelect: { _ in }
                ))
                host.frame = CGRect(origin: .zero, size: CGSize(width: layout.width, height: layout.height))
                host.layoutSubtreeIfNeeded()
                XCTAssertEqual(host.fittingSize.width, layout.width, accuracy: 2, "\(style) rendered width mismatch")
                XCTAssertEqual(host.fittingSize.height, layout.height, accuracy: 2, "\(style) rendered height mismatch")
            }
        }
    }

    func testCompactMinimalCollapsesByDefaultAndExpandsOnDemand() {
        let model = ActionsBarModel()
        let collapsed = model.layout(availableWidth: 900, showsHistory: false, style: .compactMinimal, isExpanded: false)
        let expanded = model.layout(availableWidth: 900, showsHistory: false, style: .compactMinimal, isExpanded: true)
        XCTAssertTrue(collapsed.hasExpandToggle)
        XCTAssertTrue(collapsed.slots.contains { $0.target == .toggleExpand })
        XCTAssertFalse(collapsed.showsMoreMenuButton)
        XCTAssertLessThan(collapsed.width, expanded.width)
        XCTAssertLessThan(collapsed.annotationTools.count + collapsed.outputActions.count,
                          expanded.annotationTools.count + expanded.outputActions.count)
        XCTAssertTrue(expanded.hasExpandToggle)
        XCTAssertTrue(expanded.slots.contains { $0.target == .toggleExpand })
    }

    func testDualTierStacksOutputsAboveAnnotationsAndStaysCompact() {
        let model = ActionsBarModel()
        let singleRow = model.layout(availableWidth: 1000, showsHistory: false, style: .liquidGlass)
        let dualTier = model.layout(availableWidth: 1000, showsHistory: false, style: .dualTier)
        XCTAssertTrue(dualTier.isTwoRowDeck)
        XCTAssertEqual(dualTier.height, 74)
        XCTAssertLessThan(dualTier.width, singleRow.width)

        let confirmSlot = dualTier.slots.first { $0.target == .action(.confirm) }
        let arrowSlot = dualTier.slots.first { $0.target == .action(.arrow) }
        XCTAssertNotNil(confirmSlot)
        XCTAssertNotNil(arrowSlot)
        XCTAssertLessThan(confirmSlot!.frame.maxY, arrowSlot!.frame.minY, "上排输出区应在下排标注区上方")
    }

    func testSelectionToolbarStylePersistsAcrossConfigRoundTrip() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: dir) }
        let file = dir.appendingPathComponent("settings.json")
        let store = ConfigStore(fileURL: file)
        XCTAssertEqual(store.settings.capture.selectionToolbarStyle, .liquidGlass)

        for style in ActionsBarStyle.allCases {
            store.update { $0.capture.selectionToolbarStyle = style }
            let reloaded = ConfigStore(fileURL: file)
            XCTAssertEqual(reloaded.settings.capture.selectionToolbarStyle, style)
        }
    }

}
