import AppKit
import Darwin

// The file descriptor is held for this one process. A crash or force-quit
// also releases the lock, so a stale file never disables future sessions.
private final class Owner {
    private let fd: Int32
    init() throws {
        let root = try FileManager.default.url(for:.applicationSupportDirectory,in:.userDomainMask,
                                              appropriateFor:nil,create:true).appendingPathComponent("Dendro")
        try FileManager.default.createDirectory(at:root,withIntermediateDirectories:true,
                                                attributes:[.posixPermissions:0o700])
        let handle = open(root.appendingPathComponent("screen.lock").path,O_WRONLY|O_CREAT|O_NOFOLLOW|O_NONBLOCK,0o600)
        guard handle >= 0 else { throw ScreenFault.session }
        var st = stat()
        guard fstat(handle,&st) == 0, st.st_uid == getuid(), (st.st_mode & S_IFMT) == S_IFREG,
              (st.st_mode & 0o077) == 0, flock(handle,LOCK_EX|LOCK_NB) == 0 else {
            close(handle)
            throw ScreenFault.busy
        }
        fd = handle
    }
    deinit { close(fd) }
}

@MainActor private final class Sharing: NSObject {
    private let request: Request
    private let link: Wire
    private let pulse = DispatchQueue(label:"fr.dendro.screen.heartbeat")
    private var owner: Owner?
    private var indicator: Indicator?
    private var bridge: EventBridge?
    private var video: Encoder?
    private var live: LiveCapture?
    private var chart: TestPattern?
    private var displayBounds = CGRect.zero
    private var sourceID: UInt32 = 0
    private var captureID: UInt32 = 0
    private var desktop: DesktopFit?
    private var configuring = true
    private var adaptation: Adaptation?
    private var revision: UInt32 { adaptation?.revision ?? 0 }
    private var lastResize: TimeInterval = 0
    private var timer: Timer?
    private var stopped = false
    private var ticks = 0
    private var started = ProcessInfo.processInfo.systemUptime
    private var lastPacket = ProcessInfo.processInfo.systemUptime

    init(_ request: Request, _ link: Wire) {
        self.request = request
        self.adaptation = request.adaptation
        self.link = link
    }

    func authenticate() {
        let link = link, request = request
        DispatchQueue.global(qos:.userInitiated).async {
            do {
                try request.authenticate(link)
                Task { @MainActor in await self.begin() }
            } catch {
                let reason = error as? ScreenFault ?? .host
                DispatchQueue.main.async { self.end(reason) }
            }
        }
        DispatchQueue.main.asyncAfter(deadline:.now()+20) {
            if self.timer == nil { self.end(.timeout) }
        }
    }

    private func prepare(_ picture: Picture, failed: @escaping (ScreenFault)->Void) throws -> Encoder {
        guard !stopped else { throw ScreenFault.closed }
        let encoder = try Encoder(info:picture,link:link,failed:failed)
        video = encoder
        try link.packet(73,JSONEncoder().encode(picture),revision:revision)
        return encoder
    }
    private func configure(_ size: Adaptation?) async throws {
        guard !stopped else { throw ScreenFault.closed }
        let epoch = revision
        let reject: (ScreenFault)->Void = { [weak self] problem in
            DispatchQueue.main.async {
                guard let self, self.revision == epoch else { return }
                self.end(problem)
            }
        }
        if request.diagnostic {
            let native = request.display == 32 ? Monitor(id:32,width:5120,height:1440)
                                                : Monitor(id:0,width:3840,height:2160)
            let desktop = size?.layout == .desktop
            let image: Monitor
            if desktop, let target = size?.size.desktop {
                image = Monitor(id:native.id,width:target.width,height:target.height)
            } else { image = native }
            let change = size.map { ResizeInfo($0,kind:desktop ? .chart : .stream) }
            let picture = try Picture(image,others:[image],request:request,resize:change)
            let test = try TestPattern(prepare(picture,failed:reject),failed:reject)
            chart = test
            test.begin()
            return
        }

        try Access.verify(request)
        if let size, size.layout == .desktop {
            guard request.control else { throw ScreenFault.input }
            if desktop == nil {
                desktop = DesktopFit(sourceID)
                if indicator == nil {
                    indicator = try Indicator(request,screen:sourceID) { [weak self] in self?.end(.stopped) }
                }
            }
            try await desktop?.adapt(to:size.size,rapid:request.fast)
        }
        guard !stopped else { throw ScreenFault.closed }
        captureID = desktop?.captured ?? sourceID
        let change = size.map { ResizeInfo($0,kind:desktop?.applied ?? .stream) }
        let (screen, picture) = try await LiveCapture.choose(request,source:sourceID,captureID:captureID,resize:change)
        try Access.verify(request)
        guard !stopped, CGDisplayIsActive(captureID) != 0, desktop?.matches != false else { throw ScreenFault.display }
        displayBounds = CGDisplayBounds(captureID)
        if indicator == nil || desktop != nil {
            let current = try Indicator(request,screen:captureID) { [weak self] in self?.end(.stopped) }
            indicator?.hide()
            indicator = current
        }
        guard indicator?.visible == true else { throw ScreenFault.stopped }
        if request.control { bridge = EventBridge(bounds:displayBounds) }
        let capture = LiveCapture(encoder:try prepare(picture,failed:reject),failed:reject)
        live = capture
        try await capture.begin(screen)
    }

    private func begin() async {
        do {
            guard !stopped else { return }
            owner = try Owner()
            if !request.diagnostic {
                try Access.verify(request)
                sourceID = request.display == 0 ? CGMainDisplayID() : request.display
                guard CGDisplayIsActive(sourceID) != 0 else { throw ScreenFault.display }
                observe()
            }
            try await configure(adaptation)
            guard !stopped else { return }
            configuring = false
            started = ProcessInfo.processInfo.systemUptime
            lastPacket = started
            let ticker = Timer(timeInterval:0.5,repeats:true) { [weak self] _ in
                Task { @MainActor in self?.pollState() }
            }
            RunLoop.main.add(ticker,forMode:.common)
            timer = ticker
            read()
        } catch { end(error as? ScreenFault ?? .capture) }
    }
    private func resize(_ line: String) throws {
        guard let previous = adaptation, !configuring else { throw ScreenFault.protocolError }
        let change = try previous.updated(line)
        try Access.verify(request)
        configuring = true
        adaptation = change
        // Invalidate callbacks before releasing pressed keys or touching
        // the display. The owner, indicator and SSH channel stay alive.
        stopMedia()
        Task { @MainActor in
            do {
                let elapsed = ProcessInfo.processInfo.systemUptime - self.lastResize
                if elapsed < 0.2 { try await Task.sleep(nanoseconds:200_000_000) }
                guard !self.stopped else { return }
                self.lastResize = ProcessInfo.processInfo.systemUptime
                try await self.configure(change)
                self.configuring = false
            } catch { self.end(error as? ScreenFault ?? .capture) }
        }
    }
    private func observe() {
        let space = NSWorkspace.shared.notificationCenter
        for n in [NSWorkspace.willSleepNotification,NSWorkspace.screensDidSleepNotification,
                  NSWorkspace.sessionDidResignActiveNotification,NSWorkspace.willPowerOffNotification] {
            space.addObserver(self,selector:#selector(locked),name:n,object:nil)
        }
        DistributedNotificationCenter.default().addObserver(self,selector:#selector(locked),
                name:Notification.Name("com.apple.screenIsLocked"),object:nil)
        NotificationCenter.default.addObserver(self,selector:#selector(displayChanged),
                name:NSApplication.didChangeScreenParametersNotification,object:nil)
    }
    @objc private func locked(_ n: Notification) { end(.locked) }
    private var sameDisplay: Bool {
        CGDisplayIsActive(captureID) != 0 && CGDisplayBounds(captureID) == displayBounds &&
            desktop?.matches != false
    }
    @objc private func displayChanged(_ n: Notification) {
        if !stopped && !configuring && !sameDisplay { end(.display) }
    }

    private func pollState() {
        guard !stopped else { return }
        let now = ProcessInfo.processInfo.systemUptime
        guard now-lastPacket < 6 else { end(.timeout); return }
        if request.diagnostic {
            if now-started >= 90 { end(.stopped); return }
        } else if !configuring, let video {
            guard indicator?.visible == true else { end(.stopped); return }
            guard sameDisplay else { end(.display); return }
            if request.fast, ticks % 2 == 0,
               let mode = CGDisplayCopyDisplayMode(captureID),
               let hz = Int(exactly:mode.refreshRate.rounded()), hz > 0,
               (hz >= 120) != (video.info.fps == 120) {
                end(.display); return
            }
            do { try Access.verify(request) } catch { end(error as? ScreenFault ?? .permissions); return }
        }
        ticks += 1
        if ticks % 2 == 0 {
            pulse.async { [link] in
                do { try link.packet(72) } catch { self.fail(.closed) }
            }
        }
    }
    nonisolated private func fail(_ reason: ScreenFault) {
        DispatchQueue.main.async { self.end(reason) }
    }
    private func read() {
        DispatchQueue.global(qos:.userInteractive).async { [link] in
            do {
                let decoder = JSONDecoder()
                try link.lines { line in
                    if line == Data("stop".utf8) { throw ScreenFault.stopped }
                    let ping = line == Data("ping".utf8)
                    let ack = line == Data("ack".utf8) || line.starts(with:[97,99,107,32])
                    let size = line.starts(with:[115,105,122,101,32])
                    let event = ping || ack || size ? nil : try decoder.decode(RemoteEvent.self,from:line)
                    // Synchronous dispatch bounds the number of unprocessed
                    // events and preserves the exact order of keys and drags.
                    try DispatchQueue.main.sync {
                        guard !self.stopped else { throw ScreenFault.closed }
                        self.lastPacket = ProcessInfo.processInfo.systemUptime
                        if ack {
                            let expected = self.adaptation == nil ? "ack" : "ack \(self.revision)"
                            if line.elementsEqual(expected.utf8) { self.video?.acknowledge() }
                        }
                        if size { try self.resize(String(decoding:line,as:UTF8.self)) }
                        if let event {
                            guard !self.configuring else { return }
                            guard let bridge = self.bridge, self.indicator?.visible == true else { throw ScreenFault.input }
                            guard Access.unlocked else { throw ScreenFault.locked }
                            guard CGDisplayIsActive(self.captureID) != 0,
                                  CGDisplayBounds(self.captureID) == self.displayBounds else { throw ScreenFault.display }
                            try bridge.apply(event)
                        }
                    }
                }
            } catch { self.fail(error as? ScreenFault ?? .input) }
        }
    }

    private func stopMedia() {
        bridge?.release()
        bridge = nil
        live?.stop()
        live = nil
        chart?.stop()
        chart = nil
        video?.close()
        video = nil
    }
    private func stopLocal() {
        timer?.invalidate()
        stopMedia()
        desktop?.restore()
        desktop = nil
        indicator?.hide()
        indicator = nil
        owner = nil
    }
    func terminate() {
        if !stopped { stopped = true; stopLocal() }
        link.finish()
    }
    func end(_ reason: ScreenFault) {
        guard !stopped else { return }
        stopped = true
        stopLocal()
        // The local stop is immediate even if a remote receiver is wedged.
        DispatchQueue.global(qos:.userInitiated).async { [link] in
            if reason != .closed { link.error(reason) }
            link.finish()
            DispatchQueue.main.async { NSApp.terminate(nil) }
        }
        DispatchQueue.main.asyncAfter(deadline:.now()+0.4) {
            self.link.finish()
            NSApp.terminate(nil)
        }
    }
}

@MainActor private final class Application: NSObject, NSApplicationDelegate {
    private var sharing: Sharing?
    private var panel: PermissionsPanel?
    func applicationDidFinishLaunching(_ notification: Notification) {
        let a = CommandLine.arguments
        if a.count == 1 || (a.count == 2 && a[1].hasPrefix("-psn_")) {
            panel = PermissionsPanel()
            panel?.show()
            return
        }
        guard a.count == 7, a[1] == "--session",
              let r = try? Request(source:a[3],profile:a[4],access:a[5],display:a[6]),
              let connection = try? guiConnection(a[2]) else { NSApp.terminate(nil); return }
        sharing = Sharing(r,connection)
        sharing?.authenticate()
    }
    func applicationWillTerminate(_ notification: Notification) { sharing?.terminate() }
}

@main struct Entry {
    @MainActor static func main() {
        signal(SIGPIPE,SIG_IGN)
        let a = CommandLine.arguments
        if a.count > 1 && a[1] == "--relay" {
            do {
                guard a.count == 5,
                      let ip = ProcessInfo.processInfo.environment["SSH_CONNECTION"]?.split(separator:" ").first
                else { throw ScreenFault.host }
                try relay(Request(source:String(ip),profile:a[2],access:a[3],display:a[4]))
            } catch {
                let reason = error as? ScreenFault ?? .session
                let msg = Data(reason.rawValue.utf8)
                try? sendData(STDOUT_FILENO,Data([69,0,0,0,UInt8(msg.count)])+msg)
                exit(1)
            }
            return
        }
        let app = NSApplication.shared
        let handler = Application()
        app.setActivationPolicy(.accessory)
        app.delegate = handler
        withExtendedLifetime(handler) { app.run() }
    }
}
