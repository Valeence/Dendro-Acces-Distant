import {useEffect,useRef,useState,type CSSProperties} from 'react';
import {IconScreen,IconChevronDown,IconFolder,IconRetry,IconWarning} from '@dendro/components/icons';
import {BusyCube} from '@dendro/components/ui';
import {Glyph} from '@dendro/views/Modules';
import {ask,bytes,message,type Info,type Profile,type Translate} from './api';
import {Mini} from './Mini';
import type {PowerAction} from './PowerDialog';

function uptime(value:number|null,t:Translate){
 if(value===null)return '—';
 return (value>=86400?Math.floor(value/86400)+t(' j ',' d '):'')+Math.floor(value%86400/3600)+' h '+Math.floor(value%3600/60)+' min';
}
function chart(points:(number|null)[],positions:number[],color:string,uid:string) {
 const end=points.length-1;
 const paths:string[]=[];
 let cur='';
 for(let i=0;i<points.length;i++){
   const v=points[i];
   if(v==null){if(cur)paths.push(cur);cur='';continue}
   cur+=(cur?' L':'M')+positions[i]+' '+(60-.55*v);
 }
 if(cur)paths.push(cur);
 return <svg viewBox="0 0 300 67" preserveAspectRatio="none" role="presentation" className="rm-chart" style={{color}}>
  <defs><linearGradient id={uid} x1="0" x2="0" y1="0" y2="1">
    <stop stopColor="currentColor" stopOpacity=".17"/><stop offset="1" stopColor="currentColor" stopOpacity=".015"/>
  </linearGradient></defs>
  <path d="M0 5H300M0 32H300M0 60H300" stroke="var(--line)" strokeWidth=".8" strokeDasharray="3 5"/>
  {paths.map((d,i)=><g key={i}>
    {paths.length===1&&points.length>1&&points[0]!=null&&points[end]!=null&&<path d={d+' V66 H0Z'} fill={'url(#'+uid+')'}/>}
    <path d={d} stroke="currentColor" fill="none" strokeWidth="2" vectorEffect="non-scaling-stroke" strokeLinejoin="round"/>
  </g>)}
  {end>=0&&points[end]!=null&&<circle cx={end?298:3} cy={60-.55*points[end]!} r={2.6} fill="currentColor"/>}
 </svg>
}

const periods=[2,5,10] as const;
type Period=typeof periods[number];
const intervalKey='dendro.remote.interval';
function savedInterval():Period {
 try{
   const value=localStorage.getItem(intervalKey);
   return periods.find(s=>String(s)===value)??10;
 }catch{return 10}
}

type Reading={at:number;metrics:Info};
function useReadings(id:number,active:boolean,seconds:Period){
 const [rows,setRows]=useState<Reading[]>([]);
 const [notice,setNotice]=useState('');
 const [paused,pause]=useState(false);
 const [refresh,update]=useState(0);
 const [pending,setPending]=useState(false);
 const flight=useRef<{start:number;response:Promise<Info>}|null>(null);
 const first=useRef(true);
 useEffect(()=>{
    if(!active||paused)return;
    let live=true;
    let timer:number;
    const period=seconds*1000;
    const run=async()=>{
      if(!live)return;
      // Changing the interval while top is running must not start a second SSH query.
      if(!flight.current){
        // Only a new session can use the passive five-second cache.
        flight.current={start:performance.now(),response:ask<Info>('metrics',{id,refresh:!first.current})};
        first.current=false;
      }
      const request=flight.current;
      setPending(true);
      let delay=period;
      try{
        const metrics=await request.response;
        if(!live)return;
        // Count the one-second CPU sample and the round trip in the interval.
        delay=Math.max(250,period-(performance.now()-request.start));
        const at=Date.now();
        setRows(old=>{
          const gap=at-(old[old.length-1]?.at??0);
          const point={at,metrics};
          if(!old.length||gap<0||gap>24000)return [point];
          if(gap<1000)return [...old.slice(0,-1),point];
          return [...old.slice(-29),point];
        });
        setNotice('');
      }catch(e){if(live&&String(e)!=='hidden')setNotice(String(e))}
      finally{
        if(flight.current===request)flight.current=null;
        if(live){setPending(false);timer=window.setTimeout(run,delay)}
      }
    };
    void run();
    return()=>{live=false;window.clearTimeout(timer);setPending(false)};
 },[active,id,refresh,paused,seconds]);
 return {rows,notice,paused,pause,pending,refreshNow:()=>{pause(false);update(n=>n+1)}};
}

type Props={id:number;t:Translate;profile:Profile;active:boolean;go:(tab:'files'|'terminal'|'screen')=>void;
 power:(kind:PowerAction['kind'])=>void;powerDisabled:boolean};
export function Overview({id,t,profile,active,go,power,powerDisabled}:Props){
 const [seconds,setSeconds]=useState(savedInterval);
 const setIntervalSeconds=(value:Period)=>{
   setSeconds(value);
   try{localStorage.setItem(intervalKey,String(value))}catch{/* current session only */}
 };
 const {rows,notice,paused,pause,pending,refreshNow}=useReadings(id,active,seconds);
 const [breakdown,showBreakdown]=useState(false);
 const [capacity,showCapacity]=useState(false);
 const latest=rows[rows.length-1];
 const data=latest?.metrics;
 // Keep the relative spacing of older samples when the interval changes.
 const positions=rows.map(({at})=>300*(at-rows[0].at)/Math.max(1,latest.at-rows[0].at));
 const space=(n:number)=>bytes(n,t,2,1000);
 const storage=data?.free!=null&&data.disk?{total:data.disk,free:data.free,used:data.disk-data.free}:null;
 const percent=(n:number|null)=>n==null?'—':n.toLocaleString(t('fr-FR','en-US'),{maximumFractionDigits:1})+' %';
 const pct=(a:number|null,b:number|null)=>a==null||!b?null:100*a/b;
 const ram=(m:Info)=>pct(m.used,m.ram);
 const disk=(m:Info)=>pct(m.free!=null&&m.disk?m.disk-m.free:null,m.disk);
 const series=[{label:t('Processeur','Processor'),value:(m:Info)=>m.cpu,color:'#5098ff',info:data?.cores?t(data.cores+' cœurs logiques',data.cores+' logical cores'):'—'},
 {label:t('Mémoire utilisée','Memory in use'),value:ram,color:'#78dfc1',info:data?.used!=null?bytes(data.used,t,2)+' / '+bytes(data.ram,t):data?t('Mesure indisponible','Reading unavailable'):'—'},
 {label:t('Stockage utilisé','Storage used'),value:disk,color:'#c0a3ff',info:storage?space(storage.free)+t(' libres',' free'):data?t('Mesure indisponible','Reading unavailable'):'—'}];
 return <div className="rm-overview">
   <div className="rm-statusline">
     <div><i className={paused||notice?'paused':''}/>{paused?t('Suivi en pause','Monitoring paused'):t('Dernier relevé','Last reading')}
       <span>{latest?new Date(latest.at).toLocaleTimeString(t('fr-FR','en-GB')):t('Lecture…','Reading…')}</span></div>
     <div>
        {pending&&!latest&&<BusyCube/>}
        <div className="rm-pills rm-interval" role="group" aria-label={t('Intervalle entre les relevés','Reading interval')}>
          {periods.map(s=><button type="button" key={s} onClick={()=>setIntervalSeconds(s)}
             aria-pressed={seconds===s} title={t('Un relevé toutes les '+s+' s','Read every '+s+' s')}>{s} s</button>)}
        </div>
        <button className="rm-link" onClick={()=>pause(!paused)}>{paused?t('Reprendre','Resume'):t('Mettre en pause','Pause')}</button>
        <button className="rm-icon" title={t('Actualiser','Refresh')} aria-label={t('Actualiser','Refresh')} onClick={refreshNow} disabled={pending}><IconRetry/></button>
     </div>
   </div>
   {notice&&<div className="rm-error"><IconWarning/>{message(t,notice)}</div>}
   <div className="rm-hero rm-box">
    <div className="rm-machine">
     <div className="rm-eyebrow"><i/>{data?'macOS '+data.os:'SSH'}</div>
     <h2 title={data?.name}>{data?.name||'Mac mini'}</h2>
     <p>{[data?.chip,data?.ram?bytes(data.ram,t):null,data?.model].filter(Boolean).join('  ·  ')||profile.user+'@'+profile.target}</p>
    </div>
    <div className="rm-art"><Mini t={t} online/></div>
    <div className="rm-fast">
      <button className="rm-btn primary" onClick={()=>go('screen')}><IconScreen/>{t('Écran','Screen')}</button>
      <button className="rm-btn" onClick={()=>go('terminal')}><Glyph name="remote" size={16}/><span className="rm-long">{t('Ouvrir le terminal','Open terminal')}</span><span className="rm-short">Terminal</span></button>
      <button className="rm-btn" onClick={()=>go('files')}><IconFolder/><span className="rm-long">{t('Parcourir les fichiers','Browse files')}</span><span className="rm-short">{t('Fichiers','Files')}</span></button>
      <div className="rm-power-tools">
       <button className="rm-btn rm-schedule" disabled={powerDisabled} onClick={()=>power('schedule')}
        title={t('Programmer le démarrage','Schedule startup')} aria-label={t('Programmer le démarrage','Schedule startup')}>
        <svg width="16" height="16" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" aria-hidden="true">
          <circle cx="10" cy="10" r="8"/><path d="M10 5v5l3 2"/></svg>
        <span className="rm-long">{t('Programmer le démarrage','Schedule startup')}</span>
        <span className="rm-short">{t('Démarrage','Startup')}</span>
       </button>
       <button className="rm-btn rm-restart" disabled={powerDisabled} onClick={()=>power('restart')}
        title={t('Redémarrer le Mac','Restart Mac')} aria-label={t('Redémarrer le Mac','Restart Mac')}>
        <IconRetry size={16}/><span>{t('Redémarrer','Restart')}</span>
       </button>
      </div>
    </div>
    <dl>{[
        [t('Connexion SSH','SSH session'),profile.user+'@'+profile.target],
        [t('Latence SSH','SSH latency'),data?data.latency+' ms':'—'],
        [t('Temps de fonctionnement','Uptime'),data?uptime(data.uptime,t):'—'],
        [t('Processus','Processes'),String(data?.processes??'—')],
    ].map(([label,v])=><div key={label}><dt>{label}</dt><dd title={v}>{v}</dd></div>)}</dl>
   </div>
   <div className="rm-stats">{series.map((metric,i)=><article key={i} className="rm-box" style={{'--i':i} as CSSProperties}>
     <h3><span className="dc-mono">0{i+1}</span>{metric.label}<i style={{background:metric.color}}/></h3>
     <strong>{data?percent(metric.value(data)):'—'}</strong>
     <small>{i===1&&data?.memory?
       <button type="button" className="rm-memory-toggle" aria-expanded={breakdown}
        aria-controls="rm-memory-detail" onClick={()=>showBreakdown(!breakdown)}
        title={breakdown?t('Afficher la courbe','Show history'):t('Détailler la mémoire utilisée','Show memory breakdown')}>
         {metric.info}<IconChevronDown size={13}/>
       </button>:i===2&&storage?
       <button type="button" className="rm-disk-toggle" aria-expanded={capacity}
        aria-controls="rm-disk-detail" onClick={()=>showCapacity(!capacity)}
        title={capacity?t('Afficher la courbe','Show history'):t('Détailler le stockage','Show storage breakdown')}>
         {metric.info}<IconChevronDown size={13}/>
       </button>:metric.info}</small>
     {i===1&&data?.memory&&<dl className="rm-memory-detail" id="rm-memory-detail" hidden={!breakdown}>
        <div><dt>{t('Applications','Apps')}</dt><dd>{bytes(data.memory.apps,t,2)}</dd></div>
        <div><dt>{t('Résidente','Wired')}</dt><dd>{bytes(data.memory.wired,t,2)}</dd></div>
        <div><dt>{t('Compressée','Compressed')}</dt><dd>{bytes(data.memory.compressed,t,2)}</dd></div>
     </dl>}
     {i===2&&storage&&<dl className="rm-disk-detail" id="rm-disk-detail" hidden={!capacity}>
        <div><dt>{t('Utilisé','Used')}</dt><dd>{space(storage.used)}</dd></div>
        <div><dt>{t('Libre','Free')}</dt><dd>{space(storage.free)}</dd></div>
        <div><dt>{t('Capacité','Capacity')}</dt><dd>{space(storage.total)}</dd></div>
     </dl>}
     {!(i===1&&data?.memory&&breakdown||i===2&&storage&&capacity)&&chart(rows.map(({metrics})=>metric.value(metrics)),positions,metric.color,'rm-m'+i)}
   </article>)}</div>
   <footer>
    {t('Relevés toutes les '+seconds+' s environ dans cette vue. Charge moyenne du processeur sur 1 s.','Readings about every '+seconds+' s in this view. CPU averaged over 1 s.')}
    {data?.memory&&<> {data.memory.cached!=null?
      t('La mémoire utilisée exclut '+bytes(data.memory.cached,t,2)+' de cache.','Memory use excludes '+bytes(data.memory.cached,t,2)+' of cache.'):
      t('La mémoire utilisée exclut le cache de fichiers.','Memory use excludes cached files.')}</>}
    {' '}{t('Sur APFS, les volumes partagent l’espace libre.','APFS volumes share free space.')}
   </footer>
 </div>
}
