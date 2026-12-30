import {useEffect,useRef,useState} from 'react';
import {IconRetry} from '@dendro/components/icons';
import type {Translate} from './api';
import {initialMini,orbitRenderer,type Orbit} from './orbit';

const photo=new URL('./mini.png',import.meta.url).href;
let model:Promise<ArrayBuffer>|undefined;
function loadMesh(){
  return model??=fetch(new URL('./mini.mesh',import.meta.url)).then(r=>{
    if(!r.ok)throw Error('Mac mini');
    return r.arrayBuffer();
  }).catch(e=>{model=undefined;throw e});
}

// Keep the Cycles render until the first gesture. No animation loop, network
// requests to the Mac or WebGL work while the image is at rest.
export function Mini({online=false,t}:{online?:boolean;t:Translate}){
 const canvas=useRef<HTMLCanvasElement>(null);
 const view=useRef<ReturnType<typeof orbitRenderer>|null>(null);
 const [angles,setAngles]=useState<Orbit|null>(null);
 const [ready,setReady]=useState(false);
 const [failed,setFailed]=useState(false);
 const drag=useRef<{id:number;x:number;y:number;start:Orbit}|null>(null);
 const moved=useRef(false);
 const active=!!angles;
 useEffect(()=>{
   if(!active)return;
   const node=canvas.current!;
   let live=true;
   const fallback=()=>{if(live){setReady(false);setAngles(null);setFailed(true)}};
   node.addEventListener('webglcontextlost',fallback);
   void loadMesh().then(bytes=>{
     if(!live)return;
     view.current=orbitRenderer(node,bytes);
     setReady(true);
   }).catch(fallback);
   return ()=>{
     live=false;node.removeEventListener('webglcontextlost',fallback);
     view.current?.dispose();view.current=null;
   };
 },[active]);
 useEffect(()=>{
   if(!ready||!angles)return;
   const frame=requestAnimationFrame(()=>view.current?.draw(angles,online));
   return ()=>cancelAnimationFrame(frame);
 },[ready,angles,online]);
 const home=()=>{setAngles(null);setReady(false);drag.current=null};
 const turn=({yaw,pitch}:Orbit,x:number,y:number)=>{
   if(!failed)setAngles({yaw:(yaw+x)%360,pitch:Math.max(-89,Math.min(89,pitch+y))});
 };
 const title=t('Glisse pour tourner le Mac mini, ou utilise les flèches.','Drag to rotate the Mac mini, or use the arrow keys.');
 const reset=t('Revenir à la vue initiale','Reset view');
 return <div className="rm-mini">
   <button className="rm-orbit" type="button" disabled={failed}
     title={failed?t('Vue 3D indisponible','3D view unavailable'):title}
     aria-label={t('Faire pivoter le Mac mini','Rotate Mac mini')}
     aria-keyshortcuts="ArrowLeft ArrowRight ArrowUp ArrowDown Home"
     onPointerDown={e=>{
       if(e.button!==0||!e.isPrimary)return;
       moved.current=false;
       drag.current={id:e.pointerId,x:e.clientX,y:e.clientY,start:angles??initialMini};
       e.currentTarget.setPointerCapture(e.pointerId);
     }}
     onPointerMove={e=>{
       const p=drag.current;
       if(!p||p.id!==e.pointerId)return;
       const dx=e.clientX-p.x,dy=e.clientY-p.y;
       if(!moved.current&&Math.abs(dx)+Math.abs(dy)<4)return;
       moved.current=true;
       const step=210/Math.max(145,e.currentTarget.clientWidth);
       turn(p.start,-dx*step,dy*step);
     }}
     onLostPointerCapture={e=>{if(drag.current?.id===e.pointerId)drag.current=null}}
     onClick={e=>{if(e.detail===0||!moved.current)turn(angles??initialMini,90,0)}}
     onKeyDown={e=>{
       if(e.key==='Home'||e.key==='Escape'){e.preventDefault();home();return}
       const keys:Record<string,[number,number]>={ArrowLeft:[-15,0],ArrowRight:[15,0],ArrowDown:[0,-15],ArrowUp:[0,15]};
       if(keys[e.key]){e.preventDefault();turn(angles??initialMini,...keys[e.key])}
     }}>
     <img src={photo} alt="" draggable={false} hidden={ready}/>
     {!ready&&online&&<svg aria-hidden="true" viewBox="0 0 1160 756">
       <circle cx="934.74" cy="496.65" r="13" fill="#6eface" opacity=".19"/>
       <circle cx="934.74" cy="496.65" r="5.6" fill="#cbffed"/>
     </svg>}
     <canvas aria-hidden="true" ref={canvas} width="1000" height="652" hidden={!ready}/>
     {!active&&!failed&&<span className="rm-orbit-label" aria-hidden="true">360°</span>}
   </button>
   {active&&<button type="button" className="rm-orbit-home" onClick={home} aria-label={reset} title={reset}><IconRetry/></button>}
 </div>
}
