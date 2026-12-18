# Journal des versions

Les versions suivent la forme majeure.mineure.correctif. Chaque version publiée a sa page sur
https://github.com/dofus-community-project/dcp/releases, avec l'installeur et ses empreintes.

## 0.5.5

- Écouté en plus, pour tes outils (Achat-revente, Suivi de forgemagie, Bénéfices) : le détail de
  tes ventes faites en ton absence, quand tu l'ouvres en cliquant sur « N lots vendus » à la
  connexion. Pour chaque vente : l'objet, son jet, la quantité, le prix et la date. Le jeu y
  joint tes ventes d'avant, jusqu'aux 1 000 dernières : elles partent avec. « Mon commerce » sait
  ainsi quel objet s'est vendu pendant que tu n'étais pas là, au lieu du montant seul. Rien ne
  part si tu n'ouvres pas le détail, et le même détail, rouvert sans nouvelle vente entre-temps,
  ne part qu'une fois.

## 0.5.4

- « Mon commerce » ne montre plus les mêmes kamas sous deux personnages après une connexion. À
  chaque connexion, le jeu donne tes kamas un instant avant de dire quel personnage tu as choisi :
  ce premier relevé partait sous une marque provisoire, comme s'il venait d'un autre personnage.
  Il attend maintenant ce choix sur ton PC, puis part avec ton personnage.
- Une banque vidée de ses kamas affiche 0, et un personnage qui a tout dépensé aussi. Le jeu ne
  dit pas un total à zéro, il l'omet : le logiciel gardait l'ancien montant, ou ne notait rien.
- Le logiciel redémarré pendant que tu joues garde ton personnage, au lieu de noter tout le reste
  de ta partie sous une marque provisoire. Pour ça, il garde sur ton PC, pour chaque connexion du
  jeu encore ouverte, la marque de son personnage (`connections.json`, effacé ligne par ligne dès
  que la connexion se ferme).
- Le logiciel lancé alors que tu jouais déjà reconnaît ton personnage, si la collecte de fond est
  allumée : c'est le seul présent dans la liste de chaque carte où tu arrives, sur au moins trois
  cartes différentes. Tes notes partent alors sous ton personnage au lieu d'une marque provisoire
  que le site ne peut pas compter. Une équipe qui se déplace ensemble laisse le doute, et rien
  n'est pris. Rien de nouveau n'est écouté : ce sont les listes de la collecte de fond.
- Des kamas qui reviennent à un montant déjà vu (4 578 500, puis 4 578 356, puis 4 578 500) sont
  notés à chaque fois : le dernier relevé n'était pas noté.
- Une banque et l'inventaire d'un personnage qui ne porte rien se confondent moins. Chaque note
  de tes outils porte aussi la version du jeu, quand le logiciel la connaît, pour que le site
  les départage lui-même. Rien de nouveau n'est écouté.

## 0.5.3

- Le logiciel regarde toutes les dix minutes s'il existe une nouvelle version, au lieu de toutes les
  heures : le bandeau « Nouvelle version » arrive vite après une sortie.
- Collecte de fond : une heure de jeu passée sans changer de carte compte maintenant comme les
  autres (seul dans ta maison, posté au même endroit, un long combat). Le site ne compte une heure
  que si un personnage croisé pendant cette heure lui arrive ; ton propre personnage, que le jeu
  met dans la liste de chaque carte où tu arrives, est donc noté encore au début de chaque heure
  où ton jeu tourne. Rien de nouveau n'est écouté ni envoyé : son niveau, son apparence et son
  code, comme à chaque carte.
- Ce qui n'est pas encore parti de la collecte de fond reste 48 heures sur ton PC, au lieu de
  72 : le site ne prend pas plus ancien.

## 0.5.2

- Quand une fenêtre du jeu passe par-dessus la liste de l'HDV (le cours du marché, la fiche d'un
  objet, l'inventaire, un menu, une bulle d'info), les pastilles des lignes qu'elle cache ne se
  dessinent plus par-dessus elle : elles s'effacent dessous et reviennent dès qu'elle se ferme ou
  se déplace. Celles des lignes restées en vue ne bougent pas et ne clignotent pas. Le cercle
  autour du bouton du cours des ventes s'en va lui aussi dès que quelque chose le couvre.

## 0.5.1

- À l'HDV des créatures (Dragodindes, Muldos, Volkornes, familiers), les sosies sont nommés dès
  ta première visite. Deux objets que le jeu dessine pareil se départagent à leur nom : le
  logiciel trace le nom de chaque sosie dans la police du jeu, Lexend, le coupe là où le jeu le
  couperait (sur un espace ou après un trait d'union, comme « Aigue-marine »), et le compare à la
  ligne. Plus rien à apprendre d'abord : toutes les lettres, accents compris, dans les quatre
  langues, et les objets qui sortiront demain. La police est fournie avec le logiciel ; rien n'est
  téléchargé ni envoyé pour ça.
- Il ne s'en sert qu'après avoir vu, sur deux lignes qu'il reconnaît déjà par leur icône, que le
  jeu écrit bien comme elle trace. Si une mise à jour du jeu change sa police, il la laisse de
  côté et réapprend les lettres sur ton PC, comme avant : jamais une ligne nommée au hasard. Dans
  le doute, la ligne n'a de pastille que si tous ses sosies en méritent une.
- Une ligne dont le nom passe sous le haut ou le bas de la liste n'est pas lue ; une ligne dont
  seule la bordure dépasse l'est maintenant. Un reste de lettre sous un nom, quand l'interface
  est réduite, n'est plus pris pour une deuxième ligne.

## 0.5.0

- Quand tu fermes le jeu, le logiciel arrête de dire qu'il est à l'écoute de ton jeu, en une
  seconde ou deux. Jusqu'ici, il le disait tant qu'il restait ouvert, dès qu'il avait entendu le
  jeu une fois. Il ne se fie plus à ce qu'il a entendu en dernier, puisqu'un joueur immobile ne
  reçoit presque rien : il demande à Windows, chaque seconde, si `Dofus.exe` tourne et s'il tient
  sa connexion au serveur, comme le montre le Gestionnaire des tâches. Jeu fermé, tué, planté,
  ou retour à l'écran de connexion (« Dofus est ouvert ») : l'accueil et l'icône près de
  l'horloge le disent ; avec deux jeux ouverts, celui qui reste est toujours entendu. Seuls les
  noms des programmes sont regardés, rien n'en est gardé ni envoyé ; la fenêtre et le README le
  disent. Les mises à jour automatiques attendent que tous tes jeux soient fermés.
- À l'hôtel de vente, quand plusieurs catégories sont affichées à la fois (plusieurs cochées, ou
  une recherche qui en couvre plusieurs, comme « mousse »), toutes leurs lignes portent leurs
  pastilles. Jusqu'ici, seule la dernière catégorie reçue en avait. Ce qu'est une ligne se lit
  sur son icône, parmi tout ce que le jeu a reçu depuis l'ouverture de l'hôtel de vente, et ne
  dépend plus ni du tri ni des filtres. Deux objets à la même icône ne sont jamais départagés
  au hasard : la ligne n'a de pastille que si les deux en méritent une. Rien de nouveau n'est
  demandé au site : toujours une question par liste reçue. Fermer l'hôtel de vente retire tout.
- Le bouton du cours du marché n'est plus montré du doigt pour un objet sans prix moyen (« -----
  » dans la liste, « Prix moyen : 0 » dans son volet) : le jeu n'y met pas de bouton, l'anneau
  ne pouvait pas venir, et sa ligne ne promet plus ce point-là.
- Deux objets à la même icône (les Artefacts, les deux Boucliers en mousse, les Amourlettes…)
  sont départagés par ce que leur ligne écrit, jamais par sa place : deux sosies affichés
  ensemble se reconnaissent à leur nom (le plus long est le plus large, ou celui qui passe sur
  deux lignes), et un sosie que tu as déjà ouvert se reconnaît ensuite partout à la largeur de
  son nom. Le logiciel garde ces mesures sur ton PC (`writing-learnt.json`). Tant qu'il n'est
  pas sûr, la ligne n'a de pastille que si tous ses sosies en méritent une.
- Sur un HDV en partie caché, les pastilles s'arrêtent au bord de la fenêtre qui le cache.
- L'HDV en partie caché par une autre fenêtre du jeu (l'inventaire, le volet d'un objet) ou
  au bord de l'écran reste suivi : il était perdu tant qu'il le restait.
- L'anneau du cours du marché vient dès que le volet s'affiche, sans attendre une nouvelle
  réponse du site quand la liste l'a déjà dit, et le logiciel cesse de chercher un bouton absent
  au bout d'une seconde et demie.

## 0.4.0

- Le logiciel parle anglais, espagnol et portugais du Brésil, en plus du français. À
  l'installation, il prend la langue de Windows quand il la parle, l'anglais sinon. Si tu
  l'utilisais déjà, il reste en français. « Langue », dans « Logiciel », en choisit une autre, et
  la fenêtre et l'affichage en jeu changent tout de suite. Il dit les
  choses avec les mots du site et du jeu dans chaque langue : Marketplace, Mercadillo, Mercado
  pour l'HDV ; Smithmagic, Forjamagia pour la forgemagie. En français, rien ne change.
- L'installeur parle aussi ces quatre langues, celle de Windows d'abord.
- La page de connexion de ton compte s'ouvre dans la langue du logiciel (`/en/link`,
  `/es/vincular`…).
- Les noms des objets, dans le journal et dans tes annonces au-dessus de ton HDV, sont dans la
  langue du logiciel. Pour ça, quand ce n'est pas le français, le logiciel demande au site les
  noms dans cette langue (`?lang=en`, par exemple) et les garde dans `items.<langue>.json` ; la
  question sur tes annonces porte aussi la langue. C'est tout ce que ça dit de toi. Le README le
  dit.
- Ce qui est écouté est déclaré dans chaque langue (`definitions/listened.en.json`,
  `listened.es.json`, `listened.pt-br.json`). Un test vérifie que chaque langue liste exactement
  ce que liste le français, dans le même ordre ; ce qui est écouté ne change pas.
- Au-dessus de ton HDV, quand tout ne tient pas sur deux lignes, ce que tu as de l'objet (ton
  annonce, les tiens) passe sur une troisième ligne : la barre ne déborde plus sur le jeu.
- L'affichage en jeu marche quelle que soit la langue de ton jeu. Le logiciel ne reconnaît plus
  l'HDV et l'atelier au texte de leur titre, mais à leur cadre et à leurs icônes, qui sont les
  mêmes dans toutes les langues. Il les trouve aussi plus vite.
- Les % des runes s'affichent dans tous les ateliers de forgemagie. Jusqu'ici, seul l'atelier de
  costumage était reconnu : le titre de l'atelier change avec le métier (Forgemager,
  Joaillomager, Cordomager…).

## 0.3.2

- Tes combats ne s'arrêtent plus à chaque mise à jour du jeu. Ses messages changent alors de
  nom, et jusqu'ici le logiciel ne gardait plus aucun combat tant que le site ne connaissait pas
  les nouveaux. Il reconnaît maintenant un combat à la forme de son premier et de son dernier
  message, et une salle de donjon à l'heure du serveur de jeu qui suit chaque changement de
  carte. Le combat part sur ton compte, où le site l'apprend et l'affiche tout seul dès qu'il
  sait lire la nouvelle version. Ce qui part dans ce cas est dit dans la fenêtre, dans le « ? »
  de « Mes combats » et dans le README : seulement ce que ton jeu reçoit uniquement en combat,
  plus les déplacements et le placement des combattants. Jamais ta discussion, ni ce que tu
  gagnes à la fin. Le journal le dit aussi : « il s'affichera dès que le site connaîtra la
  nouvelle version ».
- Plus de fil perdu quand un morceau de la connexion arrive en retard. Quand un paquet du jeu
  arrivait après le suivant, le logiciel reprenait la lecture au milieu d'un message, et tout
  ce qui suivait était perdu jusqu'à la reconnexion : annonces, résultats de rune, combats. Les
  morceaux arrivés en avance attendent maintenant celui qui manque (64 au plus, 4 Mo au plus) ;
  s'il ne vient jamais, la lecture reprend au message suivant.

## 0.3.1

- Accueil, carte des points : « +N depuis le lancement » disparaît. Ce chiffre était faux : au
  démarrage, la fenêtre affichait d'abord le compte de ce PC, puis celui de ton compte, et
  prenait l'écart pour des points gagnés. Tant que le site n'a pas dit ce que ton compte
  contient, la carte affiche « … » au lieu d'un nombre qui n'est pas le tien.
- La carte est remise d'aplomb : le nombre, ce que c'est en dessous, puis ce que ça donne (tes
  accès temps réel). Plus de texte serré sur trois lignes.
- Les grands nombres s'écrivent partout de la même façon : tous les chiffres sous le million,
  groupés par trois (4 125, 123 456), puis « M » et « Md » (1,23 M). Jamais de « k ». Les points
  ne gardent leur dixième qu'en dessous de 100.
- « Mon commerce » est sur le site, en bêta : https://dofus-community-project.com/mon-commerce.
  La 0.3.0 disait le contraire de ce qu'elle faisait : que ce que tes outils notent restait sur
  ton PC, « pas ailleurs », tant que le site ne savait pas le recevoir. Le site le reçoit depuis
  le 12 décembre : avec un compte connecté et un outil allumé, tes notes partaient déjà sur ton
  compte. La fenêtre et le README disent maintenant ce qui se passe : gardé sur ton PC (5 000
  notes au plus), envoyé sur ton compte peu après quand il est connecté, puis effacé de ton PC ;
  sans compte, ça attend sur ton PC. Sur le site, toi seul le vois, dans « Mon commerce », et tu
  peux l'y effacer. Les quatre outils portent « bêta » au lieu de « bientôt ». Ce que le logiciel
  écoute et envoie pour eux ne change pas.
- Les questions pour l'affichage en jeu partent toutes avec l'accès de ton compte. Trois
  partaient sans lui : où en sont tes annonces (onglet Vente), ce que valent tes exemplaires, et
  quels prix sont à relever dans la liste ouverte. Les deux premières donnent le prix le plus bas
  du moment, que le site va réserver aux joueurs connectés. Le site sait donc qui les pose, comme
  pour ce que vaut l'objet ouvert. Un accès refusé te déconnecte, comme partout ailleurs. Le
  README et le « ? » de « Les prix au-dessus de ton HDV » le disent.
- Ce qui est écouté et partagé en plus : le niveau et l'expérience d'un familier ou d'une monture,
  avec son annonce. Le site suit ces objets niveau par niveau ; jusqu'ici il devinait le niveau à
  partir des bonus, parce que le jeu le range dans un champ que le logiciel ne gardait pas. De ce
  champ ne partent que le niveau et l'expérience : ce qu'il porte pour d'autres effets (l'apparence
  d'un Dofus, par exemple) reste de côté. Ajouté à « Voir ce qui est écouté » et au README.
- Forgemagie : « l'objet posé à l'atelier » et « le résultat de chaque rune » ne reconnaissent plus
  que l'atelier de forgemagie. Un ingrédient posé sur un autre établi et le résultat d'un craft
  étaient pris pour de la forgemagie : ils partaient avec tes résultats de forgemagie, comptaient
  dans le suivi de forgemagie de « Mon commerce », et faisaient demander au site les lignes de
  chaque sorte d'ingrédient. Sur un enregistrement de jeu : 144 ingrédients et 2 crafts reconnus
  avant, plus aucun ; sur une séance de forgemagie de 23 runes, rien ne change. Un objet posé au
  concasseur n'est plus reconnu non plus.
- Ton historique de forgemagie, sur ton PC, a une limite : `workshop.jsonl` garde les 40 000
  derniers messages de l'atelier, `forge.jsonl` tes 20 000 dernières runes, les plus anciens
  effacés d'abord. Ils grossissaient sans fin et manquaient au tableau de ce qui reste sur ton
  PC, dans le README. Ils s'écrivent à part, sans jamais faire attendre l'écoute du jeu. À la
  première ouverture, ce que les versions d'avant y avaient écrit pour tes crafts (ingrédients posés sur un
  établi, objets fabriqués, objets posés au concasseur) en est retiré ; tes runes restent.

## 0.3.0

- La fenêtre est rangée en quatre endroits, toujours en bas : Accueil, Allumé, Journal, Logiciel.
  Rien n'est retiré, tout a changé de place.
- L'accueil répond sans rien ouvrir : ton jeu est-il écouté, ton compte est-il connecté, ce qui
  est parti aujourd'hui, où en sont tes points. Ce qui demande ton attention (écoute à autoriser,
  compte à connecter, mise à jour, ligne éteinte) s'y affiche, et seulement quand il y en a.
- « Ce qui est allumé » réunit tous les interrupteurs, rangés par famille comme les outils du
  site : HDV, Serveurs, Combats, Métiers. « Mes outils sur le site » s'appelle « Mon commerce »,
  dans la famille HDV. Les explications sont les mêmes, derrière le « ? ».
- « Aujourd'hui » compte ce qui est parti depuis minuit, famille par famille, et chaque ligne
  ouvre le journal sur sa famille. Le compte est fait sur ton PC à partir du journal : rien de
  plus n'est écouté ni envoyé.
- Le journal se filtre : tout, partagé, pour toi, questions.
- Le fichier du journal ne grossit plus sans fin : il garde 30 jours, puis il est mis de côté à
  la place du précédent et un nouveau commence. Il reste donc 30 à 60 jours sur ton PC. La
  première fois, ton fichier actuel est mis de côté en entier, puis effacé 30 jours plus tard.
- Le compte, « Voir ce qui est écouté », « Retirer l'écoute », le lancement avec Windows et les
  mises à jour sont dans « Logiciel ».
- Tout se fait aussi au clavier : Tab passe d'un bouton à l'autre, de haut en bas, Échap referme
  une explication ou revient en arrière.
- « Autoriser l'écoute » reste sous les yeux : la liste de ce qui est écouté défile au-dessus du
  bouton. Tant que l'écoute n'est pas autorisée, cette liste le dit au lieu d'afficher « écouté ».
- Les mots changent : « À l'écoute de ton jeu » remplace « Connecté au jeu », dans la fenêtre et
  sur l'icône près de l'horloge. « Connecté » ne parle plus que de ton compte.
- Sans compte connecté, la fenêtre dit aussi que les prix au-dessus de ton HDV ne s'affichent
  pas : le logiciel ne peut pas les demander au site.
- Premier lancement : une configuration en trois étapes (ce que DCP écoute, ton compte, ce qui
  est allumé), chacune passable, le tout passable en un clic. Tout y est proposé allumé, tes
  outils de « Mon commerce » compris, et tu éteins ce que tu ne veux pas. Ces outils ne sont pas
  encore sur le site : la fenêtre dit que ce qu'ils notent est gardé sur ton PC d'ici là. Tant qu'elle n'est ni terminée ni
  passée, rien de ton jeu n'est écouté, gardé ni envoyé, pas même le serveur de jeu que tu
  choisis ; l'icône près de l'horloge le dit, et le logiciel ne se lance pas avec Windows. Avant,
  les prix vus entre l'autorisation de l'écoute et la connexion du compte attendaient sur ton PC
  et partaient à la connexion. Si tu utilisais déjà le logiciel, tu ne la vois pas : tes réglages
  s'appliquent tels quels, et tes outils restent éteints si tu ne les avais pas allumés.
- Si tes réglages ne peuvent pas être relus (fichier abîmé), le logiciel ne suppose plus que tout
  est allumé : il repasse par la configuration, n'écoute rien d'ici là, et garde l'ancien fichier
  à côté. Les réglages s'écrivent maintenant de façon à ne plus pouvoir être coupés en deux.
- Mes combats : chaque combat terminé part tout seul sur ton compte, où tu le revois sur le site.
  Il arrive en privé, toi seul le vois ; le site garde tes 10 derniers, et c'est là que tu gardes,
  nommes ou partages. Le logiciel n'a ni liste ni lecteur.
- Ce qui est écouté en plus, pendant un combat : sa carte, les combattants (nom, classe, niveau,
  apparence), les déplacements, les sorts, les dégâts, le résultat. Les messages partent tels que
  le jeu les a écrits : c'est le site qui les lit.
- Un donjon part en un seul morceau. Pour ça, en donjon seulement : les salles traversées, la carte
  d'où tu entres, celle où tu ressors, et l'heure du serveur de jeu à chacune. Hors donjon, tes
  déplacements ne sont pas gardés : seule la dernière carte où tu es arrivé est tenue en mémoire,
  le temps de voir si la suivante est un donjon.
- Le serveur de jeu sur lequel tu joues part avec le combat.
- Le nom des autres joueurs de tes combats part avec le combat ; si tu le partages, tu choisis sur
  le site si ces noms s'affichent. Le nom de ton personnage part aussi, dans tes combats seulement.
- Un interrupteur, « Mes combats », allumé par défaut : éteint, rien de tes combats n'est gardé ni
  envoyé, et ce qui attendait de partir est effacé. Il faut un compte connecté ; ça ne rapporte
  pas de points.
- Ce qui change dans ce qui était écrit : le logiciel ne dit plus qu'il ne retient jamais tes
  combats, tes déplacements ni le nom des autres joueurs. C'est maintenant : jamais en dehors de
  tes combats et de tes donjons, et jamais avec « Mes combats » éteint.
- Chaque combat ou donjon parti a sa ligne dans le journal, marquée « pour toi ».
- La liste des messages d'un combat vient du site, parce qu'elle change à chaque mise à jour du
  jeu. Après une mise à jour du jeu, tant que le site ne la donne pas, aucun combat n'est gardé.

## 0.2.1

- La mise à jour se vérifie dès le lancement : s'il existe une nouvelle version, le logiciel
  l'installe et se relance avant de faire quoi que ce soit. Ensuite il regarde toutes les
  heures, et ne se met à jour tout seul que si Dofus est fermé.
- Un écran d'ouverture le dit : « Recherche de mise à jour… », puis « À jour », ou le
  téléchargement de la nouvelle version avec sa progression.

## 0.2.0

- La collecte de fond : pendant que tu joues, le logiciel note tes minutes de jeu et, pour chaque
  personnage que ton jeu croise sur ta carte, son niveau et sa classe. C'est ce qui permettra au
  site de dire combien de joueurs a un serveur, de quelles classes et de quels niveaux. Le nom
  des personnages ne part jamais.
- En échange : 5 points par heure de jeu avec le logiciel ouvert, sans limite par jour.
- Un interrupteur, « La collecte de fond », allumé par défaut : éteint, rien n'est noté ni envoyé.
- Les mises à jour ne passent plus inaperçues : elles s'installent toutes seules quand Dofus n'est
  pas lancé (interrupteur « Mises à jour automatiques »), jamais pendant que tu joues ; sinon un
  bandeau en haut de la fenêtre te prévient. Quand le site n'accepte plus une version, la fenêtre
  n'affiche plus que la mise à jour à faire.
- Le logiciel dit sa version au site à chaque envoi, pour qu'une version retirée soit refusée.
- Tout ce qui est écouté est déclaré dans `definitions/listened.json` ; un test échoue si la
  fenêtre ou le README ne le disent pas mot pour mot.

## 0.1.2

- Le logiciel ne s'ouvre plus en double : le lancer alors qu'il tourne déjà (dans la zone de
  notification, par exemple après un démarrage avec Windows) ramène sa fenêtre au premier plan.

## 0.1.1

- Installeur : le titre de la première et de la dernière page n'est plus coupé.
- Chaque version publie aussi l'installeur sous le nom `DCP-setup.exe`, pour une adresse de
  téléchargement qui ne change pas :
  https://github.com/dofus-community-project/dcp/releases/latest/download/DCP-setup.exe
- Première version proposée par la mise à jour automatique aux logiciels déjà installés.

## 0.1.0

Première version publiée.

- Écoute passive des messages de l'HDV et de l'atelier de forgemagie reçus par le jeu, par un
  service Windows installé avec l'accord du joueur (`dcp-reader-service.exe`).
- Barre au-dessus de la fenêtre de l'HDV : le moins cher du moment, le prix des bons et des
  beaux jets, les ventes par jour, la valeur de tes exemplaires, la place de tes annonces.
- Marques sur la liste de l'HDV pour les objets dont le prix est à voir.
- Forgemagie (bêta) : le % de réussite de chaque rune sous l'atelier.
- Partage des prix vus à l'HDV et des résultats de runes avec le site, un interrupteur pour
  chacun. Seuls les champs décrits dans `definitions/messages.json` partent.
- Outils du compte (achat-revente, suivi de forgemagie, bénéfices, fil), éteints par défaut :
  chacun fait noter pour ton compte tes achats, ventes, mises en vente, stock, kamas ou runes,
  selon ce dont il a besoin. Le site les affichera plus tard.
- Journal, dans le logiciel, de tout ce qui est parti du PC.
- Connexion du logiciel par le navigateur, avec un code à comparer, sans rien saisir dans le
  logiciel ; points et accès temps réel.
- Mise à jour proposée dans la fenêtre quand une version plus récente est publiée ; rien ne
  s'installe sans clic.
