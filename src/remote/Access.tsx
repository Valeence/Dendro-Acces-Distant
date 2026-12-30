import {lazy,Suspense,useCallback,useEffect,useRef,useState,type CSSProperties} from 'react';
import {IconClose,IconRetry,IconWarning} from '@dendro/components/icons';
import {BusyCube,HoverRow,RollingCube} from '@dendro/components/ui';
import type {Language} from '@dendro/lib/desktop';
import {isTauri} from '@dendro/lib/native';
import {ask,message,modeLabel,type Mode,type Settings,type Profile} from './api';
import {Connect} from './Connect';
import {Gear} from './MacCard';
import {Overview} from './Overview';
import {PowerDialog,type PowerAction} from './PowerDialog';
import {Files} from './Files';
import '../styles/remote.css';
import {Developer,type DevStatus} from './Developer';

const Console=lazy(()=>import('./Terminal'));
const Screen=lazy(()=>import('./Screen'));
type Tab='overview'|'screen'|'terminal'|'files'|'developer';
const order:Tab[]=['overview','screen','terminal','files','developer'];
type Props={language:Language;active:boolean;shown:boolean;onBusy:(busy:boolean)=>void};
type Connection={id:number;profile:Profile;quick:boolean};
const delays=[1000,2500,5000,10000,20000,30000];
const retryable=new Set(['unreachable','ssh-timeout','ssh','wireguard','busy','endpoint','lan-offline','lan-name']);
const modeKey='dendro.remote.mode';
function lastMode():Mode{
 try{return localStorage.getItem(modeKey)==='local'?'local':'wireguard'}catch{return 'wireguard'}
}
const autoKey='dendro.remote.reconnect';
function savedPreference(){try{return localStorage.getItem(autoKey)!=='off'}catch{return true}}

export default function Access({language,active,shown,onBusy}:Props){
 const t=useCallback((fr:string,en:string)=>language==='fr'?fr:en,[language]);
 const [settings,setSettings]=useState<Settings|null>(null);
 const [session,setSession]=useState<Connection|null>(null);
 const [error,setError]=useState<unknown>(null);
 const [tab,setTab]=useState<Tab>('overview');
 // Side the next pane enters from: 1 right, -1 left. The page follows the Dendro App bar when it opens (null).
 const [side,setSide]=useState<1|-1|null>(null);
 const at=useRef(tab);
 at.current=tab;
 const [visited,remember]=useState<Set<Tab>>(new Set());
 const [lost,setLost]=useState<unknown>(null);
 const [skipCheck,setSkip]=useState(false);
 const [transfer,transferActive]=useState(false);
 const [developer,setDeveloper]=useState<DevStatus|null>(null);
 const [devBusy,setDevBusy]=useState(false);
 const blocked=transfer||devBusy;
 const resume=useRef<Promise<number|null>|null>(null);
 const resumedId=useRef<number|null>(null);
 const [closing,setClosing]=useState(false);
 const [pairing,setPairing]=useState(false);
 const [power,setPower]=useState<PowerAction['kind']|null>(null);
 const [powering,setPowering]=useState(false);
 const [powerNotice,setPowerNotice]=useState<string|null>(null);
 const [pairError,setPairError]=useState<unknown>(null);
 const [auto,setAuto]=useState(savedPreference);
 const [retry,setRetry]=useState<{profile:Profile;index:number}|null>(null);
 const [restored,setRestored]=useState<'connected'|'enrolled'|null>(null);
 const epoch=useRef(0);
 const [initialMode]=useState(lastMode);
 const choice=useRef<Mode>(initialMode);
 const confirmation=useRef<HTMLDialogElement>(null);
 const preferences=useRef<HTMLDialogElement>(null);
 useEffect(()=>onBusy(blocked),[onBusy,blocked]);
 const go=useCallback((target:Tab)=>{
   remember(old=>old.has(target)?old:new Set([...old,target]));
   if(target!==at.current)setSide(order.indexOf(target)>order.indexOf(at.current)?1:-1);
   setTab(target);
 },[]);
 const load=useCallback(async(initial=false)=>{
    const n=epoch.current;
    setError(null);
    try{
      // Reuse the same startup request if React remounts this effect.
      // Only the Windows updater can request a one-shot SSH reconnection.
      if(initial&&savedPreference()){
        const id=await (resume.current??=ask<number|null>('dev_resume',{}).catch(()=>null));
        if(n!==epoch.current)return;
        resumedId.current=id;
      }
      const data=await ask<Settings>('settings',{create:false,mode:choice.current});
      if(n!==epoch.current)return;
      choice.current=data.mode;
      setSettings(data);
      if(data.online&&data.profile)setSession({id:data.online,profile:data.profile,quick:data.quick});
    }catch(e){if(n===epoch.current)setError(e)}
 },[]);
 useEffect(()=>{void load(true);return()=>{epoch.current++;onBusy(false)}},[load,onBusy]);
 const sessionId=session?.id;
 useEffect(()=>{
   if(!sessionId||session?.profile.mode!=='local'||!session.quick){
     setDeveloper(null);setDevBusy(false);
     setTab(current=>current==='developer'?'overview':current);
     return;
   }
   let live=true;
   void ask<DevStatus>('dev_status',{id:sessionId}).then(status=>{
     if(!live||!status.enabled)return;
     setDeveloper(status);
     if(resumedId.current===sessionId){
       resumedId.current=null;
       go('developer');
       setRestored('connected');
     }
   }).catch(()=>{/* Optional workstation configuration. Leave the other tools available. */});
   return()=>{live=false};
 },[sessionId,session?.profile.mode,session?.quick,go]);
 useEffect(()=>{if(!shown){confirmation.current?.close();preferences.current?.close();setPower(null);setSide(null)}},[shown]);
 const switchMode=useCallback((mode:Mode)=>{
   if(mode===choice.current)return;
   epoch.current++;
   choice.current=mode;
   setSide(mode==='local'?-1:1);
   try{localStorage.setItem(modeKey,mode)}catch{/* keep the selection in memory */}
   setSettings(null);setSkip(false);setLost(null);setError(null);setPowerNotice(null);
   void load();
 },[load]);
 const setReconnect=(v:boolean)=>{
   setAuto(v);
   try{localStorage.setItem(autoKey,v?'on':'off')}catch{/* current session only */}
 };
 const connected=useCallback((id:number,profile:Profile,quick:boolean,problem?:unknown,enrolled=false)=>{
    setPowerNotice(null);setSide(1);
    setSession({id,profile,quick});setRetry(null);setLost(null);setError(problem??null);setRestored(enrolled?'enrolled':null);
    go('overview');
 },[go]);
 const clear=useCallback(()=>{
    setPower(null);setSide(-1);
    resumedId.current=null;setDeveloper(null);setDevBusy(false);
    setSession(null);transferActive(false);remember(new Set());setTab('overview');
    confirmation.current?.close();preferences.current?.close();
    setSettings(null);setRestored(null);setSkip(true);setError(null);
 },[]);
 const disconnect=useCallback(async()=>{
   epoch.current++;setClosing(true);setError(null);
   try{
    await ask('disconnect');
    clear();setPowerNotice(null);setLost(null);setRetry(null);await load();
   }catch(e){setError(e)}
   finally{setClosing(false)}
 },[clear,load]);
 const confirmPower=async(action:PowerAction,secret:string)=>{
   if(!session||action.kind!==power||powering||pairing||closing||blocked)throw 'busy';
   const n=epoch.current;
   setPowering(true);setPowerNotice(null);setRestored(null);
   try{
     await ask('power',{id:session.id,action,confirmed:true,secret});
     if(n!==epoch.current)return;
     setPower(null);
     if(action.kind==='schedule'){
       const when=new Date(action.at*1000).toLocaleString(t('fr-FR','en-GB'),{dateStyle:'medium',timeStyle:'short'});
       setPowerNotice(t('Démarrage programmé pour le '+when+' (heure du PC).','Startup scheduled for '+when+' (PC time).'));
     }else{
       clear();setLost(null);
       setPowerNotice(t('Redémarrage demandé. Le Mac peut prendre quelques minutes avant de répondre.','Restart requested. The Mac may take a few minutes to respond.'));
       if(session.quick&&auto)setRetry({profile:session.profile,index:0});
       else await load();
     }
   }catch(e){
     if(n!==epoch.current)return;
     if(e!=='power-unknown')throw e;
     setPower(null);setPowerNotice(message(t,e));
   }finally{setPowering(false)}
 };
 const pair=async()=>{
    if(!session||pairing||closing||blocked)return;
    const n=epoch.current;
    setPairError(null);setPairing(true);
    try{
      await ask('pair',{id:session.id,enabled:!session.quick});
      if(n===epoch.current)setSession({...session,quick:!session.quick});
    }catch(e){if(n===epoch.current)setPairError(e)}
    finally{setPairing(false)}
 };
 useEffect(()=>{
   if(!session||closing||pairing||powering)return;
   let live=true;
   const n=epoch.current;
   let timer:number;
   const check=async()=>{
      try{
        const id=await ask<number|null>('state');
        if(!live||n!==epoch.current)return;
        if(id!==session.id){
          live=false;clear();
          if(!id&&session.quick&&auto)setRetry({profile:session.profile,index:0});
          else{setLost('offline');void load()}
          return;
        }
      }catch(e){if(live&&n===epoch.current)setError(e)}
      if(live)timer=window.setTimeout(check,4000);
   };
   void check();
   return()=>{live=false;window.clearTimeout(timer)};
 },[session,closing,pairing,powering,auto,clear,load]);
 useEffect(()=>{
   if(!retry||closing)return;
   const n=epoch.current;
   let live=true;
   const run=async()=>{
     if(n!==epoch.current||!live)return;
     try{
       const id=await ask<number>('quick',{profile:retry.profile});
       if(n!==epoch.current||!live)return;
       connected(id,retry.profile,true);setRestored('connected');
     }catch(e){
       if(n!==epoch.current||!live)return;
       const next=retry.index+1;
       if(next<delays.length&&retryable.has(String(e)))setRetry({...retry,index:next});
       else{setRetry(null);setLost(e);void load()}
     }
   };
   const timer=window.setTimeout(run,delays[retry.index]);
   return()=>{live=false;window.clearTimeout(timer)};
 },[retry,closing,connected,load]);
 useEffect(()=>{
    if(!restored||!active)return;
    const timer=window.setTimeout(()=>setRestored(null),8500);
    return()=>window.clearTimeout(timer);
 },[restored,active]);
 useEffect(()=>{
   if(!powerNotice||!active)return;
   const timer=window.setTimeout(()=>setPowerNotice(null),15000);
   return()=>window.clearTimeout(timer);
 },[powerNotice,active]);
 const nav:[Tab,string][]=[['overview',t('Vue d’ensemble','Overview')],['screen',t('Écran','Screen')],['terminal','Terminal'],['files',t('Fichiers','Files')]];
 if(developer)nav.push(['developer',t('Développement','Development')]);
 const mark=<span className="rm-mark dc-mono">DENDRO MAC</span>;
 return <main className="rm" hidden={!shown} data-connected={!!session} style={side?{'--dir':side} as CSSProperties:undefined}>
   {!session&&<header className="rm-nav rm-welcome">
     {mark}<span className="rm-area">{t('Connexion','Connection')}</span>
     <div className="rm-host"><small><i/>{retry?t('Reconnexion…','Reconnecting…'):modeLabel(t,settings?.mode??choice.current)}</small></div>
   </header>}
   {!session&&!retry&&settings&&<Connect key={settings.mode} onMode={switchMode} t={t} initialSettings={settings} lost={lost} active={active} skipCheck={skipCheck} onConnect={connected}
     onSaved={()=>{setSettings(null);setLost(null);setSkip(false);void load()}}/>}
   {!session&&!retry&&!settings&&!error&&<div className="da-center"><BusyCube/></div>}
   {retry&&<section className="rm-onboard">
    <article className="rm-box rm-recovery">
      <BusyCube/><h2>{t('Reconnexion au Mac…','Reconnecting to Mac…')}</h2>
      <p role="status">{t('Tentative','Attempt')} {retry.index+1} / {delays.length} · {retry.profile.user} · {modeLabel(t,retry.profile.mode)}</p>
      <p>{t('Les commandes et les transferts interrompus ne seront pas relancés.','Interrupted commands and transfers will not be restarted.')}</p>
      <button type="button" className="rm-btn" disabled={closing} onClick={()=>void disconnect()}>{t('Annuler','Cancel')}</button>
    </article>
   </section>}
   {session&&<div className="rm-work" key={session.id}>
      <header className="rm-nav">
        {mark}
        <HoverRow className="rm-pills" aria-label={t('Accès distant','Remote access')}>
          <RollingCube current='[aria-pressed="true"]'/>
          {nav.map(([key,label])=><button type="button" key={key} aria-pressed={tab===key} data-tab={key} onClick={()=>go(key)}>{label}{key==='files'&&transfer&&<BusyCube/>}{key==='developer'&&devBusy&&<i className="rd-working"/>}</button>)}
        </HoverRow>
        <div className="rm-host"><small><i/><span>{isTauri?t('Connecté','Connected'):t('Démonstration','Preview')} · </span>{modeLabel(t,session.profile.mode)}</small></div>
        <button className="rm-icon rm-settings" type="button" aria-label={t('Réglages de connexion','Connection settings')} title={t('Réglages de connexion','Connection settings')} disabled={closing||pairing} onClick={()=>{setPairError(null);preferences.current?.showModal()}}><Gear/></button>
        <button type="button" className="rm-btn" disabled={closing||pairing||blocked} title={devBusy?t('Mise à jour en préparation','Preparing update'):transfer?t('Transfert en cours','Transferring'):undefined} onClick={()=>confirmation.current?.showModal()}>
         <svg width="16" height="16" viewBox="0 0 16 16" stroke="currentColor" fill="none" strokeWidth="1.35"><path d="M8 1v7m-3-5a6 6 0 1 0 6 0"/></svg>
         {t('Déconnecter','Disconnect')}
        </button>
      </header>
      <section className="rm-pane" hidden={tab!=='overview'}>
        <Overview t={t} active={active&&tab==='overview'} profile={session.profile} id={session.id} go={go}
          power={setPower} powerDisabled={closing||pairing||blocked||powering}/>
      </section>
      {tab==='screen'&&active&&<section className="rm-pane rm-display">
        <Suspense fallback={<div className="da-center"><BusyCube/></div>}>
          <Screen t={t} id={session.id} local={session.profile.mode==='local'} paired={session.quick}
            settings={()=>{setPairError(null);preferences.current?.showModal()}}/>
        </Suspense>
      </section>}
      {visited.has('terminal')&&<section className="rm-pane" hidden={tab!=='terminal'}>
        <Suspense fallback={<div className="da-center"><BusyCube/></div>}>
          <Console t={t} mode={session.profile.mode??'wireguard'} id={session.id} active={active&&tab==='terminal'}/>
        </Suspense>
      </section>}
      {visited.has('files')&&<section className="rm-pane" hidden={tab!=='files'}>
        <Files id={session.id} t={t} active={active&&tab==='files'} onBusy={transferActive}/>
      </section>}
      {developer&&<section className="rm-pane rd-pane" hidden={tab!=='developer'}>
        <Developer t={t} id={session.id} initial={developer} active={active&&tab==='developer'}
          blocked={closing||pairing||powering||transfer} onBusy={setDevBusy} reconnect={session.quick&&auto}/>
      </section>}
   </div>}
   {session&&power&&<PowerDialog t={t} kind={power} profile={session.profile} pending={powering}
     cancel={()=>setPower(null)} confirm={confirmPower}/>}
   {powerNotice&&<div className="rm-restored rm-center rm-power-notice" role="status">
     {powerNotice}
     <button className="rm-icon" aria-label={t('Fermer','Dismiss')} onClick={()=>setPowerNotice(null)}><IconClose/></button>
   </div>}
   {session&&restored&&!powerNotice&&<div className="rm-restored rm-center" role="status">
     {restored==='enrolled'?t('Connexion en un clic activée sur ce PC.','One-click access enabled on this PC.'):t('Connexion rétablie. Les commandes et les transferts interrompus restent arrêtés.','Reconnected. Interrupted commands and transfers remain stopped.')}
     <button className="rm-icon" aria-label={t('Fermer','Dismiss')} onClick={()=>setRestored(null)}><IconClose/></button>
   </div>}
   <dialog className="rm-modal rm-preferences" ref={preferences} onCancel={e=>{if(pairing)e.preventDefault()}}>
    {session&&<>
     <header><h2>{t('Réglages de connexion','Connection settings')}</h2>
      <button className="rm-icon" disabled={pairing} aria-label={t('Fermer','Close')} onClick={()=>preferences.current?.close()}><IconClose/></button></header>
     <small>{modeLabel(t,session.profile.mode)} · {session.profile.user} · {session.profile.target}</small>
     <div className="rm-formline"/>
     <h3>{t('Connexion en un clic','One-click access')}</h3>
     <p>{session.quick?t('Retirer la clé Dendro révoque l’accès en un clic pour ce mode sur le Mac et supprime la clé de ce PC.','Removing this key revokes one-click access for this mode on the Mac and deletes the key from this PC.'):
        t('Dendro ajoute une clé SSH dédiée à ce mode sur le Mac. Windows protège la clé privée sur ce PC. Ton mot de passe n’est jamais enregistré.','Dendro adds a dedicated SSH key for this mode on the Mac. Windows protects the private key on this PC. Your password is never saved.')}</p>
     <button className={'rm-btn rm-pair '+(session.quick?'danger':'primary')} disabled={pairing||blocked||closing} onClick={()=>void pair()}>
      {pairing&&<BusyCube/>}{session.quick?t('Retirer la clé Dendro','Remove Dendro key'):t('Activer la connexion en un clic','Enable one-click access')}
     </button>
     {!!pairError&&<div className="rm-error" role="alert">{message(t,pairError)}</div>}
     <div className="rm-formline"/>
     <label className="rm-check"><input type="checkbox" checked={session.quick&&auto} disabled={!session.quick||pairing} onChange={e=>setReconnect(e.currentTarget.checked)}/>
       {t('Reconnexion automatique','Automatic reconnection')}</label>
     <p>{t('Après une coupure, Dendro réessaie dans le même mode sans rejouer les commandes ni reprendre les transferts.','After an interruption, Dendro retries in the same mode without replaying commands or resuming transfers.')}</p>
     <small>{t('Déconnecte le Mac pour changer de mode ou modifier le profil.','Disconnect to switch modes or edit the profile.')}</small>
    </>}
   </dialog>
   {!!error&&<div className="rm-error rm-center" role="status"><IconWarning/>{message(t,error)}<button className="rm-btn" onClick={()=>session?setError(null):load()}>
    {session?<IconClose/>:<><IconRetry/>{t('Réessayer','Retry')}</>}
   </button>
   {!session&&!settings&&<button type="button" className="rm-btn" onClick={()=>switchMode(choice.current==='local'?'wireguard':'local')}>
    {modeLabel(t,choice.current==='local'?'wireguard':'local')}
   </button>}</div>}
   <dialog className="rm-modal" ref={confirmation}>
     <h2>{t('Déconnecter le Mac ?','Disconnect the Mac?')}</h2>
     <p>{session?.profile.mode==='local'?t('Le partage d’écran, les terminaux et la connexion SSH locale seront fermés.','This stops screen sharing and closes all terminals and the local SSH session.'):t('Les terminaux ouverts et le tunnel WireGuard de Dendro seront fermés.','This closes all open terminals and the Dendro WireGuard tunnel.')}</p>
     <div className="rm-actions">
       <button className="rm-link" onClick={()=>confirmation.current?.close()}>{t('Annuler','Cancel')}</button>
       <button className="rm-btn primary" disabled={blocked||closing} onClick={()=>void disconnect()}>{t('Déconnecter','Disconnect')}</button>
     </div>
   </dialog>
 </main>
}
