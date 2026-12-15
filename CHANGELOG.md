# Journal des versions

Les versions suivent la forme majeure.mineure.correctif. Chaque version publiée a sa page sur
https://github.com/dofus-community-project/dcp/releases, avec l'installeur et ses empreintes.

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
