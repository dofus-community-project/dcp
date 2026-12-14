# Journal des versions

Les versions suivent la forme majeure.mineure.correctif. Chaque version publiée a sa page sur
https://github.com/dofus-community-project/dcp/releases, avec l'installeur et ses empreintes.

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
