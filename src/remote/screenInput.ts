import {ask} from './api';
import type {StreamKey} from './screenVideo';

type At={x:number;y:number};
export type Input =
  | {k:'move'} & At
  | {k:'down'|'up';b:number;n:number} & At
  | {k:'scroll';dx:number;dy:number} & At
  | {k:'key';code:number;pressed:boolean;again?:boolean}
  | {k:'text';text:string}
  | {k:'release'};

const scan:Record<string,number>={
  KeyA:0,KeyS:1,KeyD:2,KeyF:3,KeyH:4,KeyG:5,KeyZ:6,KeyX:7,KeyC:8,KeyV:9,
  IntlBackslash:10,KeyB:11,KeyQ:12,KeyW:13,KeyE:14,KeyR:15,KeyY:16,KeyT:17,
  Digit1:18,Digit2:19,Digit3:20,Digit4:21,Digit6:22,Digit5:23,Equal:24,Digit9:25,
  Digit7:26,Minus:27,Digit8:28,Digit0:29,BracketRight:30,KeyO:31,KeyU:32,
  BracketLeft:33,KeyI:34,KeyP:35,Enter:36,KeyL:37,KeyJ:38,Quote:39,KeyK:40,
  Semicolon:41,Backslash:42,Comma:43,Slash:44,KeyN:45,KeyM:46,Period:47,Tab:48,
  Space:49,Backquote:50,Backspace:51,Escape:53,MetaRight:54,MetaLeft:55,ShiftLeft:56,
  CapsLock:57,AltLeft:58,ControlLeft:59,ShiftRight:60,AltRight:61,ControlRight:62,
  NumpadDecimal:65,NumpadMultiply:67,NumpadAdd:69,NumLock:71,NumpadDivide:75,
  NumpadEnter:76,NumpadSubtract:78,NumpadEqual:81,Numpad0:82,Numpad1:83,Numpad2:84,
  Numpad3:85,Numpad4:86,Numpad5:87,Numpad6:88,Numpad7:89,Numpad8:91,Numpad9:92,
  F5:96,F6:97,F7:98,F3:99,F8:100,F9:101,F11:103,F13:105,F16:106,F14:107,F10:109,
  F12:111,F15:113,Insert:114,Home:115,PageUp:116,Delete:117,F4:118,End:119,F2:120,
  PageDown:121,F1:122,ArrowLeft:123,ArrowRight:124,ArrowDown:125,ArrowUp:126
};
const limit=(v:number,min:number,max:number)=>Math.max(min,Math.min(v,max));
export function position(box:DOMRect,x:number,y:number):At{
  return {x:limit((x-box.left)/Math.max(1,box.width-1),0,1),
          y:limit((y-box.top)/Math.max(1,box.height-1),0,1)};
}
const button=[0,2,1]; // DOM middle/right are the reverse of CGMouseButton.
const press=(code:number,pressed:boolean,again=false):Input=>({k:'key',code,pressed,again});

// An EditContext lets the browser finish a Windows dead key or IME sequence
// on the focused canvas. Never send partial candidates or retain a text buffer.
type TextContext=EventTarget & {
  readonly text:string;
  updateText(start:number,end:number,value:string):void;
  updateSelection(start:number,end:number):void;
};
type EditCanvas=HTMLCanvasElement & {editContext:TextContext|null};
function textContext(canvas:HTMLCanvasElement,signal:AbortSignal,submit:(v:string)=>void){
  const ec=(window as Window & {EditContext?:new()=>TextContext}).EditContext;
  if(!ec)return;
  const target=canvas as EditCanvas;
  let context:TextContext;
  try{context=new ec();target.editContext=context}catch{return}
  let composing=false;
  const reset=()=>{
    composing=false;
    if(context.text.length)context.updateText(0,context.text.length,'');
    context.updateSelection(0,0);
  };
  const commit=()=>{
    if(composing)return;
    const value=context.text;
    reset();
    if(document.activeElement===canvas&&document.hasFocus())submit(value);
  };
  context.addEventListener('compositionstart',()=>{composing=true},{signal});
  context.addEventListener('compositionend',()=>{composing=false;commit()},{signal});
  context.addEventListener('textupdate',commit,{signal});
  canvas.addEventListener('paste',e=>e.preventDefault(),{signal});
  canvas.addEventListener('drop',e=>e.preventDefault(),{signal});
  return {reset,dispose(){reset();target.editContext=null}};
}

export function control(canvas:HTMLCanvasElement,key:StreamKey,command:()=>boolean,physical:()=>boolean,
                        exit:()=>void,failed:(problem:unknown)=>void,revision?:number,
                        bounds=(target:HTMLCanvasElement)=>target.getBoundingClientRect()){
  const events:Input[]=[];
  const held=new Map<string,number>();
  const down=new Set<number>();
  const abort=new AbortController();
  const options={signal:abort.signal,passive:false};
  let writing=false,scheduled=false,closed=false,altGr=false;
  let lastClick={at:0,x:0,y:0,n:1,b:-1};
  const flush=async()=>{
    scheduled=false;
    if(writing||closed||!events.length)return;
    writing=true;
    try{
      while(!closed&&events.length)await ask('screen_input',{...key,revision,events:events.splice(0,64)});
    }catch(e){if(!closed)failed(e)}
    finally{writing=false}
  };
  const emit=(event:Input)=>{
    if(closed)return;
    if(event.k==='move'&&events[events.length-1]?.k==='move')events.pop();
    if(events.length>=256){failed('screen-timeout');return}
    events.push(event);
    if(!writing&&!scheduled){scheduled=true;queueMicrotask(()=>void flush())}
  };
  const submit=(text:string)=>{
    if(text&&text.length<=64&&!/[\p{Cc}\p{Cf}]/u.test(text))emit({k:'text',text});
  };
  const context=textContext(canvas,abort.signal,value=>{if(!physical())submit(value)});
  const release=()=>{
    context?.reset();
    if(held.size||down.size)emit({k:'release'});
    held.clear();down.clear();altGr=false;
  };
  const chord=(codes:number[])=>{
    release();
    for(const c of codes)emit(press(c,true));
    for(const c of codes.slice().reverse())emit(press(c,false));
    canvas.focus({preventScroll:true});
  };
  const pos=(e:MouseEvent)=>position(bounds(canvas),e.clientX,e.clientY);
  canvas.addEventListener('contextmenu',e=>e.preventDefault(),options);
  canvas.addEventListener('auxclick',e=>e.preventDefault(),options);
  canvas.addEventListener('dragstart',e=>e.preventDefault(),options);
  const changeButton=(e:PointerEvent,pressed:boolean)=>{
    if(!e.isPrimary||button[e.button]===undefined)return;
    const b=button[e.button];
    if(pressed===down.has(b))return;
    if(pressed){
      const multi=b===lastClick.b && e.timeStamp-lastClick.at<470 &&
        Math.hypot(e.clientX-lastClick.x,e.clientY-lastClick.y)<6;
      lastClick={at:e.timeStamp,x:e.clientX,y:e.clientY,b,n:multi?lastClick.n%3+1:1};
      down.add(b);
    }else down.delete(b);
    emit({k:pressed?'down':'up',b,n:lastClick.n,...pos(e)});
  };
  canvas.addEventListener('pointermove',e=>{
    if(!e.isPrimary||!document.hasFocus())return;
    // With simultaneous buttons, only the first press and the last release
    // are pointerdown/up. Intermediate transitions are pointermove events.
    if(down.size&&button[e.button]!==undefined){
      changeButton(e,!!(e.buttons & (1<<button[e.button])));
    }
    emit({k:'move',...pos(e)});
  },options);
  canvas.addEventListener('pointerdown',e=>{
    e.preventDefault();
    if(!e.isPrimary||button[e.button]===undefined)return;
    canvas.focus({preventScroll:true});
    canvas.setPointerCapture(e.pointerId);
    changeButton(e,true);
  },options);
  canvas.addEventListener('pointerup',e=>{
    e.preventDefault();
    changeButton(e,false);
  },options);
  canvas.addEventListener('pointercancel',release,options);
  canvas.addEventListener('lostpointercapture',()=>{if(down.size)release()},options);
  canvas.addEventListener('wheel',e=>{
    e.preventDefault();
    if(!document.hasFocus())return;
    const unit=e.deltaMode===1?18:e.deltaMode===2?canvas.clientHeight:1;
    const px=(v:number)=>limit(Math.round(v*unit),-2000,2000);
    emit({k:'scroll',dx:px(e.deltaX),dy:px(e.deltaY),...pos(e)});
  },options);
  canvas.addEventListener('keydown',e=>{
    if(e.code==='Escape'&&document.fullscreenElement){release();return}
    e.stopPropagation();
    if(e.ctrlKey&&e.altKey&&e.code==='End'){e.preventDefault();release();exit();return}
    if(!physical()){
      if(e.key==='Dead'||e.isComposing||e.key==='Process')return;
      if(e.key==='AltGraph'||(e.code==='AltRight'&&e.getModifierState('AltGraph'))){
        e.preventDefault();release();altGr=true;return;
      }
      const literal=altGr||e.getModifierState('AltGraph')||(!e.ctrlKey&&!e.metaKey&&!e.altKey);
      if(literal&&Array.from(e.key).length===1&&e.key!==' '){
        // Use the committed text, including accents, in current WebView2.
        if(!context){e.preventDefault();submit(e.key)}
        return;
      }
    }
    e.preventDefault();
    const c=held.get(e.code)??(command()&&e.code==='ControlLeft'?55:scan[e.code]);
    if(c===undefined||(!e.repeat&&held.has(e.code)))return;
    if(!held.has(e.code)&&Array.from(held.values()).includes(c)){held.set(e.code,c);return}
    emit(press(c,true,e.repeat));held.set(e.code,c);
  },options);
  canvas.addEventListener('keyup',e=>{
    if(e.key==='AltGraph'||e.code==='AltRight')altGr=false;
    const c=held.get(e.code);
    if(c===undefined)return;
    e.preventDefault();e.stopPropagation();held.delete(e.code);
    if(!Array.from(held.values()).includes(c))emit(press(c,false));
  },options);
  canvas.addEventListener('compositionend',e=>{
    if(!context&&!physical())submit(e.data);
  },options);
  canvas.addEventListener('blur',release,options);
  window.addEventListener('blur',release,options);
  return {chord,release,dispose(){
    closed=true;events.length=0;abort.abort();context?.dispose();
    // Closing the SSH stream releases keys on the Mac even if this webview disappears.
  }};
}
