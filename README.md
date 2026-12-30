# Accès distant · Dendro App

Ouvre le terminal de ton Mac, transfère des fichiers et suis ses performances en SSH local ou via WireGuard.

## Ajouter l’onglet

Dans une édition modulaire de **Dendro App** sous Windows, ouvre **Modules**, colle le lien ci-dessous et clique sur **Ajouter**. Valide la sélection et relance l’application si elle te le propose.

```text
https://github.com/Valeence/Dendro-Acces-Distant
```

Le dépôt est privé. Pour télécharger depuis GitHub, connecte [GitHub CLI](https://cli.github.com/) avec `gh auth login` sur ce PC avec un compte qui peut lire le dépôt. Dendro vérifie la signature du fichier `dendro-remote-win-x64.dmod` qui correspond exactement au lanceur installé. Les sources Git ne sont jamais exécutées lors de l’ajout.

## Développer

Les vues React et le terminal se trouvent dans `src/`. Les commandes sont déclarées dans `commands.rs` et leurs implémentations dans `native/remote/`. Le transport Windows se trouve dans `wireguard/`. Le [compagnon Dendro Écran pour macOS](macos/DendroScreen/README.md) se compile séparément sur le Mac. L’ajout de l’onglet ne lance aucune connexion.

Le manifeste [dendro.module.json](dendro.module.json) indique l’identité, la version et les libellés de cet onglet. Le code est versionné ici. La compilation des bibliothèques et du lanceur partage les types Rust du [socle](https://github.com/Valeence/Dendro-App/tree/modules-github), avec la même chaîne de compilation et les mêmes dépendances.

1. Clone la branche `modules-github` du socle et exécute `npm ci` puis `npm run modules:sync` à sa racine.
2. Dans `extensions/remote`, crée une branche de travail. Ce répertoire est un dépôt Git distinct.
3. Depuis la racine du socle, exécute `npm run build:unsigned` sous Windows x64, puis essaie le module dans `artifacts/development/DendroApp.exe`.
4. Pour une nouvelle édition, publie le commit de ce module et actualise son entrée dans `modules/sources.lock.json` du socle. Suis le [guide des modules](https://github.com/Valeence/Dendro-App/blob/modules-github/docs/Modules.md) pour les tests et la publication des paquets compatibles.
