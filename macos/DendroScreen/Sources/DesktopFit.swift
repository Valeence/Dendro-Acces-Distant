import AppKit
import CoreGraphics

// A session-scoped mirror keeps the physical Mac visible, including the stop
// button. Only the authenticated control path may construct this object.
@MainActor final class DesktopFit {
    let source: CGDirectDisplayID
    private let original: CGDisplayMode
    private var display: UnsafeMutableRawPointer?
    private var mirror: CGDirectDisplayID = 0
    private var lastSize: WindowSize?
    private var physicalMode: Int32?
    private var closed = false
    private var virtualUnavailable = false
    private(set) var applied: AppliedLayout = .stream
    var captured: CGDirectDisplayID { mirror == 0 ? source : mirror }

    init?(_ source: CGDirectDisplayID) {
        guard CGDisplayIsActive(source) != 0, CGDisplayIsInMirrorSet(source) == 0,
              CGDisplayIsAsleep(source) == 0, let mode = CGDisplayCopyDisplayMode(source) else { return nil }
        self.source = source
        original = mode
    }
    private func online() -> Set<CGDirectDisplayID> {
        var ids = [CGDirectDisplayID](repeating:0,count:32)
        var count: UInt32 = 0
        guard CGGetOnlineDisplayList(32,&ids,&count) == .success else { return [] }
        return Set(ids.prefix(Int(count)))
    }
    private func check() throws {
        guard !closed else { throw ScreenFault.closed }
        guard Access.unlocked else { throw ScreenFault.locked }
        guard CGDisplayIsOnline(source) != 0 else { throw ScreenFault.display }
    }
    private func settle(_ ms: UInt64) async throws {
        try await Task.sleep(nanoseconds:ms*1_000_000)
        try check()
    }
    private func link(_ other: CGDirectDisplayID, restoring: Bool = false) -> Bool {
        var c: CGDisplayConfigRef?
        guard CGBeginDisplayConfiguration(&c) == .success, let config = c else { return false }
        guard CGConfigureDisplayMirrorOfDisplay(config,source,other) == .success,
              !restoring || CGConfigureDisplayWithDisplayMode(config,source,original,nil) == .success else {
            CGCancelDisplayConfiguration(config)
            return false
        }
        // Never save a configuration in the system's display preferences.
        return CGCompleteDisplayConfiguration(config,.forAppOnly) == .success
    }
    private func setPhysicalMode(_ mode: CGDisplayMode) -> Bool {
        var c: CGDisplayConfigRef?
        guard CGBeginDisplayConfiguration(&c) == .success, let config = c else { return false }
        guard CGConfigureDisplayWithDisplayMode(config,source,mode,nil) == .success else {
            CGCancelDisplayConfiguration(config)
            return false
        }
        // Keep the fallback temporary even if the SSH relay or app crashes.
        return CGCompleteDisplayConfiguration(config,.forAppOnly) == .success
    }
    private func exact(_ size: WindowSize) -> Bool {
        let bounds = CGDisplayBounds(mirror)
        return CGDisplayIsActive(mirror) != 0 && CGDisplayMirrorsDisplay(source) == mirror &&
            bounds.width == CGFloat(size.width) && bounds.height == CGFloat(size.height)
    }
    private func virtual(_ size: WindowSize, hz: Double) async throws -> Bool {
        guard !virtualUnavailable, source == CGMainDisplayID() || mirror == CGMainDisplayID() else { return false }
        if let display {
            guard online() == [source,mirror], CGDisplayMirrorsDisplay(source) == mirror else { throw ScreenFault.display }
            if lastSize == size && exact(size) { return true }
            guard DendroSetSize(display,UInt32(size.width),UInt32(size.height),hz) else { return false }
        } else {
            guard online() == [source], CGDisplayIsInMirrorSet(source) == 0 else { return false }
            var id: CGDirectDisplayID = 0
            guard let token = DendroNewDisplay(UInt32(size.width),UInt32(size.height),hz,&id) else { return false }
            display = token
            mirror = id
        }
        // The WindowServer publishes virtual modes asynchronously. Reapply
        // the mirror to select the updated mode without detaching the panel.
        try await settle(120)
        for i in 0..<3 {
            if online() == [source,mirror] && link(mirror) {
                for _ in 0..<6 {
                    try await settle(45)
                    if exact(size) {
                        lastSize = size
                        applied = .virtual
                        return true
                    }
                }
            }
            if i < 2 { try await settle(100) }
        }
        return false
    }
    private func removeMirror() {
        guard let display else { return }
        if CGDisplayMirrorsDisplay(source) == mirror {
            if !link(kCGNullDirectDisplay,restoring:true) { _ = link(kCGNullDirectDisplay) }
        }
        DendroDropDisplay(display)
        self.display = nil
        mirror = 0
        lastSize = nil
    }
    func adapt(to window: WindowSize, rapid: Bool) async throws {
        try check()
        let size = window.desktop
        let frequency: Double = rapid ? 120 : 60
        if mirror == 0 && size.width == original.width && size.height == original.height &&
            original.pixelWidth == original.width && original.pixelHeight == original.height && physicalMode == nil {
            applied = .physical
            return
        }
        if try await virtual(size,hz:frequency) { return }
        try check()
        virtualUnavailable = true
        if display != nil {
            removeMirror()
            try await settle(350)
        }
        // On unsupported macOS versions only use modes advertised by the
        // original display. Never move another monitor into a mirror set.
        guard CGDisplayIsActive(source) != 0, CGDisplayIsInMirrorSet(source) == 0 else { throw ScreenFault.display }
        let options = [kCGDisplayShowDuplicateLowResolutionModes as String:true] as CFDictionary
        let modes = CGDisplayCopyAllDisplayModes(source,options) as? [CGDisplayMode] ?? []
        let aspect = Double(size.width)/Double(size.height)
        let usable = modes.filter { mode in
            mode.isUsableForDesktopGUI() && mode.width >= 800 && mode.height >= 500 &&
            mode.width <= 5120 && mode.height <= 5120 && mode.pixelWidth == mode.width &&
            mode.pixelHeight == mode.height && (mode.refreshRate == 0 ||
                mode.refreshRate.rounded() >= min(frequency,original.refreshRate.rounded()))
        }
        func score(_ m: CGDisplayMode) -> Double {
            let ratio = Double(m.width)/Double(m.height)
            let shape = abs(log(ratio/aspect))
            let area = abs(log((Double(m.width)*Double(m.height))/Double(size.width*size.height)))
            return shape*6 + area + (m.refreshRate == original.refreshRate ? 0 : 0.1)
        }
        if let best = usable.min(by:{score($0) < score($1)}) {
            if CGDisplayCopyDisplayMode(source)?.ioDisplayModeID != best.ioDisplayModeID {
                if setPhysicalMode(best) {
                    physicalMode = best.ioDisplayModeID
                    try await settle(240)
                }
            }
            if CGDisplayCopyDisplayMode(source)?.ioDisplayModeID == best.ioDisplayModeID {
                applied = .physical
                return
            }
        }
        applied = .stream
    }
    var matches: Bool {
        if let lastSize { return exact(lastSize) && online() == [source,mirror] }
        if let physicalMode { return CGDisplayCopyDisplayMode(source)?.ioDisplayModeID == physicalMode }
        return CGDisplayIsActive(source) != 0 && CGDisplayIsInMirrorSet(source) == 0 &&
            CGDisplayCopyDisplayMode(source)?.ioDisplayModeID == original.ioDisplayModeID
    }
    func restore() {
        guard !closed else { return }
        closed = true
        let wasMirror = mirror != 0 && CGDisplayMirrorsDisplay(source) == mirror
        removeMirror()
        guard CGDisplayIsOnline(source) != 0 && CGDisplayIsInMirrorSet(source) == 0,
              let current = CGDisplayCopyDisplayMode(source),
              (wasMirror || current.ioDisplayModeID == physicalMode),
              current.ioDisplayModeID != original.ioDisplayModeID else { return }
        _ = setPhysicalMode(original)
    }
}
