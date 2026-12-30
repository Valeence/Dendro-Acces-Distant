import {invoke, isTauri} from '@dendro/lib/native';
export type Translate=(fr:string,en:string)=>string;
export type Mode='wireguard'|'local';
export const modeLabel=(t:Translate,mode?:Mode)=>mode==='local'?t('SSH local','Local SSH'):'WireGuard';
export type Profile={mode?:Mode;endpoint:string;peer:string;address:string;target:string;user:string;port:number};
export type Settings={mode:Mode;public:string|null;profile:Profile|null;online:number|null;quick:boolean;name:string|null};
export type Proof={known:boolean;algorithm:string;fingerprint:string;millis:number};
export type Info={os:string;name:string;model:string;chip:string;uptime:number|null;cores:number|null;cpu:number|null;ram:number|null;used:number|null;memory:{apps:number;wired:number;compressed:number;cached:number|null}|null;disk:number|null;free:number|null;processes:number|null;latency:number};
export type Item={name:string;kind:'folder'|'file'|'link'|'other';size:number|null;modified:number|null};
export type Listing={home:string;directory:string;entries:Item[];skipped:number};
export type Progress={name:string;done:number;total:number};
export const initial: Profile={endpoint:'',peer:'',address:'',target:'',user:'',port:22};
export const ask=<T>(verb:string,args?:Record<string,unknown>):Promise<T> => {
  if(isTauri) return invoke<T>('remote_'+verb,args);
  // A separate browser-only fixture is used for offline screenshots. Tauri
  // always calls the real backend, even with preview query parameters.
  return import('./preview').then(({fixture})=>fixture(verb,args) as Promise<T>);
};
export function message(t:Translate,problem:unknown):string {
  const cases:Record<string,[string,string]>={
    module:['Module indisponible. Relance Dendro pour le réparer.','Module unavailable. Restart Dendro to repair it.'],
    identity:['La clé de ce PC est illisible. Ouvre ta session Windows habituelle.','Cannot read the PC key. Use your usual Windows account.'],
    lan:['Utilise l’IPv4 privée du Mac sur le même réseau Wi-Fi ou Ethernet, ou son nom en .local. Vérifie le port SSH.','Enter the Mac’s private IPv4 address on the same Wi-Fi or Ethernet network, or its .local name. Check the SSH port.'],
    'lan-name':['Impossible d’identifier ce Mac sur le réseau local. Essaie son adresse IPv4.','Cannot identify this Mac on the local network. Try its IPv4 address.'],
    'lan-offline':['Le Mac ne répond pas en SSH local. Vérifie son adresse, le port et « Session à distance » sur le Mac.','No response over local SSH. Check the address, port and Remote Login on the Mac.'],
    'wake-setup':['Connecte-toi une première fois en SSH local avec le Mac allumé pour que Dendro mémorise son adresse réseau.','Sign in once over local SSH while the Mac is awake so Dendro can remember its network address.'],
    'wake-lan':['Rejoins le même réseau local que le Mac pour envoyer le signal de réveil.','Join the Mac’s local network to send the wake signal.'],
    'wake-timeout':['Signal envoyé, mais le Mac ne répond pas. Vérifie la réactivation pour accès réseau et la connexion Ethernet. Un Mac éteint ne reçoit pas ce signal.','Signal sent, but the Mac did not respond. Check Wake for network access and Ethernet. A shut-down Mac cannot receive this signal.'],
    'power-date':['Choisis une heure dans au moins une minute, dans les 366 prochains jours.','Choose a time at least a minute from now and within the next 366 days.'],
    'power-denied':['Le Mac a refusé la commande. Vérifie le mot de passe et les droits administrateur du compte.','The Mac refused the command. Check the account password and administrator privileges.'],
    'power-unknown':['Le Mac n’a pas confirmé la commande. Vérifie son état avant de réessayer.','The Mac did not confirm the command. Check its state before trying again.'],
    source:['L’adresse locale de ce PC a changé. Connecte-toi manuellement pour réautoriser sa clé.','This PC’s local address changed. Sign in manually to authorize its key again.'],
    address:['Indique deux adresses privées différentes du même type et un port SSH valide.','Enter two different private IPs of the same family and a valid SSH port.'],
    user:['Indique le nom court de ton compte Mac, sans espace.','Enter your short Mac account name, without spaces.'],
    peer:['Vérifie la clé publique du serveur WireGuard. Elle doit être différente de celle du PC.','Check the WireGuard server public key. It must differ from the PC key.'],
    endpoint:['Vérifie le nom du serveur et son port UDP, par exemple vpn.example.org:51820.','Check the server name and UDP port, for example vpn.example.org:51820.'],
    psk:['La clé prépartagée WireGuard est invalide. Laisse ce champ vide si ton serveur ne l’utilise pas.','Invalid WireGuard preshared key. Leave it empty if unused.'],
    unreachable:['Le Mac ne répond pas dans le tunnel. Vérifie le pair du PC, les adresses et « Session à distance » sur le Mac.','No response in the tunnel. Check the PC peer, addresses and Remote Login on the Mac.'],
    wireguard:['Le tunnel WireGuard n’a pas pu démarrer. Vérifie le profil.','Could not open the WireGuard tunnel. Check your profile.'],
    'host-key':['Le Mac ne présente pas une clé SSH prise en charge.','Unsupported SSH server key.'],
    proof:['Vérifie l’empreinte du Mac avant de te connecter.','Verify the Mac fingerprint before connecting.'],
    changed:['L’identité SSH a changé. Connexion bloquée. Vérifie la clé directement sur le Mac.','The SSH identity changed. Connection blocked. Verify the key on your Mac.'],
    ssh:['La négociation SSH a échoué. Vérifie le port et la session à distance.','SSH handshake failed. Check the port and Remote Login.'],
    'ssh-timeout':['Le Mac a mis trop de temps à répondre.','The Mac took too long to respond.'],
    secret:['Saisis ton mot de passe macOS.','Enter your macOS password.'],
    key:['Impossible de lire la clé SSH. Choisis la clé privée OpenSSH et vérifie sa phrase secrète.','Cannot read the SSH key. Pick your OpenSSH private key and check its passphrase.'],
    login:['Connexion refusée. Vérifie ton nom court, ton mot de passe ou la clé SSH autorisée.','Login denied. Check the account, password or authorized SSH key.'],
    vault:['Windows n’a pas pu ouvrir ou protéger la clé de ce compte.','Windows could not unlock or protect this account’s key.'],
    pair:['Le Mac n’a pas confirmé le changement de clé. Vérifie les droits du dossier ~/.ssh et réessaie dans les réglages.','The Mac did not confirm the key change. Check ~/.ssh permissions and retry in settings.'],
    denied:['Le Mac a refusé la clé Dendro. Connecte-toi avec ton mot de passe pour la réautoriser.','The Mac rejected the Dendro key. Sign in with your password to authorize it again.'],
    unpaired:['Active la connexion en un clic sur ce PC après avoir ouvert une session.','Enable one-click access on this PC after signing in.'],
    qr:['Aucun QR code lisible. Choisis une image PNG ou JPEG nette, jusqu’à 4 096 px et 12 Mo.','No readable QR code. Choose a clear PNG or JPEG up to 4,096 px and 12 MB.'],
    'qr-many':['Recadre l’image pour conserver un seul QR code.','Crop the image to include just one QR code.'],
    'qr-clipboard':['Copie une image du QR code dans le presse-papiers puis réessaie.','Copy the QR code image to the clipboard and try again.'],
    config:['Utilise un profil WireGuard dédié au PC, avec un seul pair et sans script.','Use a WireGuard profile for this PC with one peer and no scripts.'],
    route:['L’adresse du Mac doit faire partie des réseaux autorisés dans le profil WireGuard.','The Mac address must be in the allowed networks of this WireGuard profile.'],
    storage:['Impossible de lire ou d’enregistrer le profil local.','Cannot read or save your local profile.'],
    profile:['Vérifie les paramètres WireGuard.','Check the WireGuard settings.'],
    connected:['Déconnecte le Mac avant de changer de profil.','Disconnect before changing the profile.'],
    offline:['Connexion au Mac interrompue. Reconnecte-toi.','Mac connection lost. Please reconnect.'],
    shell:['Le Mac a refusé la session de terminal.','The Mac denied the shell session.'],
    pty:['Le Mac a refusé le terminal interactif.','The Mac denied the interactive terminal.'],
    tabs:['Quatre terminaux sont déjà ouverts.','Four terminals are already open.'],
    closed:['Session de terminal terminée.','Terminal session ended.'],
    metrics:['Les mesures du Mac sont indisponibles. Le terminal et les fichiers restent accessibles.','Mac metrics unavailable. You can still use the terminal and files.'],
    macos:['Le suivi nécessite macOS et ses outils système.','Monitoring requires macOS and its system tools.'],
    busy:['Une opération est déjà en cours.','An operation is already in progress.'],
    updating:['Une mise à jour s’installe. Attends la relance de Dendro App.','An update is being installed. Wait for Dendro App to restart.'],
    sftp:['Opération SFTP refusée ou indisponible. Vérifie l’accès au dossier.','SFTP operation denied or unavailable. Check access to this folder.'],
    missing:['Cet élément n’existe plus. Actualise le dossier.','The item no longer exists. Refresh the folder.'],
    filename:['Choisis un nom valide, sans barre oblique.','Choose a valid name without a slash.'],
    path:['Indique un chemin absolu sur le Mac, sans « .. ».','Enter an absolute path on the Mac without “..”.'],
    kind:['Le transfert est limité aux fichiers ordinaires.','Only regular files can be transferred.'],
    permission:['macOS a refusé l’accès à cet élément.','macOS denied access to this item.'],
    exists:['Cet élément existe déjà. Choisis un autre nom pour conserver les deux.','Already exists. Choose a different name to keep both.'],
    'not-empty':['Impossible de supprimer le dossier. Vérifie qu’il est vide et accessible.','Cannot delete this folder. Make sure it is empty and accessible.'],
    transfer:['Transfert interrompu. Vérifie la connexion et l’espace disponible.','Transfer interrupted. Check the connection and available space.'],
    local:['Accès au fichier Windows impossible.','Cannot access the Windows file.'],
    size:['La taille du fichier a changé pendant le transfert.','The file size changed during transfer.'],
    cancelled:['Opération annulée.','Operation cancelled.'],
    clipboard:['Copie le texte sélectionné avec Ctrl+C.','Copy the selected text with Ctrl+C.'],
    preview:['Action disponible dans l’application Windows.','This action is available in the Windows app.'],
  };
  return t(...(cases[String(problem)] ?? ['Opération impossible. Vérifie ta connexion.','Could not complete the operation. Check your connection.']));
}
export function bytes(size:number|null,t:Translate,precision=1,base:1000|1024=1024) {
  if(size===null)return '—';
  let unit=0;
  while(size>=base&&unit<4){size/=base;unit++}
  return size.toLocaleString(t('fr-FR','en-US'),{maximumFractionDigits:precision})+' '+t('o Ko Mo Go To','B KB MB GB TB').split(' ')[unit];
}
