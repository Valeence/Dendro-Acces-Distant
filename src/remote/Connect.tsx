import {useEffect,useRef,useState} from 'react';
import {IconArrowRight,IconCheck,IconChevronLeft,IconCopy,IconFolder,IconRetry,IconWarning} from '@dendro/components/icons';
import {BusyCube} from '@dendro/components/ui';
import {ask,initial,message,type Mode,type Settings,type Profile,type Proof,type Translate} from './api';
import {Mini} from './Mini';
import {MacCard,ModeChoice} from './MacCard';

type Props={t:Translate;initialSettings:Settings;onMode:(value:Mode)=>void;active:boolean;skipCheck:boolean;lost:unknown;
 onConnect:(id:number,p:Profile,quick:boolean,problem?:unknown,enrolled?:boolean)=>void;onSaved:()=>void};
export function Connect({t,initialSettings,onConnect,lost,active,skipCheck,onSaved,onMode}:Props) {
 const mode=initialSettings.mode;
 const local=mode==='local';
 const blank:Profile=local?{...initial,mode:'local'}:initial;
 const [profile,change]=useState<Profile>(initialSettings.profile??blank);
 const [publicKey,key]=useState(initialSettings.public);
 const [manual,setManual]=useState(initialSettings.profile??blank);
 const [page,show]=useState<'card'|'start'|'network'|'login'>(initialSettings.profile?'card':local?'network':'start');
 const [direct,setDirect]=useState(false);
 const [enroll,setEnroll]=useState(false);
 const [repair,setRepair]=useState(false);
 const [first,firstVisit]=useState(true);
 const savedProfile=initialSettings.profile;
 const [file,setFile]=useState(false);
 const paired=initialSettings.quick&&!file&&savedProfile&&
   (['user','address','peer','target','port'] as const).every(k=>savedProfile[k]===profile[k]);
 const [proof,setProof]=useState<Proof|null>(null);
 const [approved,accept]=useState(false);
 const [psk,setPsk]=useState('');
 const [useKey,chooseKey]=useState(false);
 const [secret,setSecret]=useState('');
 const [wait,working]=useState('');
 const [failed,fail]=useState<unknown>(savedProfile?null:lost);
 const [copied,mark]=useState(false);
 const step=local?(page==='network'?1:2):page==='start'?1:page==='network'?2:3;
 const card=useRef<HTMLElement>(null);
 const serial=useRef(0);
 useEffect(()=>{card.current?.scrollTo(0,0)},[page]);
 useEffect(()=>{if(!copied)return;const tm=setTimeout(()=>mark(false),2400);return()=>clearTimeout(tm)},[copied]);
 const op=async (action:string,run:(live:()=>boolean)=>Promise<void>)=>{
   const n=++serial.current;
   working(action);fail(null);
   try{await run(()=>n===serial.current)}
   catch(e){if(n===serial.current&&String(e)!=='cancelled')fail(e)}
   finally{if(n===serial.current)working('')}
 };
 const copy=async (text:string)=>{
   try{await navigator.clipboard.writeText(text);mark(true)}
   catch{fail('clipboard')}
 };
 const update=(field:keyof Profile,v:string)=>{
   const next={...profile,[field]:field==='port'?Number(v):v.trim()};
   change(next);if(!file)setManual(next);fail(null);
 };
 const clear=()=>{setProof(null);accept(false);setSecret('');fail(null)};
 const backToCard=async()=>{
   ++serial.current;clear();working('');setPsk('');setFile(false);setDirect(false);setEnroll(false);setRepair(false);
   if(savedProfile){change(savedProfile);setManual(savedProfile)}
   await ask('disconnect').catch(()=>undefined);
   firstVisit(false);show('card');
 };
 const reset=async()=>{
   ++serial.current;clear();working('');setPsk('');
   if(file){change(manual);setFile(false)}
   await ask('disconnect').catch(()=>undefined);
   show('start');
 };
 const switchSetup=(next:Mode)=>op('mode',async live=>{
   // Clear the previous identity check before leaving an unsaved setup.
   await ask('disconnect');
   if(live())onMode(next);
 });
 const probe=()=>op('probe',async live=>{
   const found=await ask<Proof>('probe',{profile,psk,imported:file});
   if(live()){setProof(found);accept(false);setDirect(false);setEnroll(false);show('login')}
 });
 const authenticate=()=>op('login',async live=>{
   if(!proof||(!proof.known&&!approved))return;
   const pending=ask<number>('connect',{mode,fingerprint:proof.fingerprint,approved,secret,useKey});
   setSecret('');
   const id=await pending;
   if(!live())return;
   setPsk('');
   if(enroll){
     working('pair');
     try{await ask('pair',{id,enabled:true})}
     catch(problem){if(live())onConnect(id,profile,false,problem);return}
   }
   if(live())onConnect(id,profile,!!paired||enroll,undefined,enroll);
 });
 const cancel=async()=>{
   ++serial.current;working('');clear();
   await ask('disconnect').catch(()=>undefined);
   if(direct){firstVisit(false);setDirect(false);show('card')}
   else if(file){change(manual);setFile(false);show('start')}else show('network');
 };
 const chooseFile=(kind:'file'|'qr'|'clipboard')=>op(kind,async live=>{
   const imported=await ask<Pick<Profile,'endpoint'|'address'|'peer'> & {target:string|null}>(
     kind==='file'?'import':'qr',{clipboard:kind==='clipboard'});
   if(live()){
     change({...initial,...imported,user:manual.user,target:imported.target||manual.target,port:manual.port});
     setPsk('');setFile(true);show('network');
   }
 });
 const generate=()=>op('create',async live=>{
   const result=await ask<Settings>('settings',{create:true,mode:'wireguard'});
   if(live())key(result.public);
 });
 const field=(k:keyof Profile,label:string,sample:string,wide=false)=>
   <label className={wide?'rm-wide':''}><span>{label}</span>
    <input name={k} spellCheck={false} autoComplete="off" type={k==='port'?'number':'text'}
      min={k==='port'?1:undefined} max={k==='port'?65535:undefined} maxLength={k==='peer'?44:270}
      placeholder={sample} value={profile[k]||''} required disabled={!!wait}
      onChange={e=>update(k,e.currentTarget.value)}/></label>;
 const pcKey=publicKey&&<div className="rm-key">
   <div><small>{t('Clé publique de ce PC','This PC’s public key')}</small><code>{publicKey}</code></div>
   <button type="button" className="rm-icon" aria-label={t('Copier la clé publique','Copy public key')} title={t('Copier la clé publique','Copy public key')} onClick={()=>copy(publicKey)}>
    {copied?<IconCheck/>:<IconCopy/>}
   </button>
 </div>;
 const sections=local?[
   [t('Trouver le Mac','Find your Mac'),t('Adresse locale et compte macOS','Local address and macOS account')],
   [t('Ouvrir une session','Sign in'),t('Vérification de l’identité SSH','SSH identity verification')],
 ]:[
   [t('Associer ce PC','Pair this PC'),t('QR code, fichier ou clé publique','QR code, file or public key')],
   [t('Configurer le tunnel','Set up the tunnel'),t('Serveur WireGuard et Mac','WireGuard server and Mac')],
   [t('Ouvrir une session','Sign in'),t('Identité SSH et compte macOS','SSH identity and macOS account')],
 ];
 if(page==='card'&&savedProfile)return <MacCard t={t} onMode={onMode} active={active} profile={savedProfile}
   name={initialSettings.name} quick={initialSettings.quick} skipCheck={first&&skipCheck} error={first?lost:null}
   onSettings={()=>{firstVisit(false);setDirect(false);clear();show('network')}}
   onLogin={(checked,fix)=>{clear();setDirect(true);setRepair(fix);setEnroll(false);setProof(checked);show('login')}}
   onConnect={id=>onConnect(id,savedProfile,true)}/>;
 return <section className="rm-onboard" ref={card}>
   <div className="rm-setup">
    <aside className="rm-left">
      <div className="rm-art"><Mini t={t}/></div>
      <div className="rm-eyebrow"><i/>{t('ACCÈS DISTANT','REMOTE ACCESS')}</div>
      <h1 dir="auto">{direct&&initialSettings.name||'Mac mini'}</h1>
      <p>{t('Retrouve le terminal, les fichiers et les performances de ton Mac dans Dendro.','Access your Mac’s terminal, files and performance in Dendro.')}</p>
      {!direct&&<ol className="rm-steps">{sections.map(([title,hint],i)=><li className={i+1===step?'is-current':i<step?'is-done':''} aria-current={i+1===step?'step':undefined} key={i}>
        <span>{i+1<step?<IconCheck size={14}/>:i+1}</span><div><b>{title}</b><small>{hint}</small></div>
      </li>)}</ol>}
    </aside>
    <div className="rm-box rm-setup-main">
     <header className="rm-formtop">
       <div className="rm-eyebrow">{direct?t('COMPTE MACOS','MACOS ACCOUNT'):savedProfile&&page==='network'?t('RÉGLAGES DE CONNEXION','CONNECTION SETTINGS'):<>{t('CONNEXION','CONNECTION')} &nbsp; / &nbsp; 0{step} — 0{sections.length}</>}</div>
       {(step>1||savedProfile)&&<button type="button" className="rm-link" disabled={!!wait} onClick={()=>{
         if(direct||page==='start'||(page==='network'&&savedProfile&&!file))void backToCard();
         else if(page==='network')void reset();else{clear();show('network')}
       }}><IconChevronLeft size={13}/>{t('Retour','Back')}</button>}
     </header>
     {!savedProfile&&step===1&&<ModeChoice mode={mode} t={t} disabled={!!wait} onMode={value=>void switchSetup(value)}/>}
     {page==='start'&&<>
      <h2>{t('Associer ce PC à WireGuard','Pair this PC with WireGuard')}</h2>
      <p>{t('Utilise le profil fourni par ton serveur WireGuard ou la clé publique du PC.','Use your WireGuard client profile or this PC’s public key.')}</p>
      <div className="rm-path">
       <h3>{t('Importer le profil du PC','Import this PC’s profile')}</h3>
       <p>{t('Ouvre ou colle une image du QR code créé pour ce PC. Garde le profil du Mac sur le Mac.','Open or paste a QR code image created for this PC. Keep the Mac’s own profile on the Mac.')}</p>
       <div className="rm-imports">
        <button className="rm-btn rm-qr" type="button" disabled={!!wait} onClick={()=>chooseFile('qr')}>
         {wait==='qr'?<BusyCube/>:<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true"><path d="M1 1h5v5H1zM10 1h5v5h-5zM1 10h5v5H1zM9 10h2v3H9v2m4-6h2v3m-2 2h2v1"/></svg>}
         {t('Ouvrir un QR code','Open QR code')}
        </button>
        <button className="rm-btn rm-paste" type="button" disabled={!!wait} onClick={()=>chooseFile('clipboard')}>{wait==='clipboard'?<BusyCube/>:<IconCopy/>}{t('Coller l’image','Paste image')}</button>
        <button className="rm-link rm-conf" type="button" disabled={!!wait} onClick={()=>chooseFile('file')}>{wait==='file'?<BusyCube/>:<IconFolder/>}{t('Choisir un fichier .conf','Choose a .conf file')}</button>
       </div>
      </div>
      <div className="rm-or">{t('OU','OR')}</div>
      <h3>{t('Mon serveur demande une clé publique','My server needs a public key')}</h3>
      <p>{t('Ajoute un pair sur le serveur avec cette clé. Note l’adresse VPN que tu attribues au PC.','Add a peer on your server using this key. Keep the VPN address assigned to this PC.')}</p>
      {pcKey}
      {copied&&<small role="status" className="rm-good">{t('Clé publique copiée','Public key copied')}</small>}
      <div className="rm-actions">
        <small>{t('La clé privée reste sur ce PC.','The private key stays on this PC.')}</small>
        <button type="button" disabled={!!wait} className="rm-btn primary" onClick={()=>publicKey?(clear(),show('network')):generate()}>
          {wait==='create'?<BusyCube/>:null}{publicKey?t('Continuer','Continue'):t('Créer la clé du PC','Create PC key')} <IconArrowRight size={14}/>
        </button>
      </div>
     </>}
     {page==='network'&&<form onSubmit={e=>{e.preventDefault();if(!wait)void probe()}} autoComplete="off">
       <h2>{local?t('SSH sur le réseau local','SSH on the local network'):t('Connexion au Mac','Connect to Mac')}</h2>
       {local?<p>{t('Connecte ce PC et le Mac au même réseau Wi-Fi ou Ethernet. SSH chiffre le terminal et les transferts de fichiers.','Connect this PC and the Mac to the same Wi-Fi or Ethernet network. SSH encrypts the terminal and file transfers.')}</p>:<>
       {savedProfile&&!file&&<button className="rm-link rm-edit-import" type="button" disabled={!!wait} onClick={reset}>{t('Associer un autre profil ou importer un QR code','Pair another profile or import a QR code')}</button>}
       {file?<><p className="rm-good"><IconCheck size={13}/> {t('Profil WireGuard chargé','WireGuard profile loaded')}</p>
        <div className="rm-key"><div><small>{profile.endpoint}</small><code>{t('Ce PC','This PC')} · {profile.address}</code></div></div></>:
        <><p>{t('Recopie les informations de ton serveur WireGuard. Les valeurs grisées sont des exemples.','Enter details from your WireGuard server. Gray values are examples.')}</p>
        <div className="rm-fields">
         {field('endpoint',t('Serveur et port UDP','Server and UDP port'),'vpn.example.org:51820')}
         {field('address',t('IP du PC dans le VPN','PC VPN address'),'10.8.0.3')}
         {field('peer',t('Clé publique du serveur','Server public key'),t('Clé publique WireGuard du pair distant','Remote peer WireGuard public key'),true)}
        </div>
        <details className="rm-more"><summary>{t('Clé prépartagée facultative','Optional preshared key')}</summary>
          <input type="password" aria-label="PresharedKey" placeholder="PresharedKey" maxLength={44} autoComplete="off" value={psk} disabled={!!wait} onChange={e=>setPsk(e.target.value.trim())}/>
        </details></>}
       <div className="rm-formline" />
       <h3>{t('Compte du Mac mini','Mac mini account')}</h3></>}
       <div className={local?'rm-fields rm-local-address':'rm-fields rm-address'}>
         {local?field('target',t('Adresse IPv4 ou nom local du Mac','Mac IPv4 address or local name'),'Mac-mini.local',true):
           field('target',t('IP du Mac dans le VPN','Mac VPN address'),'10.8.0.2')}
         {field('port',t('Port SSH','SSH port'),'22')}
         {field('user',t('Nom court macOS','macOS short name'),t('Ex. alex','e.g. alex'))}
       </div>
       <details className="rm-more"><summary>{t('Où trouver ces informations ?','Where do I find this information?')}</summary>
         {local?<p>{t('Sur le Mac, ouvre Réglages Système → Général → Partage. Le nom d’hôte local finit par .local. Active « Session à distance » pour ton compte uniquement. Dans la commande SSH, le nom court précède @ et l’adresse du Mac le suit.','On your Mac, open System Settings → General → Sharing. The local hostname ends in .local. Enable Remote Login only for your account. The SSH command shows the short name before @ and the Mac address after it.')}</p>:<>
         <p>{t('L’adresse du Mac figure dans ses réglages WireGuard. Sur le Mac, ouvre Réglages Système → Général → Partage → Session à distance. Active-la uniquement pour ton compte. Son nom court apparaît avant @ dans la commande SSH.','Find the Mac IP in its WireGuard settings. On the Mac, open System Settings → General → Sharing → Remote Login. Enable it for your account only. The short name appears before @ in the SSH command.')}</p>
         {!file&&<>{pcKey}<p>{t('Le serveur doit associer cette clé à l’IP du PC et autoriser la communication avec le Mac.','The server must associate this key with your PC’s IP and allow traffic to your Mac.')}</p></>}</>}
       </details>
       <div className="rm-actions">
        {wait==='probe'?<button className="rm-link" type="button" onClick={cancel}>{t('Annuler','Cancel')}</button>:file?<small>{t('Le fichier reste sur ce PC.','The file stays on this PC.')}</small>:
         <button type="button" className="rm-link" disabled={!!wait} onClick={()=>op('save',async live=>{
           await ask('save',{profile});if(live())onSaved()
         })}>{t('Enregistrer','Save')}</button>}
        <button className="rm-btn primary" type="submit" disabled={!!wait}>
          {wait==='probe'?<><BusyCube/>{t('Vérification…','Checking…')}</>:<>{t('Tester la connexion','Test connection')}<IconArrowRight/></>}
        </button>
       </div>
     </form>}
     {page==='login'&&proof&&<form autoComplete="off" onSubmit={e=>{e.preventDefault();if(!wait)void authenticate()}}>
       <h2>{t('Ouvrir une session','Sign in')}</h2>
       <p className="rm-good"><IconCheck size={14}/> {proof.known?t('Identité SSH reconnue','Known SSH identity'):t('Le Mac répond','Mac responding')} · {local?t('SSH local','Local SSH'):'WireGuard'}</p>
       {(!direct||!proof.known)&&<div className="rm-proof">
        <small>{proof.known?t('Identité SSH reconnue','Known SSH identity'):t('Empreinte SSH à vérifier','Check the SSH fingerprint')} · {proof.algorithm}</small>
        <code>{proof.fingerprint}</code>
        {!proof.known&&<>
         <p>{t('Sur le Mac, saisis cette commande dans Terminal et compare les deux empreintes.','On your Mac, run this command in Terminal and compare the two fingerprints.')}</p>
         <code>ssh-keygen -lf /etc/ssh/ssh_host_{proof.algorithm.includes('ed25519')?'ed25519':proof.algorithm.includes('ecdsa')?'ecdsa':'rsa'}_key.pub</code>
         <label className="rm-check"><input type="checkbox" checked={approved} onChange={e=>accept(e.target.checked)}/>{t('Les empreintes correspondent','The fingerprints match')}</label>
        </>}
       </div>}
       <h3 className="rm-account">{profile.user}@{profile.target}</h3>
       <div className="rm-pills">
        {[false,true].map(k=><button type="button" key={String(k)} aria-pressed={useKey===k} disabled={!!wait} onClick={()=>{chooseKey(k);setSecret('')}}>
          {k?t('Clé SSH','SSH key'):t('Mot de passe','Password')}</button>)}
       </div>
       <label className="rm-login"><span>{useKey?t('Phrase secrète de la clé, si nécessaire','Key passphrase, if needed'):t('Mot de passe de ton compte Mac','Mac account password')}</span>
        <input autoFocus={proof.known} type="password" maxLength={4096} autoComplete="off" disabled={!!wait||(!proof.known&&!approved)} required={!useKey} value={secret} onChange={e=>setSecret(e.target.value)}/>
       </label>
       {(!paired||repair)&&<div className="rm-enroll">
        <label className="rm-check"><input type="checkbox" checked={enroll} disabled={!!wait||(!proof.known&&!approved)} onChange={e=>setEnroll(e.currentTarget.checked)}/>
          {repair?t('Réautoriser la clé de ce PC','Authorize this PC again'):t('Activer la connexion en un clic','Enable one-click access')}</label>
        <small>{local?t('La clé SSH est limitée à l’adresse locale actuelle de ce PC. Windows protège la clé privée.','This SSH key is limited to this PC’s current local address. Windows protects the private key.'):t('Dendro ajoute une clé SSH dédiée à WireGuard sur le Mac. Windows protège la clé privée.','Dendro adds a dedicated SSH key for WireGuard on your Mac. Windows protects the private key.')}{(file||psk)&&t(' Les clés WireGuard seront aussi mémorisées sur ce PC.',' WireGuard keys will also be saved on this PC.')}</small>
       </div>}
       <div className="rm-actions">
        {wait&&wait!=='pair'?<button className="rm-link" type="button" onClick={cancel}>{t('Annuler','Cancel')}</button>:<small>{t('Aucun mot de passe enregistré.','No passwords saved.')}</small>}
        <button className="rm-btn primary" type="submit" disabled={!!wait||(!proof.known&&!approved)}>
         {wait?<BusyCube/>:useKey?<IconFolder/>:null}{wait==='pair'?t('Activation…','Enabling…'):useKey?t('Choisir ma clé SSH','Choose SSH key'):t('Se connecter','Sign in')}
        </button>
       </div>
     </form>}
     {!!failed&&<div className="rm-error" role="status"><IconWarning/>{message(t,failed)}
       {failed==='offline'&&<button type="button" aria-label={t('Fermer','Dismiss')} onClick={()=>fail(null)}><IconRetry/></button>}
     </div>}
    </div>
   </div>
 </section>
}
