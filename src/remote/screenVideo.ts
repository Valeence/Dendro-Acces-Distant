import {ask} from './api';
import type {Receipt} from './screenSizing';
import {codecName,type VideoCodec} from './screenCodec';

export type Quality='ultra'|'rapid'|'fluid'|'quality';
export type AccessMode='control'|'view'|'test';
export type Monitor={id:number;width:number;height:number};
export type Picture={
  width:number;height:number;display:number;screens:Monitor[];
  diagnostic:boolean;packed:boolean;fps:number;bitrate:number;codec?:VideoCodec;
  localCursor:boolean;sourceHz?:number|null;resize?:Receipt;
};
export type Rate={fps:number;mbps:string};
export type StreamKey={id:number;ticket:number};

function blit(ctx:CanvasRenderingContext2D,frame:VideoFrame,p:Picture){
  const {width:w,height:h}=p;
  if(!p.packed){ctx.drawImage(frame,0,0,w,h);return}
  // The G9's halves occupy the same video frame, separated at an even
  // chroma boundary. Unpack pixel-for-pixel before CSS scaling or zoom.
  if(w>h){
    ctx.drawImage(frame,0,0,w/2,h,0,0,w/2,h);
    ctx.drawImage(frame,0,h,w/2,h,w/2,0,w/2,h);
  }else{
    ctx.drawImage(frame,0,0,w,h/2,0,0,w,h/2);
    ctx.drawImage(frame,w,0,w,h/2,0,h/2,w,h/2);
  }
}

export function play(key:StreamKey,p:Picture,canvas:HTMLCanvasElement,
                     ready:(picture:Picture)=>void,stats:(r:Rate)=>void,failed:(problem:unknown)=>void){
  const ctx=canvas.getContext('2d',{alpha:false,desynchronized:true});
  if(!ctx||typeof VideoDecoder==='undefined')throw 'screen-decoder';
  let decoder:VideoDecoder|undefined;
  let disposed=false,started=false,software=false,frames=0,bytes=0,ts=0;
  let last=performance.now();
  let bootstrap:EncodedVideoChunk[]=[];
  let queueLimit=p.fps===120?2:3;
  let pending:EncodedVideoChunk[]=[];
  let resume:(()=>void)|undefined;
  const fail=(cause:unknown)=>{
    if(!disposed)failed(cause==='screen-decoder'&&p.codec==='hevc'?'screen-hevc':cause);
  };
  // Keep the entire startup sequence for software fallback, up to 8 units.
  // At 120 fps a cold hardware decoder can take longer than those 8 frames.
  const hasRoom=()=>!pending.length&&bootstrap.length<8&&(!decoder||decoder.decodeQueueSize<queueLimit);
  // Only the pull loop waits. A decoder change, a dequeue or disposal can
  // wake it, even when WebCodecs never posts another event for the old codec.
  const waitForRoom=()=>new Promise<void>((resolve,reject)=>{
    const timer=window.setTimeout(()=>{resume=undefined;reject('screen-timeout')},2500);
    resume=()=>{clearTimeout(timer);resume=undefined;resolve()};
  });
  const pump=(d:VideoDecoder)=>{
    if(disposed||decoder!==d||d.state!=='configured')return;
    try{
      // On software fallback, replay the IDR and every reference in order.
      // A pull already in flight can finish during this replay.
      while(pending.length&&d.decodeQueueSize<queueLimit)d.decode(pending.shift()!);
      if(hasRoom())resume?.();
    }catch{fail('screen-decoder')}
  };
  const configure=(name:string)=>{
    const {width:w,height:h}=p;
    const codedWidth=p.packed?(w>h?w/2:w*2):w;
    const codedHeight=p.packed?(w>h?h*2:h/2):h;
    const d:VideoDecoder=new VideoDecoder({
      output(frame){
        try{
          if(disposed||decoder!==d)return;
          if(frame.displayWidth!==codedWidth||frame.displayHeight!==codedHeight)throw 'screen-protocol';
          // Keep the last complete picture visible until its replacement
          // can be drawn. Never clear the canvas on the resize message.
          if(!started){
            if(canvas.width!==w)canvas.width=w;
            if(canvas.height!==h)canvas.height=h;
          }
          blit(ctx,frame,p);
          frames++;
          if(!started){started=true;bootstrap=[];clearTimeout(timeout);ready(p)}
          if(resume||pending.length)pump(d);
        }catch(e){fail(e)}finally{frame.close()}
      },
      error(){
        if(disposed||decoder!==d)return;
        if(!started&&!software&&bootstrap.length){
          software=true;
          pending=bootstrap.slice();
          try{configure(name);return}catch{/* report below */}
        }
        fail('screen-decoder');
      }
    });
    decoder=d;
    d.ondequeue=()=>pump(d);
    d.configure({codec:name,codedWidth,codedHeight,optimizeForLatency:true,
      hardwareAcceleration:software?'prefer-software':'prefer-hardware'});
    pump(d);
  };
  const report=window.setInterval(()=>{
    if(disposed)return;
    const now=performance.now(),dt=now-last;
    stats({fps:Math.round(frames*1000/dt),mbps:(bytes*8/1000/dt).toFixed(1)});
    last=now;frames=bytes=0;
  },1000);
  const watchdog=()=>window.setTimeout(()=>{if(!started)fail('screen-timeout')},9000);
  let timeout=watchdog();
  const change=(frame:Uint8Array)=>{
    if(!started||!p.resize||frame.length>16385)throw 'screen-protocol';
    let next:Picture;
    try{next=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(frame.subarray(1)))}
    catch{throw 'screen-protocol'}
    // Rust authenticates and validates the full receipt. Keep the WebCodecs
    // boundary tied to this stream too, including consecutive generations.
    if(!next?.resize||next.resize.revision!==p.resize.revision+1||
       next.diagnostic!==p.diagnostic||next.display!==p.display||
       (next.codec??'h264')!==(p.codec??'h264'))throw 'screen-protocol';
    const old=decoder;
    decoder=undefined;
    if(old&&old.state!=='closed')old.close();
    p=next;
    started=software=false;
    queueLimit=p.fps===120?2:3;
    bootstrap=[];pending=[];
    last=performance.now();frames=bytes=0;
    timeout=watchdog();
  };
  const run=async()=>{
    while(!disposed){
      // A new pull also acknowledges the previous frame. Do not let decoder
      // stalls grow an unbounded queue or drop reference pictures.
      if(!hasRoom())await waitForRoom();
      if(disposed)return;
      const raw=await ask<ArrayBuffer>('screen_frame',key);
      if(disposed)return;
      const frame=new Uint8Array(raw);
      if(frame[0]===72)continue;
      if(frame[0]===73){change(frame);continue}
      const sync=frame[0]===75;
      if(!sync&&frame[0]!==86)throw 'screen-protocol';
      const data=frame.subarray(1);
      if(!decoder){
        if(!sync)throw 'screen-protocol';
        const name=codecName(data,p.codec);
        try{configure(name)}catch{throw 'screen-decoder'}
      }
      const chunk=new EncodedVideoChunk({type:sync?'key':'delta',data,timestamp:ts});
      ts+=Math.round(1_000_000/p.fps);
      if(!started)bootstrap.push(chunk);
      bytes+=data.byteLength;
      pending.push(chunk);
      pump(decoder!);
    }
  };
  void run().catch(fail);
  return ()=>{
    disposed=true;
    resume?.();
    clearTimeout(timeout);clearInterval(report);
    if(decoder&&decoder.state!=='closed')decoder.close();
    bootstrap=[];pending=[];
    // Release GPU memory and remove the previous desktop even on a failed reconnect.
    canvas.width=1;canvas.height=1;
  };
}
