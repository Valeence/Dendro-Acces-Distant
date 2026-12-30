import { useEffect, useRef, useState, type CSSProperties } from 'react';
import { IconArrowRight, IconCheck, IconComputer, IconCube, IconFolder, IconPlay, IconRetry, IconStop, IconUndo, IconWarning } from '@dendro/components/icons';
import { BusyCube } from '@dendro/components/ui';
import { ask, message, type Translate } from './api';
import '../styles/developer.css';

export type DevStatus = {
  enabled: boolean;
  phase: 'idle' | 'fetching' | 'fetched' | 'building' | 'ready' | 'installing' | 'failed';
  step: string;
  version: string;
  sourceVersion: string | null;
  nextVersion: string | null;
  rollbackVersion: string | null;
  digest: string | null;
  files: number;
  changes: string[];
  error: string | null;
  log: string[];
  project: string;
};

type Props = {
  t: Translate;
  id: number;
  initial: DevStatus;
  active: boolean;
  blocked: boolean;
  reconnect: boolean;
  onBusy: (busy: boolean) => void;
};
type Approval = 'build' | 'install' | 'rollback';
type Action = 'fetch' | Approval;
const working = (s: DevStatus) => ['fetching', 'building', 'installing'].includes(s.phase);
function supportsDeveloper(version: string | null) {
  const [major, minor] = (version ?? '').split('.').map(Number);
  return major > 1 || (major === 1 && minor >= 21);
}

function confirmationKey(data: DevStatus, reconnect: boolean) {
  return JSON.stringify([data.phase, data.digest, data.nextVersion, data.rollbackVersion, reconnect]);
}

function Confirm({ t, action, data, reconnect, close, approve }: {
  t: Translate; action: Approval; data: DevStatus; reconnect: boolean;
  close: () => void; approve: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [trusted, setTrusted] = useState(false);
  const build = action === 'build', restore = action === 'rollback';
  const version = restore ? data.rollbackVersion : data.nextVersion;
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  return <dialog className="rm-modal rd-confirm" aria-labelledby="rd-title" ref={ref}
    onCancel={e => { e.preventDefault(); close(); }}>
    <h2 id="rd-title">{build ? t('Exécuter le code du Mac ?', 'Run code from the Mac?') :
      (restore ? t('Restaurer Dendro ', 'Restore Dendro ') : t('Installer Dendro ', 'Install Dendro ')) + version + t(' ?', '?')}</h2>
    {build ? <>
      <p>{t('Vérifie les modifications du projet. Les tests et les scripts de compilation du Mac s’exécuteront sur ce PC avec les droits de ton compte Windows.',
        'Review the project changes. Tests and build scripts from the Mac will run on this PC with your Windows account permissions.')}</p>
      <code>{data.project}{'\n'}{data.digest}</code>
      <label className="rm-check">
        <input type="checkbox" checked={trusted} onChange={e => setTrusted(e.currentTarget.checked)} />
        {t('J’ai vérifié ces modifications et je fais confiance à ce code.', 'I reviewed these changes and trust this code.')}
      </label>
    </> : <>
      <p>{restore
        ? t('La version sauvegardée remplacera la version actuelle. Le projet sur le Mac restera intact.',
          'The saved version will replace the current one. The project on the Mac will stay untouched.')
        : t('Dendro sauvegardera la version actuelle avant de la remplacer.', 'Dendro will back up the current version before replacing it.')}</p>
      <p>{t('La session SSH et les terminaux ouverts se fermeront. Le BIOS reprendra la ventilation quelques secondes pendant le redémarrage de Dendro.',
        'The SSH session and open terminals will close. The BIOS will handle cooling for a few seconds while Dendro restarts.')}</p>
      <p>{restore && !supportsDeveloper(version)
        ? t('Cette version ne propose pas le menu Développement. Après la restauration, tu devras te reconnecter au Mac manuellement.',
          'This version does not include the Development menu. After restoring, you will need to reconnect to the Mac manually.')
        : reconnect ? t('Dendro tentera de rétablir la connexion SSH. Le partage d’écran restera arrêté.',
        'Dendro will try to reconnect over SSH. Screen sharing will stay off.') : t('Tu devras te reconnecter au Mac manuellement.',
          'You will need to reconnect to the Mac manually.')}</p>
    </>}
    <div className="rm-actions">
      <button type="button" className="rm-link" onClick={close}>{t('Annuler', 'Cancel')}</button>
      <button type="button" className="rm-btn primary" disabled={build && !trusted} onClick={approve}>
        {build ? t('Compiler et tester', 'Build and test') : restore ? t('Restaurer et relancer', 'Restore and restart') : t('Installer et relancer', 'Install and restart')}
      </button>
    </div>
  </dialog>;
}

function ProjectArt() {
  return <svg className="rd-art" viewBox="0 0 280 108" fill="none" aria-hidden="true">
    <defs>
      <linearGradient id="rd-silver" x1="0%" y1="0%" x2="95%" y2="100%">
        <stop stopColor="#585f6b"/><stop offset="1" stopColor="#292d34"/>
      </linearGradient>
      <linearGradient id="rd-edge">
        <stop stopColor="#13161c"/><stop offset=".19" stopColor="#424953"/><stop offset=".9" stopColor="#363d47"/><stop offset="1" stopColor="#1f242a"/>
      </linearGradient>
    </defs>
    <g strokeLinejoin="round">
      <path d="M17 56Q17 50 27 50H90Q100 50 100 56V78Q100 85 89 85H28Q17 85 17 78Z" fill="url(#rd-edge)" stroke="#59616d"/>
      <path d="M18 54L28 30Q30 26 38 26H80Q88 26 90 30L99 54Q102 61 90 61H27Q15 61 18 54Z" fill="url(#rd-silver)" stroke="#757e89"/>
      <path d="M51 40L46 43L51 46M66 40L71 43L66 46M61 38L56 48" stroke="#b1c8eb" strokeWidth="2"/>
      <path d="M31 73h6m6 0h6" stroke="#0a0c10" strokeLinecap="round" strokeWidth="3"/>
      <circle cx="87" cy="73" r="1.5" fill="#b9ddff"/>
      <path d="M114 57H157" stroke="#5794fb" strokeWidth="1.5" strokeDasharray="3 5"/>
      <path d="M150 51L157 57L150 63" stroke="#79aeff" strokeWidth="1.5"/>
      <path d="M207 80L205 91H197Q195 91 195 94H241Q241 91 239 91H231L229 80Z" fill="url(#rd-silver)" stroke="#656d79"/>
      <rect x="171" y="21" width="94" height="60" rx="6" fill="#232730" stroke="#656d79"/>
      <rect x="175" y="25" width="86" height="49" rx="3" fill="#111a28"/>
      <path d="M186 39l5 4-5 4m9-1h9" stroke="#82b5ff" strokeWidth="1.8"/>
      <path d="M186 55h40m-40 6h25" stroke="#324665" strokeWidth="2.5"/>
      <rect x="235" y="39" width="14" height="14" rx="3" fill="#407fdd"/>
      <path d="M239 46l2 2 4-4" stroke="white" strokeWidth="1.5"/>
    </g>
  </svg>;
}

export function Developer({ t, id, initial, active, blocked, reconnect, onBusy }: Props) {
  const [data, setData] = useState(initial);
  const [log, showLog] = useState(working(initial));
  const [request, setRequest] = useState<Action | null>(null);
  const [confirm, setConfirm] = useState<{ action: Approval; key: string } | null>(null);
  const [problem, setProblem] = useState('');
  const [cancelling, setCancelling] = useState(false);
  const serial = useRef(0);
  const lock = useRef(false);
  const output = useRef<HTMLPreElement>(null);
  const busy = request !== null || working(data);
  const disabled = busy || blocked || !data.enabled;
  const ready = data.phase === 'ready' && !!data.digest && !!data.nextVersion;
  const buildable = !!data.digest && (data.phase === 'fetched' || data.phase === 'failed');
  const currentKey = confirmationKey(data, reconnect);
  const canApprove = (action: Approval) => !disabled && (action === 'build' ? buildable : action === 'install' ? ready : !!data.rollbackVersion);
  const problemText = (error: unknown) => {
    const text = error instanceof Error ? error.message : String(error);
    return /\s/.test(text) ? text : message(t, text);
  };

  useEffect(() => onBusy(busy), [busy, onBusy]);
  useEffect(() => {
    if (data.phase !== 'building') setCancelling(false);
  }, [data.phase]);
  useEffect(() => {
    if (!active || disabled || confirm?.key !== currentKey) setConfirm(null);
  }, [active, disabled, currentKey, confirm]);
  // One poll at a time. Never let a progress response replace the result of a command.
  useEffect(() => {
    if (!active && !busy) return;
    let live = true;
    let timer: number;
    const poll = async () => {
      const n = serial.current;
      try {
        const value = await ask<DevStatus>('dev_status', { id });
        if (live && n === serial.current) setData(value);
      } catch {
        // A dropped SSH session is handled by Access. The command can still finish on Windows.
      }
      if (live && busy) timer = window.setTimeout(poll, 1200);
    };
    if (busy) timer = window.setTimeout(poll, 500);
    else void poll();
    return () => { live = false; window.clearTimeout(timer); };
  }, [id, active, busy]);
  useEffect(() => {
    if (log && busy && output.current) output.current.scrollTop = output.current.scrollHeight;
  }, [log, busy, data.log.length, data.log[data.log.length - 1]]);

  const cancel = async () => {
    if (!active || cancelling || data.phase !== 'building') return;
    const n = serial.current;
    setCancelling(true);
    try {
      // The build command owns the result and releases the busy guard.
      await ask<void>('dev_cancel', { id });
    } catch (e) {
      if (n !== serial.current) return;
      setProblem(problemText(e));
      setCancelling(false);
    }
  };
  const run = async (action: Action) => {
    if (lock.current || !active || disabled) return;
    if (action !== 'fetch' && (confirm?.action !== action || confirm.key !== currentKey || !canApprove(action))) return;
    lock.current = true;
    serial.current++;
    setConfirm(null);
    setProblem('');
    setRequest(action);
    showLog(action !== 'fetch');
    try {
      const digest = data.digest ?? '';
      const rollback = action === 'rollback';
      const version = rollback ? data.rollbackVersion : data.nextVersion;
      const result = await (action === 'fetch' ? ask<DevStatus>('dev_fetch', { id }) :
        action === 'build' ? ask<DevStatus>('dev_build', { id, digest }) :
          ask<DevStatus>('dev_install', { id, digest, rollback, version, reconnect: reconnect && supportsDeveloper(version) }));
      setData(result);
      if (result.phase === 'failed') showLog(true);
    } catch (e) {
      setProblem(problemText(e));
    } finally {
      serial.current++;
      lock.current = false;
      setRequest(null);
    }
  };

  const stages = [
    { label: t('Sources du Mac', 'Mac source files'), keys: ['receive'] },
    { label: t('Préparation', 'Preparation'), keys: ['prepare', 'dependencies'] },
    { label: t('Tests', 'Tests'), keys: ['tests'] },
    { label: t('Compilation Windows', 'Windows build'), keys: ['compile'] },
    { label: t('Vérification du paquet', 'Package verification'), keys: ['verify'] },
  ];
  const step = data.phase === 'ready' ? stages.length : data.phase === 'fetched' ? 1 :
    data.phase === 'fetching' ? 0 : data.phase === 'idle' || data.phase === 'installing' ? -1 :
      stages.findIndex(stage => stage.keys.includes(data.step));
  const status = data.phase === 'ready' ? t('Prête à installer', 'Ready to install') :
    data.phase === 'idle' ? t('En attente des sources', 'Waiting for source files') :
      data.phase === 'failed' ? t('Opération interrompue', 'Operation stopped') :
        data.phase === 'fetched' ? t('Sources reçues', 'Source files received') :
          data.phase === 'installing' ? t('Redémarrage de Dendro…', 'Restarting Dendro…') :
            data.step === 'dependencies' ? t('Installation des dépendances…', 'Installing dependencies…') :
              (stages[step]?.label ?? t('Préparation', 'Preparation')) + '…';
  const error = problem || (data.error ? problemText(data.error) : '');
  const open = (action: Approval) => setConfirm({ action, key: currentKey });
  return <div className="rd" data-phase={data.phase}>
    <header className="rd-head">
      <div>
        <h2>Dendro App</h2>
        <code><IconFolder size={15}/>{data.project}</code>
      </div>
      <button type="button" className={'rm-btn rd-fetch' + (!ready && !buildable ? ' primary' : '')}
        disabled={disabled} onClick={() => void run('fetch')}>
        {request === 'fetch' || data.phase === 'fetching' ? <BusyCube/> : <IconRetry size={15}/>}
        {t('Récupérer les modifications', 'Get changes from Mac')}
      </button>
    </header>
    <section className="rd-source">
      <nav aria-label={t('Projet', 'Project')}>
        <button type="button" aria-pressed={!log} onClick={() => showLog(false)}>{t('Modifications', 'Changes')}
          {!!data.digest && <span>{data.changes.length}</span>}</button>
        <button type="button" aria-pressed={log} onClick={() => showLog(true)}>{t('Journal', 'Build log')}</button>
        {data.digest && <code title={data.digest}>{data.digest.slice(0, 10)}</code>}
      </nav>
      {log && data.log.length ? <pre ref={output} tabIndex={0} aria-label={t('Journal de compilation', 'Build log')}>{data.log.join('\n')}</pre> :
        !log && data.changes.length ? <ul className="rd-files" tabIndex={0}>{data.changes.map((entry, index) => {
          const tag = /^[+~-] /.test(entry) ? entry[0] : '';
          const label = tag === '+' ? t('Ajouté', 'Added') : tag === '-' ? t('Supprimé', 'Deleted') : t('Modifié', 'Modified');
          return <li key={index}><span data-kind={tag} title={label} aria-label={label}>{tag || '~'}</span><code>{tag ? entry.slice(2) : entry}</code></li>;
        })}</ul> : <div className="rd-blank">
          <ProjectArt/>
          <h3>{log ? t('Journal de compilation', 'Build log') : data.digest ? t('Aucune modification', 'No changes') : t('Du Mac vers ce PC', 'From Mac to PC')}</h3>
          <p>{log ? t('Les étapes de la compilation s’afficheront ici.', 'Build steps will appear here.') :
            data.digest ? t('Les fichiers reçus correspondent à la dernière copie enregistrée.', 'The source files match the last saved copy.') :
              t('Enregistre tes modifications sur le Mac, puis récupère le projet ici pour le tester sous Windows.',
                'Save your changes on the Mac, then fetch the project here to test it on Windows.')}</p>
        </div>}
      <footer>
        <span>{data.digest ? data.files + t(' fichiers reçus', ' files received') : t('Sources sur le Mac', 'Source files on Mac')}</span>
        {data.sourceVersion && <span>{t('Projet', 'Project')} <b>{data.sourceVersion}</b></span>}
      </footer>
    </section>
    <aside className="rd-install">
      <div className="rd-version">
        <h3><IconComputer size={17}/>{t('Sur ce PC', 'On this PC')}</h3>
        <div><b>{data.version}</b>{data.nextVersion && <><IconArrowRight size={17}/><b>{data.nextVersion}</b></>}</div>
      </div>
      <ol aria-label={t('Étapes de la mise à jour', 'Update steps')}>
        {stages.map(({ label }, i) => {
          const state = i < step ? 'done' : i === step && data.phase === 'failed' ? 'failed' : i === step && working(data) ? 'doing' : 'todo';
          return <li key={i} data-state={state} style={{ '--i': i } as CSSProperties}>
            <span>{state === 'done' ? <IconCheck size={13}/> : state === 'failed' ? <IconWarning size={13}/> : state === 'doing' ? <BusyCube/> : i+1}</span>{label}
          </li>;
        })}
      </ol>
      <div className="rd-controls">
        <div role="status" className="rd-status" data-ready={ready}>{status}</div>
        {data.phase === 'building' ? <button type="button" className="rm-btn rd-cancel"
          disabled={cancelling} onClick={() => void cancel()}>
          {cancelling ? <><BusyCube/>{t('Annulation en cours…', 'Cancelling…')}</> :
            <><IconStop size={13}/>{t('Annuler la compilation', 'Cancel build')}</>}
        </button> : <button type="button" className={'rm-btn rd-build' + (buildable ? ' primary' : '')}
          disabled={!canApprove('build')} onClick={() => open('build')}>
          <IconPlay size={14}/>{t('Compiler et tester', 'Build and test')}
        </button>}
        <button type="button" className={'rm-btn rd-update' + (ready ? ' primary' : '')}
          disabled={!canApprove('install')} onClick={() => open('install')}>
          <IconCube size={16}/>{t('Installer et relancer', 'Install and restart')}
        </button>
      </div>
      {data.rollbackVersion && <button type="button" className="rm-link rd-rollback" disabled={!canApprove('rollback')} onClick={() => open('rollback')}>
        <IconUndo size={15}/>{t('Restaurer la version ', 'Restore version ')}{data.rollbackVersion}
      </button>}
    </aside>
    {(blocked || error) && <div className="rm-error" role="alert"><IconWarning/>{error || t('Termine l’opération en cours avant de continuer.', 'Finish the current operation before continuing.')}</div>}
    {confirm && active && confirm.key === currentKey && canApprove(confirm.action) &&
      <Confirm t={t} action={confirm.action} data={data} reconnect={reconnect}
        close={() => setConfirm(null)} approve={() => void run(confirm.action)}/>}
  </div>;
}
