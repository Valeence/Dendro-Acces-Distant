import Foundation

// The layout is part of the authenticated opening request. A resize is only
// allowed to change dimensions, never the chosen display, privileges or layout.
enum Layout: String, Codable { case stream, desktop }
enum AppliedLayout: String, Codable { case stream, virtual, physical, chart }

struct WindowSize: Equatable {
    let width: Int
    let height: Int
    init(_ w: Int, _ h: Int) throws {
        guard (128...16384).contains(w), (128...16384).contains(h) else { throw ScreenFault.display }
        width = w
        height = h
    }

    // Display coordinates are physical viewport pixels, including Windows DPI.
    // Avoid tiny desktops and round to an even raster for the NV12 encoder.
    var desktop: WindowSize {
        let w = Double(width), h = Double(height)
        let floor = max(1, 800/w, 500/h)
        let scale = min(floor, 5120/max(w,h), 2160/min(w,h), sqrt(8_294_400/(w*h)))
        func even(_ value: Double) -> Int { Int(value * scale / 2) * 2 }
        return WindowSize(desktopWidth:max(800,even(w)), desktopHeight:max(500,even(h)))
    }
    private init(desktopWidth w: Int, desktopHeight h: Int) { width = w; height = h }
}

struct Adaptation {
    let layout: Layout
    let size: WindowSize
    let revision: UInt32

    init(layout: Layout, size: WindowSize, revision: UInt32 = 0) {
        self.layout = layout
        self.size = size
        self.revision = revision
    }
    func updated(_ text: String) throws -> Adaptation {
        let items = text.split(separator:" ",omittingEmptySubsequences:false)
        guard items.count == 4, items[0] == "size",
              let step = UInt32(items[1]), step > 0, step-1 == revision,
              let width = Int(items[2]), let height = Int(items[3]),
              text == "size \(step) \(width) \(height)" else { throw ScreenFault.protocolError }
        return Adaptation(layout:layout,size:try WindowSize(width,height),revision:step)
    }
}

struct ResizeInfo: Codable {
    let revision: UInt32
    let width: Int
    let height: Int
    let kind: AppliedLayout
    init(_ a: Adaptation, kind: AppliedLayout) {
        revision = a.revision
        width = a.size.width
        height = a.size.height
        self.kind = kind
    }
    func scale(monitor: Monitor, quality: Bool) -> Double {
        // Keep enough pixels for a full-bleed view when the original display
        // has a different shape. Bound by both the codec and the profile.
        let w = Double(monitor.width), h = Double(monitor.height)
        let fill = max(Double(width)/w,Double(height)/h)
        let long = (quality ? 5120.0 : 3840.0)/max(w,h)
        let short = (quality ? 2160.0 : 1440.0)/min(w,h)
        let budget = sqrt((quality ? 8_294_400.0 : 4_147_200.0)/(w*h))
        return min(1.0,fill,long,short,budget)
    }
}
