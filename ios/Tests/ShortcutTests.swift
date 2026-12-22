import XCTest
@testable import Airhand

final class ShortcutTests: XCTestCase {
    func testCopyUsesRemoteOperatingSystem() {
        XCTAssertEqual(ShortcutProfiles.defaults(for: .mac).first { $0.id == "combo_copy_mac" }?.codes, ["MetaLeft", "KeyC"])
        XCTAssertEqual(ShortcutProfiles.defaults(for: .windows).first { $0.id == "combo_copy" }?.codes, ["ControlLeft", "KeyC"])
        XCTAssertEqual(ShortcutProfiles.defaults(for: .linux).first { $0.id == "combo_copy" }?.codes, ["ControlLeft", "KeyC"])
    }

    func testOnlyKeyboardKeys() {
        XCTAssertTrue(SavedShortcut.isKey("MetaLeft"))
        XCTAssertTrue(SavedShortcut.isKey("PrintScreen"))
        XCTAssertFalse(SavedShortcut.isKey("mouse:left"))
        XCTAssertFalse(SavedShortcut.isKey("wheel:up"))
        XCTAssertFalse(SavedShortcut.isKey("pad:a"))
        XCTAssertFalse(SavedShortcut(id: "custom:x", title: "X", codes: ["ControlLeft", "AltLeft", "ShiftLeft", "MetaLeft", "KeyA"]).isValid)
    }

    func testModifiersArePressedFirst() {
        XCTAssertEqual(SavedShortcut.ordered(["KeyC", "ControlLeft", "ShiftLeft"]), ["ControlLeft", "ShiftLeft", "KeyC"])
        XCTAssertEqual(SavedShortcut.ordered(["MetaLeft", "Tab"]), ["MetaLeft", "Tab"])
    }

    func testSavedListKeepsOrderAndPicksUpNewPresets() {
        let defaults = ShortcutProfiles.merge(nil, for: .linux)
        XCTAssertEqual(defaults.map(\.id), ShortcutProfiles.defaults(for: .linux).map(\.id))

        // 用户把复制挪到最前、加了一个自己的；保存的列表里少了一个内置的（新版本加的）、多了一个已经去掉的内置的
        let custom = SavedShortcut(id: "custom:1", title: "Find", codes: ["ControlLeft", "KeyF"])
        let saved = [defaults.first { $0.id == "combo_copy" }!, custom, SavedShortcut(id: "combo_gone", title: nil, codes: ["KeyG"])]
            + defaults.filter { $0.id != "combo_copy" && $0.id != "combo_undo" }
        let merged = ShortcutProfiles.merge(saved, for: .linux)
        XCTAssertEqual(merged.first?.id, "combo_copy")
        XCTAssertEqual(merged[1], custom)
        XCTAssertEqual(merged.last?.id, "combo_undo")
        XCTAssertEqual(merged.count, defaults.count + 1)
    }
}
