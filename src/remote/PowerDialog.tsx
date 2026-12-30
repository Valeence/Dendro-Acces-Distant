import {useEffect,useRef,useState} from 'react';
import {IconWarning} from '@dendro/components/icons';
import {BusyCube} from '@dendro/components/ui';
import {isTauri} from '@dendro/lib/native';
import {message,type Profile,type Translate} from './api';

export type PowerAction={kind:'restart'}|{kind:'schedule';at:number};
type Props={
 t:Translate;kind:PowerAction['kind'];profile:Profile;pending:boolean;
 cancel:()=>void;confirm:(action:PowerAction,secret:string)=>Promise<void>;
};

function localTime(date:Date){
 return new Date(date.getTime()-date.getTimezoneOffset()*60000).toISOString().slice(0,16);
}

export function PowerDialog({t,kind,profile,pending,cancel,confirm}:Props){
 const dialog=useRef<HTMLDialogElement>(null);
 const password=useRef<HTMLInputElement>(null);
 const [date,setDate]=useState(()=>localTime(new Date(Date.now()+3600000)));
 const [ready,setReady]=useState(false);
 const [error,setError]=useState<unknown>(null);
 const schedule=kind==='schedule';
 useEffect(()=>{
   const el=dialog.current!;
   el.showModal();
   return()=>el.close();
 },[]);
 const submit=async()=>{
   const field=password.current;
   if(pending||!field?.value)return;
   const instant=new Date(date);
   const delay=instant.getTime()-Date.now();
   if(schedule&&(!Number.isFinite(delay)||delay<60000||delay>366*86400000||localTime(instant)!==date)){
     setError('power-date');return;
   }
   setError(null);
   const request=confirm(schedule?{kind,at:instant.getTime()/1000}:{kind},field.value);
   field.value='';setReady(false);
   try{await request}catch(e){setError(e)}
 };
 return <dialog className="rm-modal rm-power" ref={dialog} aria-labelledby="rm-power-title"
   onCancel={e=>{e.preventDefault();if(!pending)cancel()}}>
   <h2 id="rm-power-title">{schedule?t('Programmer le démarrage','Schedule startup'):t('Redémarrer le Mac ?','Restart the Mac?')}</h2>
   <small className="rm-account">{profile.user}@{profile.target}</small>
   {schedule?<><p>{t('Le Mac démarrera ou sortira de veille une seule fois à l’heure choisie. Une fois la programmation confirmée, tu peux éteindre le Mac. Laisse-le branché.','The Mac will start up or wake once at the selected time. You can shut it down after scheduling. Leave it plugged in.')}</p>
    <label>{t('Date et heure de ce PC','Date and time on this PC')}
     <input type="datetime-local" value={date} disabled={pending} required
       onChange={e=>{setDate(e.currentTarget.value);setError(null)}}/>
    </label></>:<p>{t('Enregistre tes documents avant de continuer. Le Mac redémarrera immédiatement et fermera les applications, les terminaux et la connexion SSH. Les modifications non enregistrées risquent d’être perdues.','Save your work first. Restarting immediately closes apps, terminals and SSH. Unsaved changes may be lost.')}</p>}
   <p>{t('Avec FileVault, tu devras peut-être déverrouiller le Mac sur place.','With FileVault, you may need to unlock the Mac in person.')}</p>
   <label>{isTauri?t('Mot de passe du compte administrateur macOS','macOS administrator account password'):t('Démonstration · Mot de passe fictif','Preview · Dummy password')}
     <input type="password" ref={password} autoComplete="off" disabled={pending} required maxLength={4096}
       onChange={e=>setReady(!!e.currentTarget.value)}/>
     <small>{isTauri?t('Dendro ne conserve pas ce mot de passe.','Dendro does not save this password.'):t('Cette simulation ne contacte aucun Mac.','This simulation never contacts a Mac.')}</small>
   </label>
   {!!error&&<div className="rm-error" role="alert"><IconWarning/>{message(t,error)}</div>}
   <div className="rm-actions">
     <button type="button" className="rm-link" onClick={cancel} disabled={pending}>{t('Annuler','Cancel')}</button>
     <button type="button" className={'rm-btn '+(schedule?'primary':'danger')} disabled={pending||!ready||(schedule&&!date)} onClick={()=>void submit()}>
       {pending&&<BusyCube/>}{schedule?t('Programmer','Schedule'):t('Redémarrer maintenant','Restart now')}
     </button>
   </div>
 </dialog>
}
