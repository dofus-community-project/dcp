# Dofus Community Project : le logiciel

Le seul site officiel du projet est https://dofus-community-project.com. Le seul endroit où télécharger le logiciel est la page des versions de ce dépôt : https://github.com/dofus-community-project/dcp/releases. Un autre site ou un autre fichier qui porte ce nom n'est pas le nôtre.

Projet de joueurs, sans lien avec Ankama. Nous ne garantissons rien sur la position de l'éditeur : lis le code et décide.

## Ce que c'est

DCP est un site de prix de l'hôtel de vente de Dofus, tenu à jour par les joueurs. Ce logiciel Windows fait une écoute passive de quelques messages que ton jeu reçoit, partage les prix de l'HDV avec le site, et affiche les prix des autres joueurs dans une fenêtre posée par-dessus le jeu. Il envoie aussi tes combats sur ton compte, pour que tu les revoies sur le site.

Le logiciel parle français, anglais, espagnol et portugais du Brésil (English, Español, Português). À l'installation, il prend la langue de Windows quand il la parle, l'anglais sinon ; si tu l'utilisais déjà, il reste en français. « Langue », dans « Logiciel », en choisit une autre. Ce README reste en français ; ce qui est écouté est déclaré dans chaque langue (voir plus bas).

## Ce qui est écouté

L'écoute se fait sur le réseau de ton PC, en lecture seule, sur le port du jeu uniquement. De ce qui passe, le logiciel ne retient que les messages de cette liste. Le reste est ignoré.

Pour l'HDV (si l'affichage HDV ou le partage des prix est allumé) :

- les annonces d'un objet que tu ouvres : prix et jets ;
- le niveau et l'expérience d'un familier ou d'une monture, avec son annonce ;
- son cours des ventes, la liste d'une catégorie ;
- les prix moyens du jour ;
- tes annonces et tes objets, pour comparer les tiens.

Pour la forgemagie (si l'affichage forgemagie ou le partage des résultats est allumé) :

- l'objet posé à l'atelier ;
- le résultat de chaque rune.

Pour la collecte de fond (si elle est allumée) :

- les personnages présents sur ta carte : leur niveau et leur apparence, qui dit leur classe ;
- le fait que ton jeu tourne, minute par minute.

Pour tes combats (si « Mes combats » est allumé et ton compte connecté) :

- pendant un combat : sa carte, les combattants (nom, classe, niveau, apparence), les déplacements, les sorts, les dégâts, le résultat ;
- en donjon : les salles traversées, la carte d'où tu entres, celle où tu ressors, et l'heure du serveur de jeu à chacune ;
- hors donjon : la carte où tu viens d'arriver, oubliée dès la suivante si ce n'est pas un donjon ;
- ces messages sont gardés entiers : ils portent aussi le numéro que le jeu donne à chaque combattant et ses caractéristiques de combat ;
- après une mise à jour du jeu, le temps que le site apprenne ses nouveaux noms : combats et salles de donjon reconnus à leur forme ; d'un combat ne part que ce que ton jeu reçoit uniquement en combat ;
- le serveur de jeu sur lequel tu joues, envoyé avec le combat.

Les messages d'un combat changent de nom à chaque mise à jour du jeu : c'est le site qui en donne la liste au logiciel, et le logiciel ne garde que ceux-là, du début à la fin du combat. Juste après une mise à jour, tant que le site n'a pas appris les nouveaux noms, le logiciel reconnaît le combat à sa forme : voir « Tes combats » plus bas. Les cartes qui font partie d'un donjon viennent aussi du site. Hors donjon, la carte où tu viens d'arriver n'est tenue qu'en mémoire, une seule à la fois : elle sert à savoir d'où tu entres si la suivante est un donjon. Elle n'est jamais écrite sur ton disque, et ne part que comme carte d'entrée d'un donjon.

Pour tes outils sur le site (chacun n'ajoute que ce dont il a besoin ; la configuration du premier lancement les propose allumés comme le reste, et si tu utilisais déjà le logiciel ils restent comme tu les avais laissés) :

- tes achats à l'HDV, tes ventes encaissées pendant que tu joues, et le montant de celles faites en ton absence ;
- le détail de tes ventes faites en ton absence, quand tu l'ouvres : objet, jet, quantité, prix et date de chacune, avec tes ventes d'avant, jusqu'aux 1 000 dernières ;
- tes mises en vente ;
- ta banque quand tu l'ouvres, et ton inventaire ;
- ton total de kamas, pour l'outil Bénéfices seulement ;
- quand le logiciel est lancé après ta connexion et que la collecte de fond est allumée : lequel des personnages présents sur ta carte est le tien, pour marquer tes notes ;
- chaque rune que tu passes et son résultat.

Toujours :

- le serveur de jeu que tu choisis.

Les interrupteurs d'une famille éteints, ses messages sont ignorés comme le reste.

Au premier lancement, le logiciel commence par une configuration en trois étapes : ce qu'il écoute, ton compte, ce qui est allumé. Tant qu'elle n'est ni terminée ni passée, rien de ton jeu n'est écouté, gardé ni envoyé, pas même le serveur de jeu que tu choisis, et le logiciel ne se lance pas avec Windows. Elle ne s'affiche qu'une fois, et jamais si tu utilisais déjà le logiciel. Une exception : si tes réglages ne peuvent pas être relus, le logiciel ne suppose rien de ce que tu avais éteint. Il repasse par la configuration, le dit, et garde l'ancien fichier à côté (`settings.unread.json`, dans le dossier de données). Tout ce qu'elle règle se change ensuite dans « Ce qui est allumé ».

Le logiciel regarde aussi l'écran, dans la zone du jeu seulement, pour savoir où poser son affichage : il y reconnaît les fenêtres de l'HDV et de l'atelier. Rien de l'écran n'est gardé ni envoyé.

Pour dire si ton jeu est ouvert, le logiciel demande à Windows, chaque seconde, ce que montre aussi le Gestionnaire des tâches : le nom des programmes lancés (un `Dofus.exe` par jeu ouvert) et les connexions de ton PC, avec le programme qui tient chacune. Un jeu qui tient une connexion vers le port du jeu est sur un serveur ; un jeu fermé, tué ou planté n'en tient plus, et à l'écran de connexion non plus. C'est aussi ce qui sépare plusieurs jeux ouverts en même temps. Seuls les noms des programmes sont regardés, rien n'est lu dedans, et rien de tout ça n'est envoyé (`crates/app/src/presence.rs`, `crates/app/src/owners.rs`). Si un de tes outils est allumé, le logiciel garde sur ton PC, pour chaque connexion du jeu encore ouverte, le serveur, le port et le numéro du programme qui la tient, avec la marque du personnage qu'elle joue (`connections.json`, voir plus bas) : redémarré pendant que tu joues, il retrouve ainsi ton personnage. Il demande alors à Windows l'heure à laquelle ce jeu a été lancé : un jeu lancé après coup est un autre jeu, auquel Windows a redonné le même numéro, et il n'en reprend rien.

## Ce qui part de ton PC

Vers https://dofus-community-project.com, et nulle part ailleurs. Sans compte connecté, rien de ton jeu ne part.

Ce que tu partages, avec un interrupteur pour chaque ligne :

- les prix que tu vois à l'HDV : annonces d'un objet (prix et jets ; pour un familier ou une monture, aussi son niveau et son expérience), cours des ventes, liste d'une catégorie, prix moyens du jour ;
- tes résultats de forgemagie : l'objet posé à l'atelier, la rune, le résultat.
- la collecte de fond : toutes les 10 minutes, tes minutes de jeu par serveur, et pour chaque personnage que ton jeu a croisé sur ta carte son niveau, les numéros de son apparence (qui disent sa classe) et un code calculé sur ton PC qui évite de le compter deux fois. Son nom, sa guilde et le numéro que le jeu lui donne ne partent pas. Ton propre personnage en fait partie : le jeu le met dans la liste de chaque carte où tu arrives, et le logiciel le note encore au début de chaque heure où ton jeu tourne (il le reconnaît : c'est celui qui est dans toutes les listes de ce jeu), pour qu'une heure passée sans changer de carte compte aussi. C'est ce qui donne les 5 points par heure de jeu : le site compte une heure quand un personnage croisé pendant cette heure lui est arrivé (`crates/app/src/background.rs`).

Chaque envoi porte le serveur de jeu et l'heure. Du message du jeu, seuls les champs nommés dans `definitions/messages.json` partent, tels que le jeu les a écrits : le logiciel ne calcule rien à la place.

Tes combats, si « Mes combats » est allumé (`crates/app/src/fights.rs`) :

- chaque combat terminé part tout seul sur ton compte. Il y arrive en privé : toi seul le vois, tant que tu ne le partages pas sur le site. Le site garde tes 10 derniers ; garder, nommer, partager se font sur le site. Le logiciel n'a ni liste de combats ni lecteur ;
- un donjon part en un seul morceau à sa sortie : ses combats et, entre eux, la carte et l'heure du serveur de jeu à chaque changement de salle, de la carte d'où tu entres à celle où tu ressors. Si le site ne reconnaît pas le donjon, ses combats partent un par un ;
- ce qui part, ce sont les messages du combat tels que ton jeu les a reçus, avec l'heure de ton PC pour chacun. Ils ne sont pas réduits comme les prix : c'est le site qui les lit, pour qu'un combat déjà envoyé profite d'une lecture améliorée. En plus de ce qui est cité plus haut, ils portent ce que le jeu y met sur chaque combattant, dont le numéro que le jeu lui donne et ses caractéristiques de combat ;
- le serveur de jeu sur lequel tu joues part avec chaque combat et chaque donjon, quand le logiciel l'a reconnu ;
- le nom des combattants en fait partie : le tien, et celui des autres joueurs de tes combats. Quand tu partages un combat, tu choisis sur le site si les noms des autres s'affichent ;
- ne partent pas : ta discussion, ce qui se passe en dehors de tes combats, tes déplacements hors donjon ;
- juste après une mise à jour du jeu, ses messages changent de nom et le site ne les connaît pas encore. Le logiciel reconnaît alors un combat à la forme de son premier et de son dernier message, et un changement de salle à la forme de l'heure du serveur de jeu qui le suit (`crates/app/src/shapes.rs`). Il garde sur ton PC tout ce que ton jeu reçoit pendant le combat, mais n'en envoie que ce que ton jeu reçoit uniquement en combat (un genre de message jamais entendu hors combat depuis le lancement du logiciel, sans texte où figure une espace), plus les déplacements et le placement des combattants (des nombres seulement, avec le numéro d'un combattant). Ne partent pas : ta discussion, ce qui arrive aussi hors combat, et les derniers messages avant la fin qu'on ne voit pas plus tôt dans le combat (c'est là que le jeu dit ce que tu as gagné). Le combat part marqué comme venant d'une version que le site ne lit pas encore : le site le garde en privé, apprend les nouveaux noms avec ces premiers combats, et le montre dans « Mes combats » dès qu'il sait le lire. Juste après le lancement du logiciel, ce tri attend qu'il ait entendu 300 messages hors combat : en attendant, le combat reste entier dans le dossier `fights`, discussion comprise, et n'est envoyé qu'une fois trié ;
- un combat interrompu (jeu fermé, connexion perdue) n'est pas envoyé. Dans un donjon, il n'en reste que son premier message, pour que le site sache que le passage a été coupé ;
- un combat qui n'a pas pu partir attend dans le dossier de données (`fights`, 20 au plus, les plus anciens effacés d'abord) et repart plus tard. Sans compte connecté, aucun combat n'est gardé ;
- éteindre « Mes combats » arrête tout : plus rien n'est gardé ni envoyé, et ce qui attendait est effacé. Ça ne rapporte pas de points.

Ce que tes outils notent pour ton compte, si tu en allumes un (`crates/app/src/personal.rs`) : les messages de la liste ci-dessus, réduits de la même façon, rangés à part de ce qui est partagé. Ils ne rapportent pas de points.

- ce qu'un outil allumé note est d'abord gardé sur ton PC (`personal.jsonl`, dans le dossier de données, 5 000 notes au plus, les plus anciennes effacées d'abord) ;
- chaque note porte une marque du personnage qu'elle concerne : 16 lettres et chiffres calculés sur ton PC à partir du numéro que le jeu donne à ce personnage et d'un sel tiré au hasard une fois (`source.salt`). Elle sépare tes personnages sans dire lesquels ; le numéro du personnage ne part pas, et sur un autre PC la même marque ne veut rien dire. Elle commence par `c-` ;
- à la connexion, le jeu donne tes kamas un instant avant de dire quel personnage tu as choisi : ce qui est noté avant ce choix attend sur ton PC, puis part avec la marque de ce personnage. Ça attend 30 minutes ou 2 000 notes au plus ; au-delà, ou si la connexion se ferme avant, ces notes partent avec une marque provisoire, propre à cette connexion, qui commence par `t-`. C'est aussi la marque d'une partie commencée avant le lancement du logiciel, sauf s'il l'avait déjà vue (`connections.json`) ou s'il reconnaît ton personnage. Il le reconnaît si la collecte de fond est allumée : le jeu met ton personnage dans la liste de chaque carte où tu arrives, et c'est le seul personnage présent dans toutes ces listes, sur au moins trois cartes différentes (le numéro de chaque carte sert à les compter : il reste en mémoire et ne part pas). Tant que deux personnages sont dans toutes les listes (une équipe qui se déplace ensemble), il n'en prend aucun. Si le jeu dit ensuite quel personnage tu as choisi, c'est ce choix qui compte ;
- chaque note porte aussi le nom que le jeu donne à son message (quelques lettres, qui changent à chaque mise à jour du jeu) et, quand le logiciel la connaît, la version du jeu, par exemple `3.8.4.9`. Il la reconnaît aux noms des deux messages d'un changement de carte, que le site lui donne avec la liste des messages d'un combat. Une fois le personnage connu, une note attend au plus 10 secondes de plus cette version ;
- le détail de tes ventes faites en ton absence part tel que le jeu le donne quand tu l'ouvres : tes 1 000 dernières ventes au plus, chacune avec l'objet, son jet, la quantité, le prix et la date. Le même détail, rouvert sans nouvelle vente entre-temps, ne part qu'une fois ;
- le jeu ne dit pas un total de kamas à zéro, il l'omet : dans la fiche de ton personnage, ta banque ou ton inventaire, le logiciel l'écrit 0 dans la note. Un total retiré parce que l'outil Bénéfices est éteint, lui, n'est pas écrit ;
- compte connecté, ces notes partent sur ton compte peu après. Le logiciel demande d'abord au site quelles notes il prend, n'envoie que celles-là, et les efface de ton PC dès que le site les a reçues. Sans compte connecté, elles attendent sur ton PC et partent quand tu te connectes ;
- sur le site, elles sont dans « Mon commerce » (bêta) : toi seul les vois, et tu peux les y effacer ;
- chaque envoi a sa ligne dans le journal, marquée « pour toi » ;
- éteindre un outil efface ce qui attendait encore pour lui sur ton PC. Ce qui est déjà sur ton compte y reste, tant que tu ne l'effaces pas sur le site.

Les questions posées au site pour l'affichage en jeu, tant que cet affichage est allumé, avec l'accès de ton compte : le site sait qui les pose. Il répond et n'en garde rien. Quand le logiciel ne parle pas français, la question sur tes annonces porte aussi sa langue (`?lang=en`, par exemple), pour que le site réponde avec les noms du jeu dans cette langue :

- ce que vaut l'objet que tu regardes, et ses lignes pour la forgemagie (son numéro) ;
- quels prix sont à voir dans la liste ouverte (les numéros des objets de la catégorie) ;
- ce que valent tes exemplaires de l'objet ouvert (leur jet) ;
- où en sont tes annonces (objet, prix et jet de chacune).

Pour le compte : une demande de connexion, qui ne dit rien de toi et ouvre le site dans ton navigateur, sur sa page de connexion dans la langue du logiciel (`/fr/lier`, `/en/link`…) ; une fois que tu as confirmé sur le site, le logiciel reçoit un accès propre à cet appareil et l'adresse de ton compte, pour l'afficher. Cet accès part avec tout ce qui part de ton jeu (partages, collecte de fond, combats, notes de tes outils) et avec chaque question posée pour l'affichage en jeu : c'est ce qui dit au site que c'est toi. Il ne part pas avec les téléchargements du paragraphe suivant.

Au démarrage, le logiciel télécharge du site la liste des objets et les empreintes de leurs icônes, pour reconnaître les lignes de l'HDV. Quand il ne parle pas français, il télécharge aussi les noms des objets dans sa langue (`/v1/items/order?lang=en`, par exemple), pour les afficher dans le journal : la langue choisie est tout ce que cette demande dit de toi. Pour les mises à jour, il lit `latest.json` sur la page des versions de ce dépôt. Au démarrage puis toutes les dix minutes, il demande au site la plus ancienne version acceptée et la liste des messages d'un combat (`/v1/software`), et, si « Mes combats » est allumé, la liste des cartes de donjon (`/v1/dungeons/maps`). Rien de toi n'est envoyé dans ces cas.

Tout ce qui part s'affiche dans le logiciel, ligne par ligne : « Journal », en bas de la fenêtre. L'accueil en donne le compte du jour, famille par famille ; ce compte est fait sur ton PC, à partir de ce journal. Le fichier du journal (`shared.log`) garde 30 jours de lignes ; il est alors mis de côté (`shared.earlier.log`, à la place du précédent) et un nouveau commence. Il reste donc entre 30 et 60 jours sur ton PC, jamais plus.

## Ce qui reste sur ton PC, et jusqu'où

Tout est dans le dossier de données, et rien n'y grossit sans fin :

| Fichier | Ce que c'est | Limite |
|---|---|---|
| `shared.log`, `shared.earlier.log` | le journal de ce qui est parti | 30 à 60 jours, 16 Mo par fichier au plus |
| `outbox.jsonl` | ce qui attend de partir vers le site | 20 000 relevés ; au-delà, les nouveaux ne sont pas gardés |
| `held.jsonl` | ce qui a été vu sur un serveur pas encore reconnu | 5 000 relevés, 3 jours |
| `personal.jsonl` | ce que tes outils ont noté et qui n'est pas encore sur ton compte | 5 000 notes, les plus anciennes effacées d'abord |
| `connections.json` | pour chaque connexion du jeu encore ouverte : le serveur, le port, le numéro du programme qui la tient, la marque du personnage qu'elle joue et la version du jeu, pour qu'un redémarrage du logiciel en pleine partie garde ton personnage. Seulement si un de tes outils est allumé | une ligne par connexion ouverte, effacée dès que Windows ne la liste plus |
| `fights` | les combats qui attendent de partir | 20 combats, 24 Mo |
| `workshop.jsonl` | ce que l'atelier de forgemagie a dit, réduit comme ce qui part : ton historique, qui ne part pas | 40 000 messages (deux par rune), les plus anciens effacés d'abord |
| `forge.jsonl` | les runes que tu as passées, tirées de ces messages | 20 000 runes, les plus anciennes effacées d'abord |
| `background.json` | la collecte de fond pas encore envoyée | 48 heures (le site ne prend pas plus ancien), 5 000 personnages par heure et par serveur |
| `hosts.json` | l'adresse des serveurs de jeu absents des définitions | une ligne par serveur de jeu |
| `settings.json`, `settings.unread.json` | tes réglages, et au plus une copie de réglages illisibles | deux fichiers |
| `items.json`, `items.<langue>.json`, `icons.json`, `icons-learnt.json`, `writing-learnt.json`, `tally.json`, `source.salt` | la liste des objets, leurs noms dans la langue du logiciel (si ce n'est pas le français), les empreintes d'icônes, la largeur en pixels du nom et du niveau des lignes de l'HDV déjà reconnues, et la forme des lettres telles que le jeu les dessine (pour départager deux objets à la même icône), ton compte de points local, un sel | remplacés, jamais allongés ; `icons-learnt.json` : une entrée par objet du jeu au plus ; `writing-learnt.json` : 2 000 objets au plus, 200 lettres par taille d'interface et 4 tailles au plus |

`events.log` et `trace.jsonl` n'existent que si tu les demandes (variables d'essai, fichier `trace.on`) : eux n'ont pas de limite.

## Ce que le logiciel ne fait jamais

- Envoyer quoi que ce soit au jeu : ni clic, ni touche, ni message.
- Lire ou modifier la mémoire du jeu.
- Toucher aux fichiers du jeu.
- Retenir ta discussion, tes échanges, tes identifiants.
- Retenir tes déplacements hors donjon, ou le nom des autres joueurs en dehors de tes combats.
- Retenir quoi que ce soit de tes combats quand « Mes combats » est éteint.
- Envoyer le nom de ton compte. Le nom de ton personnage ne part que dans tes combats, dont il fait partie.
- Envoyer ou garder des images de ton écran.
- Se relancer pour une mise à jour au milieu de ta session de jeu.

## Où c'est dans le code

| Question | Fichier |
|---|---|
| Quels messages du jeu sont reconnus ? | `definitions/messages.json` : ce qui n'y est pas décrit est ignoré |
| Comment le réseau est-il écouté ? | `crates/reader/src/capture.rs` : tout ce qui n'est pas la connexion du jeu est écarté dans `parse_segment` |
| Quelle partie demande les droits d'administrateur ? | `crates/service`, courte exprès : c'est `dcp-reader-service.exe` |
| Qu'est-ce qui est ignoré quand un interrupteur est éteint ? | `listens_to`, `shares`, `keeps` et `records_fights`, dans `crates/app/src/settings.rs` |
| Qu'est-ce qui retient tout pendant la configuration du premier lancement ? | `welcoming`, dans le même fichier : tant qu'il est vrai, `listens_to`, `notes_background` et `records_fights` répondent non, donc aucun message du jeu n'est retenu, le choix du serveur compris |
| Où sont rangés les interrupteurs de la fenêtre ? | `FAMILIES` et `FEATURES`, dans `crates/app/ui/main.html` : une fonctionnalité de plus est une ligne de plus dans cette liste, et ses textes dans chaque fichier de `crates/app/locales` |
| Qu'est-ce qui est écouté, en un seul endroit ? | `definitions/listened.json` : la déclaration que la fenêtre affiche et que ce fichier reprend mot pour mot. Dans les autres langues, `listened.en.json`, `listened.es.json`, `listened.pt-br.json` : les mêmes lignes, dans le même ordre, pour les mêmes messages (des tests le vérifient) |
| Où sont les textes du logiciel ? | `crates/app/locales/<langue>.json`, un fichier par langue : la fenêtre, l'affichage en jeu, le journal, l'icône près de l'horloge. Une langue de plus, c'est son fichier de textes et sa déclaration `definitions/listened.<langue>.json` (`crates/app/build.rs` les trouve tout seul ; un test vérifie qu'il ne manque rien), plus son nom parmi les langues de l'installeur, dans `crates/app/tauri.conf.json` |
| Qu'est-ce qui part ? | `crates/app/src/contribute.rs` (ce qui est partagé), `crates/app/src/background.rs` (la collecte de fond), `crates/app/src/fights.rs` (tes combats), `crates/app/src/personal.rs` (ce que tes outils notent pour ton compte) et `crates/app/src/service.rs` (les questions pour l'affichage en jeu) |
| Que reste-t-il d'un message avant l'envoi ? | `described`, dans `crates/protocol/src/matcher.rs`. Les messages d'un combat partent entiers : voir `crates/app/src/fights.rs` |
| Quels messages sont gardés pendant un combat, et où s'arrête un donjon ? | `Recorder::take`, dans `crates/app/src/fights.rs`, avec toutes ses limites en tête de fichier |
| Où est le journal de ce qui est parti ? | `crates/app/src/journal.rs` |
| Comment l'écran est-il regardé ? | `crates/locator`, et `follow_game` dans `crates/app/src/main.rs` |
| Comment le nom d'une ligne de l'HDV est-il lu ? | `crates/app/src/writing.rs` (largeur, coupure sur deux lignes, comparaison à la ligne) et `crates/app/src/lexend.rs` (le nom tracé dans la police du jeu, Lexend, fournie dans `crates/app/fonts`) |
| Comment se font les mises à jour ? | `crates/app/src/update.rs` |
| Que fait l'installeur en plus de copier les fichiers ? | `crates/app/installer/hooks.nsh` |

## Les mises à jour

Le logiciel regarde dès son lancement, puis toutes les dix minutes, s'il existe une version plus récente sur la page des versions de ce dépôt. Il demande aussi au site quelle est la plus ancienne version qu'il accepte encore.

- Au lancement, une nouvelle version s'installe avant toute autre chose : le logiciel se ferme, l'installeur tourne sans rien demander, le logiciel se relance. Il vient de s'ouvrir, rien n'est interrompu. Un interrupteur, « Mises à jour automatiques », l'éteint.
- Ensuite, elle s'installe de la même façon seulement si Dofus est fermé. Pendant que tu joues, rien ne redémarre : un bandeau en haut de l'accueil te prévient, et la mise à jour se fait au prochain lancement ou quand tu cliques.
- Une version que le site n'accepte plus doit être quittée : la fenêtre n'affiche plus que la mise à jour à faire, et le site refuse ce que cette version partage.

L'installeur téléchargé n'est accepté que s'il porte la signature du projet (`crates/app/src/update.rs`).

## Ce que Windows te montre

| Où | Nom |
|---|---|
| Programme | `DCP.exe` |
| Demande d'autorisation, service Windows | `dcp-reader-service.exe`, « DCP Reader Service », décrit dans la langue du logiciel au moment où tu autorises l'écoute |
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
| `DCP_WELCOME` (avec `DCP_DEBUG`) | repasse par la configuration du premier lancement, quels que soient les réglages |
| `DCP_REPLAY`, `DCP_REPLAY_ADDRESS` | rejoue un enregistrement au lieu d'écouter le jeu ; rien n'en est partagé |
| `DCP_SERVICE`, `DCP_TOKEN` | une autre adresse pour le site, un autre accès |

## Désinstaller

Paramètres de Windows, Applications, Dofus Community Project, Désinstaller. Windows demande ton accord pour retirer le service d'écoute, sa règle de pare-feu et son dossier. Le dossier `%LOCALAPPDATA%\DCP` reste, avec ton historique : tu peux le supprimer.

Dans le logiciel, « Retirer l'écoute » (dans « Logiciel ») enlève seulement le service, sa règle et son dossier.

## Licence

GPL-3.0 : voir `LICENSE`. Les composants d'autres auteurs et leurs licences sont dans `THIRD-PARTY-NOTICES.md`, fourni aussi avec l'installeur.

Le nom des objets de l'HDV est tracé dans Lexend, la police du jeu, par les auteurs du projet Lexend (https://github.com/googlefonts/lexend). Elle est publiée sous la licence SIL Open Font License 1.1 et incluse telle quelle, prise dans le dépôt de Google Fonts : `crates/app/fonts/`, avec sa licence `OFL.txt` (`Lexend-OFL.txt` à côté du logiciel installé).
