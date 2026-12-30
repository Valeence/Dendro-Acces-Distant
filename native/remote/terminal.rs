//! Each tab owns a remote PTY. The frontend reads the next chunk only after
//! xterm has consumed the previous one, keeping SSH window backpressure.
use super::{client,locked,session,Arc,AsyncMutex,CancellationToken,Duration,Engine,Result,Session,STANDARD,timeout};
use russh::{Channel,ChannelMsg,ChannelReadHalf,ChannelWriteHalf};
use tauri::AppHandle;

pub(super) struct Shell {
    reader:AsyncMutex<ChannelReadHalf>,
    writer:ChannelWriteHalf<client::Msg>,
    stop:CancellationToken,
}
pub(super) async fn accepted(ch:&mut Channel<client::Msg>)->Result<()> {
    loop {
        match ch.wait().await {
            Some(ChannelMsg::Success)=>return Ok(()),
            Some(ChannelMsg::WindowAdjusted{..})=>continue,
            _=>return Err("request"),
        }
    }
}
fn dimensions(cols:u32,rows:u32)->(u32,u32){(cols.clamp(2,600),rows.clamp(2,240))}
impl Session {
    fn shell(&self,tab:u64)->Result<Arc<Shell>>{
        locked(&self.shells).get(&tab).cloned().ok_or("closed")
    }
    pub(super) async fn open_shell(&self,cols:u32,rows:u32)->Result<u64>{
        if locked(&self.shells).len()>=4{return Err("tabs")}
        let (cols,rows)=dimensions(cols,rows);
        let mut ch=self.ssh.channel_open_session().await.map_err(|_|"shell")?;
        ch.request_pty(true,"xterm-256color",cols,rows,0,0,&[]).await.map_err(|_|"pty")?;
        accepted(&mut ch).await.map_err(|_|"pty")?;
        ch.request_shell(true).await.map_err(|_|"shell")?;
        accepted(&mut ch).await.map_err(|_|"shell")?;
        let (rx,tx)=ch.split();
        let tab=crate::util::unique_stamp()+1;
        let mut slots=locked(&self.shells);
        if slots.len()>=4{return Err("tabs")}
        slots.insert(tab,Arc::new(Shell{reader:AsyncMutex::new(rx),writer:tx,stop:self.stop.child_token()}));
        Ok(tab)
    }
    pub(super) async fn read_shell(&self,tab:u64)->Result<Option<String>>{
        let term=self.shell(tab)?;
        let mut reader=term.reader.try_lock().map_err(|_|"busy")?;
        loop{
            let msg=tokio::select!{
                _=term.stop.cancelled()=>return Ok(None),
                msg=reader.wait()=>msg,
            };
            match msg{
                Some(ChannelMsg::Data{data})|Some(ChannelMsg::ExtendedData{data,..}) if !data.is_empty()=>{
                    return Ok(Some(STANDARD.encode(data)))
                },
                None|Some(ChannelMsg::Close|ChannelMsg::Eof|ChannelMsg::Failure)=>{
                    locked(&self.shells).remove(&tab);
                    let _=term.writer.close().await;
                    return Ok(None)
                },
                _=>{}
            }
        }
    }
    pub(super) async fn write_shell(&self,tab:u64,data:String)->Result<()>{
        if data.len()>65536{return Err("size")}
        let term=self.shell(tab)?;
        timeout(Duration::from_secs(12),term.writer.data_bytes(data.into_bytes())).await.map_err(|_|"ssh-timeout")?.map_err(|_|"closed")
    }
    pub(super) async fn close_shell(&self,tab:u64)->Result<()>{
        let shell=locked(&self.shells).remove(&tab);
        if let Some(shell)=shell{
            shell.stop.cancel();
            let _=timeout(Duration::from_secs(2),shell.writer.close()).await;
        }
        Ok(())
    }
}
#[tauri::command]
pub(crate) async fn remote_shell(app:AppHandle,id:u64,cols:u32,rows:u32)->Result<u64>{
    timeout(Duration::from_secs(12),session(&app,id)?.open_shell(cols,rows)).await.map_err(|_|"ssh-timeout")?
}
#[tauri::command]
pub(crate) async fn remote_read(app:AppHandle,id:u64,tab:u64)->Result<Option<String>>{
    session(&app,id)?.read_shell(tab).await
}
#[tauri::command]
pub(crate) async fn remote_write(app:AppHandle,id:u64,tab:u64,data:String)->Result<()>{
    session(&app,id)?.write_shell(tab,data).await
}
#[tauri::command]
pub(crate) async fn remote_resize(app:AppHandle,id:u64,tab:u64,cols:u32,rows:u32)->Result<()>{
    let (cols,rows)=dimensions(cols,rows);
    session(&app,id)?.shell(tab)?.writer.window_change(cols,rows,0,0).await.map_err(|_|"closed")
}
#[tauri::command]
pub(crate) async fn remote_close(app:AppHandle,id:u64,tab:u64)->Result<()>{
    session(&app,id)?.close_shell(tab).await
}
