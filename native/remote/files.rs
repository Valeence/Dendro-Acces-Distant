//! Only SFTP is used for file operations. No name ever enters a shell.
//! Local paths are returned by Windows pickers, never by the remote server.
use super::{session,locked,timeout,Duration,Session,Result,CancellationToken};
use russh_sftp::{client::{SftpSession,error::Error},protocol::{OpenFlags,StatusCode}};
use serde::Serialize;
use std::{future::Future,path::Path,time::Instant};
use tauri::{ipc::Channel,AppHandle,Manager};
use tokio::io::{AsyncRead,AsyncReadExt,AsyncWrite,AsyncWriteExt};

#[derive(Serialize,Debug)]
pub(crate) struct Entry {
    pub(super) name:String,
    kind:&'static str,
    size:Option<u64>,
    modified:Option<u32>,
}
#[derive(Serialize,Debug)]
pub(crate) struct Listing{
    pub(super) directory:String,
    pub(super) home:String,
    pub(super) entries:Vec<Entry>,
    skipped:usize,
}
fn error(e:Error)->&'static str{
    match e{
        Error::Status(s) if s.status_code==StatusCode::PermissionDenied=>"permission",
        Error::Status(s) if s.status_code==StatusCode::NoSuchFile=>"missing",
        Error::Timeout=>"ssh-timeout",
        _=>"sftp"
    }
}
pub(super) fn valid_name(name:&str)->bool{
    !matches!(name,""|"."|"..") && name.len()<=255 && !name.contains('/') &&
        !name.chars().any(|c|c.is_control()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn folder(path:&str)->Result<()> {
    if path.len()>4096 || !path.starts_with('/') || !path.split('/').all(|s|s.is_empty()||valid_name(s)) {return Err("path")}
    Ok(())
}
pub(super) fn child(dir:&str,name:&str)->Result<String>{
    folder(dir)?;
    if !valid_name(name){return Err("filename")}
    Ok(format!("{}/{}",dir.trim_end_matches('/'),name))
}
pub(super) fn windows_name(name:&str)->String{
    let clean:String=name.chars().map(|ch|if "\\/:*?\"<>|".contains(ch)||ch.is_control(){'_'}else{ch}).collect();
    let clean=clean.trim_end_matches(['.',' ']);
    let short=clean.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    if short.is_empty()||matches!(short.as_str(),"CON"|"PRN"|"NUL"|"AUX"|"CONIN$"|"CONOUT$") ||
       (["COM","LPT"].iter().any(|x|short.starts_with(x)) && short.chars().count()==4){
        format!("mac-{clean}")
    }else{clean.to_string()}
}
async fn unused(s:&SftpSession,path:&str)->Result<()>{
    match s.symlink_metadata(path).await{
        Err(Error::Status(e)) if e.status_code==StatusCode::NoSuchFile=>Ok(()),
        Ok(_)=>Err("exists"),
        Err(e)=>Err(error(e)),
    }
}
impl Session {
    pub(super) async fn files(&self)->Result<&SftpSession>{
        self.sftp.get_or_try_init(||async{
            let mut channel=self.ssh.channel_open_session().await.map_err(|_|"sftp")?;
            channel.request_subsystem(true,"sftp").await.map_err(|_|"sftp")?;
            super::terminal::accepted(&mut channel).await.map_err(|_|"sftp")?;
            let sftp=SftpSession::new(channel.into_stream()).await.map_err(error)?;
            sftp.set_timeout(18);
            Ok(sftp)
        }).await
    }
    pub(super) async fn list(&self,dir:&str)->Result<Listing>{
        if !dir.is_empty(){folder(dir)?;}
        let s=self.files().await?;
        let home=s.canonicalize(".").await.map_err(error)?;
        folder(&home)?;
        let directory=if dir.is_empty(){home.clone()}else{s.canonicalize(dir).await.map_err(error)?};
        folder(&directory)?;
        let files=s.read_dir(&directory).await.map_err(error)?;
        let mut entries=Vec::new();
        let mut skipped=0;
        for file in files{
            let name=file.file_name();
            if !valid_name(&name) ||entries.len()>=10000 {skipped+=1;continue;}
            let ty=file.file_type();
            let kind=if ty.is_dir(){"folder"}else if ty.is_file(){"file"}else if ty.is_symlink(){"link"}else{"other"};
            let m=file.metadata();
            entries.push(Entry{name,kind,size:m.size,modified:m.mtime});
        }
        Ok(Listing{directory,home,entries,skipped})
    }
    pub(super) async fn change(&self,dir:&str,action:&str,name:&str,next:&str)->Result<()>{
        let path=child(dir,name)?;
        let s=self.files().await?;
        match action{
            "mkdir"=>{unused(s,&path).await?;s.create_dir(path).await.map_err(error)},
            "rename"=>{
                let dest=child(dir,next)?;
                unused(s,&dest).await?;
                s.rename(path,dest).await.map_err(error)
            },
            // Never recurse, and do not follow a link when removing it.
            "delete" if next==name=>{
                let m=s.symlink_metadata(&path).await.map_err(error)?;
                if m.is_dir(){s.remove_dir(path).await.map_err(|_|"not-empty")}
                else if m.is_regular()||m.is_symlink(){s.remove_file(path).await.map_err(error)}
                else{Err("kind")}
            },
            _=>Err("request"),
        }
    }
}

#[tauri::command]
pub(crate) async fn remote_list(app:AppHandle,id:u64,dir:String)->Result<Listing>{
    timeout(Duration::from_secs(30),session(&app,id)?.list(&dir)).await.map_err(|_|"ssh-timeout")?
}
#[tauri::command]
pub(crate) async fn remote_change(app:AppHandle,id:u64,dir:String,action:String,name:String,next:String)->Result<()>{
    timeout(Duration::from_secs(30),session(&app,id)?.change(&dir,&action,&name,&next)).await.map_err(|_|"ssh-timeout")?
}

pub(super) async fn copy_stream(reader:&mut (impl AsyncRead+Unpin),writer:&mut (impl AsyncWrite+Unpin),total:u64,
    cancel:&CancellationToken,progress:&impl Fn(u64))->Result<()>{
    let mut buffer=vec![0u8;128*1024];
    let mut n=0u64;
    let mut last=Instant::now();
    progress(0);
    loop{
        let len=tokio::select!{
            biased;
            _=cancel.cancelled()=>return Err("cancelled"),
            read=reader.read(&mut buffer)=>read.map_err(|_|"transfer")?,
        };
        if len==0{break;}
        n=n.checked_add(len as u64).filter(|v|*v<=total).ok_or("size")?;
        tokio::select!{
            biased;
            _=cancel.cancelled()=>return Err("cancelled"),
            write=writer.write_all(&buffer[..len])=>write.map_err(|_|"transfer")?,
        };
        if last.elapsed()>=Duration::from_millis(120){last=Instant::now();progress(n);}
    }
    writer.flush().await.map_err(|_|"transfer")?;
    if n!=total{return Err("size")}
    if cancel.is_cancelled(){return Err("cancelled")}
    progress(n);
    Ok(())
}
pub(super) async fn upload(s:&SftpSession,dir:&str,local:&Path,token:&CancellationToken,report:&impl Fn(u64,u64))->Result<()>{
    let name=local.file_name().and_then(|n|n.to_str()).ok_or("filename")?;
    let dest=child(dir,name)?;
    let mut reader=tokio::fs::File::open(local).await.map_err(|_|"local")?;
    let meta=reader.metadata().await.map_err(|_|"local")?;
    if !meta.is_file(){return Err("kind")}
    if token.is_cancelled(){return Err("cancelled")}
    unused(s,&dest).await?;
    use rand_core::{OsRng,RngCore};
    let temp=child(dir,&format!(".dendro-{:016x}.part",OsRng.next_u64()))?;
    let mut out=s.open_with_flags(&temp,OpenFlags::WRITE|OpenFlags::CREATE|OpenFlags::EXCLUDE).await.map_err(error)?;
    let save=async{
        let size=meta.len();
        let copied=copy_stream(&mut reader,&mut out,size,token,&|n|report(n,size)).await;
        let closed=out.close().await;
        copied?;
        closed.map_err(|_|"transfer")?;
        if s.metadata(&temp).await.map_err(error)?.size!=Some(size){return Err("size")}
        unused(s,&dest).await?;
        if token.is_cancelled(){return Err("cancelled")}
        s.rename(&temp,dest).await.map_err(error)
    }.await;
    if save.is_err(){let _=s.remove_file(temp).await;}
    save
}
pub(super) async fn download(s:&SftpSession,dir:&str,name:&str,local:&Path,token:&CancellationToken,report:&impl Fn(u64,u64))->Result<()>{
    let path=child(dir,name)?;
    if local.try_exists().map_err(|_|"local")?{return Err("exists")}
    let meta=s.symlink_metadata(&path).await.map_err(error)?;
    if !meta.is_regular(){return Err("kind")}
    let mut input=s.open(path).await.map_err(error)?;
    let size=input.metadata().await.map_err(|_|"sftp")?.size.ok_or("size")?;
    let dir=local.parent().ok_or("local")?;
    let tmp=tempfile::Builder::new().prefix(".dendro-").suffix(".part").tempfile_in(dir).map_err(|_|"local")?;
    let mut writer=tokio::fs::File::from_std(tmp.reopen().map_err(|_|"local")?);
    copy_stream(&mut input,&mut writer,size,token,&|n|report(n,size)).await?;
    writer.sync_all().await.map_err(|_|"local")?;
    drop(writer);
    input.close().await.map_err(|_|"transfer")?;
    if token.is_cancelled(){return Err("cancelled")}
    tmp.persist_noclobber(local).map_err(|e|if e.error.kind()==std::io::ErrorKind::AlreadyExists{"exists"}else{"local"})?;
    Ok(())
}
pub(super) struct Transfer<'a,F:Fn()>{session:&'a Session,changed:F}
impl<'a,F:Fn()> Transfer<'a,F>{
    pub(super) fn start(session:&'a Session,changed:F)->Result<(Self,CancellationToken)>{
        let token=session.stop.child_token();
        {
            let mut slot=locked(&session.transfer);
            if slot.is_some(){return Err("busy")}
            *slot=Some(token.clone());
        }
        changed();
        Ok((Self{session,changed},token))
    }
}
impl<F:Fn()> Drop for Transfer<'_,F>{
    fn drop(&mut self){
        locked(&self.session.transfer).take();
        (self.changed)();
    }
}
/// The Windows picker may stay open after the connection is gone, on any page.
pub(super) async fn chosen<T>(picker:impl Future<Output=Option<T>>,token:&CancellationToken,lost:impl Future<Output=()>)->Result<T>{
    tokio::select!{
        biased;
        _=token.cancelled()=>Err("cancelled"),
        _=lost=>Err("offline"),
        file=picker=>file.ok_or("cancelled"),
    }
}
#[derive(Serialize)]
pub(crate) struct Update { name:String,done:u64,total:u64 }
#[tauri::command]
pub(crate) async fn remote_transfer(app:AppHandle,id:u64,dir:String,name:Option<String>,progress:Channel<Update>)->Result<String>{
    let s;
    let (_guard,token)={
        // Serialize the start of a transfer with a power request on this session.
        let state=app.state::<super::Remote>();
        let _gate=state.gate.try_lock().map_err(|_|"busy")?;
        s=state.current(id)?;
        Transfer::start(&s,||crate::desktop::transfer_activity(&app))?
    };
    if crate::desktop::updating(&app){return Err("updating")}
    let lost=||async{while !s.ssh.is_closed(){tokio::time::sleep(Duration::from_secs(1)).await}};
    folder(&dir)?;
    let sftp=timeout(Duration::from_secs(20),s.files()).await.map_err(|_|"ssh-timeout")??;
    if let Some(name)=name{
        child(&dir,&name)?;
        let path=chosen(rfd::AsyncFileDialog::new().set_title("Enregistrer une copie").set_file_name(windows_name(&name)).save_file(),&token,lost()).await?;
        download(sftp,&dir,&name,path.path(),&token,&|done,total|{
            let _=progress.send(Update{name:name.clone(),done,total});
        }).await?;
        Ok(name)
    }else{
        let path=chosen(rfd::AsyncFileDialog::new().set_title("Envoyer vers le Mac").pick_file(),&token,lost()).await?;
        let name=path.file_name();
        upload(sftp,&dir,path.path(),&token,&|done,total|{
            let _=progress.send(Update{name:name.clone(),done,total});
        }).await?;
        Ok(name)
    }
}
#[tauri::command]
pub(crate) fn remote_cancel(app:AppHandle,id:u64)->Result<()>{
    if let Some(stop)=locked(&session(&app,id)?.transfer).as_ref(){stop.cancel();}
    Ok(())
}
