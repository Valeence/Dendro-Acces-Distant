import Foundation

// VideoToolbox is configured with AllowFrameReordering = false. Some of its
// hardware encoders omit the corresponding H.264 VUI restriction. A receiver
// can then buffer a full decoded picture buffer before showing the first frame.
// Signal zero reordered pictures on these locally produced streams only.
// H.264 sections 7.3.2.1.1 and E.1.1. Preserve all colour and timing fields.
enum OrderedH264 {
    private enum Skip: Error { case unsupported }
    private struct Reader {
        var bits: [UInt8] = []
        var position = 0

        init(_ nal: UnsafeBufferPointer<UInt8>) throws {
            guard (5...512).contains(nal.count), nal[0] & 0x9f == 7, nal[1] == 100 else {
                throw Skip.unsupported
            }
            var zeros = 0
            for i in 1..<nal.count {
                let b = nal[i]
                if zeros == 2 && b == 3 {
                    guard i+1 < nal.count, nal[i+1] <= 3 else { throw Skip.unsupported }
                    zeros = 0
                    continue
                }
                zeros = b == 0 ? zeros+1 : 0
                for shift in (0...7).reversed() { bits.append((b >> shift) & 1) }
            }
        }
        mutating func read(_ n: Int = 1) throws -> Int {
            guard position + n <= bits.count else { throw Skip.unsupported }
            var result = 0
            for _ in 0..<n {
                result = result * 2 + Int(bits[position])
                position += 1
            }
            return result
        }
        mutating func skip(_ n: Int) throws {
            guard position + n <= bits.count else { throw Skip.unsupported }
            position += n
        }
        mutating func ue() throws -> Int {
            var n = 0
            while try read() == 0 {
                n += 1
                guard n <= 16 else { throw Skip.unsupported }
            }
            return try (1 << n) - 1 + read(n)
        }
        mutating func layout() throws -> (Int, Int, Bool) {
            // Only progressive, 8-bit High 4:2:0 without scaling lists.
            try skip(24)
            guard try ue() <= 31, try ue() == 1, try ue() == 0, try ue() == 0,
                  try read(2) == 0, try ue() <= 12 else { throw Skip.unsupported }
            switch try ue() {
            case 0: _ = try ue()
            case 2: break
            default: throw Skip.unsupported
            }
            let refs = try ue()
            guard (1...16).contains(refs) else { throw Skip.unsupported }
            try skip(1)
            _ = try ue(); _ = try ue()
            guard try read() == 1 else { throw Skip.unsupported }
            try skip(1)
            if try read() == 1 { for _ in 0..<4 { _ = try ue() } }
            let vui = try read() == 1
            if vui {
                if try read() == 1, try read(8) == 255 { try skip(32) }
                if try read() == 1 { try skip(1) }
                if try read() == 1 {
                    try skip(4)
                    if try read() == 1 { try skip(24) }
                }
                if try read() == 1 { _ = try ue(); _ = try ue() }
                if try read() == 1 { try skip(65) }
                // Do not rewrite HRD parameters or explicit restrictions.
                guard try read(2) == 0 else { throw Skip.unsupported }
                try skip(1)
                guard try read() == 0 else { throw Skip.unsupported }
            }
            let cut = position-1
            guard try read() == 1, bits.count-position < 8,
                  !bits[position...].contains(1) else { throw Skip.unsupported }
            return (cut,refs,vui)
        }
    }

    static func restricted(_ nal: UnsafeBufferPointer<UInt8>) -> [UInt8]? {
        guard var reader = try? Reader(nal),
              let (cut,refs,vui) = try? reader.layout() else { return nil }
        var bits = Array(reader.bits.prefix(cut))
        if !vui { bits += [1,0,0,0,0,0,0,0,0] }
        bits += [1,1] // restriction present, motion across picture boundaries
        // Default byte, bit and motion limits. Zero pictures to reorder,
        // with enough space for every reference advertised by the encoder.
        for value in [2,1,16,16,0,refs] {
            let code = value+1
            let order = Int.bitWidth - 1 - code.leadingZeroBitCount
            bits += [UInt8](repeating:0,count:order)
            for i in (0...order).reversed() { bits.append(UInt8((code >> i) & 1)) }
        }
        bits.append(1)
        while bits.count % 8 != 0 { bits.append(0) }
        var result = [nal[0]]
        for i in stride(from:0,to:bits.count,by:8) {
            let b = bits[i..<(i+8)].reduce(UInt8(0)) { ($0 << 1) | $1 }
            if b <= 3 && result.suffix(2).elementsEqual([0,0]) { result.append(3) }
            result.append(b)
        }
        return result
    }
}
