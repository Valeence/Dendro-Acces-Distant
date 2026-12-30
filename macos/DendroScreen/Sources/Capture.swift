import Foundation
import ScreenCaptureKit
import CoreMedia
import CoreGraphics
import ApplicationServices

enum Access {
    static var recording: Bool { CGPreflightScreenCaptureAccess() }
    static var canControl: Bool { AXIsProcessTrusted() && CGPreflightPostEventAccess() }
    static var unlocked: Bool {
        guard let d = CGSessionCopyCurrentDictionary() as? [String:Any] else { return false }
        return (d[kCGSessionUserIDKey as String] as? UInt32) == getuid()
            && (d[kCGSessionOnConsoleKey as String] as? Bool) == true
            && (d[kCGSessionLoginDoneKey as String] as? Bool) == true
            && (d["CGSSessionScreenIsLocked"] as? Bool) != true
    }
    static func verify(_ request: Request) throws {
        guard !request.diagnostic else { return }
        guard unlocked else { throw ScreenFault.locked }
        guard recording else { throw ScreenFault.recording }
        if request.control && !canControl { throw ScreenFault.accessibility }
    }
}

final class LiveCapture: NSObject, SCStreamOutput, SCStreamDelegate {
    private var stream: SCStream?
    private let encoder: Encoder
    private let failed: (ScreenFault)->Void
    init(encoder: Encoder, failed: @escaping (ScreenFault)->Void) {
        self.encoder = encoder
        self.failed = failed
    }

    private static func spec(_ screen: SCDisplay) -> Monitor {
        let scale = Double(SCContentFilter(display: screen, excludingWindows: []).pointPixelScale)
        let bounds = CGDisplayBounds(screen.displayID)
        return Monitor(id: screen.displayID, width: Int((bounds.width * scale).rounded()),
                       height: Int((bounds.height * scale).rounded()))
    }
    static func choose(_ request: Request, source: UInt32, captureID: UInt32,
                       resize: ResizeInfo?) async throws -> (SCDisplay,Picture) {
        try Access.verify(request)
        // ScreenCaptureKit can publish the new display after CoreGraphics.
        // Never substitute a different display, even briefly.
        var displays = [SCDisplay]()
        for attempt in 0..<4 {
            if attempt > 0 {
                try await Task.sleep(nanoseconds:100_000_000)
                try Access.verify(request)
            }
            let content = try await SCShareableContent.excludingDesktopWindows(false,onScreenWindowsOnly:true)
            displays = content.displays.filter { CGDisplayIsActive($0.displayID) != 0 }
            if captureID == source || displays.contains(where:{ $0.displayID == captureID }) { break }
        }
        guard let display = displays.first(where: { $0.displayID == captureID }) else { throw ScreenFault.display }
        let rate = CGDisplayCopyDisplayMode(captureID)?.refreshRate ?? 0
        let raster = spec(display)
        // The temporary display is an implementation detail. Preserve the
        // physical display selected and authenticated by Windows.
        let monitor = Monitor(id:source,width:raster.width,height:raster.height)
        let others = displays.filter { $0.displayID != captureID && $0.displayID != source }
        let info = try Picture(monitor,others:[monitor]+others.prefix(15).map(spec),
                               request:request,refreshRate:rate,resize:resize)
        return (display,info)
    }

    func begin(_ screen: SCDisplay) async throws {
        let filter = SCContentFilter(display: screen, excludingWindows: [])
        let config = SCStreamConfiguration()
        config.width = encoder.info.width
        config.height = encoder.info.height
        config.minimumFrameInterval = CMTime(value: 1,timescale: Int32(encoder.info.fps))
        // Leave capture a free surface while VideoToolbox holds its inputs.
        config.queueDepth = encoder.info.fps == 120 ? 5 : 3
        config.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        config.colorMatrix = kCVImageBufferYCbCrMatrix_ITU_R_709_2
        config.colorSpaceName = CGColorSpace.sRGB
        // Only the paired controller may substitute its local pointer. This
        // changes the captured video, never the cursor on the Mac itself.
        config.showsCursor = !encoder.info.localCursor
        config.scalesToFit = true
        // Sizing already preserves the aspect. Let the odd pixel of rounding
        // land on content rather than baking a dark border into the frame.
        if encoder.info.resize != nil { config.preservesAspectRatio = false }
        config.capturesAudio = false
        let next = SCStream(filter:filter,configuration:config,delegate:self)
        try next.addStreamOutput(self,type:.screen,sampleHandlerQueue:encoder.sourceQueue)
        stream = next
        try await next.startCapture()
    }
    func stop() {
        stream?.stopCapture(completionHandler: { _ in })
        stream = nil
    }
    func stream(_ stream: SCStream, didStopWithError error: Error) { failed(.capture) }
    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sample.isValid,
              let attachments = CMSampleBufferGetSampleAttachmentsArray(sample,createIfNecessary:false)
                    as? [[SCStreamFrameInfo:Any]],
              let raw = attachments.first?[.status] as? Int, let status = SCFrameStatus(rawValue:raw) else { return }
        switch status {
        case .complete:
            guard let image = CMSampleBufferGetImageBuffer(sample),
                  CVPixelBufferGetWidth(image) == encoder.info.width, CVPixelBufferGetHeight(image) == encoder.info.height
            else { failed(.display); return }
            encoder.submit(image)
        case .blank, .suspended, .stopped:
            failed(.locked)
        default: break
        }
    }
}
