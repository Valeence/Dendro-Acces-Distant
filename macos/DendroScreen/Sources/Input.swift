import Foundation
import CoreGraphics

// All positions refer to the displayed image, not the Windows window. Convert
// via the selected Mac's point bounds, including negative origins and Retina.
struct RemoteEvent: Decodable {
    let k: String
    var x, y: Double?
    var b, n: Int?
    var dx, dy: Int32?
    var code: UInt16?
    var pressed, again: Bool?
    var text: String?

    func location(_ rect: CGRect) throws -> CGPoint {
        guard let x, let y, (0...1).contains(x), (0...1).contains(y), rect.width >= 1, rect.height >= 1 else {
            throw ScreenFault.input
        }
        return CGPoint(x: rect.minX + x * (rect.width - 1), y: rect.minY + y * (rect.height - 1))
    }
}

// Owned by the main queue. A dropped connection, blur, Mac lock or explicit
// stop releases only the keys and buttons pressed by this client.
final class EventBridge {
    private let bounds: CGRect
    private let post: (CGEvent) -> Void
    private let src = CGEventSource(stateID: .privateState)
    private var keys: [CGKeyCode] = []
    private var buttons: [Int] = []
    private var clicks = [1,1,1]
    private var point = CGPoint.zero
    private static let modifiers: [CGKeyCode: CGEventFlags] = [
        54: .maskCommand, 55: .maskCommand, 56: .maskShift, 60: .maskShift,
        58: .maskAlternate, 61: .maskAlternate, 59: .maskControl, 62: .maskControl
    ]
    private var flags: CGEventFlags { keys.compactMap { Self.modifiers[$0] }.reduce([]) { $0.union($1) } }
    init(bounds: CGRect, post: @escaping (CGEvent) -> Void = { $0.post(tap: .cghidEventTap) }) {
        self.bounds = bounds
        self.post = post
        src?.localEventsSuppressionInterval = 0
    }

    private func mouse(_ type: CGEventType, _ b: Int, delta: CGPoint = .zero) throws {
        guard let event = CGEvent(mouseEventSource: src, mouseType: type, mouseCursorPosition: point,
                                  mouseButton: CGMouseButton(rawValue: UInt32(b))!) else { throw ScreenFault.input }
        event.flags = flags
        event.setIntegerValueField(.mouseEventClickState, value: Int64(clicks[b]))
        event.setDoubleValueField(.mouseEventDeltaX, value: delta.x)
        event.setDoubleValueField(.mouseEventDeltaY, value: delta.y)
        post(event)
    }
    private func button(_ b: Int, _ down: Bool, _ count: Int) throws {
        guard (0...2).contains(b), (1...3).contains(count) else { throw ScreenFault.input }
        guard buttons.contains(b) != down else { return }
        if down {
            buttons.append(b)
            clicks[b] = count
        } else { buttons.removeAll { $0 == b } }
        let types: [CGEventType] = down ? [.leftMouseDown,.rightMouseDown,.otherMouseDown]
                                      : [.leftMouseUp,.rightMouseUp,.otherMouseUp]
        try mouse(types[b],b)
    }
    private func key(_ code: CGKeyCode, _ down: Bool, _ repeated: Bool = false) throws {
        guard code < 127 else { throw ScreenFault.input }
        let modifier = Self.modifiers[code] != nil
        let held = keys.contains(code)
        if held == down && !(down && repeated && !modifier) { return }
        guard let e = CGEvent(keyboardEventSource: src, virtualKey: code, keyDown: down) else { throw ScreenFault.input }
        if down && !held { keys.append(code) }
        if !down { keys.removeAll { $0 == code } }
        e.flags = flags
        if modifier { e.type = .flagsChanged }
        if down && held { e.setIntegerValueField(.keyboardEventAutorepeat, value: 1) }
        post(e)
    }
    private func unicode(_ str: String) throws {
        let units = Array(str.utf16)
        guard !units.isEmpty, units.count <= 64,
              !str.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }) else {
            throw ScreenFault.input
        }
        for down in [true,false] {
            guard let e = CGEvent(keyboardEventSource: src, virtualKey: 0, keyDown: down) else { throw ScreenFault.input }
            e.flags = []
            e.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
            post(e)
        }
    }
    func apply(_ event: RemoteEvent) throws {
        switch event.k {
        case "release": release()
        case "key":
            guard let code = event.code, let down = event.pressed else { throw ScreenFault.input }
            try key(code,down,event.again ?? false)
        case "text":
            guard let value = event.text else { throw ScreenFault.input }
            try unicode(value)
        case "move","down","up","scroll":
            let previous = point
            point = try event.location(bounds)
            switch event.k {
            case "move":
                let delta = CGPoint(x: point.x-previous.x, y: point.y-previous.y)
                if let b = buttons.last {
                    let drag: [CGEventType] = [.leftMouseDragged,.rightMouseDragged,.otherMouseDragged]
                    try mouse(drag[b],b,delta: delta)
                } else { try mouse(.mouseMoved,0,delta: delta) }
            case "down","up":
                guard let b = event.b else { throw ScreenFault.input }
                try button(b, event.k == "down", event.n ?? 1)
            default:
                guard let dx = event.dx, let dy = event.dy, (-2000...2000).contains(dx), (-2000...2000).contains(dy),
                      let e = CGEvent(scrollWheelEvent2Source: src, units: .pixel, wheelCount: 2,
                                      wheel1: -dy, wheel2: -dx, wheel3: 0) else { throw ScreenFault.input }
                e.location = point
                e.flags = flags
                post(e)
            }
        default: throw ScreenFault.input
        }
    }
    func release() {
        for b in buttons.reversed() { try? button(b,false,1) }
        for c in keys.reversed() { try? key(c,false) }
    }
}
