import Foundation
import CoreVideo

// The rapid diagnostic starts with a single Core Graphics BGRA card.
// Convert once to video-range BT.709. Each tick scrolls a strip of that
// card across both halves, in the same NV12 format as ScreenCaptureKit.
struct NV12Chart {
    private let width: Int
    private let height: Int
    private let pixels: [UInt8]

    init(_ bgra: UnsafeRawBufferPointer, width: Int, height: Int, rowBytes: Int) throws {
        guard width > 0, height > 0, width % 2 == 0, height % 2 == 0,
              rowBytes > 0, width <= rowBytes/4, height <= bgra.count/rowBytes else {
            throw ScreenFault.encoder
        }
        self.width = width
        self.height = height
        let area = width*height
        var image = [UInt8](repeating:0,count:area + area/2)
        for y in stride(from:0,to:height,by:2) {
            for x in stride(from:0,to:width,by:2) {
                var r = 0, g = 0, b = 0
                for i in 0..<4 {
                    let row = y + i/2, col = x + i%2
                    let j = row*rowBytes + col*4
                    let red = Int(bgra[j+2]), green = Int(bgra[j+1]), blue = Int(bgra[j])
                    let luma = (47*red + 157*green + 16*blue + 128) >> 8
                    image[row*width + col] = UInt8(16 + luma)
                    r += red; g += green; b += blue
                }
                // One interleaved CbCr pair per 2x2 block.
                let chroma = area + (y/2)*width + x
                let cb = (-26*r - 86*g + 112*b + 512) >> 10
                let cr = (112*r - 102*g - 10*b + 512) >> 10
                image[chroma] = UInt8(128 + cb)
                image[chroma+1] = UInt8(128 + cr)
            }
        }
        pixels = image
    }

    func render(_ dest: CVPixelBuffer, frame: Int) throws {
        guard CVPixelBufferGetPixelFormatType(dest) == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
              CVPixelBufferGetWidth(dest) == width, CVPixelBufferGetHeight(dest) == height,
              CVPixelBufferGetPlaneCount(dest) == 2, frame >= 0,
              CVPixelBufferLockBaseAddress(dest,[]) == kCVReturnSuccess else { throw ScreenFault.encoder }
        defer { CVPixelBufferUnlockBaseAddress(dest,[]) }
        // Even boundaries keep the luma and chroma planes in phase.
        let edge = (width/128)*2
        let span = width-2*edge
        let shift = ((frame % span) * 4) % span
        let first = (height*7/9)/2*2, last = (height*35/36)/2*2
        try pixels.withUnsafeBufferPointer { data in
            guard let start = data.baseAddress else { throw ScreenFault.encoder }
            for plane in 0...1 {
                guard let dst = CVPixelBufferGetBaseAddressOfPlane(dest,plane) else { throw ScreenFault.encoder }
                let rowBytes = CVPixelBufferGetBytesPerRowOfPlane(dest,plane)
                let divisor = plane == 0 ? 1 : 2
                let src = start + (plane == 0 ? 0 : width*height)
                guard rowBytes >= width else { throw ScreenFault.encoder }
                for y in 0..<(height/divisor) {
                    let a = src + y*width, b = dst + y*rowBytes
                    if shift != 0 && y >= first/divisor && y < last/divisor {
                        if edge > 0 {
                            memcpy(b,a,edge)
                            memcpy(b+edge+span,a+edge+span,edge)
                        }
                        memcpy(b+edge,a+edge+shift,span-shift)
                        memcpy(b+edge+span-shift,a+edge,shift)
                    } else {
                        memcpy(b,a,width)
                    }
                }
            }
        }
        CVBufferSetAttachment(dest,kCVImageBufferYCbCrMatrixKey,kCVImageBufferYCbCrMatrix_ITU_R_709_2,.shouldPropagate)
    }
}

// The hardware H.264 encoder accepts a 2560×2880 frame, but rejects a
// 5120×1440 frame on the first encode. Stack both halves in the same access
// unit. One timestamp and one decoder keep the seam in sync, with no scaling.
final class Packing {
    let width: Int
    let height: Int
    let horizontal: Bool
    private var pool: CVPixelBufferPool?
    private var format: OSType?
    init(_ p: Picture) {
        horizontal = p.width > p.height
        width = !p.packed ? p.width : horizontal ? p.width/2 : p.width*2
        height = !p.packed ? p.height : horizontal ? p.height*2 : p.height/2
    }
    private func reserve(_ type: OSType) throws -> CVPixelBuffer {
        if pool == nil || type != format {
            let config: [CFString:Any] = [
                kCVPixelBufferPixelFormatTypeKey:type,
                kCVPixelBufferWidthKey:width, kCVPixelBufferHeightKey:height,
                kCVPixelBufferIOSurfacePropertiesKey:[:] as [String:String]
            ]
            guard CVPixelBufferPoolCreate(nil,nil,config as CFDictionary,&pool) == kCVReturnSuccess else {
                throw ScreenFault.encoder
            }
            format = type
        }
        var result: CVPixelBuffer?
        guard let pool, CVPixelBufferPoolCreatePixelBuffer(nil,pool,&result) == kCVReturnSuccess, let result else {
            throw ScreenFault.encoder
        }
        return result
    }
    func encode(_ source: CVPixelBuffer) throws -> CVPixelBuffer {
        let type = CVPixelBufferGetPixelFormatType(source)
        let rgb = type == kCVPixelFormatType_32BGRA
        guard rgb || type == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
              CVPixelBufferGetWidth(source) == (horizontal ? width*2 : width/2),
              CVPixelBufferGetHeight(source) == (horizontal ? height/2 : height*2) else { throw ScreenFault.encoder }
        let dest = try reserve(type)
        guard CVPixelBufferLockBaseAddress(source,.readOnly) == kCVReturnSuccess else { throw ScreenFault.encoder }
        defer { CVPixelBufferUnlockBaseAddress(source,.readOnly) }
        guard CVPixelBufferLockBaseAddress(dest,[]) == kCVReturnSuccess else { throw ScreenFault.encoder }
        defer { CVPixelBufferUnlockBaseAddress(dest,[]) }
        for plane in 0..<(rgb ? 1 : 2) {
            guard let src = rgb ? CVPixelBufferGetBaseAddress(source) : CVPixelBufferGetBaseAddressOfPlane(source,plane),
                  let dst = rgb ? CVPixelBufferGetBaseAddress(dest) : CVPixelBufferGetBaseAddressOfPlane(dest,plane)
            else { throw ScreenFault.encoder }
            let a = rgb ? CVPixelBufferGetBytesPerRow(source) : CVPixelBufferGetBytesPerRowOfPlane(source,plane)
            let b = rgb ? CVPixelBufferGetBytesPerRow(dest) : CVPixelBufferGetBytesPerRowOfPlane(dest,plane)
            let bytes = (horizontal ? width : width/2) * (rgb ? 4 : 1)
            let rows = (horizontal ? height/2 : height) / (plane == 0 ? 1 : 2)
            let inOffset = horizontal ? bytes : a*rows
            let outOffset = horizontal ? b*rows : bytes
            for y in 0..<rows {
                memcpy(dst+b*y,src+a*y,bytes)
                memcpy(dst+b*y+outOffset,src+a*y+inOffset,bytes)
            }
        }
        CVBufferPropagateAttachments(source,dest)
        return dest
    }
}
