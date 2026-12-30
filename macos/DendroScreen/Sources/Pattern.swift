import Foundation
import CoreVideo
import CoreGraphics
import CoreText

// The diagnostic path has no reference to a display or an input source.
// It exercises the real compressor, SSH link and decoder with a moving chart.
final class TestPattern: @unchecked Sendable {
    private let pool: CVPixelBufferPool
    private let encoder: Encoder
    private let failed: (ScreenFault)->Void
    private let tick: DispatchSourceTimer
    private let card: CGImage?
    private let rapid: NV12Chart?
    private var frame = 0

    init(_ encoder: Encoder, failed: @escaping (ScreenFault)->Void) throws {
        self.encoder = encoder
        self.failed = failed
        tick = DispatchSource.makeTimerSource(queue: encoder.sourceQueue)
        let info = encoder.info
        let nv12 = info.fps == 120 || info.codec == .hevc
        let config: [CFString:Any] = [
            kCVPixelBufferPixelFormatTypeKey: nv12 ? kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
                                                 : kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey: info.width, kCVPixelBufferHeightKey: info.height,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as [String:String]
        ]
        var tmp: CVPixelBufferPool?
        guard CVPixelBufferPoolCreate(nil,nil,config as CFDictionary,&tmp) == kCVReturnSuccess, let tmp else {
            throw ScreenFault.encoder
        }
        pool = tmp
        guard let c = Self.context(nil,info.width,info.height,0) else { throw ScreenFault.encoder }
        let scale = CGFloat(info.height)/900
        c.scaleBy(x:scale,y:scale)
        let w = CGFloat(info.width)/scale
        c.setFillColor(red:0.035,green:0.07,blue:0.082,alpha:1)
        c.fill(CGRect(x:0,y:0,width:w,height:900))
        if w > 1800 {
            for i in 0..<18 {
                let d = CGFloat(328 + 38*i)
                c.setStrokeColor(red:0.1,green:0.64,blue:0.62,alpha:CGFloat(18-i)/32)
                c.setLineWidth(4)
                c.strokeEllipse(in:CGRect(x:160-d/2,y:220-d/2,width:d,height:d))
            }
        }
        c.translateBy(x:(w-1600)/2,y:0)
        Self.paint(c, info)
        if nv12 {
            // A full-width moving ruler crosses the centre of the G9.
            // Leave the text, colour bars and outside border stationary.
            for i in 0..<120 {
                let x = (1600-w)/2 + CGFloat(i)*w/120
                let h = CGFloat(24 + (i*37)%109)
                c.setFillColor(red:0.21,green:0.83,blue:0.74,alpha:0.92)
                c.fill(CGRect(x:x,y:45,width:w/200,height:h))
                c.setFillColor(gray:1,alpha:0.85)
                c.fill(CGRect(x:x,y:35,width:2,height:i%10 == 0 ? 148 : 9))
            }
        }
        c.setStrokeColor(gray:0.82,alpha:0.8)
        c.setLineWidth(2)
        c.stroke(CGRect(x:(1600-w)/2+12,y:12,width:w-24,height:876))
        if nv12 {
            c.flush()
            rapid = try withExtendedLifetime(c) {
                guard let base = c.data else { throw ScreenFault.encoder }
                let bytes = UnsafeRawBufferPointer(start:base,count:c.bytesPerRow*info.height)
                return try NV12Chart(bytes,width:info.width,height:info.height,rowBytes:c.bytesPerRow)
            }
            card = nil
        } else {
            guard let image = c.makeImage() else { throw ScreenFault.encoder }
            card = image
            rapid = nil
        }
    }

    private static func context(_ pointer: UnsafeMutableRawPointer?, _ w: Int, _ h: Int, _ row: Int) -> CGContext? {
        CGContext(data: pointer,width: w,height: h,bitsPerComponent: 8,bytesPerRow: row,
                  space: CGColorSpaceCreateDeviceRGB(),bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue |
                    CGBitmapInfo.byteOrder32Little.rawValue)
    }

    private static func paint(_ c: CGContext, _ info: Picture) {
        func label(_ value: String, _ x: CGFloat, _ y: CGFloat, _ size: CGFloat, weight: Bool = false) {
            let font = CTFontCreateWithName((weight ? "HelveticaNeue-Bold" : "HelveticaNeue") as CFString, size, nil)
            let attr: [CFString:Any] = [kCTFontAttributeName:font, kCTForegroundColorAttributeName:CGColor(gray:1,alpha:1)]
            let str = CFAttributedStringCreate(nil,value as CFString,attr as CFDictionary)!
            c.textPosition = CGPoint(x:x,y:y)
            CTLineDraw(CTLineCreateWithAttributedString(str),c)
        }
        for i in 0..<18 {
            c.setStrokeColor(red:0.1,green:0.64,blue:0.62,alpha:CGFloat(18-i)/25)
            c.setLineWidth(4)
            let size = CGFloat(350 + 38*i)
            c.strokeEllipse(in:CGRect(x:1320-size/2,y:632-size/2,width:size,height:size))
        }
        label("DENDRO    /    ÉCRAN",112,759,22,weight:true)
        label("Mire vidéo",108,567,98,weight:true)
        label("\(info.width) × \(info.height)    ·    \(info.fps) i/s    ·    \(info.codec.title)",114,494,35)
        label("Test de la liaison locale avec le Mac mini",115,427,25)
        label("Aucune capture du bureau",115,383,25)
        for (i,color) in [(0.92,0.93,0.91),(1.0,0.8,0.28),(0.96,0.35,0.28),(0.78,0.38,0.73),
                          (0.32,0.46,0.92),(0.25,0.8,0.91),(0.26,0.82,0.63)].enumerated() {
            c.setFillColor(red:color.0,green:color.1,blue:color.2,alpha:1)
            c.fill(CGRect(x:116 + i*82,y:250,width:77,height:54))
        }
        for i in 0..<200 {
            c.setFillColor(gray:i%2 == 0 ? 1:0,alpha:1)
            c.fill(CGRect(x:730+i,y:250,width:1,height:54))
        }
        c.setFillColor(gray:1,alpha:0.18)
        c.fill(CGRect(x:118,y:116,width:1360,height:4))
    }
    func begin() {
        tick.setEventHandler { [weak self] in self?.draw() }
        tick.schedule(deadline:.now(),repeating:.nanoseconds(1_000_000_000/encoder.info.fps),
                      leeway:rapid == nil ? .milliseconds(1) : .microseconds(250))
        tick.resume()
    }
    func stop() { tick.cancel() }
    private func draw() {
        var pixel: CVPixelBuffer?
        guard CVPixelBufferPoolCreatePixelBuffer(nil,pool,&pixel) == kCVReturnSuccess, let pixel else {
            failed(.encoder); return
        }
        if let rapid {
            do { try rapid.render(pixel,frame:frame) } catch { failed(.encoder); return }
            encoder.submit(pixel)
            frame += 1
            return
        }
        guard let card else { failed(.encoder); return }
        let info = encoder.info
        guard CVPixelBufferLockBaseAddress(pixel,[]) == kCVReturnSuccess else { failed(.encoder); return }
        if let c = Self.context(CVPixelBufferGetBaseAddress(pixel),info.width,info.height,CVPixelBufferGetBytesPerRow(pixel)) {
            c.draw(card, in: CGRect(x:0,y:0,width:info.width,height:info.height))
            let scale = CGFloat(info.height)/900
            c.scaleBy(x:scale,y:scale)
            c.translateBy(x:(CGFloat(info.width)/scale-1600)/2,y:0)
            let t = Double(frame)/Double(info.fps)*Double.pi
            c.setFillColor(red:0.38,green:0.94,blue:0.73,alpha:1)
            c.fillEllipse(in: CGRect(x:782-678*cos(t),y:102,width:32,height:32))
            c.fillEllipse(in: CGRect(x:1304 + 176*cos(t),y:616 + 176*sin(t),width:32,height:32))
            c.flush()
        } else {
            CVPixelBufferUnlockBaseAddress(pixel,[])
            failed(.encoder); return
        }
        CVPixelBufferUnlockBaseAddress(pixel,[])
        encoder.submit(pixel)
        frame += 1
    }
}
