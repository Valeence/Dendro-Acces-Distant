import AppKit
import ApplicationServices

@MainActor private func label(_ value: String, _ rect: NSRect, _ size: CGFloat,
                              _ weight: NSFont.Weight = .regular, _ colour: NSColor = .labelColor) -> NSTextField {
    let field = NSTextField(labelWithString: value)
    field.frame = rect
    field.font = NSFont.systemFont(ofSize: size, weight: weight)
    field.textColor = colour
    field.usesSingleLineMode = false
    field.lineBreakMode = .byWordWrapping
    field.maximumNumberOfLines = 4
    return field
}

@MainActor final class Indicator: NSObject {
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    private let panel: NSPanel
    private let stop: () -> Void
    init(_ request: Request, screen: UInt32, stop: @escaping () -> Void) throws {
        self.stop = stop
        let box = NSScreen.screens.first {
            ($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? UInt32) == screen
        }?.visibleFrame
        guard let box else { throw ScreenFault.display }
        let rect = NSRect(x:box.maxX-326,y:box.maxY-72,width:312,height:58)
        panel = NSPanel(contentRect:rect,styleMask:[.nonactivatingPanel,.borderless],
                        backing:.buffered,defer:false)
        super.init()
        let mode = request.control ? "Contrôle à distance" : "Écran partagé"
        if let btn = item.button {
            btn.title = "  Dendro · Arrêter"
            btn.image = NSImage(systemSymbolName:"stop.circle.fill",accessibilityDescription:"Arrêter le partage")
            btn.imagePosition = .imageLeft
            btn.contentTintColor = .systemRed
            btn.toolTip = "\(mode) depuis \(request.source). Cliquer pour arrêter."
            btn.target = self
            btn.action = #selector(halt)
        }
        panel.isReleasedWhenClosed = false
        panel.hidesOnDeactivate = false
        panel.level = NSWindow.Level(rawValue:NSWindow.Level.statusBar.rawValue+1)
        panel.isMovableByWindowBackground = true
        panel.collectionBehavior = [.canJoinAllSpaces,.fullScreenAuxiliary,.stationary,.ignoresCycle]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        let back = NSView(frame:NSRect(x:0,y:0,width:312,height:58))
        back.wantsLayer = true
        back.layer?.cornerRadius = 13
        back.layer?.backgroundColor = NSColor(srgbRed:0.11,green:0.12,blue:0.14,alpha:0.98).cgColor
        back.layer?.borderWidth = 1
        back.layer?.borderColor = NSColor.systemRed.cgColor
        back.addSubview(label("●",NSRect(x:13,y:18,width:24,height:22),15,.bold,.systemRed))
        back.addSubview(label(mode,NSRect(x:37,y:28,width:175,height:19),13,.semibold,.white))
        back.addSubview(label("Dendro · \(request.source)",NSRect(x:37,y:10,width:175,height:17),
                              11,.regular,.init(white:0.86,alpha:1)))
        let button = NSButton(title:"Arrêter",target:self,action:#selector(halt))
        button.bezelStyle = .rounded
        button.bezelColor = .systemRed
        button.frame = NSRect(x:213,y:11,width:88,height:36)
        back.addSubview(button)
        panel.contentView = back
        panel.orderFrontRegardless()
        guard panel.isVisible else { hide(); throw ScreenFault.session }
    }
    var visible: Bool { panel.isVisible && !panel.isMiniaturized }
    @objc private func halt() { stop() }
    func hide() {
        NSStatusBar.system.removeStatusItem(item)
        panel.orderOut(nil)
    }
}

@MainActor final class PermissionsPanel: NSObject, NSWindowDelegate {
    private let panel = NSWindow(contentRect:NSRect(x:0,y:0,width:530,height:376),
                                styleMask:[.titled,.closable],backing:.buffered,defer:false)
    private let recording = NSButton()
    private let control = NSButton()
    private let note = label("",NSRect(x:30,y:49,width:470,height:56),12,.regular,.secondaryLabelColor)
    private var refresh: Timer?
    func show() {
        guard let view = panel.contentView else { NSApp.terminate(nil); return }
        panel.title = "Dendro Écran"
        panel.isReleasedWhenClosed = false
        panel.delegate = self
        let logo = NSImageView(frame:NSRect(x:27,y:295,width:52,height:52))
        logo.image = NSApp.applicationIconImage
        view.addSubview(logo)
        view.addSubview(label("Dendro Écran",NSRect(x:92,y:318,width:370,height:30),22,.bold))
        view.addSubview(label("Autorisations sur ce Mac",NSRect(x:93,y:296,width:370,height:22),
                             13,.regular,.secondaryLabelColor))
        view.addSubview(label("Le PC associé peut lancer une session sur le réseau local. Le bouton Arrêter reste visible sur le Mac pendant le partage.",
                              NSRect(x:30,y:229,width:470,height:51),13))
        func row(_ title: String, _ sub: String, _ button: NSButton, _ action: Selector, _ y: CGFloat) {
            view.addSubview(label(title,NSRect(x:30,y:y+21,width:315,height:22),14,.semibold))
            view.addSubview(label(sub,NSRect(x:30,y:y,width:315,height:20),12,.regular,.secondaryLabelColor))
            button.frame = NSRect(x:349,y:y+2,width:154,height:36)
            button.bezelStyle = .rounded
            button.target = self
            button.action = action
            view.addSubview(button)
        }
        row("Enregistrement de l’écran","Pour voir le bureau en direct.",recording,#selector(enableRecording),172)
        row("Accessibilité","Pour utiliser la souris et le clavier.",control,#selector(enableInput),115)
        view.addSubview(note)
        let done = NSButton(title:"Fermer",target:self,action:#selector(close))
        done.keyEquivalent = "\r"
        done.frame = NSRect(x:393,y:13,width:108,height:32)
        view.addSubview(done)
        check()
        refresh = Timer.scheduledTimer(withTimeInterval:1,repeats:true) { [weak self] _ in
            Task { @MainActor in self?.check() }
        }
        panel.center()
        panel.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps:true)
    }
    private func check() {
        let rec = Access.recording, ctl = Access.canControl
        recording.title = rec ? "Autorisé ✓" : "Autoriser…"
        recording.isEnabled = !rec
        control.title = ctl ? "Autorisée ✓" : "Autoriser…"
        control.isEnabled = !ctl
        note.stringValue = rec && ctl
            ? "Tout est prêt. Ferme cette fenêtre, puis ouvre Accès distant → Écran dans Dendro sur le PC."
            : "Active Dendro Écran dans Réglages Système. Si macOS demande de quitter l’app, accepte, puis démarre la session depuis le PC."
    }
    private func settings(_ name: String) {
        if let url = URL(string:"x-apple.systempreferences:com.apple.preference.security?Privacy_\(name)") {
            NSWorkspace.shared.open(url)
        }
    }
    @objc private func enableRecording() {
        if !CGRequestScreenCaptureAccess() { settings("ScreenCapture") }
        check()
    }
    @objc private func enableInput() {
        let prompt = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        if !AXIsProcessTrustedWithOptions([prompt:true] as CFDictionary) { settings("Accessibility") }
        check()
    }
    @objc private func close() { panel.close() }
    func windowWillClose(_ notification: Notification) {
        refresh?.invalidate()
        NSApp.terminate(nil)
    }
}
