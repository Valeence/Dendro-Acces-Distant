# Dendro Écran pour macOS

Le composant de Dendro App 1.17.0 fonctionne dans la session graphique de l’utilisateur du Mac mini. Le côté Windows propose les profils **Ultra**, **Réactif**, **Fluide** et **Haute qualité**, un mode lecture seule et une mire de diagnostic. Le [guide d’utilisation](https://github.com/Valeence/Dendro-App/blob/modules-github/docs/Acces-distant.md#piloter-le-mac-avec-dendro-écran) décrit l’association et le premier démarrage.

Mets les deux appareils à jour pour utiliser **Bureau adaptatif** et **Flux adaptatif**. Le PC envoie la taille de la zone vidéo en pixels physiques et regroupe les changements pendant 300 ms. La demande signée lie le mode de présentation au profil, à l’accès et au moniteur. Les changements de taille suivants gardent ces choix et utilisent des numéros consécutifs sur le même canal SSH. Chaque changement commence un nouveau flux HEVC ou H.264 par une image complète. Le PC garde la dernière image et suspend les entrées pendant la transition.

[DesktopFit](Sources/DesktopFit.swift) utilise en contrôle sur un moniteur unique les classes facultatives et non documentées de CoreGraphics, résolues dans [VirtualDisplay](Sources/VirtualDisplay.m). Le moniteur physique recopie le bureau virtuel. La configuration reste temporaire et Dendro rétablit le mode d’origine à l’arrêt. En cas d’indisponibilité, Dendro cherche une résolution compatible du moniteur ou adapte uniquement la vidéo. Le bureau virtuel vise au moins 800 × 500, au maximum 5 120 pixels sur le grand côté, 2 160 sur le petit et 8 294 400 pixels au total. Les formats très étroits et les limites du codec peuvent entraîner un recadrage. Le mode **Flux adaptatif**, obligatoire en lecture seule, ne reconfigure aucun moniteur. La mire ne touche jamais aux écrans.

**Réactif** privilégie la cadence. Ce profil vise 120 i/s à la même définition maximale que **Fluide** et revient à 60 i/s quand macOS annonce une fréquence inférieure à 120 Hz. Avec le contrôle activé, la capture omet le pointeur et Windows affiche le sien. Les valeurs de cadence de capture, d’encodage et de diagnostic viennent de `Picture.fps`. Les débits moyens visés atteignent 34 Mbit/s pour **Fluide** et 60 Mbit/s pour **Haute qualité** ou **Réactif** à 120 i/s. Pour les flux supérieurs à 34 Mbit/s, le composant demande aussi à [VideoToolbox](https://developer.apple.com/documentation/videotoolbox/kvtcompressionpropertykey_dataratelimits) de viser un maximum de 72 Mbit/s sur 200 ms. L’encodeur peut dépasser cette valeur, notamment sur des images très bruitées.

## Compiler sur le Mac

Le projet cible les Mac Apple Silicon sous macOS 14 ou ultérieur. Il utilise Swift et les frameworks du système. La compilation nécessite les outils de développement d’Apple, un SDK macOS récent et une identité **Apple Development** valide dans le trousseau du compte. Pour une première installation, exécute ces commandes dans Terminal sur le Mac depuis la racine du dépôt. Si tu as déjà installé une version à signature ad hoc, suis la [procédure de migration](#migrer-depuis-une-signature-ad-hoc).

```sh
cd macos/DendroScreen
sh test.sh
sh build.sh --init-signing
sh install.sh
```

Si tu copies uniquement le dossier `DendroScreen` sur le Mac, ajoute le fichier `src-tauri/icons/icon.icns` à côté de `build.sh` sous le nom `Icon.icns`. Cette signature Apple Development sert à l’installation locale. Le paquet n’est pas notarié pour la diffusion publique.

Le script d’installation copie l’app dans `~/Applications/Dendro Ecran.app`. Le nom affiché est **Dendro Écran**. Le chemin du paquet sert au démarrage depuis Windows. L’installation ne modifie ni les droits de confidentialité, ni la configuration SSH, ni le démarrage du Mac.

### Conserver les autorisations

Lors de la première compilation, `--init-signing` mémorise uniquement les identifiants publics de l’équipe Apple et du développeur dans `~/Library/Application Support/Dendro/Signature/apple-development-v1`. La clé privée reste dans le trousseau. Si plusieurs identités conviennent, indique l’empreinte de celle à utiliser via `DENDRO_SCREEN_IDENTITY` parmi les résultats de `security find-identity -v -p codesigning`. Le choix d’une empreinte ne peut pas changer le compte enregistré.

[signing.sh](signing.sh) vérifie que macOS reconnaît l’app par son identifiant `fr.dendro.screen`, son certificat de développement Mac délivré par Apple, son équipe et le compte du développeur. La [règle d’identité de l’app](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements/) reste la même lorsque le code change. Pour renouveler le certificat, garde le même compte et la même équipe. Une identité absente ou incompatible bloque la compilation et une règle différente bloque l’installation.

### Mettre à jour

Dans `macos/DendroScreen`, exécute `sh test.sh` puis `sh build.sh` avec le trousseau déverrouillé. En cas d’erreur de signature depuis SSH, utilise Terminal dans la session graphique du Mac. Arrête le partage et quitte la fenêtre des autorisations. Vérifie la version installée avant de la remplacer.

```sh
app="$HOME/Applications/Dendro Ecran.app"
codesign --verify --strict --verbose=2 "$app"
codesign -d -r- "$app"
shasum -a 256 "$app/Contents/MacOS/DendroScreen"
```

Compare cette empreinte à celle de la dernière installation. Passe l’empreinte SHA-256 vérifiée comme seul argument de `sh install.sh`. Le script conserve l’ancienne application dans `Build`. Il vérifie la signature avant et après la copie. Préserve les autorisations macOS lors des mises à jour normales.

### Migrer depuis une signature ad hoc

Les anciennes versions utilisaient une identité liée à l’empreinte de chaque compilation. Vérifie la signature avec `codesign -dv "$app"` et cherche `Signature=adhoc`. Sauvegarde le paquet et contrôle son empreinte comme indiqué plus haut. Lance `sh test.sh`, puis `sh build.sh --init-signing` si l’identité n’est pas encore enregistrée. Ferme Dendro Écran et passe `--migrate-adhoc` avant l’empreinte vérifiée dans la commande `sh install.sh`. Ce mode n’accepte que la migration initiale.

Ouvre ensuite `~/Applications/Dendro Ecran.app`. macOS peut demander une nouvelle validation de l’[enregistrement de l’écran](https://support.apple.com/fr-fr/guide/mac-help/mchld6aa7d23/mac) et de l’[accessibilité](https://support.apple.com/fr-fr/guide/mac-help/mh43185/mac). Si l’ancienne entrée apparaît encore activée et que l’app refuse l’accès, retire uniquement Dendro Écran dans le réglage concerné et ajoute à nouveau le paquet installé. macOS garde la décision finale et peut afficher ses propres rappels.

## Fonctionnement

- [Transport](Sources/Transport.swift) lance l’app par les services de macOS depuis un canal de la connexion SSH locale. La communication entre les deux processus passe par une socket Unix temporaire du même compte. Le composant n’ouvre aucun port réseau. Il vérifie une preuve à usage unique avec CryptoKit et la ligne de la clé Dendro associée à l’adresse privée du PC dans `~/.ssh/authorized_keys`.
- [Host](Sources/Host.swift) limite le Mac à une session. Un indicateur flottant et le bouton dans la barre des menus permettent de l’arrêter. Les touches et boutons maintenus sont relâchés à l’arrêt. Le Mac met fin au partage après environ six secondes sans réponse du PC, au verrouillage ou en cas de changement d’écran.
- [Capture](Sources/Capture.swift) utilise [ScreenCaptureKit](https://developer.apple.com/documentation/screencapturekit/capturing-screen-content-in-macos). [Video](Sources/Video.swift) encode l’image SDR en HEVC matériel pour Ultra et en H.264 matériel pour les autres profils avec [VideoToolbox](https://developer.apple.com/documentation/videotoolbox/vtcompressionsession). En haute qualité au-delà de 34 Mbit/s, le Mac accepte jusqu’à quatre images en cours d’encodage ou de transfert, ou six si l’image dépasse 4 147 200 pixels. Si les données en attente d’acquittement représentent quatre images au débit visé, il privilégie la dernière image brute reçue. **Fluide** limite à trois le nombre d’images en cours. **Réactif** en accepte trois, ou quatre au-delà de 2 560 × 1 440 pixels à 120 i/s. À cette cadence, le budget de données en attente correspond à trois images. Chaque session commence par une image complète. Sur les flux à haut débit, l’intervalle maximal entre ces images passe à 30 secondes pour réduire les pointes de trafic. La limite de fréquence ne force pas l’envoi d’images identiques sur un bureau immobile.
- **Ultra** combine la définition de Haute qualité et la fréquence de Réactif. Il utilise un maximum de cinq images en cours. [AdaptiveBitrate](Sources/AdaptiveBitrate.swift) suit le délai des acquittements sur des fenêtres d’environ une seconde. Sous pression durable, il réduit le débit par paliers de 20 % jusqu’à 40 % du plafond initial, sans réduire la définition. Après trois fenêtres stables, il remonte par paliers de 10 % du plafond. La cible maximale atteint 60 Mbit/s sur le G9. Le lecteur vérifie la prise en charge du HEVC avant d’envoyer la demande de partage.
- À 120 i/s, la capture peut remplacer l’unique image brute en attente pendant que l’encodeur travaille. Les images déjà compressées partent dans l’ordre dès qu’elles sont prêtes. Pour les flux H.264 où VideoToolbox omet l’indication d’ordre de présentation, [OrderedH264](Sources/OrderedH264.swift) précise au décodeur qu’il peut afficher immédiatement les images produites sans réordonnancement. Le contenu des images reste intact.
- [Packing](Sources/Packing.swift) place les deux moitiés d’une image 5 120 × 1 440 dans une seule image 2 560 × 2 880 afin de rester dans les dimensions de l’encodeur. Le [lecteur Windows](../../src/remote/screenVideo.ts) les juxtapose avant la mise à l’échelle. Le flux adaptatif conserve le mode d’affichage du Mac. Le bureau adaptatif peut changer ce mode temporairement.
- [Input](Sources/Input.swift) positionne la souris dans les coordonnées de l’écran sélectionné et envoie les [événements Core Graphics](https://developer.apple.com/documentation/coregraphics/cgevent/post%28tap%3A%29) uniquement dans une session de contrôle autorisée. En lecture seule et avec la mire, le gestionnaire de saisie est absent.

## Tester sans partager le bureau

Avec deux compilations signées distinctes, lance `sh test-signing.sh "/chemin/vers/autre/Dendro Ecran.app"` après la compilation. Ce test contrôle la compatibilité dans les deux sens et simule la migration et la mise à jour dans un dossier temporaire. Il refuse aussi les paquets modifiés, les identités incorrectes et le retour à une signature ad hoc. Il n’ouvre aucune app et ne change aucun droit.

`sh test.sh` vérifie localement l’association, les modes, les limites, le transport, le format ultra-large et les entrées. Les événements de ces tests restent en mémoire. La mire de **Tester la vidéo** est calculée sur le Mac sans ouvrir le bureau et s’arrête après 90 secondes au plus.

Sur le PC, `npm test` comprend des tests WebView2 et navigateur avec une mire synthétique. Le test Rust facultatif `remote::screen::tests::synthetic_stream` nécessite un Mac déjà associé en mode local avec Dendro Écran installé. Il utilise les paramètres locaux et écrit des flux de mire dans un nouveau dossier dont le chemin est défini par `DENDRO_SCREEN_DIAGNOSTIC`. Il mesure la réception des mires 16:9 et 32:9 dans les trois profils, puis vérifie l’arrêt lors d’une interruption. La mire à 120 i/s utilise un motif défilant au format NV12 et ne dépend pas du réglage du moniteur. Le test facultatif `remote::screen::tests::synthetic_resize` utilise le dossier neuf indiqué par `DENDRO_RESIZE_DIAGNOSTIC` et vérifie six tailles successives par profil avec la mire, jusqu’au 32:9. Aucun de ces tests ne garantit le comportement du bureau réel avant l’octroi des autorisations et un essai manuel.

## Retirer le composant

Arrête le partage, quitte le panneau et retire les deux autorisations dans **Réglages Système → Confidentialité et sécurité**. Place **Dendro Écran** du dossier Applications de ton compte dans la Corbeille. Pour révoquer également la connexion SSH en un clic, retire la clé depuis les réglages de connexion de Dendro sur Windows.
