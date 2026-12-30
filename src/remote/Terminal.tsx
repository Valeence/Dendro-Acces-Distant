import {useEffect,useRef,useState} from 'react';
import {Terminal as XTerm} from '@xterm/xterm';
import {FitAddon} from '@xterm/addon-fit';
import '@xterm/xterm/css/xterm.css';
import {IconClose,IconCopy,IconRetry} from '@dendro/components/icons';
import {BusyCube} from '@dendro/components/ui';
import {ask,message,modeLabel,type Mode,type Translate} from './api';

type Props={t:Translate;id:number;active:boolean};
type Tab={index:number;generation:number};
type ChildProps=Props&{restart:()=>void};
function Pane({id,active,t,restart}:ChildProps){
 const node=useRef<HTMLDivElement>(null);
 const terminal=useRef<XTerm|null>(null);
 const resize=useRef(()=>{});
 const [err,setError]=useState('');
 const [opening,setOpening]=useState(true);
 const [pending,setPending]=useState('');
 const [hint,setHint]=useState('');
 const confirm=useRef<HTMLDialogElement>(null);
 const focused=useRef(active);
 focused.current=active;
 const language=useRef(t);
 language.current=t;
 const paste=useRef<(text:string)=>void>(()=>{});
 paste.current=(text)=>{
    if(!text||!focused.current||err)return;
    if(text.length>500000){setHint(t('Collage trop long. Utilise Fichiers.','Paste too large. Use Files.'));return}
    if(/[\r\n\x00-\x08\x0b-\x1f\x7f]/.test(text)){
      setPending(text);
      if(!confirm.current?.open)confirm.current?.showModal();
    }else terminal.current?.paste(text)
 };
 const copy=async()=>{
    const s=terminal.current?.getSelection();if(!s){setHint(language.current('Sélectionne du texte.','Select text first.'));return}
    try{await navigator.clipboard.writeText(s);setHint(language.current('Copié','Copied'))}
    catch{setHint(message(language.current,'clipboard'))}
 };
 const pasteClipboard=async()=>{
    try{paste.current(await navigator.clipboard.readText())}
    catch{setHint(language.current('Utilise Ctrl+V dans le terminal.','Use Ctrl+V in the terminal.'))}
 };
 useEffect(()=>{if(!hint)return;const tm=setTimeout(()=>setHint(''),2500);return()=>clearTimeout(tm)},[hint]);
 useEffect(()=>{
    const host=node.current!;
    const term=new XTerm({
      fontFamily:'"Cascadia Mono", Consolas, monospace',fontSize:15,lineHeight:1.26,
      cursorStyle:'bar',cursorBlink:true,scrollback:4000,allowProposedApi:false,
      allowTransparency:false,linkHandler:{activate:()=>undefined},rightClickSelectsWord:true,
      theme:{background:'#10100e',foreground:'#ecebe6',cursor:'#66adff',selectionBackground:'#234e7e',
       black:'#343739',brightBlack:'#8d939b',blue:'#64a9ff',green:'#80dfb2',red:'#ff968f',cyan:'#8ed8de'}
    });
    const fit=new FitAddon();
    term.loadAddon(fit);term.open(host);terminal.current=term;
    // No remote URL handler, title control, clipboard access or notifications.
    for(const n of [0,1,2,8,9,52,777,1337])term.parser.registerOscHandler(n,()=>true);
    let disposed=false,tab:number|undefined,scheduled=0,ended=false;
    const stop=(why:unknown)=>{
      if(disposed||ended)return;
      ended=true;term.options.disableStdin=true;
      setOpening(false);setError(String(why));
      if(tab!==undefined)void ask('close',{id,tab}).catch(()=>undefined);
    };
    const close=()=>{if(tab!==undefined&&!ended)void ask('close',{id,tab}).catch(()=>undefined)};
    const adjust=()=>{
      if(disposed||!focused.current||host.clientWidth<64||host.clientHeight<50)return;
      fit.fit();
    };
    resize.current=()=>{adjust();if(!ended)term.focus()};
    const watch=new ResizeObserver(()=>{cancelAnimationFrame(scheduled);scheduled=requestAnimationFrame(adjust)});
    watch.observe(host);
    term.onResize(({cols,rows})=>{
      if(!ended&&tab!==undefined)void ask('resize',{id,tab,cols,rows}).catch(stop);
    });
    const clipboard=(event:ClipboardEvent)=>{
      event.preventDefault();event.stopImmediatePropagation();
      paste.current(event.clipboardData?.getData('text/plain')??'');
    };
    host.addEventListener('paste',clipboard,true);
    term.attachCustomKeyEventHandler(event=>{
      if(event.ctrlKey&&event.shiftKey&&['c','v'].includes(event.key.toLowerCase())){
        if(event.type==='keydown'){
          event.preventDefault();
          if(event.key.toLowerCase()==='c')void copy();else void pasteClipboard();
        }
        return false;
      }
      return true;
    });
    let queue=Promise.resolve();
    term.onData(data=>{
      if(tab===undefined||ended)return;
      queue=queue.then(async()=>{
        while(!disposed&&!ended&&data.length){
          let limit=Math.min(12000,data.length);
          if(limit<data.length&&/[\uD800-\uDBFF]/.test(data[limit-1]))limit--;
          await ask('write',{id,tab,data:data.slice(0,limit)});
          data=data.slice(limit);
        }
      }).catch(stop)
    });
    const connect=async()=>{
      await document.fonts.ready;
      if(disposed)return;
      adjust();
      term.options.disableStdin=true;
      tab=await ask<number>('shell',{id,cols:term.cols,rows:term.rows});
      if(disposed){close();return}
      term.options.disableStdin=false;
      setOpening(false);
      if(focused.current){adjust();term.focus()}
      await ask('resize',{id,tab,cols:term.cols,rows:term.rows});
      while(!disposed&&!ended){
        const encoded=await ask<string|null>('read',{id,tab});
        if(disposed||ended)return;
        if(encoded===null){stop('closed');return}
        const bytes=Uint8Array.from(atob(encoded),char=>char.charCodeAt(0));
        await new Promise<void>(resolve=>term.write(bytes,resolve));
      }
    };
    void connect().catch(stop);
    return()=>{
      disposed=true;cancelAnimationFrame(scheduled);watch.disconnect();
      host.removeEventListener('paste',clipboard,true);close();term.dispose();terminal.current=null;
    }
 },[id]);
 useEffect(()=>{
    if(!active){confirm.current?.close();setPending('');return}
    const frame=requestAnimationFrame(()=>resize.current());
    return()=>cancelAnimationFrame(frame);
 },[active]);
 return <section hidden={!active} className="rm-term-body">
   <div ref={node} className="rm-xterm" />
   <footer className="rm-terminal-footer">
     <span>{opening?<><BusyCube/>{t('Ouverture…','Opening…')}</>:err?message(t,err):hint||t('Session SSH · Ctrl+Maj+C pour copier, Ctrl+Maj+V pour coller','SSH session · Ctrl+Shift+C to copy, Ctrl+Shift+V to paste')}</span>
     {err&&<button className="rm-link" onClick={restart}><IconRetry/>{t('Rouvrir','Reopen')}</button>}
     <button className="rm-link" onClick={copy}><IconCopy/>{t('Copier','Copy')}</button>
     <button className="rm-link" disabled={!!err||opening} onClick={pasteClipboard}>{t('Coller','Paste')}</button>
     <button className="rm-link" onClick={()=>{terminal.current?.clear();terminal.current?.focus()}}>{t('Effacer','Clear')}</button>
   </footer>
   <dialog className="rm-modal" ref={confirm} onClose={()=>setPending('')}>
     <h2>{t('Vérifier le collage','Check paste')}</h2>
     <p>{t('Ce texte contient des retours à la ligne ou des caractères de contrôle. Son collage peut exécuter des commandes sur le Mac.','This text contains line breaks or control characters. Pasting could run commands on the Mac.')}</p>
     <pre>{pending.slice(0,1200).replace(/[\x00-\x09\x0b-\x1f\x7f]/g,c=>JSON.stringify(c).slice(1,-1))}{pending.length>1200?'…':''}</pre>
     <div className="rm-actions"><button className="rm-link" onClick={()=>confirm.current?.close()}>{t('Annuler','Cancel')}</button>
      <button className="rm-btn primary" onClick={()=>{terminal.current?.paste(pending);confirm.current?.close();terminal.current?.focus()}}>{t('Coller dans le terminal','Paste in terminal')}</button></div>
   </dialog>
 </section>
}

export default function Terminal({t,id,active,mode}:Props&{mode:Mode}) {
 const next=useRef(2);
 const [tabs,change]=useState<Tab[]>([{index:1,generation:0}]);
 const [selected,select]=useState(1);
 const add=()=>{if(tabs.length===4)return;const index=next.current++;change([...tabs,{index,generation:0}]);select(index)};
 const close=(tab:Tab)=>{
    const remaining=tabs.filter(row=>row!==tab);
    if(selected===tab.index)select(remaining[remaining.length-1]?.index??0);
    change(remaining);
 };
 return <div className="rm-terminal rm-box">
  <div className="rm-term-tabs">
    {tabs.map(row=><div key={row.index} className={row.index===selected?'is-active':''}>
      <button aria-pressed={row.index===selected} onClick={()=>select(row.index)}><span>›_</span> SSH {row.index}</button>
      <button className="rm-icon" aria-label={t('Fermer la session ','Close session ')+row.index} onClick={()=>close(row)}><IconClose size={14}/></button>
    </div>)}
    <button className="rm-icon" aria-label={t('Nouveau terminal','New terminal')} title={t('Nouveau terminal','New terminal')} disabled={tabs.length===4} onClick={add}>＋</button>
    <small>{mode==='local'?modeLabel(t,mode):<>WireGuard &nbsp; / &nbsp; SSH</>}</small>
  </div>
  {tabs.map(row=><Pane t={t} id={id} key={row.index+'-'+row.generation} active={active&&row.index===selected} restart={()=>change(tabs.map(x=>x===row?{...row,generation:row.generation+1}:x))}/>)}
  {!tabs.length&&<div className="da-center"><button className="rm-btn primary" onClick={add}>{t('Nouveau terminal','New terminal')}</button></div>}
 </div>
}
