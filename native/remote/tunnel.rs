//! Only the signed-in user’s WireGuard worker can supply a VPN stream.
//! No host-side TCP connect, listening socket, new adapter or route change.
use super::{Profile, Result};
use crate::modules::WIREGUARD;
use serde::{Deserialize, Serialize};
use std::{
    io, os::windows::fs::{MetadataExt, OpenOptionsExt}, path::Path,
    pin::Pin, process::Stdio, sync::LazyLock, task::{Context,Poll},time::Duration
};
use tokio::{io::{AsyncRead,AsyncWrite,AsyncReadExt,AsyncWriteExt,ReadBuf},process::{Child,ChildStdin,ChildStdout,Command},time::{sleep,timeout}};
use tokio_util::{sync::{CancellationToken,DropGuard},task::TaskTracker};
use zeroize::Zeroizing;

#[derive(Serialize)]
struct Request<'a> {
    op: &'a str,
    #[serde(flatten)]
    profile: Option<&'a Profile>,
    psk: &'a str,
    imported: &'a str,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Reply { public:Option<String>, millis:u64, error:Option<String> }

/// The worker needs a moment after its pipes close: the Mac only stops the
/// shells of a connection once it has seen it end.
const GOODBYE:Duration=Duration::from_secs(2);
/// Every live worker, including the one of an attempt the user abandoned.
static LIVE:LazyLock<TaskTracker>=LazyLock::new(TaskTracker::new);
static QUIT:LazyLock<CancellationToken>=LazyLock::new(CancellationToken::new);
/// Only when the app exits: an update replaces the file of the worker.
pub(super) async fn all_gone(){
    LIVE.close();
    LIVE.wait().await;
}
pub(super) async fn kill_all(){
    QUIT.cancel();
    let _=timeout(Duration::from_millis(500),all_gone()).await;
}
#[derive(Clone,Default)]
pub(super) struct Worker {
    closing:CancellationToken,
    kill:CancellationToken,
    gone:CancellationToken,
}
impl Worker {
    fn watch(&self,mut child:Child,image:std::fs::File){
        let w=self.clone();
        LIVE.spawn(async move{
            let _gone=w.gone.drop_guard();
            // Never writable by another process while the worker runs.
            let _image=image;
            tokio::select!{
                _=child.wait()=>return,
                _=w.kill.cancelled()=>{},
                _=QUIT.cancelled()=>{},
                _=async{w.closing.cancelled().await;sleep(GOODBYE).await}=>{},
            }
            let _=child.kill().await;
        });
    }
    /// For an attempt cancelled while SSH negotiates: its task keeps the pipes
    /// open as long as the Mac stays silent.
    pub(super) fn guard(&self)->DropGuard{self.kill.clone().drop_guard()}
    pub(super) async fn stop(&self){
        self.kill.cancel();
        let _=timeout(Duration::from_millis(500),self.gone.cancelled()).await;
    }
    /// Wait for the end of the SSH transport, then of the worker.
    pub(super) async fn finished(&self){
        if timeout(GOODBYE+Duration::from_secs(1),self.gone.cancelled()).await.is_err(){self.stop().await;}
    }
}
pub(super) struct Tunnel {
    rx: ChildStdout, tx: ChildStdin,
    worker:Worker,
    open:bool,
}
impl Drop for Tunnel {
    // Without a connection to the Mac there is nothing to finish.
    fn drop(&mut self){
        if self.open{self.worker.closing.cancel()}else{self.worker.kill.cancel()}
    }
}
impl AsyncRead for Tunnel {
    fn poll_read(mut self:Pin<&mut Self>,cx:&mut Context<'_>,buf:&mut ReadBuf<'_>)->Poll<io::Result<()>>{
        Pin::new(&mut self.rx).poll_read(cx,buf)
    }
}
impl AsyncWrite for Tunnel {
    fn poll_write(mut self:Pin<&mut Self>,cx:&mut Context<'_>,data:&[u8])->Poll<io::Result<usize>>{
        Pin::new(&mut self.tx).poll_write(cx,data)
    }
    fn poll_flush(mut self:Pin<&mut Self>,cx:&mut Context<'_>)->Poll<io::Result<()>>{
        Pin::new(&mut self.tx).poll_flush(cx)
    }
    fn poll_shutdown(mut self:Pin<&mut Self>,cx:&mut Context<'_>)->Poll<io::Result<()>>{
        Pin::new(&mut self.tx).poll_shutdown(cx)
    }
}

fn verified_image(root:&Path)->Result<(std::path::PathBuf,std::fs::File)> {
    use std::io::Read;
    let dir=root.join("modules/remote");
    let file=dir.join("Dendro.WireGuard.exe");
    for path in [root,&root.join("modules"),&dir,&file] {
        let m=std::fs::symlink_metadata(path).map_err(|_|"module")?;
        if m.file_attributes()&0x400!=0 || (path==file && (!m.is_file() || m.len()!=WIREGUARD.len() as u64)) {
            return Err("module");
        }
    }
    // FILE_SHARE_READ only. Keep the handle open while the worker is in use.
    let mut image=std::fs::OpenOptions::new().read(true).share_mode(1).open(&file).map_err(|_|"module")?;
    let mut buf=vec![0u8;65536];
    for expected in WIREGUARD.chunks(buf.len()) {
        image.read_exact(&mut buf[..expected.len()]).map_err(|_|"module")?;
        if &buf[..expected.len()]!=expected {return Err("module");}
    }
    Ok((file,image))
}

async fn start(root:&Path,request:Request<'_>)->Result<(Tunnel,Reply)>{
    let base=root.to_path_buf();
    let (path,image)=tokio::task::spawn_blocking(move||verified_image(&base)).await.map_err(|_|"module")??;
    let mut child=Command::new(path)
        .current_dir(root).env("LOCALAPPDATA",root.parent().ok_or("storage")?).creation_flags(0x0800_0000)
        .kill_on_drop(true).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|_|"module")?;
    let mut tunnel=Tunnel{rx:child.stdout.take().ok_or("module")?,tx:child.stdin.take().ok_or("module")?,worker:Worker::default(),open:false};
    tunnel.worker.watch(child,image);
    let mut data=Zeroizing::new(serde_json::to_vec(&request).map_err(|_|"profile")?);
    data.push(b'\n');
    if data.len()>4096 {return Err("profile");}
    tunnel.write_all(&data).await.map_err(|_|"module")?;
    drop(data);
    // Never consume the first bytes of the server's SSH identification.
    let mut line=Vec::new();
    loop{
        let byte=tunnel.read_u8().await.map_err(|_|"module")?;
        if byte==b'\n'{break;}
        if line.len()>=256{return Err("module");}
        line.push(byte);
    }
    let reply:Reply=serde_json::from_slice(&line).map_err(|_|"module")?;
    if let Some(code)=reply.error{
        return Err(match code.as_str(){
            "identity"=>"identity","address"=>"address","peer"=>"peer","psk"=>"psk",
            "config"=>"config",
            "endpoint"=>"endpoint","unreachable"=>"unreachable",_=>"wireguard",
        });
    }
    Ok((tunnel,reply))
}
pub(super) async fn public(root:&Path,create:bool)->Result<Option<String>>{
    let (_,reply)=timeout(Duration::from_secs(8),start(root,Request{
        op:if create {"create"} else {"status"},profile:None,psk:"",imported:""
    })).await.map_err(|_|"module")??;
    Ok(reply.public)
}
pub(super) async fn connect(root:&Path,p:&Profile,psk:&str,imported:&str)->Result<(Tunnel,Worker,u64)>{
    if p.mode!=super::Mode::Wireguard{return Err("profile")}
    p.validate()?;
    let (mut stream,reply)=timeout(Duration::from_secs(16),start(root,Request{op:"open",profile:Some(p),psk,imported})).await.map_err(|_|"unreachable")??;
    stream.open=true;
    let worker=stream.worker.clone();
    Ok((stream,worker,reply.millis))
}
