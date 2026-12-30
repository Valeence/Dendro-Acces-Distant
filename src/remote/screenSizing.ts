import type {Picture} from './screenVideo';

export type Layout='stream'|'desktop';
type Size={width:number;height:number};
export type Receipt=Size & {revision:number;kind:'stream'|'virtual'|'physical'|'chart'};

export function viewportSize(area:HTMLElement):Size{
  const {width,height}=area.getBoundingClientRect();
  const px=(v:number)=>Math.min(16384,Math.max(128,Math.round(v*(window.devicePixelRatio||1))));
  return {width:px(width),height:px(height)};
}

// Only one change can be in flight. If the window keeps moving while the
// Mac is switching modes, skip intermediate sizes and keep just the latest.
export function followWindow(area:HTMLElement,send:(change:Size & {revision:number})=>void,fail:()=>void){
  let shown:Receipt|undefined,pending:Size|undefined,disposed=false;
  let delay=0,timeout=0;
  const same=(a:Size,b:Size)=>a.width===b.width&&a.height===b.height;
  const measure=()=>{
    clearTimeout(delay);
    if(disposed||pending||!shown||!area.clientWidth||!area.clientHeight)return;
    const target=viewportSize(area);
    if(same(shown,target))return;
    delay=window.setTimeout(()=>{
      if(disposed||pending||!shown||!area.clientWidth||!area.clientHeight)return;
      if(!same(viewportSize(area),target)){measure();return}
      pending=target;
      timeout=window.setTimeout(fail,11000);
      send({...target,revision:shown.revision+1});
    },300);
  };
  const observer=new ResizeObserver(measure);
  observer.observe(area);
  // A move between monitors can alter DPI without changing the CSS box.
  window.addEventListener('resize',measure);
  let dpi:MediaQueryList;
  const listen=()=>{
    dpi?.removeEventListener('change',listen);
    dpi=matchMedia('(resolution: '+window.devicePixelRatio+'dppx)');
    dpi.addEventListener('change',listen);
    measure();
  };
  listen();
  return {
    decoded(p:Picture){
      if(disposed)return;
      if(shown&&(!pending||!p.resize||p.resize.revision!==shown.revision+1||!same(p.resize,pending)))throw 'screen-protocol';
      clearTimeout(timeout);
      shown=p.resize;pending=undefined;
      measure();
    },
    dispose(){
      disposed=true;clearTimeout(delay);clearTimeout(timeout);
      observer.disconnect();
      window.removeEventListener('resize',measure);
      dpi.removeEventListener('change',listen);
    },
  };
}

// A cover crop must also be applied to pointer coordinates. Keep the centre
// until the pointer reaches an edge. Once panned, moving back to a button
// must leave that button in place.
export function framing(){
  let x=.5,y=.5;
  const pan=(value:number,offset:number,length:number)=>{
    const zone=Math.min(48,length*.15);
    const near=Math.max(0,Math.min(1,(offset-1)/zone));
    const far=Math.max(0,Math.min(1,(length-1-offset)/zone));
    return Math.max(1-far,Math.min(value,near));
  };
  const bounds=(canvas:HTMLCanvasElement)=>{
    const rect=canvas.getBoundingClientRect();
    if(canvas.style.objectFit!=='cover')return rect;
    const scale=Math.max(rect.width/canvas.width,rect.height/canvas.height);
    const w=canvas.width*scale,h=canvas.height*scale;
    return new DOMRect(rect.left-(w-rect.width)*x,rect.top-(h-rect.height)*y,w,h);
  };
  function bind(canvas:HTMLCanvasElement){
    x=y=.5;canvas.style.objectPosition='50% 50%';
    const move=(e:PointerEvent)=>{
      if(!e.isPrimary||canvas.style.objectFit!=='cover')return;
      const rect=canvas.getBoundingClientRect();
      const nextX=pan(x,e.clientX-rect.left,rect.width);
      const nextY=pan(y,e.clientY-rect.top,rect.height);
      if(x===nextX&&y===nextY)return;
      x=nextX;y=nextY;
      canvas.style.objectPosition=x*100+'% '+y*100+'%';
    };
    canvas.addEventListener('pointermove',move,true);
    return ()=>canvas.removeEventListener('pointermove',move,true);
  }
  return {bounds,bind};
}
