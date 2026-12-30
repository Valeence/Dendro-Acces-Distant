import {useEffect,useRef,useState} from 'react';
import {Channel} from '@tauri-apps/api/core';
import {IconClose,IconComputer,IconChevronRight,IconEdit,IconFolder,IconRetry,IconSearch,IconText,IconTrash,IconWarning} from '@dendro/components/icons';
import {BusyCube} from '@dendro/components/ui';
import {ask,bytes,message,type Item,type Listing,type Progress,type Translate} from './api';

type Props={t:Translate;id:number;active:boolean;onBusy:(busy:boolean)=>void};
type Edit='mkdir'|'rename'|'delete';
const child=(dir:string,name:string)=>dir.replace(/\/$/,'')+'/'+name;
const parent=(dir:string)=>dir.slice(0,dir.lastIndexOf('/'))||'/';

export function Files({t,id,active,onBusy}:Props){
 const [listing,display]=useState<Listing|null>(null);
 const [selected,select]=useState<Item|null>(null);
 const [editing,edit]=useState<Edit|null>(null);
 const [name,rename]=useState('');
 const [search,filter]=useState('');
 const [hidden,showHidden]=useState(false);
 const [waiting,wait]=useState('');
 const [error,fail]=useState('');
 const [notice,info]=useState('');
 const [path,input]=useState<string|null>(null);
 const [progress,report]=useState<Progress|null>(null);
 const [sort,reorder]=useState<'name'|'size'|'modified'>('name');
 const [page,goPage]=useState(0);
 const dialog=useRef<HTMLDialogElement>(null);
 const scroll=useRef<HTMLDivElement>(null);
 const serial=useRef(0);
 const timeFormat=new Intl.DateTimeFormat(t('fr-FR','en-GB'),{dateStyle:'medium',timeStyle:'short'});
 const folder=listing?.directory??'';
 const transfer=waiting==='transfer';
 const stop=!!waiting;
 const download=selected?.kind==='file';
 const entries=(listing?.entries??[]).filter(row=>(hidden||!row.name.startsWith('.'))&&row.name.toLowerCase().includes(search.toLowerCase()))
    .sort((a,b)=>Number(b.kind==='folder')-Number(a.kind==='folder')||
      (sort==='name'?0:((b[sort]??0)-(a[sort]??0)))||a.name.localeCompare(b.name,t('fr','en'),{numeric:true}));
 const start=page*150;
 const rows=entries.slice(start,start+150);
 const reset=()=>{select(null);goPage(0);if(scroll.current)scroll.current.scrollTop=0};
 const load=async(dir:string,keep=false)=>{
   const step=++serial.current;
   wait('list');fail('');if(!keep)info('');
   try{
     const res=await ask<Listing>('list',{id,dir});
     if(step!==serial.current)return;
     reset();filter('');input(null);display(res);
   }catch(e){if(serial.current===step)fail(String(e))}
   finally{if(step===serial.current)wait('')}
 };
 useEffect(()=>{
   void load('');
   return()=>{serial.current++;onBusy(false)}
 },[id,onBusy]);
 useEffect(()=>{if(!active){dialog.current?.close();edit(null);input(null)}},[active]);
 useEffect(()=>{if(editing)dialog.current?.showModal()},[editing]);
 const mutate=async()=>{
    if(!editing||stop)return;
    const source=editing==='mkdir'?name:selected?.name;
    if(!source)return;
    fail('');info('');wait('edit');
    try{
       await ask('change',{id,dir:folder,action:editing,name:source,next:editing==='delete'?source:name});
       dialog.current?.close();edit(null);
       info(editing==='mkdir'?t('Dossier créé.','Folder created.'):editing==='rename'?t('Élément renommé.','Item renamed.'):t('Élément supprimé.','Item deleted.'));
       await load(folder,true);
    }catch(e){fail(String(e));wait('')}
 };
 const file=async (item?:Item)=>{
    if(stop||!folder)return;
    const revision=serial.current;
    const channel=new Channel<Progress>();
    channel.onmessage=p=>{if(serial.current===revision)report(p)};
    fail('');info('');wait('transfer');onBusy(true);
    try{
       const done=await ask<string>('transfer',{id,dir:folder,name:item?.name??null,progress:channel});
       if(serial.current!==revision)return;
       info((item?t('Copié sur le PC · ','Saved on PC · '):t('Envoyé au Mac · ','Sent to Mac · '))+done);
       if(!item)await load(folder,true);
    }catch(e){if(String(e)!=='cancelled')fail(String(e));else info(t('Transfert annulé.','Transfer cancelled.'))}
    finally{report(null);onBusy(false);wait('')}
 };
 const open=(row:Item)=>{
    if(stop)return;
    select(row);
    if(row.kind==='folder'||row.kind==='link')void load(child(folder,row.name));
    if(row.kind==='file')void file(row);
 };
 const manage=(op:Edit)=>{fail('');info('');rename(op==='rename'?selected?.name??'':'');edit(op)};
 const actions={mkdir:t('Nouveau dossier','New folder'),rename:t('Renommer','Rename'),delete:t('Supprimer','Delete')};
 const updatePage=(i:number)=>{goPage(i);select(null);if(scroll.current)scroll.current.scrollTop=0};
 const label=editing?actions[editing]:'';
 const columns=[['name',t('Nom','Name')],['size',t('Taille','Size')],['modified',t('Modification','Modified')]] as const;
 return <div className="rm-files rm-box">
   <div className="rm-file-tools">
     <button className="rm-icon" title={t('Dossier personnel','Home folder')} aria-label={t('Dossier personnel','Home folder')} onClick={()=>load('')} disabled={stop}><IconComputer size={19}/></button>
     <button className="rm-icon rm-up" aria-label={t('Dossier parent','Parent folder')} onClick={()=>load(parent(folder))} disabled={stop||!folder||folder==='/'}>↑</button>
     <button className="rm-icon" aria-label={t('Actualiser','Refresh')} onClick={()=>load(folder)} disabled={stop}>{waiting==='list'?<BusyCube/>:<IconRetry/>}</button>
     {path===null?<button className="rm-breadcrumb" disabled={stop} title={folder} onClick={()=>input(folder)}><IconFolder/><span>{folder||'…'}</span><IconEdit size={14}/></button>:
        <form className="rm-breadcrumb" onSubmit={e=>{e.preventDefault();void load(path)}}>
          <input aria-label={t('Chemin sur le Mac','Mac path')} value={path} autoFocus onChange={e=>input(e.target.value)} onKeyDown={e=>{if(e.key==='Escape')input(null)}}/>
          <button type="submit" className="rm-icon" aria-label={t('Ouvrir','Open')} disabled={stop}><IconChevronRight/></button>
          <button type="button" className="rm-icon" aria-label={t('Annuler','Cancel')} onClick={()=>input(null)}><IconClose/></button>
        </form>}
     <label className="rm-filter"><IconSearch/><input placeholder={t('Filtrer ce dossier','Filter this folder')} value={search} onChange={e=>{reset();filter(e.target.value)}}/></label>
   </div>
   <div className="rm-file-actions">
     <button className="rm-btn primary" disabled={!folder||stop} onClick={()=>file()}><span>↑</span>{t('Envoyer au Mac','Upload to Mac')}</button>
     <button className="rm-btn" disabled={!download||stop} onClick={()=>file(selected!)}><span>↓</span>{t('Télécharger','Download')}</button>
     <button className="rm-btn" disabled={stop||!folder} onClick={()=>manage('mkdir')}><IconFolder/>{actions.mkdir}</button>
     <button className="rm-icon" disabled={stop||!selected} aria-label={actions.rename} title={actions.rename} onClick={()=>manage('rename')}><IconEdit/></button>
     <button className="rm-icon" disabled={stop||!selected||selected.kind==='other'} aria-label={actions.delete} title={actions.delete} onClick={()=>manage('delete')}><IconTrash/></button>
     <label className="rm-check"><input type="checkbox" checked={hidden} onChange={e=>{reset();showHidden(e.target.checked)}}/>{t('Fichiers masqués','Hidden files')}</label>
   </div>
   <div className="rm-row rm-file-head">{columns.map(([key,title])=><button key={key} onClick={()=>{reset();reorder(key)}}>{title}{sort===key?(key==='name'?' ↑':' ↓'):''}</button>)}</div>
   <div className="rm-file-scroll" ref={scroll}>
     {rows.map(row=><button key={row.name} className={'rm-row rm-file-item '+row.kind} disabled={stop} aria-pressed={selected===row}
         onClick={()=>select(row)} onDoubleClick={()=>open(row)}
         onKeyDown={e=>{if(e.key==='Enter'){e.preventDefault();open(row)}}}>
       <span>{row.kind==='folder'?<IconFolder size={17}/>:row.kind==='link'?<IconChevronRight size={17}/>:<IconText size={17}/>}<b title={row.name}>{row.name}</b></span>
       <small>{row.kind==='folder'?t('Dossier','Folder'):row.kind==='link'?t('Lien','Link'):bytes(row.size,t)}</small>
       <small>{row.modified==null?'—':timeFormat.format(new Date(row.modified*1000))}</small>
     </button>)}
     {!rows.length&&!stop&&<div className="da-center"><IconFolder size={31}/><p>{error?message(t,error):search?t('Aucun résultat','No match'):t('Aucun élément visible','No visible items')}</p></div>}
   </div>
   <footer className="rm-file-status">
     {transfer?<><span>{progress?progress.name:t('Choix du fichier…','Choosing file…')}</span>
       {progress&&<><progress value={progress.done} max={progress.total||1}/><small>{bytes(progress.done,t)} / {bytes(progress.total,t)}</small></>}
       {progress&&<button className="rm-link" onClick={()=>ask('cancel',{id}).catch(e=>fail(String(e)))}>{t('Annuler','Cancel')}</button>}</>:
       <><small>{entries.length} {t('éléments','items')}{listing?.skipped?' · '+listing.skipped+t(' ignorés',' skipped'):''}</small>
        <span className={error?'rm-bad':notice?'rm-good':''} role="status">{error?message(t,error):notice||t('Double-clic pour ouvrir un dossier ou télécharger un fichier.','Double-click to open a folder or download a file.')}</span>
        {selected&&selected.kind!=='file'&&selected.kind!=='other'&&<button disabled={stop} className="rm-link" onClick={()=>open(selected)}>{t('Ouvrir','Open')} <IconChevronRight/></button>}
        {entries.length>150&&<div><button disabled={!page} className="rm-icon" onClick={()=>updatePage(page-1)}>‹</button>{page+1} / {Math.ceil(entries.length/150)}<button disabled={start+150>=entries.length} className="rm-icon" onClick={()=>updatePage(page+1)}>›</button></div>}</>}
   </footer>
   <dialog className="rm-modal" ref={dialog} onClose={()=>edit(null)}>
     <form onSubmit={e=>{e.preventDefault();void mutate()}}>
      <h2>{label}</h2>
      {editing==='delete'?<><p>{t('Cet élément sera supprimé définitivement sur le Mac. Les dossiers non vides sont protégés.','This item will be permanently deleted on the Mac. Nonempty folders are protected.')}</p>
        <pre>{selected&&child(folder,selected.name)}</pre></>:
        <label className="rm-login"><span>{t('Nom sur le Mac','Name on the Mac')}</span>
          <input value={name} onChange={e=>rename(e.target.value)} ref={field=>{if(field&&editing&&dialog.current?.open&&document.activeElement===document.body)field.focus()}} required maxLength={255} />
        </label>}
      {error&&<div className="rm-error"><IconWarning/>{message(t,error)}</div>}
      <div className="rm-actions"><button type="button" className="rm-link" onClick={()=>dialog.current?.close()}>{t('Annuler','Cancel')}</button>
        <button type="submit" disabled={stop} className={'rm-btn '+(editing==='delete'?'danger':'primary')}>{label}</button></div>
     </form>
   </dialog>
 </div>
}
