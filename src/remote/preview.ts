// Browser-only QA. Never authenticates, starts a process or opens a socket.
import type {Item,Mode,Profile} from './api';
import type {DevStatus} from './Developer';
import {APP_VERSION} from '@dendro/lib/constants';

const params=new URLSearchParams(location.search);
const on=params.get('demo')==='1';
const example:Profile={address:'10.8.0.3',target:'10.8.0.2',user:'alex',port:22,endpoint:'vpn.example.org:51820',peer:'Exemple de clé publique de démonstration'};
let connected=on;
const saved=on||params.has('saved');
const profiles:Record<Mode,Profile|null>={
 wireguard:saved?example:null,
 local:saved?{mode:'local',address:'',peer:'',endpoint:'',port:22,target:'Mac-mini.local',user:'alex'}:null,
};
const quick:Record<Mode,boolean>={wireguard:params.get('saved')==='quick',local:on&&params.has('paired')};
let current:Mode=on&&params.has('lan')?'local':'wireguard';
let checked:Profile|null=null;
let sessionId=1;
let failNext='';
let attempts=0;
let awake=!params.has('offline');
window.addEventListener('dendro-demo-drop',e=>{
  connected=false;failNext=(e as CustomEvent<string>).detail||'';
  opened.forEach(handler=>handler?.(null));opened.clear();
});
const stop=()=>{connected=false;opened.forEach(handler=>handler?.(null));opened.clear()};
let n=0;
const opened=new Map<number,((data:string|null)=>void)|null>();
const ready=new Set<number>();
const home='/Volumes/Demo';
const names=['Applications','Bureau','Documents','Images','Musique','Projets','Téléchargements','Vidéos','.config','Notes.txt','Rapport.pdf'];
const files:Item[]=names.map((name,i)=>({name,kind:i<9?'folder':'file',size:i<9?null:i===9?1420:397312,modified:1798351200-40770*i}));
const encode=(value:string)=>btoa(Array.from(new TextEncoder().encode(value),x=>String.fromCharCode(x)).join(''));
const dev:DevStatus={
  enabled:on&&current==='local'&&params.has('developer'),phase:'idle',step:'',version:APP_VERSION,
  sourceVersion:null,nextVersion:null,rollbackVersion:params.has('recent')?'1.21.0':'1.20.0',digest:null,
  project:'~/Developer/Dendro-App',files:0,changes:[],error:null,log:[],
};
const devDigest='8f324c17ec6cb21ab28f0986b29167ac75c08fa2bc9bf0494d50de70f4802cb0';
const devNext=APP_VERSION.replace(/\d+$/,patch=>String(Number(patch)+1));
const wait=(ms:number)=>new Promise(resolve=>window.setTimeout(resolve,ms));
let resume=dev.enabled&&params.has('resume')&&quick[current];
let failBuild=params.has('devfail');
let waitForCancel=params.has('devcancel');
let cancelBuild:(()=>void)|null=null;
async function devFixture(verb:string,args?:Record<string,unknown>){
  if(verb==='dev_resume'){
    const restored=resume;
    resume=false;
    return restored&&connected?sessionId:null;
  }
  if(!connected||args?.id!==sessionId)throw 'offline';
  if(verb==='dev_status')return {...dev,enabled:dev.enabled&&quick[current]};
  if(!dev.enabled||!quick[current])throw 'module';
  if(verb==='dev_fetch'){
    dev.phase='fetching';dev.step='receive';
    await wait(140);
    Object.assign(dev,{phase:'fetched',step:'',digest:devDigest,files:563,sourceVersion:APP_VERSION,nextVersion:devNext,
      changes:['+ src/remote/Developer.tsx','+ src/styles/developer.css','~ src/remote/Access.tsx','~ scripts/verify-views.mjs','~ docs/Fonctions.md'],
      log:['Mac mini → Windows  ·  Dendro-App','563 files   5 changes'],error:null});
  }else if(verb==='dev_cancel'){
    if(dev.phase!=='building'||!cancelBuild)throw 'busy';
    cancelBuild();
    return;
  }else if(verb==='dev_build'){
    if(!dev.digest||args.digest!==dev.digest)throw 'busy';
    dev.phase='building';dev.step='tests';dev.error=null;
    dev.log=[...dev.log,'npm.cmd test'];
    const cancelled=await new Promise<boolean>(resolve=>{
      const timer=window.setTimeout(()=>resolve(false),waitForCancel?6000:850);
      cancelBuild=()=>{window.clearTimeout(timer);resolve(true)};
    });
    cancelBuild=null;waitForCancel=false;
    if(cancelled){
      await wait(300);
      dev.phase='failed';dev.error='Compilation annulée.';
      dev.log=[...dev.log,'Cancelled'];
    }else if(failBuild){
      failBuild=false;dev.phase='failed';dev.error='Les tests ont échoué. Vérifie le journal.';
      dev.log=[...dev.log,'✗ Windows tests'];
    }else{
      dev.phase='ready';dev.step='ready';
      dev.log=[...dev.log,'✓ Windows tests','✓ Dendro App '+devNext,'✓ SHA-256   Ed25519'];
    }
  }else if(verb==='dev_install'){
    const version=args.rollback?dev.rollbackVersion:dev.nextVersion;
    if(!version||args.version!==version||args.digest!==(dev.digest??'')||(!args.rollback&&dev.phase!=='ready'))throw 'busy';
    document.documentElement.dataset.devVersion=version;
    document.documentElement.dataset.devConfirmed=args.rollback?'rollback':'install';
    document.documentElement.dataset.devReconnect=String(args.reconnect);
    // Keep the browser running so QA can verify both confirmation paths.
  }
  return {...dev};
}
export async function fixture(verb:string,args?:Record<string,unknown>):Promise<unknown>{
 if(verb.startsWith('dev_'))return devFixture(verb,args);
 const tab=args?.tab as number;
 const profile=args?.profile as Profile;
 const mode:Mode=connected?current:profile?.mode??(args?.mode as Mode|undefined)??'wireguard';
 switch(verb){
   case 'settings':return {mode,public:mode==='wireguard'?'EXEMPLE • clé publique de démonstration':null,profile:profiles[mode],online:connected?sessionId:null,quick:quick[mode],name:profiles[mode]?'Mac mini d’Alex':null};
   case 'state':return connected?sessionId:null;
   case 'import':case 'qr':return {address:example.address,peer:example.peer,endpoint:example.endpoint,target:example.target};
   case 'probe':
     checked=profile;
     if(mode==='local'&&!awake)throw 'lan-offline';
     return {fingerprint:'SHA256:simulated-host-for-browser-preview',known:!!profiles[mode],algorithm:'ssh-ed25519',millis:12};
   case 'wake':
     if(connected||mode!=='local'||params.has('unlearned'))throw 'wake-setup';
     awake=true;return;
   case 'power':{
     if(!connected||args?.id!==sessionId||!args.confirmed)throw 'offline';
     if(!args.secret||args.secret==='denied')throw 'power-denied';
     const action=args.action as {kind:string;at?:number};
     if(action.kind==='restart')stop();
     else if(action.kind!=='schedule'||!action.at||action.at<=Date.now()/1000)throw 'power-date';
     document.documentElement.dataset.power=action.kind;
     return;
   }
   case 'connect':
     if(!checked||(checked.mode??'wireguard')!==mode)throw 'proof';
     current=mode;connected=true;profiles[mode]=checked;return ++sessionId;
   case 'pair':quick[current]=!!args?.enabled;return;
   case 'quick':{
     document.documentElement.dataset.attempts=String(++attempts);
     if(!quick[mode])throw 'unpaired';
     current=mode;
     if(failNext){const reason=failNext;failNext='';throw reason}
     connected=true;return ++sessionId;
   }
   case 'disconnect':checked=null;stop();return;
   case 'save':profiles[mode]=profile;return;
   case 'metrics':{
     const fresh=args?.refresh===true;
     if(params.has('timing')){
       window.dispatchEvent(new CustomEvent('dendro-demo-reading',{detail:fresh}));
       await new Promise(resolve=>setTimeout(resolve,1100));
     }
     const memory=params.has('missingRam')?null:{apps:(fresh?4.5:4)*2**30,wired:1.5*2**30,compressed:0.75*2**30,cached:(fresh?8.25:8.75)*2**30};
     return {name:'Mac mini',model:'Mac16,10',os:'15.4',chip:'Apple M4',uptime:318670,latency:18,processes:382,
    cores:10,cpu:17.2,ram:16*2**30,used:memory?memory.apps+memory.wired+memory.compressed:null,memory,
    disk:params.has('missingDisk')?null:494_380_000_000,free:params.has('missingDisk')?null:321_650_000_000};
   }
   case 'list':return {directory:args?.dir||home,home,entries:!args?.dir||args.dir===home?files:[],skipped:0};
   case 'shell':opened.set(++n,null);return n;
   case 'read':{
      if(!opened.has(tab))return null;
      if(!ready.has(tab)){
        ready.add(tab);
        return encode('\x1b[90mDendro  /  Session de démonstration\x1b[0m\r\n\r\n\x1b[38;5;81malex@mac-mini\x1b[0m ~ % sw_vers\r\nProductName:        macOS\r\nProductVersion:     15.4\r\n\r\n\x1b[38;5;81malex@mac-mini\x1b[0m ~ % ');
      }
      return new Promise(resolve=>opened.set(tab,resolve));
   }
   case 'write':opened.get(tab)?.(encode(String(args?.data)));return;
   case 'resize':return;
   case 'close':opened.get(tab)?.(null);opened.delete(tab);return;
   default:throw 'preview';
 }
}
