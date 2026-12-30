import Foundation
import CryptoKit
import Darwin
import Security

enum ScreenFault: String, Error {
    case host, paired, locked, session, permissions, recording, accessibility
    case display, capture, encoder, input, timeout, protocolError, stopped, busy, closed
}

struct Request {
    let source: String
    let profile: String
    let signedProfile: String
    let adaptation: Adaptation?
    let control: Bool
    let display: UInt32
    let diagnostic: Bool
    var fast: Bool { profile == "rapid" || profile == "ultra" }
    var fullSize: Bool { profile == "quality" || profile == "ultra" }
    var access: String { diagnostic ? "test" : control ? "control" : "view" }
    init(source: String, profile: String, access: String, display: String) throws {
        let octets = source.split(separator: ".", omittingEmptySubsequences: false).compactMap { UInt8($0) }
        let parts = profile.split(separator:".",omittingEmptySubsequences:false)
        guard let first = parts.first, parts.count == 1 || parts.count == 4 else { throw ScreenFault.host }
        if parts.count == 4 {
            guard let layout = Layout(rawValue:String(parts[1])),
                  layout == .stream || access == "control" || access == "test",
                  let w = Int(parts[2]), let h = Int(parts[3]),
                  String(w) == parts[2], String(h) == parts[3] else { throw ScreenFault.host }
            adaptation = Adaptation(layout:layout,size:try WindowSize(w,h))
        } else { adaptation = nil }
        guard octets.count == 4, octets.map({ String($0) }).joined(separator: ".") == source,
              octets[0] == 10 || (octets[0] == 192 && octets[1] == 168) ||
                 (octets[0] == 172 && (16...31).contains(octets[1])),
              ["fluid","quality","rapid","ultra"].contains(String(first)), ["control","view","test"].contains(access),
              let number = UInt32(display), String(number) == display else { throw ScreenFault.host }
        self.source = source
        self.profile = String(first)
        self.signedProfile = profile
        self.control = access == "control"
        self.display = number
        self.diagnostic = access == "test"
    }
    func signedMessage(_ nonce: Data) -> Data {
        Data("Dendro local display v1\n\(signedProfile)\n\(source)\n\(access)\n\(display)\n".utf8) + nonce
    }
    func check(_ proof: Data, challenge: Data, allowed: String) -> Bool {
        guard proof.count == 96, challenge.count == 32,
              let key = try? Curve25519.Signing.PublicKey(rawRepresentation: proof.prefix(32)),
              key.isValidSignature(proof.suffix(64), for: signedMessage(challenge)) else { return false }
        let blob = Data([0,0,0,11]) + Data("ssh-ed25519".utf8) + Data([0,0,0,32]) + proof.prefix(32)
        let line = "from=\"\(source)\",restrict,pty ssh-ed25519 \(blob.base64EncodedString()) Dendro-App"
        // CRLF is one extended grapheme in Swift. Split by the actual SSH
        // line delimiter even when an older entry was written by Windows.
        return allowed.utf8.split(separator: 10).contains { row in
            let bytes = row.last == 13 ? row.dropLast() : row[...]
            return bytes.elementsEqual(line.utf8)
        }
    }
    // A one-time challenge binds this display request to the actual paired LAN
    // key. The Mac never accepts a password or a key supplied by a web page.
    func authenticate(_ link: Wire) throws {
        var nonce = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, nonce.count, &nonce) == errSecSuccess else { throw ScreenFault.host }
        try link.packet(67, Data(nonce))
        let proof = try link.readExactly(96)
        let path = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".ssh/authorized_keys")
        let fd = open(path.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK)
        guard fd >= 0 else { throw ScreenFault.paired }
        defer { close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0, st.st_uid == getuid(), (st.st_mode & S_IFMT) == S_IFREG,
              (st.st_mode & 0o022) == 0, st.st_size > 0, st.st_size < 2_097_152,
              let data = try FileHandle(fileDescriptor: fd, closeOnDealloc: false).read(upToCount: Int(st.st_size)),
              check(proof, challenge: Data(nonce), allowed: String(decoding: data, as: UTF8.self)) else { throw ScreenFault.paired }
    }
}

func sendData(_ fd: Int32, _ data: Data) throws {
    try data.withUnsafeBytes { p in
        var sent = 0
        while sent < p.count {
            let count = Darwin.write(fd, p.baseAddress!.advanced(by: sent), p.count - sent)
            if count < 0 && errno == EINTR { continue }
            if count <= 0 { throw ScreenFault.closed }
            sent += count
        }
    }
}

final class Wire: @unchecked Sendable {
    let fd: Int32
    private let writing = NSLock()
    private var videoRevision: UInt32 = 0
    init(_ fd: Int32) {
        self.fd = fd
        var interval = timeval(tv_sec: 8, tv_usec: 0)
        let len = socklen_t(MemoryLayout<timeval>.size)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &interval, len)
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &interval, len)
    }
    deinit { Darwin.close(fd) }
    func finish() { shutdown(fd, SHUT_RDWR) }
    func readExactly(_ count: Int) throws -> Data {
        var buf = Data(count: count)
        try buf.withUnsafeMutableBytes { p in
            var received = 0
            while received < count {
                let n = Darwin.read(fd, p.baseAddress!.advanced(by: received), count-received)
                if n < 0 && errno == EINTR { continue }
                if n <= 0 { throw ScreenFault.closed }
                received += n
            }
        }
        return buf
    }
    func lines(_ handle: (Data) throws -> Void) throws {
        var bytes = [UInt8](repeating: 0, count: 8192)
        var line = Data()
        while true {
            let n = Darwin.read(fd, &bytes, bytes.count)
            if n < 0 && errno == EINTR { continue }
            guard n > 0 else { throw ScreenFault.closed }
            for byte in bytes[0..<n] {
                if byte == 10 { try handle(line); line.removeAll(keepingCapacity: true) }
                else if line.count < 4096 { line.append(byte) }
                else { throw ScreenFault.input }
            }
        }
    }
    // One byte of type and a big-endian payload length. The encoder writes
    // complete access units. Never interleave heartbeat and video bytes.
    func packet(_ type: UInt8, _ body: Data = Data(), revision: UInt32 = 0) throws {
        guard body.count <= 8_388_608 else { throw ScreenFault.encoder }
        var len = UInt32(body.count).bigEndian
        var head = Data([type])
        withUnsafeBytes(of: &len) { head.append(contentsOf: $0) }
        writing.lock()
        defer { writing.unlock() }
        // The metadata and video share a wire-order barrier. A late callback
        // from the old compressor cannot follow the next picture header.
        if type == 73 { videoRevision = revision }
        if (type == 75 || type == 86) && revision != videoRevision { return }
        try sendData(fd, head)
        try sendData(fd, body)
    }
    func error(_ code: ScreenFault) {
        try? packet(69, Data(code.rawValue.utf8))
    }
}

// Launch Services gives the app its own, visible macOS permission identity.
// A same-user Unix socket connects that GUI to the single SSH session. No TCP
// listener, launch daemon or persistent network service is installed.
private func address(_ path: String, _ block: (UnsafePointer<sockaddr>,socklen_t)->Int32) throws -> Int32 {
    var addr = sockaddr_un()
    let bytes = Array(path.utf8) + [UInt8(0)]
    guard bytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else { throw ScreenFault.host }
    addr.sun_family = sa_family_t(AF_UNIX)
    addr.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
    withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: bytes) }
    return withUnsafePointer(to: &addr) { pointer in
        pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { block($0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
    }
}
private func isOwner(_ fd: Int32) -> Bool {
    var uid: uid_t = 0, gid: gid_t = 0
    return getpeereid(fd, &uid, &gid) == 0 && uid == getuid() && uid != 0
}
private func channelPath(_ token: String) throws -> String {
    guard token.count == 36, UUID(uuidString: token)?.uuidString == token else { throw ScreenFault.host }
    return "/private/tmp/dendro-ecran-\(token)/io"
}
func guiConnection(_ token: String) throws -> Wire {
    let fd = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
    guard fd >= 0 else { throw ScreenFault.host }
    let io = Wire(fd)
    let path = try channelPath(token)
    var st = stat()
    let dir = URL(fileURLWithPath: path).deletingLastPathComponent().path
    guard lstat(dir,&st) == 0, st.st_uid == getuid(), (st.st_mode & S_IFMT) == S_IFDIR,
          (st.st_mode & 0o077) == 0, try address(path, { Darwin.connect(fd,$0,$1) }) == 0,
          isOwner(fd) else { throw ScreenFault.host }
    return io
}
private func forward(_ src: Int32, _ dest: Int32) {
    var buf = [UInt8](repeating: 0, count: 65536)
    while true {
        let n = Darwin.read(src, &buf, buf.count)
        if n < 0 && errno == EINTR { continue }
        if n <= 0 { break }
        do { try sendData(dest, Data(buf[0..<n])) } catch { break }
    }
}
func relay(_ r: Request) throws {
    let token = UUID().uuidString
    let path = try channelPath(token)
    let dir = URL(fileURLWithPath: path).deletingLastPathComponent().path
    guard mkdir(dir,0o700) == 0 else { throw ScreenFault.host }
    defer { unlink(path); rmdir(dir) }
    let server = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
    guard server >= 0 else { throw ScreenFault.host }
    defer { close(server) }
    _ = fcntl(server,F_SETFD,FD_CLOEXEC)
    guard try address(path,{ Darwin.bind(server,$0,$1) }) == 0, listen(server,1) == 0 else { throw ScreenFault.host }
    let p = Process()
    p.executableURL = URL(fileURLWithPath:"/usr/bin/open")
    p.arguments = ["-n","-g",Bundle.main.bundleURL.path,"--args","--session",token,r.source,r.signedProfile,r.access,String(r.display)]
    p.standardInput = FileHandle.nullDevice
    p.standardOutput = FileHandle.nullDevice
    try p.run()
    p.waitUntilExit()
    guard p.terminationStatus == 0 else { throw ScreenFault.session }
    var item = pollfd(fd: server,events: Int16(POLLIN),revents: 0)
    guard poll(&item,1,10000) > 0 else { throw ScreenFault.session }
    let fd = accept(server,nil,nil)
    guard fd >= 0 else { throw ScreenFault.session }
    defer { close(fd) }
    guard isOwner(fd) else { throw ScreenFault.host }
    unlink(path)
    let writeFD = dup(fd)
    guard writeFD >= 0 else { throw ScreenFault.host }
    DispatchQueue.global(qos:.userInteractive).async {
        forward(STDIN_FILENO,writeFD)
        shutdown(writeFD, SHUT_RDWR)
        close(writeFD)
    }
    forward(fd,STDOUT_FILENO)
    shutdown(fd, SHUT_RDWR)
}
