import Foundation
import VideoToolbox
import CoreMedia
import CoreVideo
import CoreGraphics

struct Monitor: Codable {
    let id: UInt32
    let width: Int
    let height: Int
}
enum VideoCodec: String, Codable {
    case h264, hevc
    var type: CMVideoCodecType { self == .hevc ? kCMVideoCodecType_HEVC : kCMVideoCodecType_H264 }
    var level: CFString { self == .hevc ? kVTProfileLevel_HEVC_Main_AutoLevel : kVTProfileLevel_H264_High_AutoLevel }
    var title: String { self == .hevc ? "HEVC" : "H.264" }
}
struct Picture: Codable {
    let codec: VideoCodec
    let width: Int
    let height: Int
    let fps: Int
    let bitrate: Int
    let display: UInt32
    let screens: [Monitor]
    let diagnostic: Bool
    let packed: Bool
    let sourceHz: Int?
    let localCursor: Bool
    let resize: ResizeInfo?
    init(_ monitor: Monitor, others: [Monitor], request: Request, refreshRate: Double = 0,
         resize: ResizeInfo? = nil) throws {
        self.resize = resize
        guard monitor.width > 0, monitor.height > 0 else { throw ScreenFault.display }
        let quality = request.fullSize
        let rapid = request.fast
        codec = request.profile == "ultra" ? .hevc : .h264
        let wide = max(monitor.width,monitor.height) >= 3 * min(monitor.width,monitor.height)
        let long: Double = wide ? (quality ? 5120 : 3840) : (quality ? 3840 : 2560)
        let short: Double = wide ? (quality ? 1440 : 1080) : (quality ? 2160 : 1440)
        let ratio = resize?.scale(monitor:monitor,quality:quality) ?? min(1.0, long / Double(max(monitor.width,monitor.height)),
                        short / Double(min(monitor.width,monitor.height)))
        func size(_ n: Int) -> Int { Int(Double(n)*ratio/2) * 2 }
        func aligned(_ value: Int) -> Int { value > 4096 ? value/4*4 : value }
        width = aligned(size(monitor.width))
        height = aligned(size(monitor.height))
        packed = max(width,height) > 4096
        guard min(width,height) >= 64 else { throw ScreenFault.display }
        // Zero is common on variable-refresh displays. A synthetic source
        // never queries or advertises the physical display's refresh rate.
        let hz = Int(exactly: refreshRate.rounded()) ?? 0
        sourceHz = hz > 0 && !request.diagnostic ? hz : nil
        localCursor = rapid && request.control
        fps = rapid && (sourceHz ?? 120) >= 120 ? 120 : 60
        // Allow roughly the Smooth per-frame budget at 120 Hz, with the
        // same LAN headroom as Quality. A 60 Hz fallback keeps Smooth rates.
        if quality {
            bitrate = min(60_000_000,max(20_000_000,width*height*16))
        } else if fps == 120 {
            bitrate = min(60_000_000,max(16_000_000,width*height*16))
        } else {
            bitrate = min(34_000_000,max(8_000_000,width*height*8))
        }
        display = monitor.id
        screens = others
        diagnostic = request.diagnostic
    }

    // At 120 Hz the low-latency rate controller on the M4 keeps up at
    // 2560x1440 but can fall behind on a moving 3840x1080 desktop.
    var largeFrame: Bool { width * height > 3840 * 1080 }
    var standardEncoder: Bool { codec == .hevc || largeFrame || (fps == 120 && width * height > 2560 * 1440) }
    var highRate: Bool { bitrate > 34_000_000 }

    func canEncode(inFlight: Int, unacknowledged: [Int], target: Int? = nil) -> Bool {
        if codec == .hevc {
            // The HEVC engine needs a little more overlap at full G9 size.
            // Preserve a byte limit even on receivers with a slow decoder.
            let budget = 4 * (target ?? bitrate) / (8 * fps)
            return inFlight < 5 && (inFlight < 2 || unacknowledged.reduce(0,+) < budget)
        }
        if fps == 120 {
            // Count encode and transit together. The standard encoder has
            // one extra frame in flight, with the same network byte limit.
            let budget = 3 * bitrate / (8 * fps)
            return inFlight < (standardEncoder ? 4 : 3) &&
                   (inFlight < 2 || unacknowledged.reduce(0, +) < budget)
        }
        guard highRate else { return inFlight < 3 }
        // A 4K encode may still be in progress while earlier frames travel
        // over SSH. During bursts keep only the latest uncompressed input
        // once four typical frames' worth of bytes are waiting for the PC.
        let budget = 4 * bitrate / (8 * fps)
        return inFlight < (largeFrame ? 6 : 4) &&
               (inFlight < 2 || unacknowledged.reduce(0, +) < budget)
    }
}

// One access unit per message. WebCodecs accepts Annex B directly,
// including the parameter sets prepended to each independently decodable IDR.
enum AnnexB {
    static func convert(_ sample: CMSampleBuffer, codec: VideoCodec) throws -> (UInt8,Data) {
        guard CMSampleBufferDataIsReady(sample), let block = CMSampleBufferGetDataBuffer(sample),
              let desc = CMSampleBufferGetFormatDescription(sample),
              CMFormatDescriptionGetMediaSubType(desc) == codec.type else { throw ScreenFault.encoder }
        let size = CMBlockBufferGetDataLength(block)
        guard size > 4, size < 8_388_608 else { throw ScreenFault.encoder }
        let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[CFString:Any]]
        let key = !(attachments?.first?[kCMSampleAttachmentKey_NotSync] as? Bool ?? false)
        var data = Data()
        data.reserveCapacity(size + 128)
        if key {
            let parameter = codec == .hevc ? CMVideoFormatDescriptionGetHEVCParameterSetAtIndex
                                           : CMVideoFormatDescriptionGetH264ParameterSetAtIndex
            var count = 0, length: Int32 = 0
            guard parameter(desc,0,nil,nil,&count,&length) == noErr, length == 4,
                  count >= (codec == .hevc ? 3 : 2), count <= 16
            else { throw ScreenFault.encoder }
            for i in 0..<count {
                var bytes: UnsafePointer<UInt8>?
                var n = 0
                guard parameter(desc,i,&bytes,&n,nil,nil) == noErr, let bytes, n > 0, n < 65536
                else { throw ScreenFault.encoder }
                data.append(contentsOf: [0,0,0,1])
                if codec == .h264, let sps = OrderedH264.restricted(UnsafeBufferPointer(start:bytes,count:n)) {
                    data.append(contentsOf:sps)
                } else {
                    data.append(bytes,count:n)
                }
            }
        }
        let start = data.count
        data.count += size
        try data.withUnsafeMutableBytes { raw in
            let bytes = raw.bindMemory(to: UInt8.self)
            guard CMBlockBufferCopyDataBytes(block,atOffset: 0,dataLength: size,destination: raw.baseAddress! + start) == noErr
            else { throw ScreenFault.encoder }
            var i = start
            while i < bytes.count {
                guard i+4 <= bytes.count else { throw ScreenFault.encoder }
                let length = Int(bytes[i]) << 24 | Int(bytes[i+1]) << 16 | Int(bytes[i+2]) << 8 | Int(bytes[i+3])
                guard length > 0, length <= bytes.count - i - 4 else { throw ScreenFault.encoder }
                bytes[i] = 0; bytes[i+1] = 0; bytes[i+2] = 0; bytes[i+3] = 1
                i += 4 + length
            }
        }
        return (key ? 75 : 86,data)
    }
}

// The encoder queue owns VideoToolbox and the in-flight window. At 120 Hz
// the source can replace a pending raw image even during a blocking encode.
// The send queue preserves every compressed reference picture in order.
final class Encoder: @unchecked Sendable {
    private let queue = DispatchQueue(label: "fr.dendro.screen.encode", qos: .userInteractive)
    private let capture = DispatchQueue(label: "fr.dendro.screen.capture", qos: .userInteractive)
    var sourceQueue: DispatchQueue { info.fps == 120 ? capture : queue }
    private let send = DispatchQueue(label: "fr.dendro.screen.send", qos: .userInteractive)
    let info: Picture
    private var vt: VTCompressionSession?
    private let packing: Packing
    private let link: Wire
    private let failed: (ScreenFault)->Void
    private var outstanding = 0
    private struct Sent {
        let size: Int
        let start: UInt64
        let key: Bool
    }
    private var sent: [Sent] = []
    private var adaptive: AdaptiveBitrate?
    private let inputLock = NSLock()
    private var latest: CVPixelBuffer?
    private var closed = false
    private var first: UInt64 = 0
    private var last: Int64 = -1
    private var encoded: UInt64 = 0
    init(info: Picture, link: Wire, failed: @escaping (ScreenFault)->Void) throws {
        self.info = info
        if info.codec == .hevc { adaptive = AdaptiveBitrate(maximum:info.bitrate,fps:info.fps) }
        self.packing = Packing(info)
        self.link = link
        self.failed = failed
        let hw = kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder
        let low = kVTVideoEncoderSpecification_EnableLowLatencyRateControl
        let specs = info.standardEncoder ? [[hw: true]] : [[hw: true, low: true], [hw: true]]
        for spec in specs {
            let code = VTCompressionSessionCreate(allocator: nil, width: Int32(packing.width), height: Int32(packing.height),
                codecType: info.codec.type, encoderSpecification: spec as CFDictionary,
                imageBufferAttributes: nil, compressedDataAllocator: nil, outputCallback: nil,
                refcon: nil, compressionSessionOut: &vt)
            if code == noErr && vt != nil { break }
        }
        guard let vt else { throw ScreenFault.encoder }
        let settings: [CFString:Any] = [
            kVTCompressionPropertyKey_ProfileLevel: info.codec.level,
            kVTCompressionPropertyKey_RealTime: true,
            kVTCompressionPropertyKey_AllowFrameReordering: false,
            kVTCompressionPropertyKey_ExpectedFrameRate: info.fps,
            // SSH is reliable and each new session starts with an IDR. Spacing
            // large key frames saves bandwidth during continuous motion.
            kVTCompressionPropertyKey_MaxKeyFrameInterval: info.fps * (info.highRate ? 30 : 2),
            kVTCompressionPropertyKey_AverageBitRate: info.bitrate
        ]
        for (key,value) in settings {
            guard VTSessionSetProperty(vt, key: key, value: value as CFTypeRef) == noErr else {
                VTCompressionSessionInvalidate(vt)
                throw ScreenFault.encoder
            }
        }
        if info.highRate || adaptive != nil {
            Self.limitPeak(vt,bitrate:adaptive?.target ?? 60_000_000)
        }
        guard VTCompressionSessionPrepareToEncodeFrames(vt) == noErr else {
            VTCompressionSessionInvalidate(vt)
            throw ScreenFault.encoder
        }
    }
    private static func limitPeak(_ vt: VTCompressionSession, bitrate: Int) {
        // 120% of the nominal bitrate over 200 ms. Keep the existing
        // H.264 peak of 72 Mb/s and adjust it with HEVC rate changes.
        let peak = [NSNumber(value:bitrate*3/100),NSNumber(value:0.2)] as CFArray
        _ = VTSessionSetProperty(vt,key:kVTCompressionPropertyKey_DataRateLimits,value:peak)
    }
    func close() {
        inputLock.withLock {
            closed = true
            latest = nil
        }
        queue.async { [self] in
            if let vt { VTCompressionSessionInvalidate(vt) }
            vt = nil
        }
    }
    func acknowledge() {
        let now = DispatchTime.now().uptimeNanoseconds
        queue.async { [weak self] in
            guard let self, let vt = self.vt, !self.sent.isEmpty else { return }
            self.outstanding -= 1
            let frame = self.sent.removeFirst()
            if let next = self.adaptive?.delivered(sent:frame.start,now:now,size:frame.size,key:frame.key) {
                // Some encoder versions only accept rate controls before
                // the first frame. Keep the working stream in that case.
                if VTSessionSetProperty(vt,key:kVTCompressionPropertyKey_AverageBitRate,
                                        value:NSNumber(value:next)) == noErr {
                    Self.limitPeak(vt,bitrate:next)
                } else {
                    self.adaptive = nil
                }
            }
            self.flush()
        }
    }
    func submit(_ image: CVPixelBuffer) {
        dispatchPrecondition(condition: .onQueue(sourceQueue))
        let wake = inputLock.withLock {
            guard !closed else { return false }
            let empty = latest == nil
            latest = image
            return empty
        }
        // An existing image already has a flush scheduled or is waiting
        // for an acknowledgement. Do not enqueue a work item per image.
        guard wake else { return }
        if info.fps == 120 {
            queue.async { [weak self] in self?.flush() }
        } else {
            flush()
        }
    }
    private func takeLatest() -> CVPixelBuffer? {
        inputLock.withLock {
            defer { latest = nil }
            return latest
        }
    }
    private func flush() {
        dispatchPrecondition(condition: .onQueue(queue))
        guard let vt, info.canEncode(inFlight:outstanding,unacknowledged:sent.map(\.size),
                                    target:adaptive?.target),
              let image = takeLatest() else { return }
        let frame: CVPixelBuffer
        do { frame = info.packed ? try packing.encode(image) : image }
        catch { failed(.encoder); return }
        let now = DispatchTime.now().uptimeNanoseconds
        if first == 0 { first = now }
        last = max(last + 1, Int64((now-first)/1000))
        outstanding += 1
        let pts = CMTime(value: last,timescale: 1_000_000)
        let duration = CMTime(value: 1,timescale: Int32(info.fps))
        let status = VTCompressionSessionEncodeFrame(vt, imageBuffer: frame, presentationTimeStamp: pts,
            duration: duration, frameProperties: nil, infoFlagsOut: nil) { [weak self] code, flags, sample in
            guard let self else { return }
            // Never wait behind the next hardware encode to send a frame
            // which is ready now.
            self.send.async { [self] in
                guard !self.inputLock.withLock({ self.closed }) else { return }
                if code == noErr && flags.contains(.frameDropped) {
                    self.queue.async {
                        self.outstanding -= 1
                        self.flush()
                    }
                    return
                }
                guard code == noErr, let sample else { self.failed(.encoder); return }
                do {
                    let (type,bytes) = try AnnexB.convert(sample,codec:self.info.codec)
                    if self.encoded == 0 && type != 75 { throw ScreenFault.encoder }
                    self.encoded += 1
                    // Queue the accounting before the PC can acknowledge it.
                    let frame = Sent(size:bytes.count,start:DispatchTime.now().uptimeNanoseconds,key:type==75)
                    self.queue.async { self.sent.append(frame) }
                    do { try self.link.packet(type,bytes,revision:self.info.resize?.revision ?? 0) } catch { self.failed(.closed) }
                } catch { self.failed(.encoder) }
            }
        }
        if status != noErr { failed(.encoder) }
    }
}
