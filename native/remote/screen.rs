//! Dendro Écran. A single authenticated SSH exec channel per local session.
//! Video flows in response to pulls from the decoder. No HTTP or video port.
use super::{
    client, locked, quick, root, session, terminal, timeout, Arc, AsyncMutex, CancellationToken,
    Deserialize, Duration, Mode, OnceCell, Path, Remote, Result, Serialize, Session,
};
use russh::{ChannelMsg, ChannelReadHalf, ChannelWriteHalf};
use tauri::{ipc::Response, AppHandle, Manager};

const MAX_VIDEO: usize = 8 * 1024 * 1024;
const STALE: Duration = Duration::from_secs(8);
const WRITE: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Profile {
    Fluid,
    Quality,
    Rapid,
    Ultra,
}
impl Profile {
    fn fast(self) -> bool {
        matches!(self, Self::Rapid | Self::Ultra)
    }

    fn full_size(self) -> bool {
        matches!(self, Self::Quality | Self::Ultra)
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Fluid => "fluid",
            Self::Quality => "quality",
            Self::Rapid => "rapid",
            Self::Ultra => "ultra",
        }
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Access {
    View,
    Control,
    Test,
}
impl Access {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Control => "control",
            Self::Test => "test",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Layout {
    Stream,
    Desktop,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Viewport {
    layout: Layout,
    width: u32,
    height: u32,
}
impl Viewport {
    fn valid(self, access: Access) -> bool {
        (128..=16384).contains(&self.width)
            && (128..=16384).contains(&self.height)
            && (self.layout == Layout::Stream || access != Access::View)
    }
}
impl Profile {
    pub(super) fn wire(self, access: Access, viewport: Option<Viewport>) -> Result<String> {
        let base = self.as_str();
        let Some(v) = viewport else {
            return Ok(base.to_owned());
        };
        if !v.valid(access) {
            return Err("screen-protocol");
        }
        let layout = match v.layout {
            Layout::Stream => "stream",
            Layout::Desktop => "desktop",
        };
        Ok(format!("{base}.{layout}.{}.{}", v.width, v.height))
    }
}
#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Applied {
    Stream,
    Virtual,
    Physical,
    Chart,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SizeReceipt {
    width: u32,
    height: u32,
    kind: Applied,
    revision: u32,
}
impl SizeReceipt {
    fn check(&self, v: Viewport, access: Access, revision: u32) -> Result<()> {
        let compatible = match (v.layout, access, self.kind) {
            (Layout::Stream, _, Applied::Stream) => true,
            (Layout::Desktop, Access::Test, Applied::Chart) => true,
            (
                Layout::Desktop,
                Access::Control,
                Applied::Virtual | Applied::Physical | Applied::Stream,
            ) => true,
            _ => false,
        };
        if !compatible
            || !v.valid(access)
            || self.revision != revision
            || self.width != v.width
            || self.height != v.height
        {
            return Err("screen-protocol");
        }
        Ok(())
    }
}
struct Adaptive {
    profile: Profile,
    display: u32,
    layout: Layout,
    revision: u32,
    pending: Option<Viewport>,
}
impl Adaptive {
    fn request(
        &mut self,
        access: Access,
        revision: u32,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>> {
        let target = Viewport {
            layout: self.layout,
            width,
            height,
        };
        if !target.valid(access)
            || self.pending.is_some()
            || self.revision.checked_add(1) != Some(revision)
        {
            return Err("screen-protocol");
        }
        self.pending = Some(target);
        Ok(format!("size {revision} {width} {height}\n").into_bytes())
    }
    fn accept(&mut self, picture: &Picture, access: Access) -> Result<u32> {
        let target = self.pending.ok_or("screen-protocol")?;
        let revision = self.revision.checked_add(1).ok_or("screen-protocol")?;
        picture.verify(self.profile, access, self.display)?;
        if picture.display != self.display {
            return Err("screen-protocol");
        }
        picture
            .resize
            .as_ref()
            .ok_or("screen-protocol")?
            .check(target, access, revision)?;
        self.revision = revision;
        self.pending = None;
        Ok(revision)
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct Monitor {
    id: u32,
    width: u32,
    height: u32,
}
// Older Mac builds only send H.264 and omit this field. Never infer HEVC
// from frame dimensions or a 120 Hz request alone.
#[derive(Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum VideoCodec {
    #[default]
    H264,
    Hevc,
}
#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct Picture {
    #[serde(default)]
    codec: VideoCodec,
    width: u32,
    height: u32,
    fps: u32,
    bitrate: u32,
    display: u32,
    screens: Vec<Monitor>,
    diagnostic: bool,
    packed: bool,
    #[serde(default, rename = "localCursor")]
    local_cursor: bool,
    #[serde(rename = "sourceHz")]
    source_hz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resize: Option<SizeReceipt>,
}
impl Picture {
    fn verify(&self, profile: Profile, access: Access, display: u32) -> Result<()> {
        let w = self.width;
        let h = self.height;
        if self.fps == 30 && matches!(profile, Profile::Quality) {
            return Err("screen-update");
        }
        // The signed profile fixes the codec, refresh policy and cursor
        // for the entire session, including every resize.
        let expected_fps = if profile.fast() && self.source_hz.is_none_or(|hz| hz >= 120) {
            120
        } else {
            60
        };
        let screen = self
            .screens
            .iter()
            .find(|s| s.id == self.display)
            .ok_or("screen-protocol")?;
        let wide = screen.width.max(screen.height) / 3 >= screen.width.min(screen.height);
        let (long, short) = match (profile.full_size(), wide) {
            (true, _) if self.resize.is_some() => (5120, 2160),
            (false, _) if self.resize.is_some() => (3840, 1440),
            (false, false) => (2560, 1440),
            (false, true) => (3840, 1080),
            (true, false) => (3840, 2160),
            (true, true) => (5120, 1440),
        };
        let budget = if profile.full_size() {
            8_294_400
        } else {
            4_147_200
        };
        if (self.codec == VideoCodec::Hevc) != matches!(profile, Profile::Ultra)
            || self.fps != expected_fps
            || w.saturating_mul(h) > budget
            || screen.width.max(screen.height) > 65536
            || self.bitrate > 60_000_000
            || self.bitrate == 0
            || self.local_cursor != (profile.fast() && access == Access::Control)
            || self.source_hz == Some(0)
            || (self.diagnostic && self.source_hz.is_some())
            || w.min(h) < 64
            || w.max(h) > long
            || w.min(h) > short
            || w > screen.width
            || h > screen.height
            || w % 2 != 0
            || h % 2 != 0
            || self.packed != (w.max(h) > 4096)
            || self.packed && w.max(h) % 4 != 0
            || self.diagnostic != (access == Access::Test)
            || (display != 0 && self.display != display)
            || self.screens.len() > 16
        {
            return Err("screen-protocol");
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Input {
    Move {
        x: f64,
        y: f64,
    },
    Down {
        x: f64,
        y: f64,
        b: u8,
        n: u8,
    },
    Up {
        x: f64,
        y: f64,
        b: u8,
        n: u8,
    },
    Scroll {
        x: f64,
        y: f64,
        dx: i32,
        dy: i32,
    },
    Key {
        code: u16,
        pressed: bool,
        #[serde(default)]
        again: bool,
    },
    Text {
        text: String,
    },
    Release {},
}
impl Input {
    fn valid(&self) -> bool {
        let point = |x: &f64, y: &f64| (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y);
        match self {
            Self::Move { x, y } => point(x, y),
            Self::Down { x, y, b, n } | Self::Up { x, y, b, n } => {
                point(x, y) && *b <= 2 && (1..=3).contains(n)
            }
            Self::Scroll { x, y, dx, dy } => {
                point(x, y) && dx.unsigned_abs() <= 2000 && dy.unsigned_abs() <= 2000
            }
            Self::Key { code, .. } => *code < 127,
            Self::Text { text } => {
                !text.is_empty()
                    && text.encode_utf16().count() <= 64
                    && !text.chars().any(|c| c.is_control())
            }
            Self::Release {} => true,
        }
    }
    fn batch(events: &[Self]) -> Result<Vec<u8>> {
        if events.is_empty() || events.len() > 64 || !events.iter().all(Self::valid) {
            return Err("screen-input");
        }
        let mut bytes = Vec::new();
        for event in events {
            serde_json::to_writer(&mut bytes, event).map_err(|_| "screen-input")?;
            bytes.push(b'\n');
        }
        Ok(bytes)
    }
}

fn reason(code: &[u8]) -> &'static str {
    match code {
        b"recording" => "screen-recording",
        b"accessibility" => "screen-accessibility",
        b"host" | b"paired" => "screen-paired",
        b"session" => "screen-session",
        b"locked" => "screen-locked",
        b"display" => "screen-display",
        b"input" => "screen-input",
        b"busy" => "screen-busy",
        b"encoder" => "screen-encoder",
        b"capture" => "screen-capture",
        b"timeout" => "screen-timeout",
        b"stopped" => "screen-stopped",
        _ => "screen-closed",
    }
}

// SSH packets may contain many messages or a fragment of a large access unit.
// Keep at most a single access unit plus one SSH chunk in memory.
#[derive(Default)]
struct PacketBuffer(Vec<u8>);
impl PacketBuffer {
    fn next(&mut self) -> Result<Option<Vec<u8>>> {
        if self.0.len() < 5 {
            return Ok(None);
        }
        let tag = self.0[0];
        let n = u32::from_be_bytes(self.0[1..5].try_into().unwrap()) as usize;
        let valid = match tag {
            b'C' => n == 32,
            b'I' => (1..=16384).contains(&n),
            b'H' => n == 0,
            b'K' | b'V' => (5..=MAX_VIDEO).contains(&n),
            b'E' => (1..=64).contains(&n),
            _ => false,
        };
        if !valid {
            return Err("screen-protocol");
        }
        if self.0.len() < n + 5 {
            return Ok(None);
        }
        let rest = self.0.split_off(5 + n);
        let mut packet = std::mem::replace(&mut self.0, rest);
        if tag == b'E' {
            return Err(reason(&packet[5..]));
        }
        // Strip the length. The command carries the tag and one binary frame.
        packet.copy_within(5.., 1);
        packet.truncate(n + 1);
        Ok(Some(packet))
    }
}
struct Reader {
    channel: ChannelReadHalf,
    buffer: PacketBuffer,
    ack: bool,
    synced: bool,
    revision: Option<u32>,
}
impl Reader {
    async fn receive(&mut self) -> Result<Vec<u8>> {
        loop {
            if let Some(packet) = self.buffer.next()? {
                return Ok(packet);
            }
            match self.channel.wait().await {
                Some(ChannelMsg::Data { data }) => {
                    if self.buffer.0.len() + data.len() > MAX_VIDEO + 262144 {
                        return Err("screen-protocol");
                    }
                    self.buffer.0.extend_from_slice(&data);
                }
                Some(ChannelMsg::ExitStatus {
                    exit_status: 127 | 126,
                }) => return Err("screen-missing"),
                None | Some(ChannelMsg::Close | ChannelMsg::Eof | ChannelMsg::Failure) => {
                    return Err("screen-closed")
                }
                _ => {}
            }
        }
    }
    async fn expect(&mut self, tag: u8) -> Result<Vec<u8>> {
        let p = self.receive().await?;
        if p[0] != tag {
            return Err("screen-protocol");
        }
        Ok(p)
    }
}
pub(super) struct Cast {
    ticket: u32,
    access: Access,
    token: CancellationToken,
    last_pull: std::sync::Mutex<std::time::Instant>,
    writer: OnceCell<ChannelWriteHalf<client::Msg>>,
    reader: AsyncMutex<Option<Reader>>,
    changes: std::sync::Mutex<Option<Adaptive>>,
    input_gate: AsyncMutex<()>,
}
impl Cast {
    fn reserve(
        s: &Session,
        root: &Path,
        ticket: u32,
        access: Access,
    ) -> Result<(Arc<Self>, quick::Credential)> {
        if s.profile.mode != Mode::Local || ticket == 0 {
            return Err("screen-local");
        }
        if quick::pin(root, &s.profile)? != s.fingerprint {
            return Err("changed");
        }
        let key = quick::Slot::new(root, &s.profile, &s.fingerprint)?
            .read()?
            .filter(|k| k.active && k.source.is_some() && k.source == s.worker.source())
            .ok_or("screen-paired")?;
        let mut slot = locked(&s.screen);
        if slot.is_some() {
            return Err("screen-busy");
        }
        let cast = Arc::new(Self {
            ticket,
            access,
            token: s.stop.child_token(),
            last_pull: std::sync::Mutex::new(std::time::Instant::now()),
            writer: OnceCell::new(),
            reader: AsyncMutex::new(None),
            changes: std::sync::Mutex::new(None),
            input_gate: AsyncMutex::new(()),
        });
        *slot = Some(cast.clone());
        Ok((cast, key))
    }
    fn current(s: &Session, ticket: u32) -> Result<Arc<Self>> {
        locked(&s.screen)
            .as_ref()
            .filter(|c| c.ticket == ticket && !c.token.is_cancelled())
            .cloned()
            .ok_or("screen-closed")
    }
    async fn send(&self, data: Vec<u8>) -> Result<()> {
        let tx = self.writer.get().ok_or("screen-closed")?;
        tokio::select! {
            biased;
            _=self.token.cancelled()=>Err("screen-closed"),
            reply=timeout(WRITE,tx.data_bytes(data))=>reply.map_err(|_|"screen-timeout")?.map_err(|_|"screen-closed")
        }
    }
    async fn open(
        &self,
        s: &Session,
        key: quick::Credential,
        profile: Profile,
        display: u32,
        viewport: Option<Viewport>,
    ) -> Result<Picture> {
        let mut ch = s
            .ssh
            .channel_open_session()
            .await
            .map_err(|_| "screen-session")?;
        // Only fixed enums and bounded decimal integers enter this command.
        let (p, a) = (profile.wire(self.access, viewport)?, self.access.as_str());
        let command = format!(
            r#"exec "$HOME/Applications/Dendro Ecran.app/Contents/MacOS/DendroScreen" --relay {p} {a} {display}"#
        );
        ch.exec(true, command).await.map_err(|_| "screen-session")?;
        terminal::accepted(&mut ch)
            .await
            .map_err(|_| "screen-session")?;
        let (rx, tx) = ch.split();
        self.writer.set(tx).map_err(|_| "screen-busy")?;
        let mut reader = Reader {
            channel: rx,
            buffer: PacketBuffer::default(),
            ack: false,
            synced: false,
            revision: viewport.map(|_| 0),
        };
        // A pre-1.11 Mac rejects an unknown profile before the challenge.
        // A rejection *after* the proof is still an association failure.
        let challenge = match reader.expect(b'C').await {
            Err("screen-paired") if viewport.is_some() || profile.fast() => {
                return Err("screen-update")
            }
            result => result?,
        };
        let proof = key.screen_proof(profile, self.access, viewport, display, &challenge[1..])?;
        drop(key);
        self.send(proof).await?;
        let body = reader.expect(b'I').await?;
        let info: Picture = serde_json::from_slice(&body[1..]).map_err(|_| "screen-protocol")?;
        info.verify(profile, self.access, display)?;
        match (&info.resize, viewport) {
            (Some(meta), Some(v)) => {
                meta.check(v, self.access, 0)?;
                *locked(&self.changes) = Some(Adaptive {
                    profile,
                    display: info.display,
                    layout: v.layout,
                    revision: 0,
                    pending: None,
                });
            }
            (None, None) => {}
            (None, Some(_)) => return Err("screen-update"),
            _ => return Err("screen-protocol"),
        }
        *self.reader.lock().await = Some(reader);
        Ok(info)
    }
    async fn start(
        &self,
        s: &Session,
        key: quick::Credential,
        profile: Profile,
        display: u32,
        viewport: Option<Viewport>,
    ) -> Result<Picture> {
        let result = tokio::select! {
            biased;
            _=self.token.cancelled()=>Err("screen-closed"),
            r=timeout(Duration::from_secs(22),self.open(s,key,profile,display,viewport))=>r.unwrap_or(Err("screen-timeout")),
        };
        if result.is_err() {
            stop(s, Some(self.ticket)).await;
        }
        result
    }
    // A renderer crash may discard the JS stop event. An abandoned slot
    // must not prevent a new, deliberate start on the same SSH session.
    fn watch(&self, active: &Arc<Session>) {
        *locked(&self.last_pull) = std::time::Instant::now();
        let session = Arc::downgrade(active);
        let token = self.token.clone();
        let ticket = self.ticket;
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::select! {
                    _ = token.cancelled() => return,
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                }
                let Some(s) = session.upgrade() else { return };
                let Ok(cast) = Cast::current(&s, ticket) else {
                    return;
                };
                if locked(&cast.last_pull).elapsed() > STALE {
                    stop(&s, Some(ticket)).await;
                    return;
                }
            }
        });
    }
    async fn read(&self) -> Result<Vec<u8>> {
        *locked(&self.last_pull) = std::time::Instant::now();
        let mut lock = self.reader.try_lock().map_err(|_| "screen-busy")?;
        let rx = lock.as_mut().ok_or("screen-closed")?;
        if rx.ack {
            let ack = match rx.revision {
                Some(step) => format!("ack {step}\n").into_bytes(),
                None => b"ack\n".to_vec(),
            };
            self.send(ack).await?;
            rx.ack = false;
        }
        let packet = tokio::select! {
            biased;
            _=self.token.cancelled()=>return Err("screen-closed"),
            p=timeout(STALE,rx.receive())=>p.map_err(|_|"screen-timeout")??,
        };
        match packet[0] {
            b'H' => self.send(b"ping\n".to_vec()).await?,
            b'I' => {
                let info: Picture =
                    serde_json::from_slice(&packet[1..]).map_err(|_| "screen-protocol")?;
                let revision = locked(&self.changes)
                    .as_mut()
                    .ok_or("screen-protocol")?
                    .accept(&info, self.access)?;
                rx.revision = Some(revision);
                rx.synced = false;
                // Forward only the typed header we just validated.
                let mut header = vec![b'I'];
                serde_json::to_writer(&mut header, &info).map_err(|_| "screen-protocol")?;
                return Ok(header);
            }
            b'K' | b'V' => {
                if packet[1..5] != [0, 0, 0, 1] || !rx.synced && packet[0] != b'K' {
                    return Err("screen-protocol");
                }
                rx.synced = true;
                rx.ack = true;
            }
            _ => return Err("screen-protocol"),
        }
        Ok(packet)
    }
    async fn resize(&self, revision: u32, width: u32, height: u32) -> Result<()> {
        let _guard = self.input_gate.lock().await;
        let bytes = locked(&self.changes)
            .as_mut()
            .ok_or("screen-protocol")?
            .request(self.access, revision, width, height)?;
        self.send(bytes).await
    }
    async fn input(&self, events: &[Input], revision: Option<u32>) -> Result<()> {
        if self.access != Access::Control {
            return Err("screen-readonly");
        }
        let _guard = self.input_gate.lock().await;
        // A late pointer packet from the previous geometry must never reach
        // a different on-screen location after a resize.
        match (locked(&self.changes).as_ref(), revision) {
            (Some(a), Some(n)) if a.revision != n || a.pending.is_some() => return Ok(()),
            (Some(_), Some(_)) | (None, None) => {}
            _ => return Err("screen-protocol"),
        }
        self.send(Input::batch(events)?).await
    }
}

pub(super) async fn stop(s: &Session, ticket: Option<u32>) {
    let target = {
        let mut slot = locked(&s.screen);
        if ticket.is_some() && slot.as_ref().map(|c| c.ticket) != ticket {
            return;
        }
        slot.take()
    };
    if let Some(cast) = target {
        cast.token.cancel();
        if let Some(tx) = cast.writer.get() {
            let _ = timeout(Duration::from_millis(450), async {
                let _ = tx.data_bytes(b"stop\n".to_vec()).await;
                let _ = tx.eof().await;
                let _ = tx.close().await;
            })
            .await;
        }
    }
}

#[tauri::command]
pub(crate) async fn remote_screen_start(
    app: AppHandle,
    id: u64,
    ticket: u32,
    profile: Profile,
    access: Access,
    display: u32,
    viewport: Option<Viewport>,
) -> Result<Picture> {
    let state = app.state::<Remote>();
    let (active, cast, key) = {
        let _guard = state.gate.try_lock().map_err(|_| "busy")?;
        if crate::desktop::updating(&app) { return Err("busy"); }
        let active = state.current(id)?;
        let (cast, key) = Cast::reserve(&active, &root(&app), ticket, access)?;
        (active, cast, key)
    };
    let result = cast.start(&active, key, profile, display, viewport).await?;
    cast.watch(&active);
    Ok(result)
}
pub(crate) fn hidden(app: &AppHandle) {
    let state = app.state::<Remote>();
    let Some(s) = locked(&state.online).clone() else {
        return;
    };
    let Some(cast) = locked(&s.screen).clone() else {
        return;
    };
    cast.token.cancel();
    tauri::async_runtime::spawn(async move { stop(&s, Some(cast.ticket)).await });
}
#[tauri::command]
pub(crate) async fn remote_screen_frame(app: AppHandle, id: u64, ticket: u32) -> Result<Response> {
    let s = session(&app, id)?;
    let result = Cast::current(&s, ticket)?.read().await;
    if result.is_err() && result != Err("screen-busy") {
        stop(&s, Some(ticket)).await;
    }
    result.map(Response::new)
}
#[tauri::command]
pub(crate) async fn remote_screen_input(
    app: AppHandle,
    id: u64,
    ticket: u32,
    events: Vec<Input>,
    revision: Option<u32>,
) -> Result<()> {
    let s = session(&app, id)?;
    Cast::current(&s, ticket)?.input(&events, revision).await
}
#[tauri::command]
pub(crate) async fn remote_screen_resize(
    app: AppHandle,
    id: u64,
    ticket: u32,
    revision: u32,
    width: u32,
    height: u32,
) -> Result<()> {
    let s = session(&app, id)?;
    Cast::current(&s, ticket)?
        .resize(revision, width, height)
        .await
}
#[tauri::command]
pub(crate) async fn remote_screen_stop(app: AppHandle, id: u64, ticket: u32) -> Result<()> {
    let s = session(&app, id)?;
    stop(&s, Some(ticket)).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn packet(t: u8, b: &[u8]) -> Vec<u8> {
        let mut bytes = vec![t];
        bytes.extend_from_slice(&(b.len() as u32).to_be_bytes());
        bytes.extend_from_slice(b);
        bytes
    }
    #[test]
    fn framing_works_on_fragmented_and_coalesced_channels() {
        let c = packet(b'C', &[7; 32]);
        let k = packet(b'K', &[0, 0, 0, 1, 103, 92, 32, 3]);
        let h = packet(b'H', &[]);
        let e = packet(b'E', b"stopped");
        let all = [c, k, h, e].concat();
        for split in 1..=all.len() {
            let mut reader = PacketBuffer::default();
            let mut received = Vec::new();
            for chunk in all.chunks(split) {
                reader.0.extend_from_slice(chunk);
                loop {
                    match reader.next() {
                        Ok(Some(bytes)) => received.push(bytes),
                        Ok(None) => break,
                        Err(err) => {
                            assert_eq!(err, "screen-stopped");
                            received.push(vec![b'E']);
                            break;
                        }
                    }
                }
            }
            assert_eq!(received.len(), 4);
            assert_eq!(received[0][1..], [7; 32]);
            assert_eq!(received[1], [b'K', 0, 0, 0, 1, 103, 92, 32, 3]);
            assert_eq!(received[2], [b'H']);
            assert_eq!(received[3], [b'E']);
            assert!(reader.0.is_empty());
        }
    }
    #[test]
    fn bounded_screen_protocol() {
        for (t, n) in [
            (b'K', MAX_VIDEO + 1),
            (b'V', 4),
            (b'C', 31),
            (b'I', 65535),
            (b'H', 1),
            (b'E', 1024),
            (b'X', 0),
        ] {
            let mut h = vec![t];
            h.extend_from_slice(&(n as u32).to_be_bytes());
            assert_eq!(PacketBuffer(h).next(), Err("screen-protocol"));
        }
        let mut pic = Picture {
            codec: VideoCodec::H264,
            width: 5120,
            height: 1440,
            fps: 60,
            bitrate: 60_000_000,
            display: 7,
            screens: vec![Monitor {
                id: 7,
                width: 5120,
                height: 1440,
            }],
            diagnostic: false,
            packed: true,
            source_hz: None,
            resize: None,
            local_cursor: false,
        };
        assert!(pic.verify(Profile::Quality, Access::View, 7).is_ok());
        assert!(pic.verify(Profile::Quality, Access::Control, 0).is_ok());
        assert!(pic.verify(Profile::Quality, Access::Test, 0).is_err());
        assert!(pic.verify(Profile::Quality, Access::View, 11).is_err());
        assert!(pic.verify(Profile::Fluid, Access::View, 7).is_err());
        pic.fps = 30;
        assert_eq!(
            pic.verify(Profile::Quality, Access::View, 7),
            Err("screen-update")
        );
        pic.fps = 60;
        pic.height = 4096;
        assert!(pic.verify(Profile::Quality, Access::View, 7).is_err());
    }
    #[test]
    fn both_profiles_run_at_60_with_distinct_pixel_budgets() {
        for (w, h, fluid) in [
            (5120, 1440, false),
            (1440, 5120, false),
            (3840, 2160, false),
            (2160, 3840, false),
            (3840, 1080, true),
            (1080, 3840, true),
            (2560, 1440, true),
            (1440, 2560, true),
        ] {
            let mut pic = Picture {
                codec: VideoCodec::H264,
                width: w,
                height: h,
                fps: 60,
                bitrate: 60_000_000,
                display: 1,
                screens: vec![Monitor {
                    id: 1,
                    width: w,
                    height: h,
                }],
                diagnostic: false,
                packed: w.max(h) > 4096,
                source_hz: None,
                resize: None,
                local_cursor: false,
            };
            assert!(
                pic.verify(Profile::Quality, Access::View, 1).is_ok(),
                "{w}x{h}"
            );
            assert_eq!(pic.verify(Profile::Fluid, Access::View, 1).is_ok(), fluid);
            pic.fps = 120;
            assert_eq!(pic.verify(Profile::Rapid, Access::View, 1).is_ok(), fluid);
            assert!(pic.verify(Profile::Ultra, Access::View, 1).is_err());
            pic.codec = VideoCodec::Hevc;
            assert!(pic.verify(Profile::Ultra, Access::View, 1).is_ok());
            assert!(pic.verify(Profile::Rapid, Access::View, 1).is_err());
            pic.codec = VideoCodec::H264;
            for bad_fps in [0, 30, 59, 61, 120, u32::MAX] {
                pic.fps = bad_fps;
                for p in [Profile::Fluid, Profile::Quality] {
                    assert!(pic.verify(p, Access::View, 1).is_err());
                }
            }
        }
    }
    #[test]
    fn ultra_binds_hevc_to_signed_profile_and_resizes() {
        let target = Viewport {
            layout: Layout::Desktop,
            width: 5120,
            height: 1440,
        };
        assert_eq!(
            Profile::Ultra.wire(Access::Control, Some(target)).unwrap(),
            "ultra.desktop.5120.1440"
        );
        assert!(Profile::Ultra.wire(Access::View, Some(target)).is_err());
        let mut p: Picture = serde_json::from_str(
            r#"{"width":5120,"height":1440,"codec":"hevc","display":3,"screens":[{"id":3,"width":5120,"height":1440}],"fps":120,"bitrate":60000000,"packed":true,"diagnostic":false,"localCursor":true,"sourceHz":240,"resize":{"width":5120,"height":1440,"kind":"virtual","revision":1}}"#,
        ).unwrap();
        let valid = |p: &Picture| p.verify(Profile::Ultra, Access::Control, 3).is_ok();
        assert!(valid(&p));
        assert!(p.verify(Profile::Ultra, Access::View, 3).is_err());
        p.source_hz = Some(60);
        assert!(!valid(&p));
        p.fps = 60;
        assert!(valid(&p));
        p.packed = false;
        assert!(!valid(&p));
        p.packed = true;
        p.bitrate += 1;
        assert!(!valid(&p));
        p.bitrate -= 1;
        let mut changes = Adaptive {
            profile: Profile::Ultra,
            display: 3,
            layout: target.layout,
            revision: 0,
            pending: Some(target),
        };
        p.codec = VideoCodec::H264;
        assert!(changes.accept(&p, Access::Control).is_err());
        p.codec = VideoCodec::Hevc;
        assert_eq!(changes.accept(&p, Access::Control), Ok(1));
        assert!(serde_json::from_str::<VideoCodec>(r#""vp9""#).is_err());
    }

    #[test]
    fn rapid_requires_negotiated_rate_and_cursor() {
        let legacy = r#"{"width":2560,"height":1440,"display":1,"screens":[{"id":1,"width":3840,"height":2160}],"fps":60,"bitrate":34000000,"packed":false,"diagnostic":false}"#;
        let mut pic: Picture = serde_json::from_str(legacy).unwrap();
        let valid = |p: &Picture, access| p.verify(Profile::Rapid, access, 1).is_ok();
        assert!(pic.verify(Profile::Fluid, Access::Control, 1).is_ok());
        assert!(!valid(&pic, Access::Control));
        pic.local_cursor = true;
        assert!(!valid(&pic, Access::Control));
        assert!(pic.verify(Profile::Fluid, Access::Control, 1).is_err());
        for hz in [None, Some(0), Some(60), Some(119), Some(120), Some(240)] {
            pic.source_hz = hz;
            for fps in [0, 30, 60, 90, 119, 120, 144] {
                pic.fps = fps;
                let expected = match hz {
                    Some(0) => false,
                    Some(1..=119) => fps == 60,
                    _ => fps == 120,
                };
                assert_eq!(valid(&pic, Access::Control), expected);
                assert!(!valid(&pic, Access::View));
            }
        }
        pic.fps = 120;
        pic.diagnostic = true;
        assert!(!valid(&pic, Access::Test));
        pic.source_hz = None;
        assert!(!valid(&pic, Access::Test));
        pic.local_cursor = false;
        assert!(valid(&pic, Access::Test));
        let body = serde_json::to_value(&pic).unwrap();
        assert_eq!(body["localCursor"], false);
        assert!(body["sourceHz"].is_null());
    }
    #[test]
    fn sizing_is_bound_to_access_display_and_consecutive_revisions() {
        let v = Viewport {
            layout: Layout::Desktop,
            width: 1367,
            height: 765,
        };
        assert_eq!(
            Profile::Rapid.wire(Access::Control, Some(v)).unwrap(),
            "rapid.desktop.1367.765"
        );
        assert!(Profile::Rapid.wire(Access::View, Some(v)).is_err());
        let view = Viewport {
            layout: Layout::Stream,
            ..v
        };
        assert_eq!(
            Profile::Fluid.wire(Access::View, Some(view)).unwrap(),
            "fluid.stream.1367.765"
        );
        for width in [0, 127, 16385, u32::MAX] {
            assert!(Profile::Quality
                .wire(Access::Control, Some(Viewport { width, ..v }))
                .is_err());
        }
        let mut a = Adaptive {
            profile: Profile::Quality,
            display: 3,
            layout: v.layout,
            revision: 0,
            pending: None,
        };
        let mut p = Picture {
            codec: VideoCodec::H264,
            width: 3024,
            height: 1192,
            fps: 60,
            bitrate: 50_000_000,
            display: 3,
            screens: vec![Monitor {
                id: 3,
                width: 3024,
                height: 1192,
            }],
            diagnostic: false,
            packed: false,
            local_cursor: false,
            source_hz: Some(60),
            resize: Some(SizeReceipt {
                width: 3024,
                height: 1192,
                kind: Applied::Virtual,
                revision: 1,
            }),
        };
        let c = Access::Control;
        assert!(a.accept(&p, c).is_err());
        assert!(a.request(Access::View, 1, 3024, 1192).is_err());
        assert!(a.request(c, 2, 3024, 1192).is_err());
        assert_eq!(a.request(c, 1, 3024, 1192).unwrap(), b"size 1 3024 1192\n");
        assert!(a.request(c, 1, 3024, 1192).is_err());
        p.resize.as_mut().unwrap().kind = Applied::Chart;
        assert!(a.accept(&p, c).is_err());
        p.resize.as_mut().unwrap().kind = Applied::Virtual;
        p.resize.as_mut().unwrap().height += 1;
        assert!(a.accept(&p, c).is_err());
        p.resize.as_mut().unwrap().height -= 1;
        p.display = 4;
        assert!(a.accept(&p, c).is_err());
        p.display = 3;
        assert_eq!(a.accept(&p, c), Ok(1));
        assert!(a.request(c, 1, 800, 600).is_err());
        assert!(a.accept(&p, c).is_err());
        assert!(a.request(c, 2, 3024, 1192).is_ok());
        assert!(a.accept(&p, c).is_err());
        p.resize.as_mut().unwrap().revision = 2;
        assert_eq!(a.accept(&p, c), Ok(2));
        p.width = 5120;
        p.height = 2160;
        p.packed = true;
        p.screens[0] = Monitor {
            id: 3,
            width: 5120,
            height: 2160,
        };
        assert!(p.verify(Profile::Quality, c, 3).is_err());
        a.revision = u32::MAX;
        assert!(a.request(c, 0, 800, 600).is_err());
    }

    #[test]
    fn input_is_typed_bounded_and_line_safe() {
        for value in [
            r#"{"k":"text","text":"Été"}"#,
            r#"{"k":"move","x":0.0,"y":1.0}"#,
            r#"{"k":"down","x":0.0,"y":1.0,"b":2,"n":3}"#,
            r#"{"k":"key","code":55,"pressed":true}"#,
            r#"{"k":"release"}"#,
        ] {
            let event: Input = serde_json::from_str(value).unwrap();
            let bytes = Input::batch(&[event]).unwrap();
            assert_eq!(bytes.iter().filter(|v| **v == 10).count(), 1);
        }
        for value in [
            r#"{"k":"text","text":"a\nstop"}"#,
            r#"{"k":"move","x":1.2,"y":1.0}"#,
            r#"{"k":"down","x":0,"y":0,"b":3,"n":0}"#,
            r#"{"k":"key","code":128,"pressed":true}"#,
            r#"{"k":"release","s":1}"#,
            r#"{"k":"scroll","x":0,"y":0,"dx":0,"dy":-2147483648}"#,
        ] {
            if let Ok(event) = serde_json::from_str::<Input>(value) {
                assert!(Input::batch(&[event]).is_err(), "rejected {value}");
            }
        }
        assert!(Input::batch(&(0..65).map(|_| Input::Release {}).collect::<Vec<_>>()).is_err());
    }

    /// Only the generated chart goes through this test. Record short samples
    /// with the real geometry headers for offline WebCodecs playback.
    #[tokio::test]
    #[ignore = "requires a paired Mac and a fresh DENDRO_RESIZE_DIAGNOSTIC folder"]
    async fn synthetic_resize() {
        use super::super::{quick_login, Profile as Connection};
        use std::{io::Write, path::PathBuf, time::Instant};
        let folder = PathBuf::from(std::env::var_os("DENDRO_RESIZE_DIAGNOSTIC").unwrap());
        std::fs::create_dir(&folder).unwrap();
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("DendroApp");
        let p = Connection::load(&base, Mode::Local).unwrap().unwrap();
        let session = quick_login(&base, &p).await.unwrap();
        for (index, (profile, layout)) in [
            (Profile::Quality, Layout::Desktop),
            (Profile::Ultra, Layout::Desktop),
            (Profile::Rapid, Layout::Desktop),
            (Profile::Fluid, Layout::Stream),
        ]
        .into_iter()
        .enumerate()
        {
            let ticket = index as u32 + 1;
            let (cast, key) = Cast::reserve(&session, &base, ticket, Access::Test).unwrap();
            let sizes = [
                (1367, 765),
                (1722, 765),
                (2804, 1152),
                (5120, 1440),
                (1899, 1111),
                (1280, 720),
            ];
            let viewport = Viewport {
                layout,
                width: sizes[0].0,
                height: sizes[0].1,
            };
            let mut info = cast
                .start(&session, key, profile, 32, Some(viewport))
                .await
                .unwrap();
            let mut out =
                std::fs::File::create(folder.join(format!("{}.sequence", profile.as_str())))
                    .unwrap();
            let mut record = |packet: &[u8]| {
                out.write_all(&(packet.len() as u32).to_be_bytes()).unwrap();
                out.write_all(packet).unwrap();
            };
            let mut header = vec![b'I'];
            serde_json::to_writer(&mut header, &info).unwrap();
            record(&header);
            for (step, (w, h)) in sizes.into_iter().enumerate() {
                let revision = step as u32;
                let start = Instant::now();
                if step > 0 {
                    cast.resize(revision, w, h).await.unwrap();
                    loop {
                        assert!(start.elapsed() < Duration::from_secs(8));
                        let packet = cast.read().await.unwrap();
                        if packet[0] == b'I' {
                            info = serde_json::from_slice(&packet[1..]).unwrap();
                            record(&packet);
                            break;
                        }
                    }
                }
                let receipt = info.resize.as_ref().unwrap();
                assert!(info.diagnostic);
                assert_eq!(
                    (receipt.revision, receipt.width, receipt.height),
                    (revision, w, h)
                );
                assert_eq!(
                    receipt.kind,
                    if layout == Layout::Desktop {
                        Applied::Chart
                    } else {
                        Applied::Stream
                    }
                );
                if layout == Layout::Desktop && (step != 3 || profile.full_size()) {
                    assert_eq!((info.width, info.height), (w & !1, h & !1));
                }
                let mut n = 0;
                let mut first = Instant::now();
                while n < info.fps {
                    let packet = cast.read().await.unwrap();
                    if packet[0] == b'H' {
                        continue;
                    }
                    if n == 0 {
                        assert_eq!(packet[0], b'K');
                        first = Instant::now();
                    }
                    assert!(matches!(packet[0], b'K' | b'V'));
                    if n < 12 {
                        record(&packet)
                    }
                    n += 1;
                }
                let fps = (n - 1) as f64 / first.elapsed().as_secs_f64();
                println!(
                    "{} {step}: {w}x{h} -> {}x{} @{} first={}ms {:.1} fps",
                    profile.as_str(),
                    info.width,
                    info.height,
                    info.fps,
                    first.duration_since(start).as_millis(),
                    fps
                );
            }
            stop(&session, Some(ticket)).await;
            tokio::time::sleep(Duration::from_millis(450)).await;
        }
        session.end().await;
    }

    /// Opt-in end-to-end check with the installed Mac component. Authentication
    /// and encoding are real. This path can only request the generated chart.
    #[tokio::test]
    #[ignore = "requires a paired Mac with Dendro Écran installed and an empty test directory"]
    async fn synthetic_stream() {
        use super::super::{quick_login, Profile as Connection};
        use std::{io::Write, path::PathBuf, time::Instant};
        let folder = PathBuf::from(std::env::var_os("DENDRO_SCREEN_DIAGNOSTIC").unwrap());
        std::fs::create_dir(&folder).unwrap();
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("DendroApp");
        let p = Connection::load(&base, Mode::Local).unwrap().unwrap();
        let session = quick_login(&base, &p).await.unwrap();
        for (i, (display, profile)) in [
            (32, Profile::Quality),
            (32, Profile::Fluid),
            (0, Profile::Fluid),
            (0, Profile::Quality),
            (32, Profile::Rapid),
            (0, Profile::Rapid),
            (32, Profile::Ultra),
        ]
        .into_iter()
        .enumerate()
        {
            let ticket = i as u32 + 1;
            let (cast, key) = Cast::reserve(&session, &base, ticket, Access::Test).unwrap();
            let start = Instant::now();
            let info = cast
                .start(&session, key, profile, display, None)
                .await
                .unwrap();
            assert!(info.diagnostic);
            let rapid = profile.fast();
            assert_eq!(info.fps, if rapid { 120 } else { 60 });
            let expected = match (display, profile) {
                (32, Profile::Quality | Profile::Ultra) => (5120, 1440),
                (32, Profile::Fluid | Profile::Rapid) => (3840, 1080),
                (_, Profile::Quality | Profile::Ultra) => (3840, 2160),
                (_, Profile::Fluid | Profile::Rapid) => (2560, 1440),
            };
            assert_eq!((info.width, info.height), expected);
            assert_eq!(
                cast.input(&[Input::Release {}], None).await,
                Err("screen-readonly")
            );
            assert!(Cast::current(&session, ticket + 10).is_err());
            stop(&session, Some(ticket + 1)).await;
            let name = format!("{}-{}x{}", profile.as_str(), info.width, info.height);
            let mut dest = std::fs::File::create(folder.join(format!("{name}.frames"))).unwrap();
            let mut len = 0;
            let mut seen = 0;
            let mut keys = 0;
            let mut beats = 0;
            let mut since = start;
            let mut last_frame = start;
            let mut gaps = Vec::new();
            loop {
                let frame = cast.read().await.unwrap();
                if frame[0] == b'H' {
                    beats += 1;
                    continue;
                }
                if frame[0] == b'K' {
                    keys += 1;
                }
                let arrived = Instant::now();
                if seen == 0 {
                    since = arrived;
                    assert_eq!(frame[0], b'K');
                } else {
                    gaps.push(arrived.duration_since(last_frame));
                }
                last_frame = arrived;
                seen += 1;
                len += frame.len();
                dest.write_all(&(frame.len() as u32).to_be_bytes()).unwrap();
                dest.write_all(&frame).unwrap();
                if arrived.duration_since(since) >= Duration::from_secs(if rapid { 15 } else { 4 })
                {
                    break;
                }
            }
            let fps = (seen - 1) as f64 / last_frame.duration_since(since).as_secs_f64();
            println!("{name}: {:.1} fps, {seen} frames, {len} bytes, {keys} sync, {beats} beats, first frame {:?}",fps,since.duration_since(start));
            // Arrival gaps reveal stutter even if the average is good.
            // They do not measure the latency of a click or a keystroke.
            gaps.sort_unstable();
            println!(
                "{name} frame intervals: p50 {:?}, p95 {:?}, max {:?}",
                gaps[gaps.len() / 2],
                gaps[gaps.len() * 95 / 100],
                gaps.last().unwrap()
            );
            stop(&session, Some(ticket)).await;
            assert!(keys >= 1 && beats >= 2);
            let threshold = if rapid { 110. } else { 55. };
            assert!(
                fps >= threshold,
                "diagnostic below target: {name} {fps:.1} fps"
            );
            assert!(Cast::current(&session, ticket).is_err());
            tokio::time::sleep(Duration::from_millis(450)).await;
        }
        // Stop consuming after the first picture: the Mac must enforce its
        // own inactivity deadline even if Windows never sends a stop packet.
        let (cast, key) = Cast::reserve(&session, &base, 10, Access::Test).unwrap();
        cast.start(&session, key, Profile::Fluid, 0, None)
            .await
            .unwrap();
        assert!(matches!(
            Cast::reserve(&session, &base, 11, Access::Test),
            Err("screen-busy")
        ));
        let _first = cast.read().await.unwrap();
        let until = Instant::now();
        let mut locked = cast.reader.lock().await;
        let rx = locked.as_mut().unwrap();
        let result = timeout(Duration::from_secs(10), async {
            loop {
                if let Err(e) = rx.receive().await {
                    break e;
                }
            }
        })
        .await
        .unwrap();
        assert!(matches!(result, "screen-timeout" | "screen-closed"));
        assert!(until.elapsed() >= Duration::from_secs(5));
        println!("Mac inactivity fallback: {:?}", until.elapsed());
        drop(locked);
        stop(&session, Some(10)).await;
        session.end().await;
    }
}
