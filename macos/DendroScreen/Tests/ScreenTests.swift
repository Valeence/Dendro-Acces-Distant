import Foundation
import CoreGraphics
import CoreVideo
import CryptoKit
import Darwin

@main struct ScreenTests {
    static func main() throws {
        func expect(_ cond: @autoclosure () throws -> Bool, _ name: String) throws {
            if try !cond() { fatalError(name) }
        }
        let base = "192.168.11.3"
        func request(_ a: String = "control", _ p: String = "fluid", _ d: String = "0") throws -> Request {
            try Request(source:base,profile:p,access:a,display:d)
        }
        let r = try request()
        for bad in ["127.0.0.1","172.32.0.1","192.169.0.1","100.65.1.3","10.001.2.3","10..1.2.3","::1","10.1.2.3\n"] {
            try expect((try? Request(source:bad,profile:"fluid",access:"control",display:"0")) == nil,"bad IP")
        }
        try expect((try? request("control","fluid","123;")) == nil,"non decimal display")
        try expect((try? request("any")) == nil,"bad mode")
        try expect((try? request("view","rapid120")) == nil,"unknown profile")
        let key = Curve25519.Signing.PrivateKey()
        let pub = key.publicKey.rawRepresentation
        let blob = Data([0,0,0,11])+Data("ssh-ed25519".utf8)+Data([0,0,0,32])+pub
        let allowed = "from=\"\(base)\",restrict,pty ssh-ed25519 \(blob.base64EncodedString()) Dendro-App"
        let nonce = Data(repeating:71,count:32)
        let proof = try pub + key.signature(for:r.signedMessage(nonce))
        try expect(r.check(proof,challenge:nonce,allowed:allowed+"\n"),"paired")
        try expect(r.check(proof,challenge:nonce,allowed:"# previous entry\r\n"+allowed+"\n"),"mixed CRLF")
        try expect(r.check(proof,challenge:nonce,allowed:allowed+"\r\n"),"CRLF")
        try expect(!r.check(proof,challenge:nonce,allowed:""),"removed")
        try expect(!r.check(proof,challenge:nonce,allowed:"# "+allowed),"disabled")
        try expect(!r.check(proof,challenge:Data(repeating:0,count:32),allowed:allowed),"replay")
        try expect(!request("view").check(proof,challenge:nonce,allowed:allowed),"mode")
        try expect(!request("test").check(proof,challenge:nonce,allowed:allowed),"diagnostic")
        try expect(!request("control","quality").check(proof,challenge:nonce,allowed:allowed),"profile")
        let rapid = try request("control","rapid")
        let rapidProof = try pub + key.signature(for:rapid.signedMessage(nonce))
        try expect(rapid.check(rapidProof,challenge:nonce,allowed:allowed),"signed rapid profile")
        try expect(!rapid.check(proof,challenge:nonce,allowed:allowed),"no fluid-to-rapid substitution")
        try expect(!request("view","rapid").check(rapidProof,challenge:nonce,allowed:allowed),"rapid access")
        try expect(!request("test","rapid").check(rapidProof,challenge:nonce,allowed:allowed),"rapid chart")
        let ultra = try request("control","ultra")
        let ultraProof = try pub + key.signature(for:ultra.signedMessage(nonce))
        try expect(ultra.check(ultraProof,challenge:nonce,allowed:allowed),"signed Ultra request")
        try expect(!rapid.check(ultraProof,challenge:nonce,allowed:allowed),"no Ultra-to-Rapid substitution")
        try expect(!ultra.check(rapidProof,challenge:nonce,allowed:allowed),"no Rapid-to-Ultra substitution")
        try expect(!request("view","ultra").check(ultraProof,challenge:nonce,allowed:allowed),"Ultra access")
        try expect(!request("control","fluid","23").check(proof,challenge:nonce,allowed:allowed),"screen")
        print("PASS authorised source, one-time proof and access modes")

        let adaptable = try request("control","rapid.desktop.1739.919")
        let signedSize = try pub + key.signature(for:adaptable.signedMessage(nonce))
        try expect(adaptable.check(signedSize,challenge:nonce,allowed:allowed),"signed window")
        for changed in ["rapid","rapid.desktop.1740.919","rapid.stream.1739.919","fluid.desktop.1739.919"] {
            try expect(!request("control",changed).check(signedSize,challenge:nonce,allowed:allowed),"bound layout")
        }
        try expect((try? request("view","rapid.desktop.1739.919")) == nil,"no desktop in view only")
        try expect(request("view","rapid.stream.1739.919").adaptation?.layout == .stream,"view stream")
        for invalid in ["rapid.desktop.127.900","fluid.stream.800.16385","rapid.desktop.-800.500",
                        "quality.desktop.01280.800","quality.desktop.1280.800.","rapid.other.1000.600"] {
            try expect((try? request("control",invalid)) == nil,"invalid target")
        }
        guard let fit = adaptable.adaptation else { fatalError("no fit") }
        try expect(fit.size.desktop == WindowSize(1738,918),"even source")
        let resized = try fit.updated("size 1 5120 1440")
        try expect(resized.layout == .desktop && resized.revision == 1,"layout immutable")
        for bad in ["size 2 900 600","size 0 900 600","size 01 900 600","size 1 900 0","size 1 1200 900 ",
                    "size 1  1000 800","size 1 -1 800","size 1 900 600\nstop"] {
            try expect((try? fit.updated(bad)) == nil,"invalid resize")
        }
        try expect((try? resized.updated("size 1 5120 1440")) == nil,"no stale resize")
        let actualG9 = Monitor(id:3,width:5120,height:1440)
        let streamFit = ResizeInfo(fit,kind:.stream)
        let filled = try Picture(actualG9,others:[actualG9],request:rapid,refreshRate:240,resize:streamFit)
        try expect(filled.height == 918 && filled.width >= 3266 && filled.width <= 3268,"cover crop budget")
        for (w,h) in [(128,128),(800,500),(1367,765),(1921,1081),(3500,1420),(5120,1440),
                      (5120,2160),(1440,5120),(2048,2048),(16384,16384),(16384,128)] {
            let input = try WindowSize(w,h)
            let size = input.desktop
            try expect(size.width >= 800 && size.height >= 500 && size.width*size.height <= 8_294_400,
                       "desktop bounds")
            let m = Monitor(id:3,width:size.width,height:size.height)
            let details = ResizeInfo(Adaptation(layout:.desktop,size:input),kind:.virtual)
            for profile in ["quality","rapid","fluid","ultra"] {
                let v = try Picture(m,others:[m],request:request("control",profile),refreshRate:120,resize:details)
                let full = profile == "quality" || profile == "ultra"
                try expect(v.width*v.height <= (full ? 8_294_400 : 4_147_200),"resize budget")
                try expect(v.codec == (profile == "ultra" ? .hevc : .h264),"codec bound to profile")
                try expect(v.width%2 == 0 && v.height%2 == 0,"NV12")
                try expect(!v.packed || max(v.width,v.height)%4 == 0,"packed seam")
                if w == 5120 && h == 1440 {
                    try expect(v.width == (full ? 5120 : 3840),"G9 adaptive")
                }
            }
        }
        print("PASS signed window, view-only restrictions, consecutive sizes, cover, 32:9 and pixel budgets")

        for (w,h,fw,fh,qw,qh) in [(5120,1440,3840,1080,5120,1440),(3840,2160,2560,1440,3840,2160),
                                   (2560,1440,2560,1440,2560,1440),(1440,2560,1440,2560,1440,2560),
                                   (1440,5120,1080,3840,1440,5120),(1280,720,1280,720,1280,720)] {
            let m = Monitor(id:1,width:w,height:h)
            let f = try Picture(m,others:[m],request:r)
            let q = try Picture(m,others:[m],request:request("view","quality"))
            let u = try Picture(m,others:[m],request:ultra,refreshRate:240)
            try expect(u.width == qw && u.height == qh && u.fps == 120 && u.packed == q.packed,"Ultra geometry")
            try expect(u.standardEncoder && u.localCursor && u.codec == .hevc && u.bitrate == q.bitrate,"Ultra HEVC")
            try expect(u.canEncode(inFlight:4,unacknowledged:[]) &&
                       !u.canEncode(inFlight:5,unacknowledged:[]),"Ultra bounded window")
            let bound = 4*u.bitrate/(8*120)
            try expect(!u.canEncode(inFlight:2,unacknowledged:[bound]),"Ultra byte limit")
            try expect(u.canEncode(inFlight:1,unacknowledged:[bound*4]),"Ultra large sync frame")
            try expect(!u.canEncode(inFlight:2,unacknowledged:[bound/2],target:u.bitrate/2),"adaptive limit")
            try expect(f.width == fw && f.height == fh && f.fps == 60,"fluid")
            try expect(q.width == qw && q.height == qh && q.fps == 60,"quality")
            try expect(q.bitrate > f.bitrate && q.bitrate <= 60_000_000,"quality bitrate")
            try expect(!f.highRate && !f.largeFrame && f.canEncode(inFlight:2,unacknowledged:[128]),
                       "smooth keeps low-latency settings")
            try expect(!f.canEncode(inFlight:3,unacknowledged:[]),"smooth in-flight limit")
            let large = (max(w,h) == 5120 || (max(w,h) == 3840 && min(w,h) == 2160))
            try expect(q.largeFrame == large && q.standardEncoder == large && !f.standardEncoder,
                       "hardware encoder choice")
            let window = large ? 6 : (q.highRate ? 4 : 3)
            try expect(q.canEncode(inFlight:window-1,unacknowledged:[]) &&
                       !q.canEncode(inFlight:window,unacknowledged:[]),"bounded capture window")
            if q.highRate {
                let bytes = 4*q.bitrate/(8*q.fps)
                try expect(!q.canEncode(inFlight:2,unacknowledged:[bytes-1,1]),"backpressure")
                try expect(q.canEncode(inFlight:2,unacknowledged:[bytes-1]),"resume after ack")
                try expect(q.canEncode(inFlight:1,unacknowledged:[bytes+1]),"keep pipeline active")
            }
            let d = try Picture(m,others:[m],request:request("test","quality"))
            try expect(d.fps == q.fps && d.width == qw && d.height == qh &&
                       d.bitrate == q.bitrate && d.diagnostic,"diagnostic matches live profile")
            let fast = try Picture(m,others:[m],request:rapid,refreshRate:120)
            let test = try Picture(m,others:[m],request:request("test","rapid"),refreshRate:60)
            try expect(fast.width == fw && fast.height == fh && !fast.packed &&
                       fast.fps == 120 && fast.localCursor && fast.sourceHz == 120,"rapid dimensions")
            try expect(test.width == fw && test.height == fh && test.fps == 120 &&
                       test.diagnostic && !test.localCursor && test.sourceHz == nil,"independent rapid chart")
            try expect(test.bitrate == fast.bitrate && fast.bitrate > f.bitrate &&
                       fast.bitrate <= 60_000_000,"rapid bitrate")
            let budget = 3*fast.bitrate/(8*fast.fps)
            let wideRapid = fw*fh > 2560*1440
            let fastWindow = wideRapid ? 4 : 3
            try expect(fast.standardEncoder == wideRapid && test.standardEncoder == wideRapid,
                       "rapid encoder choice")
            try expect(fast.canEncode(inFlight:fastWindow-1,unacknowledged:[]) &&
                       !fast.canEncode(inFlight:fastWindow,unacknowledged:[]),"rapid bounds hardware queue")
            try expect(!fast.canEncode(inFlight:2,unacknowledged:[budget-1,1]),"rapid byte limit")
            try expect(fast.canEncode(inFlight:2,unacknowledged:[budget-1]),"rapid resume")
            try expect(fast.canEncode(inFlight:1,unacknowledged:[budget+1]),"rapid oversize key frame")
        }
        print("PASS 60 fps, G9, 4K, native 1440p, portrait, small displays and backpressure")

        let monitor = Monitor(id:32,width:5120,height:1440)
        let rates: [(Double,Int?,Int)] = [
            (0,nil,120), (.nan,nil,120), (59.94,60,60), (90,90,60),
            (119.4,119,60), (119.88,120,120), (240,240,120)
        ]
        for (rate,hz,fps) in rates {
            let u = try Picture(monitor,others:[monitor],request:ultra,refreshRate:rate)
            let watch = try Picture(monitor,others:[monitor],request:request("view","ultra"),refreshRate:rate)
            try expect(u.fps == fps && u.sourceHz == hz && u.localCursor && u.width == 5120,"Ultra refresh")
            try expect(watch.fps == fps && !watch.localCursor && watch.codec == .hevc,"Ultra view")
            let chart = try Picture(monitor,others:[monitor],request:request("test","ultra"),refreshRate:rate)
            try expect(chart.diagnostic && !chart.localCursor && chart.sourceHz == nil && chart.fps == 120,"Ultra chart")
            let fields = try JSONSerialization.jsonObject(with:JSONEncoder().encode(chart)) as? [String:Any]
            try expect(fields?["codec"] as? String == "hevc","Ultra HEVC header")
            let ctrl = try Picture(monitor,others:[monitor],request:rapid,refreshRate:rate)
            let view = try Picture(monitor,others:[monitor],request:request("view","rapid"),refreshRate:rate)
            try expect(ctrl.fps == fps && ctrl.sourceHz == hz && ctrl.localCursor,"rapid refresh")
            try expect(view.fps == fps && view.sourceHz == hz && !view.localCursor,"captured cursor in view")
            let wire = try JSONEncoder().encode(ctrl)
            let meta = try JSONSerialization.jsonObject(with:wire) as? [String:Any]
            try expect(meta?["localCursor"] as? Bool == true && meta?["sourceHz"] as? Int == hz,"rapid metadata")
            for profile in ["fluid","quality"] {
                let old = try Picture(monitor,others:[monitor],request:request("control",profile),refreshRate:rate)
                try expect(old.fps == 60 && !old.localCursor,"legacy profile cursor and rate")
                if fps == 60 && profile == "fluid" {
                    try expect(ctrl.bitrate == old.bitrate && !ctrl.standardEncoder,"60 Hz fallback budget")
                }
            }
        }
        print("PASS 120 fps, source refresh fallback, capture cursor and rapid queue limits")

        var adaptive = AdaptiveBitrate(maximum:60_000_000,fps:120)
        var time: UInt64 = 10_000_000_000
        func samples(_ count: Int, lag: UInt64, bytes: Int, key: Bool = false) {
            for _ in 0..<count {
                _ = adaptive.delivered(sent:time-lag,now:time,size:bytes,key:key)
                time += 10_000_000
            }
        }
        samples(110,lag:100_000_000,bytes:500_000,key:true)
        samples(101,lag:100_000_000,bytes:1200)
        try expect(adaptive.target == 60_000_000,"keyframes and sparse updates retain detail")
        samples(99,lag:4_000_000,bytes:56_000)
        samples(1,lag:90_000_000,bytes:56_000)
        try expect(adaptive.target == 60_000_000,"a single stall is ignored")
        samples(100,lag:35_000_000,bytes:54_000)
        try expect(adaptive.target == 48_000_000,"sustained congestion")
        samples(700,lag:44_000_000,bytes:54_000)
        try expect(adaptive.target == 24_000_000,"Ultra detail floor")
        samples(200,lag:2_000_000,bytes:20_000)
        try expect(adaptive.target == 24_000_000,"avoid oscillation")
        samples(100,lag:2_000_000,bytes:20_000)
        try expect(adaptive.target == 30_000_000,"gradual recovery")
        samples(2000,lag:2_000_000,bytes:20_000)
        try expect(adaptive.target == 60_000_000,"never exceed the profile budget")
        print("PASS Ultra, HEVC, adaptive rate under pressure and recovery")

        do {
            func ordered(_ nal: [UInt8]) -> [UInt8]? {
                nal.withUnsafeBufferPointer { OrderedH264.restricted($0) }
            }
            // VideoToolbox High 5.2, 2560x1440, one reference, no VUI.
            let input: [UInt8] = [39,100,0,52,172,86,128,40,0,181,144]
            let expected: [UInt8] = [39,100,0,52,172,86,128,40,0,181,160,27,65,16,141,64]
            try expect(ordered(input) == expected,"announce zero reorder delay")
            try expect(ordered(expected) == nil,"existing restriction preserved")
            // Same sequence with BT.709 colour, timing and emulation prevention.
            let tagged: [UInt8] = [39,100,0,52,172,86,128,40,0,181,166,160,32,32,40,0,0,3,0,8,0,0,7,132,32]
            let preserved: [UInt8] = [39,100,0,52,172,86,128,40,0,181,166,160,32,32,40,0,0,3,0,8,0,0,7,132,109,4,66,53]
            try expect(ordered(tagged) == preserved && ordered(preserved) == nil,"keep colour and timing")
            let low: [UInt8] = [39,100,0,51,172,19,20,52,2,128,11,90,106,4,4,4,15,8,4,35,96]
            try expect(ordered(low) == nil,"preserve the low-latency encoder's VUI")
            for n in 0..<input.count { try expect(ordered(Array(input.prefix(n))) == nil,"short SPS") }
            for other in [[40,238,60,176] as [UInt8], [39,66,0,52,0], [39,100,0,0,3],
                          input+[0], [UInt8](repeating:0,count:513)] {
                try expect(ordered(other) == nil,"skip unsupported parameters")
            }
        }
        print("PASS H.264 presentation order, existing metadata, truncation and bounds")

        // A padded black/red card. Scroll across the centre and wrap before
        // the border, moving both NV12 planes by the same number of pixels.
        do {
            let w = 256, h = 72, rowBytes = w*4 + 16
            var rgb = [UInt8](repeating:0,count:rowBytes*h)
            for y in 0..<h {
                for x in (w/2)..<w { rgb[y*rowBytes+x*4+2] = 255 }
            }
            let chart = try rgb.withUnsafeBytes { bytes in
                try NV12Chart(bytes,width:w,height:h,rowBytes:rowBytes)
            }
            var frame: CVPixelBuffer?
            let type = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
            guard CVPixelBufferCreate(nil,w,h,type,nil,&frame) == kCVReturnSuccess, let frame else { fatalError() }
            for n in [0,1,62] {
                try chart.render(frame,frame:n)
                guard CVPixelBufferLockBaseAddress(frame,.readOnly) == kCVReturnSuccess else { fatalError() }
                defer { CVPixelBufferUnlockBaseAddress(frame,.readOnly) }
                func sample(_ plane: Int, _ x: Int, _ y: Int) -> UInt8 {
                    let base = CVPixelBufferGetBaseAddressOfPlane(frame,plane)!
                    return (base+y*CVPixelBufferGetBytesPerRowOfPlane(frame,plane)+x).load(as:UInt8.self)
                }
                try expect(sample(0,124,0) == 16 && sample(0,255,64) == 63,"fixed chart and border")
                let moved = n == 1
                try expect(sample(0,124,64) == (moved ? 63 : 16),"luma travels across centre")
                try expect(sample(1,124,32) == (moved ? 102 : 128) &&
                           sample(1,125,32) == (moved ? 240 : 128),"aligned CbCr")
                try expect(sample(0,248,64) == (moved ? 16 : 63),"right half wraps")
            }
        }
        print("PASS NV12 moving chart, padded rows, centre seam, both planes and wraparound")

        for (w,h) in [(5120,1440),(1440,5120)] {
            let m = Monitor(id:32,width:w,height:h)
            let pic = try Picture(m,others:[m],request:request("view","quality"))
            let layout = Packing(pic)
            try expect(pic.packed && max(layout.width,layout.height) == 2880,"packing")
            var frame: CVPixelBuffer?
            let type = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
            guard CVPixelBufferCreate(nil,w,h,type,nil,&frame) == kCVReturnSuccess, let frame else { fatalError() }
            CVPixelBufferLockBaseAddress(frame,[])
            for i in 0...1 {
                let rows = i == 0 ? h : h/2
                let base = CVPixelBufferGetBaseAddressOfPlane(frame,i)!
                let stride = CVPixelBufferGetBytesPerRowOfPlane(frame,i)
                for y in 0..<rows {
                    let p = base+y*stride
                    if w > h {
                        memset(p,Int32(6+i),w/2)
                        memset(p+w/2,Int32(106+i),w/2)
                    } else { memset(p,Int32((y < rows/2 ? 6 : 106)+i),w) }
                }
            }
            CVPixelBufferUnlockBaseAddress(frame,[])
            let out = try layout.encode(frame)
            CVPixelBufferLockBaseAddress(out,.readOnly)
            for i in 0...1 {
                let rows = layout.height / (i == 0 ? 1 : 2)
                let dst = CVPixelBufferGetBaseAddressOfPlane(out,i)!
                let stride = CVPixelBufferGetBytesPerRowOfPlane(out,i)
                for y in [0,rows/2-1,rows/2,rows-1] {
                    for x in [0,layout.width/2-1,layout.width/2,layout.width-1] {
                        let head = w > h ? y < rows/2 : x < layout.width/2
                        let value = (dst+y*stride+x).load(as:UInt8.self)
                        try expect(value == UInt8((head ? 6 : 106)+i),"NV12 seam")
                    }
                }
            }
            CVPixelBufferUnlockBaseAddress(out,.readOnly)
        }
        print("PASS 5120×1440 NV12, all four edges, both planes and portrait")

        let bounds = CGRect(x:-5120,y:-16,width:5120,height:1440)
        var events: [CGEvent] = []
        let bridge = EventBridge(bounds:bounds,post:{ events.append($0) })
        func apply(_ value: String) throws {
            try bridge.apply(JSONDecoder().decode(RemoteEvent.self,from:Data(value.utf8)))
        }
        try apply(#"{"k":"move","x":0,"y":0}"#)
        try expect(events.last!.location == CGPoint(x:-5120,y:-16),"origin")
        try apply(#"{"k":"key","code":55,"pressed":true}"#)
        try apply(#"{"k":"down","x":0.1,"y":0.8,"b":0,"n":2}"#)
        try expect(events.last!.getIntegerValueField(.mouseEventClickState) == 2,"double click")
        try apply(#"{"k":"move","x":1,"y":1}"#)
        try expect(events.last!.type == .leftMouseDragged && events.last!.flags.contains(.maskCommand),"drag")
        try expect(events.last!.location == CGPoint(x:-1,y:1423),"edge")
        try apply(#"{"k":"key","code":12,"pressed":true}"#)
        try apply(#"{"k":"release"}"#)
        try expect(events.suffix(3).map(\.type) == [.leftMouseUp,.keyUp,.flagsChanged],"release order")
        try expect(!events.last!.flags.contains(.maskCommand),"release modifiers")
        let count = events.count
        bridge.release()
        try expect(events.count == count,"idempotent")
        try apply(#"{"k":"down","x":0.2,"y":0.8,"b":0,"n":1}"#)
        try apply(#"{"k":"down","x":0.2,"y":0.8,"b":1,"n":1}"#)
        try apply(#"{"k":"up","x":0.25,"y":0.7,"b":0,"n":1}"#)
        try apply(#"{"k":"move","x":0.4,"y":0.6}"#)
        try apply(#"{"k":"release"}"#)
        try expect(events.suffix(5).map(\.type) == [.leftMouseDown,.rightMouseDown,.leftMouseUp,
                                                  .rightMouseDragged,.rightMouseUp],"overlapping buttons")
        try apply(#"{"k":"key","code":62,"pressed":true}"#)
        try apply(#"{"k":"key","code":8,"pressed":true}"#)
        try expect(events.last!.flags.contains(.maskControl) && !events.last!.flags.contains(.maskCommand),"right Ctrl")
        bridge.release()
        try apply(#"{"k":"text","text":"Été à Noël !"}"#)
        var chars = [UniChar](repeating:0,count:64)
        var length = 0
        events[events.count-2].keyboardGetUnicodeString(maxStringLength:64,actualStringLength:&length,unicodeString:&chars)
        try expect(String(decoding:chars.prefix(length),as:UTF16.self) == "Été à Noël !","Unicode roundtrip")
        try apply(#"{"k":"scroll","x":0.4,"y":0.6,"dx":0,"dy":-23}"#)
        try expect(events.last!.getIntegerValueField(.scrollWheelEventPointDeltaAxis1) == 23,"wheel")
        for bad in [#"{"k":"move","x":1.1,"y":0}"#,#"{"k":"down","x":0,"y":0,"b":3}"#,
                    #"{"k":"key","code":8000,"pressed":true}"#,#"{"k":"text","text":"\n"}"#,
                    #"{"k":"scroll","x":0,"y":0,"dx":-5000,"dy":0}"#] {
            try expect((try? apply(bad)) == nil,"bounds")
        }
        print("PASS pointer, keyboard, Unicode, drag, scroll, blur and bounds (memory sink only)")

        var pair: [Int32] = [-1,-1]
        try expect(socketpair(AF_UNIX,SOCK_STREAM,0,&pair) == 0,"socketpair")
        let a = Wire(pair[0]), b = Wire(pair[1])
        try a.packet(75,Data([4,8,2]))
        try expect(b.readExactly(8) == Data([75,0,0,0,3,4,8,2]),"wire")
        try a.packet(73,Data([9]),revision:1)
        try a.packet(86,Data([1]),revision:0)
        try a.packet(75,Data([2]),revision:1)
        try expect(b.readExactly(12) == Data([73,0,0,0,1,9,75,0,0,0,1,2]),"discard old video after header")
        try sendData(b.fd,Data("p".utf8))
        try sendData(b.fd,Data("ing\nack\nstop\n".utf8))
        b.finish()
        var lines = [String]()
        do { try a.lines { lines.append(String(decoding:$0,as:UTF8.self)) } } catch ScreenFault.closed {}
        try expect(lines == ["ping","ack","stop"],"lines")
        print("PASS binary framing and split writes")
    }
}
