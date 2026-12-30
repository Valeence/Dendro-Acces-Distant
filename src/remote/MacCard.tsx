import {useEffect,useRef,useState} from 'react';
import {IconArrowRight,IconRetry,IconWarning} from '@dendro/components/icons';
import {BusyCube} from '@dendro/components/ui';
import {ask,message,modeLabel,type Mode,type Profile,type Proof,type Translate} from './api';
import {Mini} from './Mini';

export function Gear(){
 return <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinejoin="round" aria-hidden="true">
   <path d="M9.6 2h4.8l.6 2.7 2 .9 2.4-1.3 2.3 4-2 1.8v3.8l2 1.8-2.3 4-2.4-1.3-2 .9-.6 2.7H9.6L9 19.3l-2-.9-2.4 1.3-2.3-4 2-1.8v-3.8l-2-1.8 2.3-4L7 5.6l2-.9z"/>
   <circle cx="12" cy="12" r="3.5"/>
 </svg>
}

type ChoiceProps={t:Translate;mode:Mode;disabled:boolean;onMode:(mode:Mode)=>void};
export function ModeChoice({t,mode,disabled,onMode}:ChoiceProps){
 return <div className="rm-modes rm-pills" role="group" aria-label={t('Mode de connexion','Connection mode')}>
   {(['local','wireguard'] as const).map(value=>
    <button type="button" key={value} data-mode={value} aria-pressed={mode===value}
      disabled={disabled} onClick={()=>{if(value!==mode)onMode(value)}}>
      <svg viewBox="0 0 20 20" width="17" height="17" fill="none" stroke="currentColor" strokeWidth="1.55" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
       {value==='local'?<><rect x="2" y="3" width="16" height="11" rx="2"/><path d="M7 17h6M10 14v3m-4-10 2 2-2 2m4 0h3"/></>:
        <path d="M10 2Q7 4 3.5 4.5V9q0 5 6.5 9 6.5-4 6.5-9V4.5Q13 4 10 2Zm-3 8 2 2 4-4"/>}
      </svg>{modeLabel(t,value)}
    </button>)}
 </div>
}

type Props={
 t:Translate;profile:Profile;quick:boolean;active:boolean;name:string|null;
 error:unknown;skipCheck:boolean;onSettings:()=>void;onMode:(value:Mode)=>void;
 onLogin:(proof:Proof,repair:boolean)=>void;onConnect:(id:number)=>void;
};
type Status='saved'|'checking'|'available'|'verify'|'offline';
export function MacCard({t,profile,quick,active,name,error,skipCheck,onSettings,onMode,onLogin,onConnect}:Props){
 const [status,setStatus]=useState<Status>('saved');
 const [working,work]=useState<'manual'|'quick'|'cancel'|'wake'|null>(null);
 const [failed,fail]=useState<unknown>(error);
 const request=useRef<Promise<Proof>|null>(null);
 const result=useRef<Proof|null>(null);
 const epoch=useRef(0);
 const checked=useRef(skipCheck||!!error);
 const repair=failed==='denied'||failed==='unpaired'||failed==='source';
 const mode=profile.mode??'wireguard';
 const probe=(waking=false)=>{
   if(request.current)return request.current;
   const n=epoch.current;
   setStatus('checking');result.current=null;
   const promise=ask<Proof>('probe',{profile,psk:'',imported:false});
   request.current=promise;
   void promise.then(proof=>{
     if(epoch.current!==n)return;
     result.current=proof;setStatus(proof.known?'available':'verify');
   },e=>{
     if(epoch.current!==n)return;
     setStatus('offline');if(!waking&&(e==='changed'||e==='vault'||e==='lan-name'||e==='lan'))fail(e);
   }).finally(()=>{if(request.current===promise)request.current=null});
   return promise;
 };
 useEffect(()=>{
   if(!active){checked.current=false;return}
   if(checked.current||working)return;
   const timer=window.setTimeout(()=>{
     if(checked.current)return;
     checked.current=true;
     void probe().catch(()=>undefined);
   },300);
   return()=>window.clearTimeout(timer);
 },[active]);
 useEffect(()=>()=>{epoch.current++},[]);
 useEffect(()=>{
   if(status!=='available')return;
   const timer=window.setTimeout(()=>setStatus('saved'),60000);
   return()=>window.clearTimeout(timer);
 },[status]);
 const wake=async()=>{
   if(working||mode!=='local'||request.current)return;
   const n=epoch.current;
   checked.current=true;result.current=null;work('wake');fail(null);
   try{
     await ask('wake',{profile});
     // Probe the same SSH identity without signing in or repeating the packet.
     for(const delay of [1800,3000,5000]){
       await new Promise(resolve=>window.setTimeout(resolve,delay));
       if(n!==epoch.current)return;
       try{await probe(true);return}
       catch(e){if(!['lan-offline','lan-name','ssh-timeout','ssh'].includes(String(e)))throw e}
     }
     throw 'wake-timeout';
   }catch(e){if(n===epoch.current)fail(e)}
   finally{if(n===epoch.current)work(null)}
 };
 const connect=async(manual:boolean)=>{
   if(working)return;
   checked.current=true;
   const n=epoch.current;
   work(manual?'manual':'quick');fail(null);
   try{
     if(manual){
       const proof=result.current??await probe();
       if(n===epoch.current)onLogin(proof,repair);
     }else{
       // When a passive check is in progress, share the worker instead of
       // racing a second WireGuard peer with the same address.
       if(request.current)await request.current;
       if(n!==epoch.current)return;
       const id=await ask<number>('quick',{profile});
       if(n===epoch.current)onConnect(id);
     }
   }catch(e){
     if(n===epoch.current&&e!=='cancelled'){
       fail(e);
       if(e!=='denied'&&e!=='source'){setStatus('offline');result.current=null}
     }
   }finally{if(n===epoch.current)work(null)}
 };
 const leave=async(settings:boolean,next?:Mode)=>{
   checked.current=true;epoch.current++;work('cancel');
   const pending=request.current;
   request.current=null;result.current=null;
   try{
     await ask('disconnect');
     await pending?.catch(()=>undefined);
     if(next)onMode(next);
     else if(settings)onSettings();
     else{setStatus('saved');fail(null)}
   }catch(e){fail(e)}
   finally{work(null)}
 };
 const available=status==='available';
 const label={saved:t('Profil enregistré','Saved profile'),checking:t('Vérification…','Checking…'),available:t('Disponible','Available'),
   offline:t('Indisponible','Unavailable'),verify:t('Identité à vérifier','Verify identity')}[status];
 const gear=t('Réglages de connexion','Connection settings');
 return <section className="rm-onboard rm-landing">
   <article className="rm-box rm-card">
    <div className="rm-art"><Mini t={t} online={available}/></div>
    <div className="rm-card-body">
     <header><span className="rm-eyebrow"><i/>{t('ACCÈS DISTANT','REMOTE ACCESS')}</span>
      <button type="button" className="rm-icon rm-settings" title={gear} aria-label={gear} disabled={!!working} onClick={()=>void leave(true)}><Gear/></button>
     </header>
     <h1 dir="auto">{name||'Mac mini'}</h1>
     <div className="rm-availability" data-status={status} aria-live="polite">
       <span><i/>{working==='wake'?t('Réveil en cours…','Waking…'):label}</span><small title={profile.user+'@'+profile.target}>{profile.user}@{profile.target}</small>
       {!working&&status!=='checking'&&<button className="rm-icon" type="button" aria-label={t('Actualiser la disponibilité','Refresh availability')} onClick={()=>{
         checked.current=true;fail(null);void probe().catch(()=>undefined);
       }}><IconRetry size={14}/></button>}
     </div>
     <ModeChoice t={t} mode={mode} disabled={!!working} onMode={value=>void leave(false,value)}/>
     <p>{mode==='local'&&(status==='offline'||working==='wake')?
       t('Le réveil fonctionne sur le même réseau si le Mac est en veille. Après un arrêt complet, il faut avoir programmé le démarrage.','Wake works on the same network while the Mac sleeps. Starting after shutdown requires advance scheduling.'):
       <>{mode==='local'?t('SSH chiffre tes échanges sur le même réseau Wi-Fi ou Ethernet.','Encrypted SSH on the same Wi-Fi or Ethernet network.'):
        t('SSH passe par ton tunnel WireGuard.','SSH through your WireGuard tunnel.')}
       {' '}{quick&&!repair?t('Accès en un clic activé.','One-click access is on.'):t('Utilise ton compte Mac pour te connecter.','Sign in with your Mac account.')}</>}</p>
     <div className="rm-connect-actions">
       <button type="button" className="rm-btn primary rm-open" disabled={!!working} onClick={()=>void connect(!quick||repair)}>
         {working&&working!=='wake'?<><BusyCube/>{t('Connexion…','Connecting…')}</>:<>{t('Se connecter','Connect')}<IconArrowRight/></>}
       </button>
       {mode==='local'&&<button type="button" className="rm-btn rm-wake"
         title={available?t('Le Mac répond déjà.','The Mac is already available.'):t('Réveiller le Mac en veille sur le réseau local','Wake the sleeping Mac on the local network')}
         disabled={!!working||status==='checking'||status==='verify'||available||failed==='changed'} onClick={()=>void wake()}>
         {working==='wake'?<BusyCube/>:<svg width="16" height="16" viewBox="0 0 16 16" stroke="currentColor" fill="none" strokeLinecap="round" strokeWidth="1.5" aria-hidden="true"><path d="M8 1v7m-3-5a6 6 0 1 0 6 0"/></svg>}
         {t('Réveiller','Wake')}
       </button>}
     </div>
     {working?<button type="button" className="rm-link" disabled={working==='cancel'} onClick={()=>void leave(false)}>{t('Annuler','Cancel')}</button>:
       quick&&!repair&&<button type="button" className="rm-link" onClick={()=>void connect(true)}>{t('Autre méthode de connexion','Other sign-in options')}</button>}
     {!!failed&&<div className="rm-error" role="alert"><IconWarning/>{message(t,failed)}</div>}
    </div>
   </article>
 </section>
}
