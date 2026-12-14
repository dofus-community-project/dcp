# Dofus Community Project : le logiciel

Le seul site officiel du projet est https://dofus-community-project.com. Le seul endroit où télécharger le logiciel est la page des versions de ce dépôt : https://github.com/dofus-community-project/dcp/releases. Un autre site ou un autre fichier qui porte ce nom n'est pas le nôtre.

Projet de joueurs, sans lien avec Ankama. Nous ne garantissons rien sur la position de l'éditeur : lis le code et décide.

## Ce que c'est

DCP est un site de prix de l'hôtel de vente de Dofus, tenu à jour par les joueurs. Ce logiciel Windows fait une écoute passive de quelques messages que ton jeu reçoit, partage les prix de l'HDV avec le site, et affiche les prix des autres joueurs dans une fenêtre posée par-dessus le jeu.

## Ce qui est écouté

L'écoute se fait sur le réseau de ton PC, en lecture seule, sur le port du jeu uniquement. De ce qui passe, le logiciel ne retient que les messages de cette liste. Le reste est ignoré.

Pour l'HDV (si l'affichage HDV ou le partage des prix est allumé) :

- les annonces d'un objet que tu ouvres : prix et jets ;
- son cours des ventes, la liste d'une catégorie ;
- les prix moyens du jour ;
- tes annonces et tes objets, pour comparer les tiens.

Pour la forgemagie (si l'affichage forgemagie ou le partage des résultats est allumé) :

- l'objet posé à l'atelier ;
- le résultat de chaque rune.

Pour la collecte de fond (si elle est allumée) :

- les personnages présents sur ta carte : leur niveau et leur apparence, qui dit leur classe ;
- le fait que ton jeu tourne, minute par minute.

Pour tes outils sur le site (éteints par défaut ; chacun n'ajoute que ce dont il a besoin) :

- tes achats à l'HDV, tes ventes encaissées pendant que tu joues, et le montant de celles faites en ton absence ;
- tes mises en vente ;
- ta banque quand tu l'ouvres, et ton inventaire ;
- ton total de kamas, pour l'outil Bénéfices seulement ;
- chaque rune que tu passes et son résultat.

Toujours :

- le serveur de jeu que tu choisis.

Les deux interrupteurs d'une famille éteints, ses messages sont ignorés comme le reste.

Le logiciel regarde aussi l'écran, dans la zone du jeu seulement, pour savoir où poser son affichage : il y reconnaît les fenêtres de l'HDV et de l'atelier. Rien de l'écran n'est gardé ni envoyé.

## Ce qui part de ton PC

Vers https://dofus-community-project.com, et nulle part ailleurs. Sans compte connecté, rien de ton jeu ne part.

Ce que tu partages, avec un interrupteur pour chaque ligne :

- les prix que tu vois à l'HDV : annonces d'un objet (prix et jets), cours des ventes, liste d'une catégorie, prix moyens du jour ;
- tes résultats de forgemagie : l'objet posé à l'atelier, la rune, le résultat.
- la collecte de fond : toutes les 10 minutes, tes minutes de jeu par serveur, et pour chaque personnage que ton jeu a croisé sur ta carte son niveau, les numéros de son apparence (qui disent sa classe) et un code calculé sur ton PC qui évite de le compter deux fois. Son nom, sa guilde et le numéro que le jeu lui donne ne partent pas. C'est ce qui donne les 5 points par heure de jeu (`crates/app/src/background.rs`).

Chaque envoi porte le serveur de jeu et l'heure. Du message du jeu, seuls les champs nommés dans `definitions/messages.json` partent, tels que le jeu les a écrits : le logiciel ne calcule rien à la place.

Ce que tes outils notent pour ton compte, si tu en allumes un : les messages de la liste ci-dessus, réduits de la même façon, rangés à part de ce qui est partagé. Ils ne rapportent pas de points. Ils ne partent que lorsque le site dit savoir les recevoir ; d'ici là ils attendent sur ton PC (`personal.jsonl`, dans le dossier de données). Éteindre un outil efface ce qui attendait pour lui.

Les questions posées au site pour l'affichage en jeu, tant que cet affichage est allumé. Le site répond et n'en garde rien :

- ce que vaut l'objet que tu regardes, et ses lignes pour la forgemagie (son numéro) ;
- quels prix sont à voir dans la liste ouverte (les numéros des objets de la catégorie) ;
- ce que valent tes exemplaires de l'objet ouvert (leur jet) ;
- où en sont tes annonces (objet, prix et jet de chacune).

Pour le compte : une demande de connexion, qui ne dit rien de toi et ouvre le site dans ton navigateur ; une fois que tu as confirmé sur le site, le logiciel reçoit un accès propre à cet appareil et l'adresse de ton compte, pour l'afficher.

Au démarrage, le logiciel télécharge du site la liste des objets et les empreintes de leurs icônes, pour reconnaître les lignes de l'HDV. Pour les mises à jour, il lit `latest.json` sur la page des versions de ce dépôt. Rien de toi n'est envoyé dans ces deux cas.

Tout ce qui part s'affiche dans le logiciel, ligne par ligne : « Voir tout ce qui est parti ».

## Ce que le logiciel ne fait jamais

- Envoyer quoi que ce soit au jeu : ni clic, ni touche, ni message.
- Lire ou modifier la mémoire du jeu.
- Toucher aux fichiers du jeu.
- Retenir ta discussion, tes déplacements, tes combats, tes échanges, tes identifiants, le nom des autres joueurs.
- Envoyer le nom de ton personnage ou de ton compte.
- Envoyer ou garder des images de ton écran.
- Se relancer pour une mise à jour au milieu de ta session de jeu.

## Où c'est dans le code

| Question | Fichier |
|---|---|
| Quels messages du jeu sont reconnus ? | `definitions/messages.json` : ce qui n'y est pas décrit est ignoré |
| Comment le réseau est-il écouté ? | `crates/reader/src/capture.rs` : tout ce qui n'est pas la connexion du jeu est écarté dans `parse_segment` |
| Quelle partie demande les droits d'administrateur ? | `crates/service`, courte exprès : c'est `dcp-reader-service.exe` |
| Qu'est-ce qui est ignoré quand un interrupteur est éteint ? | `listens_to`, `shares` et `keeps`, dans `crates/app/src/settings.rs` |
| Qu'est-ce qui est écouté, en un seul endroit ? | `definitions/listened.json` : la déclaration que la fenêtre et ce fichier reprennent mot pour mot (un test le vérifie) |
| Qu'est-ce qui part ? | `crates/app/src/contribute.rs` (ce qui est partagé), `crates/app/src/background.rs` (la collecte de fond), `crates/app/src/personal.rs` (ce que tes outils notent pour ton compte) et `crates/app/src/service.rs` (les questions pour l'affichage en jeu) |
| Que reste-t-il d'un message avant l'envoi ? | `described`, dans `crates/protocol/src/matcher.rs` |
| Où est le journal de ce qui est parti ? | `crates/app/src/journal.rs` |
| Comment l'écran est-il regardé ? | `crates/locator`, et `follow_game` dans `crates/app/src/main.rs` |
| Comment se font les mises à jour ? | `crates/app/src/update.rs` |
| Que fait l'installeur en plus de copier les fichiers ? | `crates/app/installer/hooks.nsh` |

## Les mises à jour

Le logiciel regarde dès son lancement, puis toutes les heures, s'il existe une version plus récente sur la page des versions de ce dépôt. Il demande aussi au site quelle est la plus ancienne version qu'il accepte encore.

- Au lancement, une nouvelle version s'installe avant toute autre chose : le logiciel se ferme, l'installeur tourne sans rien demander, le logiciel se relance. Il vient de s'ouvrir, rien n'est interrompu. Un interrupteur, « Mises à jour automatiques », l'éteint.
- Ensuite, elle s'installe de la même façon seulement si Dofus est fermé. Pendant que tu joues, rien ne redémarre : un bandeau en haut de la fenêtre te prévient, et la mise à jour se fait au prochain lancement ou quand tu cliques.
- Une version que le site n'accepte plus doit être quittée : la fenêtre n'affiche plus que la mise à jour à faire, et le site refuse ce que cette version partage.

L'installeur téléchargé n'est accepté que s'il porte la signature du projet (`crates/app/src/update.rs`).

## Ce que Windows te montre

| Où | Nom |
|---|---|
| Programme | `DCP.exe` |
| Demande d'autorisation, service Windows | `dcp-reader-service.exe`, « DCP Reader Service » |
| Règle du pare-feu | « DCP Reader Service » |
| Dossier du service | `%ProgramFiles%\DCP` |
| Dossier de données | `%LOCALAPPDATA%\DCP` |
| Démarrage avec Windows | entrée `DCP` |

Le service ne se connecte pas à internet. Il passe ce qu'il lit au logiciel par un canal local (`\\.\pipe\dcp-reader`), dans un seul sens. Quand le logiciel est fermé, il n'écoute rien. Les programmes ne sont pas encore signés : Windows affiche « Éditeur inconnu » quand il demande l'autorisation.

## Vérifier une version

La dernière version se télécharge toujours à la même adresse : https://github.com/dofus-community-project/dcp/releases/latest/download/DCP-setup.exe

La page de chaque version, sur https://github.com/dofus-community-project/dcp/releases, donne :

- `SHA256SUMS.txt` : l'empreinte SHA-256 de l'installeur et des deux programmes qu'il contient. `DCP-setup.exe` et `DCP-setup-<version>.exe` sont le même fichier, sous deux noms ;
- le lien de l'analyse VirusTotal de son installeur.

Pour vérifier le fichier que tu as téléchargé, dans PowerShell :

```
Get-FileHash .\DCP-setup.exe -Algorithm SHA256
```

L'empreinte affichée doit être celle de `SHA256SUMS.txt`.

### Ce que Windows affiche au lancement de l'installeur

Les programmes ne sont pas signés, et le fichier est récent : Windows SmartScreen l'arrête avec l'écran « Windows a protégé votre ordinateur ». Pour continuer : « Informations complémentaires », puis « Exécuter quand même ». Cet écran ne dit rien du contenu du fichier ; il dit que Windows ne connaît pas encore son éditeur. Vérifie l'empreinte avant de continuer.

### Analyses VirusTotal

Un programme nouveau et non signé est couramment signalé par quelques moteurs qui jugent sur l'allure du fichier (heuristiques) et non sur ce qu'il fait. Le résultat de chaque version est donné tel quel :

| Version | Résultat | Analyse |
|---|---|---|
| 0.1.0 | 3 moteurs sur 69 le signalent (Arctic Wolf, SecureAge, Trapmine), aucun des grands antivirus | https://www.virustotal.com/gui/file/a3e5f1787094eacfd31510b1f5fbff903cf81f152bbceb8c23159b853632961d |

<!-- Analyse VirusTotal de chaque nouvelle version : une ligne à ajouter au tableau à sa publication. -->

### Comparer avec le code

Compile la même version toi-même (voir ci-dessous) et compare les empreintes de `DCP.exe` et de `dcp-reader-service.exe` avec celles publiées. Une autre version de Rust ou de l'outil Tauri peut donner d'autres empreintes : `BUILD.txt`, publié avec chaque version, dit lesquelles ont servi. L'installeur lui-même contient l'heure de sa fabrication : son empreinte change à chaque compilation, celles des deux programmes non.

## Compiler

Il faut Windows, [Rust](https://rustup.rs) (stable) et l'outil en ligne de commande de Tauri :

```
cargo install tauri-cli --version "^2" --locked
```

Puis, à la racine du dépôt :

```
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1
```

Le script compile le service d'écoute, le logiciel et l'installeur, sans aucun chemin de ta machine dans les programmes. Il en sort :

- `dist\DCP-setup-<version>.exe`, l'installeur, et `dist\DCP-setup.exe`, le même fichier sous un nom qui ne change pas ;
- `dist\SHA256SUMS.txt`, les empreintes, et `dist\BUILD.txt`, les versions des outils ;
- `target\release\DCP.exe` et `target\service\release\dcp-reader-service.exe`.

Les versions publiées sont en plus signées pour la mise à jour automatique, avec une clé qui n'est pas dans le dépôt. Sans cette clé, le script compile la même chose, sans les deux fichiers de mise à jour.

Pour lancer les tests, après une première compilation (elle produit le service dont le logiciel a besoin) :

```
cargo test --workspace
```

Variables d'environnement pour les essais :

| Variable | Effet |
|---|---|
| `DCP_DEBUG` | note dans `events.log` (dossier de données) ce qui est envoyé à l'interface |
| `DCP_NO_READER` (avec `DCP_DEBUG`) | fait comme si l'écoute n'était pas autorisée, sans toucher au service installé |
| `DCP_REPLAY`, `DCP_REPLAY_ADDRESS` | rejoue un enregistrement au lieu d'écouter le jeu ; rien n'en est partagé |
| `DCP_SERVICE`, `DCP_TOKEN` | une autre adresse pour le site, un autre accès |

## Désinstaller

Paramètres de Windows, Applications, Dofus Community Project, Désinstaller. Windows demande ton accord pour retirer le service d'écoute, sa règle de pare-feu et son dossier. Le dossier `%LOCALAPPDATA%\DCP` reste, avec ton historique : tu peux le supprimer.

Dans le logiciel, « Retirer l'écoute » enlève seulement le service, sa règle et son dossier.

## Licence

GPL-3.0 : voir `LICENSE`. Les composants d'autres auteurs et leurs licences sont dans `THIRD-PARTY-NOTICES.md`, fourni aussi avec l'installeur.
