import {useCallback,useEffect,useLayoutEffect,useRef,useState} from 'react';
import {IconArrowRight,IconCheck,IconClose,IconExpand,IconPlay,IconScreen,IconStop,IconWarning} from '@dendro/components/icons';
import {BusyCube} from '@dendro/components/ui';
import {isTauri} from '@dendro/lib/native';
import {getCurrentWindow} from '@tauri-apps/api/window';
import {ask,message,type Translate} from './api';
import {control} from './screenInput';
import {supportsHEVC} from './screenCodec';
import {viewportSize,followWindow,framing,type Layout} from './screenSizing';
import {play,type Picture,type AccessMode,type Quality,type StreamKey,type Monitor,type Rate} from './screenVideo';
import '../styles/screen.css';

const scene=new URL('./screen.png',import.meta.url).href;
type Props={t:Translate;id:number;local:boolean;paired:boolean;settings:()=>void};
type Active={
  key:StreamKey;mode:AccessMode;end?:()=>void;inputs?:ReturnType<typeof control>;
  requested?:boolean;
  sizes?:ReturnType<typeof followWindow>;
};
function saved(key:string){try{return localStorage.getItem('dendro.screen.'+key)}catch{return null}}
function save(key:string,value:string){try{localStorage.setItem('dendro.screen.'+key,value)}catch{/* this session only */}}
function fault(t:Translate,error:string){
  const errors:Record<string,[string,string]>={
    'screen-local':['Choisis SSH local pour partager l’écran.','Choose Local SSH to share the screen.'],
    'screen-paired':['Le Mac ne reconnaît pas la clé de ce PC. Vérifie la connexion en un clic.','The Mac does not recognize this PC. Check one-click access.'],
    'screen-recording':['Sur le Mac, autorise Dendro Écran à enregistrer l’écran, puis réessaie.','On the Mac, allow Screen Recording for Dendro Écran and try again.'],
    'screen-accessibility':['Autorise Dendro Écran dans Accessibilité ou passe en lecture seule.','Allow Dendro Écran in Accessibility or switch to view only.'],
    'screen-session':['Ouvre ta session macOS sur le Mac mini, puis réessaie.','Sign in to your macOS desktop and try again.'],
    'screen-locked':['Le Mac est verrouillé ou en veille. Déverrouille-le avant de reprendre.','The Mac is locked or asleep. Unlock it to start again.'],
    'screen-missing':['Installe Dendro Écran dans le dossier Applications de ton compte Mac.','Install Dendro Écran in your Mac account’s Applications folder.'],
    'screen-update':['Mets Dendro Écran à jour sur le Mac pour utiliser ce profil et adapter l’image à la fenêtre.','Update Dendro Écran on your Mac to use this profile and fit the picture to the window.'],
    'screen-display':['La configuration des écrans a changé. Relance le partage.','The display setup changed. Start sharing again.'],
    'screen-input':['Contrôle interrompu. Vérifie l’autorisation Accessibilité sur le Mac.','Input stopped. Check Accessibility permission on the Mac.'],
    'screen-busy':['Un partage est déjà en cours. Arrête-le sur le Mac puis réessaie.','A session is already running. Stop it on the Mac and try again.'],
    'screen-encoder':['L’encodage vidéo du Mac est indisponible. Réessaie avec le profil Fluide.','The video encoder is unavailable. Try the Smooth profile.'],
    'screen-decoder':['Windows ne peut pas décoder le flux H.264. Vérifie WebView2 et le pilote graphique.','Windows cannot decode H.264. Check WebView2 and the graphics driver.'],
    'screen-hevc':['Ce PC ne peut pas décoder le HEVC en mode Ultra. Choisis Haute qualité pour la netteté ou Réactif pour les 120 i/s.','This PC cannot decode HEVC in Ultra. Choose High quality for detail or Responsive for 120 fps.'],
    'screen-capture':['Le Mac ne peut pas capturer cet écran. Vérifie l’autorisation et l’écran sélectionné.','The Mac cannot capture this display. Check Screen Recording permission and the selected display.'],
    'screen-timeout':['Le flux a cessé de répondre. Le partage a été arrêté.','The stream stopped responding. Sharing has ended.'],
    'screen-protocol':['Format vidéo incompatible. Vérifie les versions des deux applications.','Incompatible video format. Check both app versions.'],
    'screen-closed':['La liaison vidéo a été interrompue. Tu peux relancer le partage.','The video connection closed. You can start sharing again.'],
  };
  return errors[error]?t(...errors[error]):message(t,error);
}

export default function Screen({t,id,local,paired,settings}:Props){
  const [profile,setProfile]=useState<Quality>(()=>{
    const value=saved('profile');
    return value==='ultra'||value==='quality'||value==='rapid'?value:'fluid';
  });
  const [fit,setFit]=useState<Layout>(()=>saved('fit')==='stream'?'stream':'desktop');
  const [resizing,setResizing]=useState(false);
  const crop=useRef(framing());
  const [readOnly,setReadOnly]=useState(()=>saved('view')==='1');
  const selected:Layout=readOnly?'stream':fit;
  const [mapCtrl,setMapCtrl]=useState(()=>saved('command')!=='0');
  const [physical,setPhysical]=useState(()=>saved('layout')==='mac');
  const [display,setDisplay]=useState(0);
  const [monitors,setMonitors]=useState<Monitor[]>([]);
  const [mode,setMode]=useState<AccessMode|null>(null);
  const [info,setInfo]=useState<Picture|null>(null);
  const [rate,setRate]=useState<Rate|null>(null);
  const [first,setFirst]=useState(false);
  const [error,setError]=useState('');
  const [notice,setNotice]=useState('');
  const [full,setFull]=useState(false);
  const [zoom,setZoom]=useState(-1);
  const [showBar,setShowBar]=useState(true);
  const [focused,setFocused]=useState(false);
  const [closing,setClosing]=useState(false);
  const ctrl=useRef(mapCtrl);
  const layout=useRef(physical);
  const current=useRef<Active|null>(null);
  const active=useRef(true);
  const help=useRef<HTMLDialogElement>(null);
  const session=useRef<HTMLDivElement>(null);
  const viewport=useRef<HTMLDivElement>(null);
  const canvas=useRef<HTMLCanvasElement>(null);
  const time=useRef(0);

  const stop=useCallback((problem?:unknown)=>{
    const call=current.current;
    if(!call)return;
    current.current=null;
    call.sizes?.dispose();
    call.inputs?.dispose();
    call.end?.();
    if(session.current&&document.fullscreenElement===session.current)void document.exitFullscreen().catch(()=>{});
    if(active.current){
      const code=problem?String(problem):'';
      setMode(null);setInfo(null);setFirst(false);setRate(null);setZoom(-1);setResizing(false);setFocused(false);setClosing(!!call.requested);
      setError(code==='screen-stopped'?'':code);
      if(code==='screen-display'){setDisplay(0);setMonitors([])}
      setNotice(code==='screen-stopped'?(call.mode==='test'?'tested':'mac'):'');
    }
    if(call.requested)void ask('screen_stop',call.key).catch(()=>{}).finally(()=>{
      if(active.current)setClosing(false);
    });
  },[]);
  useEffect(()=>{
    active.current=true;
    const visibility=()=>{if(document.hidden)stop()};
    const quit=()=>stop();
    document.addEventListener('visibilitychange',visibility);
    window.addEventListener('pagehide',quit);
    return ()=>{
      active.current=false;stop();
      window.clearTimeout(time.current);
      document.removeEventListener('visibilitychange',visibility);window.removeEventListener('pagehide',quit);
    };
  },[stop]);
  useEffect(()=>{if(!paired||!local)stop()},[local,paired,stop]);
  const start=async(access:AccessMode)=>{
    if(!local||!paired||current.current||closing)return;
    setError('');setNotice('');
    if(typeof VideoDecoder==='undefined'){setError(profile==='ultra'?'screen-hevc':'screen-decoder');return}
    const ticket=crypto.getRandomValues(new Uint32Array(1))[0]||1;
    const call:Active={key:{id,ticket},mode:access};
    current.current=call;
    setMode(access);
    const fail=(e:unknown)=>{if(current.current===call)stop(e)};
    try{
      if(profile==='ultra'&&!(await supportsHEVC()))throw 'screen-hevc';
      // Measure the actual video area, excluding the tabs, tools and footer.
      await new Promise<void>(resolve=>requestAnimationFrame(()=>resolve()));
      if(current.current!==call)return;
      const area=viewport.current;
      if(!area||!area.clientWidth||!area.clientHeight)throw 'screen-display';
      const wide=window.screen.width/window.screen.height>3;
      const requested={layout:selected,...viewportSize(area)};
      call.requested=true;
      const data=await ask<Picture>('screen_start',{...call.key,profile,access,display:access==='test'?(wide?32:0):display,viewport:requested});
      if(current.current!==call||!canvas.current){
        void ask('screen_stop',call.key).catch(()=>{});return;
      }
      if((data.codec??'h264')!==(profile==='ultra'?'hevc':'h264')||
         data.diagnostic!==(access==='test')||!data.resize||data.resize.revision!==0||
         data.resize.width!==requested.width||data.resize.height!==requested.height)throw 'screen-protocol';
      setInfo(data);
      if(!data.diagnostic)setMonitors(data.screens);
      const target=canvas.current;
      call.sizes=followWindow(area,change=>{
        if(current.current!==call)return;
        // The Mac releases held keys before moving the desktop. Discard old
        // coordinates on this side until the matching image has been drawn.
        call.inputs?.dispose();
        call.inputs=undefined;
        setResizing(true);
        void ask('screen_resize',{...call.key,...change}).catch(fail);
      },()=>fail('screen-timeout'));
      call.end=play(call.key,data,target,picture=>{
        if(current.current!==call)return;
        call.sizes?.decoded(picture);
        setInfo(picture);setResizing(false);setFirst(true);
        if(access==='control'){
          call.inputs=control(target,call.key,()=>ctrl.current,()=>layout.current,()=>stop(),fail,
            picture.resize?.revision,crop.current.bounds);
          if(picture.resize?.revision===0)target.focus({preventScroll:true});
        }
      },setRate,fail);
    }catch(e){fail(e)}
  };

  const reveal=useCallback(()=>{
    setShowBar(true);clearTimeout(time.current);
    time.current=window.setTimeout(()=>setShowBar(false),2200);
  },[]);
  useEffect(()=>{
    // WebView2 fullscreen and the native HWND have independent lifetimes.
    // Serialize entry/exit so a rapid stop cannot leave the app fullscreen.
    let owns=false;
    let queue=Promise.resolve();
    const native=(on:boolean)=>{
      if(!isTauri)return;
      queue=queue.then(async()=>{
        const win=getCurrentWindow();
        if(on&&!owns&&!(await win.isFullscreen())){await win.setFullscreen(true);owns=true}
        else if(!on&&owns){await win.setFullscreen(false);owns=false}
      }).catch(()=>{if(active.current&&on)setNotice('fullscreen')});
    };
    const update=()=>{
      const on=!!session.current&&document.fullscreenElement===session.current;
      setFull(on);native(on);
      reveal();
    };
    const shortcut=(e:KeyboardEvent)=>{
      if(!current.current)return;
      if(e.ctrlKey&&e.altKey&&e.code==='End'){e.preventDefault();e.stopPropagation();stop()}
      if(e.key==='Escape'&&session.current&&document.fullscreenElement===session.current){
        e.preventDefault();e.stopPropagation();current.current.inputs?.release();
        void document.exitFullscreen().catch(()=>{});
      }
    };
    window.addEventListener('keydown',shortcut,true);
    document.addEventListener('fullscreenchange',update);
    return ()=>{
      window.removeEventListener('keydown',shortcut,true);
      document.removeEventListener('fullscreenchange',update);
      native(false);
    };
  },[reveal,stop]);
  const expand=()=>{
    if(full)void document.exitFullscreen().catch(()=>{});
    else if(session.current)void session.current.requestFullscreen({navigationUI:'hide'}).catch(()=>setNotice('fullscreen'));
    canvas.current?.focus({preventScroll:true});
  };
  useLayoutEffect(()=>{
    const area=viewport.current,target=canvas.current;
    if(!info||!area||!target)return;
    const unbind=crop.current.bind(target);
    const resized=()=>{
      const {width:w,height:h}=info;
      if(zoom<0){
        target.style.width='100%';target.style.height='100%';
        // Even NV12 dimensions can miss the viewport by a pixel. Use every
        // source pixel when the only difference is encoder rounding.
        const {width,height}=area.getBoundingClientRect();
        const error=Math.abs(w*height-h*width)/Math.max(width,height,1);
        target.style.objectFit=error<=2?'fill':'cover';
      }else{
        const scale=zoom?zoom/(window.devicePixelRatio||1):Math.min(area.clientWidth/w,area.clientHeight/h);
        target.style.objectFit='fill';
        target.style.width=w*scale+'px';target.style.height=h*scale+'px';
      }
    };
    const observer=new ResizeObserver(resized);
    observer.observe(area);resized();
    area.scrollLeft=(area.scrollWidth-area.clientWidth)/2;
    area.scrollTop=(area.scrollHeight-area.clientHeight)/2;
    return ()=>{observer.disconnect();unbind()};
  },[info,zoom,full]);

  const choose=(value:Quality)=>{
    if(value!==profile&&['screen-update','screen-decoder','screen-hevc','screen-encoder'].includes(error))setError('');
    setProfile(value);save('profile',value);
  };
  const pairing=local&&!paired;
  const locked=!local||!paired;
  const unit=t('i/s','fps');
  const profiles=[
    {key:'ultra',name:'Ultra',target:t('Jusqu’à 120 i/s','Up to 120 fps'),detail:t('HEVC · Débit adaptatif','HEVC · Adaptive bitrate')},
    {key:'rapid',name:t('Réactif','Responsive'),target:t('Jusqu’à 120 i/s','Up to 120 fps'),detail:t('Pour travailler','For work')},
    {key:'quality',name:t('Haute qualité','High quality'),target:'60 '+unit,detail:t('Détails fins','Fine detail')},
    {key:'fluid',name:t('Fluide','Smooth'),target:'60 '+unit,detail:t('Débit réduit','Less bandwidth')},
  ] as const;
  const macLimit=(profile==='rapid'||profile==='ultra')&&info?.fps===60
    ?info.sourceHz?t(`Écran du Mac à ${info.sourceHz} Hz`,`Mac display at ${info.sourceHz} Hz`):t('Limite du Mac','Mac limit')
    :'';
  const atMac=t('Sur le Mac','On the Mac');
  const tip=t('Clique dans l’image pour utiliser le clavier. Ctrl + Alt + Fin arrête le partage.','Click the picture to use the keyboard. Ctrl + Alt + End stops sharing.');
  return <>
    {!mode&&<div className="ds-start">
      <article className="ds-card rm-box">
        <div className="ds-art">
          <img alt="" src={scene} draggable={false}/>
          <small className="ds-link-state"><i/>{local?t('SSH local','Local SSH'):'WireGuard'} · {paired?t('PC associé','Paired PC'):t('Session ouverte','Signed in')}</small>
        </div>
        <div className="ds-config">
          <div className="ds-title"><h2>Dendro Écran</h2>
            <button type="button" className="rm-link ds-help" onClick={()=>help.current?.showModal()}>{t('Première utilisation','First use')}</button>
          </div>
          <p>{t('Affiche le bureau du Mac mini sur ce PC. Le Mac indique le partage et permet de l’arrêter à tout moment.','View the Mac mini desktop on this PC. Sharing stays visible on the Mac and can be stopped there at any time.')}</p>
          {locked?<div className="ds-needed">
            <IconScreen size={22}/>
            <div><h3>{pairing?t('Associer ce PC','Pair this PC'):t('Connexion locale requise','Local connection required')}</h3>
            <p>{pairing?t('Active la connexion en un clic pour autoriser ce PC à démarrer le partage.','Enable one-click access to allow this PC to start sharing.'):
                t('Déconnecte le Mac, puis choisis SSH local avec ce PC associé. Le partage d’écran est réservé au réseau local.','Disconnect and choose Local SSH with this paired PC. Screen sharing is limited to the local network.')}</p>
            {pairing&&<button className="rm-btn primary" type="button" onClick={settings}>{t('Réglages de connexion','Connection settings')}<IconArrowRight/></button>}</div>
          </div>:<>
            <div className="ds-profiles" role="group" aria-label={t('Profil vidéo','Video profile')}>
              {profiles.map(({key,name,target,detail})=><button type="button" aria-pressed={profile===key} data-profile={key} key={key} onClick={()=>choose(key)}>
                <span>{name}{profile===key&&<IconCheck/>}</span>
                <small>{target}<span>{detail}</span></small>
              </button>)}
            </div>
            {profile==='ultra'&&<small className="ds-rapid-tip">
              {t('Jusqu’à 5 120 × 1 440 en plein écran au format 32:9. Le débit suit la connexion. Ethernet est conseillé pour une cadence régulière.','Up to 5120 × 1440 at 32:9 in fullscreen. Bitrate follows the connection. Ethernet is recommended for steady frame delivery.')}
            </small>}
            {profile==='rapid'&&<small className="ds-rapid-tip">
              {!readOnly&&t('Le pointeur du PC se déplace sans attendre la vidéo. ','The PC pointer moves without waiting for video. ')}
              {t('Si l’écran du Mac est réglé à moins de 120 Hz, Dendro vise 60 i/s.','If the Mac display is set below 120 Hz, Dendro targets 60 fps.')}
            </small>}
            <div className="ds-fit">
              <div role="group" aria-label={t('Adaptation à la fenêtre','Window sizing')}>
                <button type="button" data-fit="desktop" aria-pressed={selected==='desktop'} disabled={readOnly}
                  onClick={()=>{setFit('desktop');save('fit','desktop')}}><IconScreen size={15}/>{t('Bureau adaptatif','Adaptive desktop')}</button>
                <button type="button" data-fit="stream" aria-pressed={selected==='stream'}
                  onClick={()=>{setFit('stream');save('fit','stream')}}><IconExpand size={15}/>{t('Flux adaptatif','Adaptive stream')}</button>
              </div>
              <small>{readOnly?t('En lecture seule, seul le flux vidéo s’adapte à la fenêtre.','In view only, only the video stream adapts to the window.'):
                selected==='desktop'?t('Le bureau du Mac suit la fenêtre. Les fenêtres du Mac peuvent bouger. La résolution initiale revient à l’arrêt.','The Mac desktop follows this window. Mac windows may move. The original resolution returns when sharing ends.'):
                t('Le Mac garde sa résolution. L’image remplit la fenêtre. Approche le pointeur des bords pour voir la suite.','The Mac keeps its resolution. Video fills the window. Move the pointer to an edge to pan.')}</small>
            </div>
            {monitors.length>1&&<label className="ds-monitors">{t('Écran du Mac','Mac display')}
              <select value={display} onChange={e=>setDisplay(Number(e.target.value))}>
                <option value="0">{t('Principal','Main')}</option>
                {monitors.map((s,i)=><option value={s.id} key={s.id}>{i+1} · {s.width} × {s.height}</option>)}
              </select>
            </label>}
            <label className="rm-check ds-control">
              <input type="checkbox" checked={!readOnly} onChange={e=>{setReadOnly(!e.target.checked);save('view',e.target.checked?'0':'1')}}/>
              {t('Contrôler la souris et le clavier','Control mouse and keyboard')}
            </label>
            <div className="ds-buttons">
              <button type="button" disabled={closing} className="rm-btn primary ds-begin" onClick={()=>void start(readOnly?'view':'control')}>
                <IconPlay/>{readOnly?t('Voir l’écran','View screen'):t('Contrôler le Mac','Control Mac')}
              </button>
              <button type="button" disabled={closing} className="rm-btn ds-test" onClick={()=>void start('test')}>{t('Tester la vidéo','Test stream')}</button>
            </div>
            <small>{t('Le test utilise une mire animée sans afficher ton bureau.','The test uses a moving pattern without showing your desktop.')}</small>
          </>}
          {error&&<div role="alert" className="rm-error"><IconWarning/>{fault(t,error)}</div>}
          {notice==='mac'&&<p role="status">{t('Partage arrêté sur le Mac.','Sharing stopped on the Mac.')}</p>}
          {notice==='tested'&&<p role="status">{t('Test de 90 secondes terminé.','90-second test complete.')}</p>}
        </div>
      </article>
    </div>}
    <div ref={session} className="ds-session" hidden={!mode} data-tools={!full||showBar} data-ready={first} data-resizing={resizing} data-revision={info?.resize?.revision} data-fit={info?.resize?.kind}
      onPointerMove={e=>{if(full&&e.clientY<65)reveal()}}>
      <div className="ds-viewport" ref={viewport} data-native={zoom>0}>
        <canvas ref={canvas} width="1" height="1" tabIndex={mode==='control'?0:-1}
          aria-label={mode==='test'?t('Mire vidéo','Test pattern'):t('Écran du Mac','Mac display')}
          data-input={first&&!resizing&&mode==='control'} data-local-cursor={mode==='control'&&!!info?.localCursor}
          onFocus={()=>setFocused(true)} onBlur={()=>setFocused(false)}/>
      </div>
      {!first&&<div className="ds-loading" role="status"><BusyCube/>{t('Ouverture du flux…','Opening video…')}</div>}
      {resizing&&<div className="ds-changing" role="status">{t('Adaptation en cours…','Resizing…')}</div>}
      <div className="ds-tools" onPointerEnter={reveal}>
        <div className="ds-active">
          <div className="ds-summary">
            <i/>{mode==='test'?t('Mire vidéo','Test pattern'):mode==='view'?t('Lecture seule','View only'):t('Contrôle','Control')}
            {info&&<small>{info.width} × {info.height}</small>}
            {info?.codec==='hevc'&&<small className="ds-ultra">Ultra · HEVC</small>}
            {info?.localCursor&&<small>{t('Pointeur local','Local pointer')}</small>}
          </div>
          {info&&<small className="ds-rates" title={t('Le PC décode uniquement les images envoyées par le Mac. La cadence baisse si le bureau reste immobile.','The PC decodes only the frames sent by the Mac. The rate drops when the desktop is still.')}>
            <span className="ds-target">{t('Cible','Target')} {info.fps} {unit}{macLimit&&' · '+macLimit}</span>
            {rate&&<span className="ds-fps">{rate.fps} {t('i/s décodées','fps decoded')}</span>}
            {rate&&<span className="ds-bitrate">{rate.mbps} Mb/s</span>}
          </small>}
        </div>
        {mode==='control'&&first&&<>
          <label className="rm-check ds-cmd" title={t('Associe Ctrl gauche à Commande. Ctrl droit reste Contrôle.','Map left Ctrl to Command. Right Ctrl stays Control.')}>
            <input type="checkbox" checked={mapCtrl} onChange={e=>{
              ctrl.current=e.target.checked;setMapCtrl(ctrl.current);save('command',ctrl.current?'1':'0');
              canvas.current?.focus({preventScroll:true});
            }}/>Ctrl → ⌘
          </label>
          <select className="ds-keys" disabled={resizing} aria-label={t('Raccourcis Mac','Mac shortcuts')} value="" onChange={e=>{
            if(e.target.value==='layout'){
              current.current?.inputs?.release();
              layout.current=!layout.current;
              setPhysical(layout.current);save('layout',layout.current?'mac':'windows');
              canvas.current?.focus({preventScroll:true});
            }else if(e.target.value)current.current?.inputs?.chord(e.target.value.split(',').map(Number))
          }}>
            <option value="">{t('Touches','Keys')}</option>
            <option value="55,48">⌘ Tab</option>
            <option value="55,49">⌘ {t('Espace','Space')}</option>
            <option value="59,126">Mission Control</option>
            <option value="55,58,53">⌘ ⌥ {t('Échap','Esc')}</option>
            <option value="53">{t('Échap','Esc')}</option>
            <optgroup label={t('Disposition','Layout')}>
              <option value="layout">{physical?t('Utiliser le clavier Windows','Use Windows layout'):t('Utiliser le clavier du Mac','Use Mac layout')}</option>
            </optgroup>
          </select>
        </>}
        {info&&<select className="ds-scale" aria-label="Zoom" value={zoom} onChange={e=>setZoom(Number(e.target.value))}>
          <option value={-1}>{t('Remplir','Fill')}</option>
          <option value={0}>{t('Tout voir','Fit all')}</option>
          <option value={1}>100 %</option><option value={1.5}>150 %</option><option value={2}>200 %</option>
        </select>}
        {first&&<button type="button" className="rm-icon ds-full" onClick={expand} title={full?t('Quitter le plein écran','Exit fullscreen'):t('Plein écran','Fullscreen')} aria-label={full?t('Quitter le plein écran','Exit fullscreen'):t('Plein écran','Fullscreen')}>
          <svg width="17" height="17" viewBox="0 0 16 16" stroke="currentColor" fill="none" strokeWidth="1.4"><path d={full?'M6 1v5H1m9-5v5h5m-9 9v-5H1m9 5v-5h5':'M1 6V1h5m4 0h5v5m0 4v5h-5m-4 0H1v-5'}/></svg>
        </button>}
        <button type="button" className="rm-btn danger ds-stop" title={t('Ctrl + Alt + Fin','Ctrl + Alt + End')} onClick={()=>stop()}><IconStop/>{t('Arrêter','Stop')}</button>
      </div>
      {!full&&<footer>
        {notice==='fullscreen'?t('Le plein écran est indisponible dans cette fenêtre.','Fullscreen is unavailable in this window.'):
          mode==='test'?t('Mire synthétique · Le bureau du Mac reste privé. Le test s’arrête après 90 secondes.','Synthetic chart · Your Mac desktop stays private. The test stops after 90 seconds.'):
          selected==='desktop'&&info?.resize?.kind==='stream'?t('Bureau adaptatif indisponible sur cet écran · Flux adaptatif actif.','Adaptive desktop unavailable on this display · Adaptive stream active.'):
          selected==='desktop'&&info?.resize?.kind==='physical'?t('Résolution compatible du Mac · Choisis « Tout voir » pour afficher tous les bords.','Compatible Mac resolution · Choose Fit all to see every edge.'):
          mode==='control'?focused?<>{physical?t('Clavier du Mac','Mac layout'):t('Clavier Windows','Windows layout')}{t(' actif · Ctrl + Alt + Fin pour arrêter le partage.',' active · Ctrl + Alt + End stops sharing.')}</>:tip:
          t('Lecture seule · La souris et le clavier restent sur ce PC.','View only · Mouse and keyboard stay on this PC.')}
      </footer>}
    </div>
    <dialog ref={help} className="rm-modal ds-help-box">
      <header><h2>{atMac}</h2><button className="rm-icon" aria-label={t('Fermer','Close')} onClick={()=>help.current?.close()}><IconClose/></button></header>
      <ol>
        <li>{t('Dans le Finder, appuie sur ⇧ ⌘ G, saisis ~/Applications puis ouvre Dendro Écran.','In Finder press ⇧ ⌘ G, enter ~/Applications and open Dendro Écran.')}</li>
        <li>{t('Autorise l’enregistrement de l’écran. Pour piloter la souris et le clavier, autorise aussi l’accessibilité.','Allow Screen Recording. To use the mouse and keyboard, also allow Accessibility.')}</li>
        <li>{t('Ferme la fenêtre sur le Mac. Ici, choisis ton profil et lance le partage.','Close the window on the Mac. Choose your profile here and start sharing.')}</li>
      </ol>
      <p>{t('Ultra conserve les détails jusqu’à 5 120 × 1 440 en 32:9 ou 3 840 × 2 160 en 16:9. Le Mac encode en HEVC et adapte le débit à la liaison. Réactif utilise le H.264 et limite la définition à 3 840 × 1 080 en 32:9 ou 2 560 × 1 440 en 16:9.','Ultra preserves detail up to 5120 × 1440 at 32:9 or 3840 × 2160 at 16:9. The Mac encodes in HEVC and adapts bitrate to the connection. Responsive uses H.264 and limits resolution to 3840 × 1080 at 32:9 or 2560 × 1440 at 16:9.')}</p>
      <p>{t('Ultra et Réactif visent 120 i/s avec le pointeur local en mode contrôle. Règle les deux écrans à 120 Hz ou plus. Si l’écran du Mac est réglé à moins de 120 Hz, la cible passe à 60 i/s.','Ultra and Responsive target 120 fps with a local pointer in control mode. Set both displays to 120 Hz or higher. A Mac display set below 120 Hz brings the target down to 60 fps.')}</p>
      <p>{t('Fluide et Haute qualité visent 60 i/s. Fluide utilise moins de débit. Haute qualité conserve davantage de détails, jusqu’à 5 120 × 1 440 en 32:9 ou 3 840 × 2 160 en 16:9 selon l’écran du Mac.','Smooth and High quality target 60 fps. Smooth uses less bandwidth. High quality preserves more detail, up to 5120 × 1440 at 32:9 or 3840 × 2160 at 16:9 depending on the Mac display.')}</p>
      <p>{t('La cible indique la cadence demandée au Mac. Le compteur affiche les images réellement décodées par le PC. Il peut descendre à zéro sur un bureau immobile.','The target is the frame rate requested from the Mac. The counter shows actual frames decoded by the PC. It can drop to zero when the desktop is still.')}</p>
      <p>{t('Bureau adaptatif crée un écran temporaire sur le Mac et affiche ce même bureau sur son moniteur. Dendro attend une courte pause après le redimensionnement. Si macOS ne permet pas la taille exacte, Dendro choisit une résolution compatible ou adapte seulement la vidéo.','Adaptive desktop creates a temporary display on the Mac and mirrors it to its monitor. Dendro waits for a short pause after resizing. If macOS cannot match the exact size, Dendro uses a compatible resolution or adapts only the video.')}</p>
      <p>{t('Flux adaptatif conserve le bureau d’origine. Remplir recadre l’image sans la déformer. Déplace le pointeur vers un bord pour faire défiler l’image ou choisis Tout voir pour retrouver le bureau entier.','Adaptive stream keeps the original desktop. Fill crops the picture without stretching it. Move the pointer to an edge to pan or choose Fit all to see the entire desktop.')}</p>
      <p>{t('Pour quitter le plein écran, appuie sur Échap. Pour arrêter le partage, utilise Arrêter ou ferme cet onglet.','Press Esc to exit fullscreen. To stop sharing, choose Stop or leave this tab.')}</p>
      <div className="rm-actions"><button className="rm-btn primary" onClick={()=>help.current?.close()}>{t('Compris','Got it')}</button></div>
    </dialog>
  </>
}
