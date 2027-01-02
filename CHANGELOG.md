# Journal des modifications

Format inspiré de [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/). Numérotation
[SemVer](https://semver.org/lang/fr/). Avant la 1.0, une version mineure peut contenir des
changements incompatibles : ils sont signalés dans les remarques de mise à jour.

## [0.0.9] - 2027-01-02

### Upgrade notes

- One database change (the period of the upcoming deadlines), applied at start-up. Back up first,
  as for each update.
- IMAP mailbox with "delete after import": a message with a small named inline image that its
  text does not show stays in the mailbox and is reported, where this image used to be ignored.
- Confirming a document asks for a second confirmation when a value has changed, or has been
  added, since the page displayed it.
- Import from Mayan EDMS: a mapping file with its own `[dates]` formats must list `%d.%m.%y` to
  read two-digit years.

### Security

- This version fixes vulnerabilities: update as soon as possible. Their details are published
  after the release, in the
  [security advisories](https://github.com/amigne/gedeon/security/advisories).

### Added

- Document page: layout suited to phones (issue #365).
- Upcoming deadlines: the period chosen by each user is remembered (issue #366).

### Fixed

- Phone: the preview no longer covers the form of the document page (issue #363), and the menu is
  folded, so that no page is wider than the screen (issue #364).
- Confirming a document no longer makes final a value that was not displayed (issue #338), and a
  date being typed is no longer erased (issue #402).
- An error sent by the reverse proxy, without a message, is shown (issue #402).
- Late answers no longer act on another page, form or period; a double submission of the same
  form is ignored (issue #345).
- E-mail dialog: it stays open during the sending, and the typed subject is kept (issue #344).
- AI: what is sent for a re-read or a batch run is always what the preview announced
  (issue #342).
- AI: a re-read that is too expensive is refused alone, without suspending the AI for the month
  (issue #339); a document that arrives during a batch run keeps its automatic suggestion
  (issue #336).
- QR-bill: the amount is only suggested for the fields in its currency (issue #340).
- IMAP mailbox: a small named inline image that is left out is reported (issue #333).
- Import from Mayan EDMS: the files of a recorded document are kept after an uncertain commit
  (issue #331), a document is no longer attached to one in the trash (issue #332), a
  correspondent merged in Gedeon is not created again, and two-digit years are read (issue #403).
- Operations guide: how the security fixes of the images arrive (issue #343). `SECURITY.md`:
  migrated documents can be sent to the AI automatically (issue #404).

### Development

- Publishing also requires a green CodeQL run (issue #346); all the required CI jobs are listed
  in `AGENTS.md` (issue #362).
- Dependencies updated (issues #369, #386, #387, #388, #389).
- End-to-end tests: three random failures fixed (issues #398, #410).

## [0.0.8] - 2026-12-26

From this version on, this changelog is written in English.

### Upgrade notes

- No database change since 0.0.7.
- The administration guides have moved to the user guide, in French and in English:
  `docs/users/fr/` and `docs/users/en/`. They are also published in the wiki.
- IMAP mailbox with "delete after import": a message with a part that could not be imported
  stays in the mailbox and is reported, where that part used to be ignored.

### Security

- An unauthenticated client could hold requests open without limit
  ([GHSA-95mv-rrwx-g669](https://github.com/amigne/gedeon/security/advisories/GHSA-95mv-rrwx-g669)).
- A user with an account could block the server with oversized lists or forms
  ([GHSA-92pc-5r8v-4vrm](https://github.com/amigne/gedeon/security/advisories/GHSA-92pc-5r8v-4vrm)).

### Added

- Tutorial with screenshots, in French and in English (issue #295).
- Installation, operations, backup and Mayan migration guides in English (issue #296).
- Audit log: every action has a readable label (issue #185).

### Fixed

- IMAP mailbox: a named inline part of an unexpected type is imported according to its actual
  content; a part left out is reported (issue #174).
- IMAP mailbox: a text file named only by `Content-Disposition` is treated as an attachment,
  not as the text of the message (issue #233).
- IMAP mailbox: the attachments of a message stay grouped when the import is retried after an
  error (issue #202).
- Sources: the tags and notes of a source are saved together with the document, so an error
  just after the import no longer loses them (issue #203).
- Upload: files with the same name no longer make the page lose the report of the upload
  (issue #183).
- Splitting a document offers to save the changes in progress instead of losing them
  (issue #217).
- Document page and list: the end of an action no longer changes the page after the user has
  left (issue #218).
- Document page: the error of a refused AI suggestion stays displayed (issue #219), and the
  processing is still tracked after a network error (issue #221).
- Continuous filing: a message is shown when the next document cannot be fetched (issue #220).
- Confirmation dialogs close when the page changes (issue #222).
- Folder: removing a document no longer clears the input in progress (issue #223).
- Filing settings: "Resume" keeps the settings that are not saved yet (issue #224).
- My account, audit log and users: errors are shown, and the list keeps the actual role after a
  refused change (issues #225, #226, #227).
- User guide: where doubtful reading is shown, and what postponing a deadline does (issues #186,
  #187).

### Development

- Development rules in `AGENTS.md`; the version is held by `VERSION` and checked in CI (issues
  #287, #288, #323).
- CI: linting of the interface, scripts, Dockerfile and workflows (issue #290), CodeQL (issue
  #291), secret detection (issue #292), scan of the image and of all dependencies, also every
  week (issue #293), unit tests of the interface (issue #294), Dependabot for Cargo and npm
  (issue #289).

## [0.0.7] - 2026-12-25

### Remarques de mise à jour

- Dossier surveillé en lecture seule : les fichiers laissés de côté jusqu'ici (au-delà des
  100 plus récents) sont importés après la mise à jour, 100 par relève.
- De nouvelles alertes peuvent apparaître pour des problèmes qui existaient déjà : fichier
  illisible dans un dossier surveillé, sauvegarde qui n'a jamais réussi.
- Fusion de documents : refusée tant qu'une relecture par l'IA est en cours pour l'un d'eux,
  pendant une heure au plus.

### Corrigé

- Suppression définitive : si elle échoue, le document reste dans la corbeille avec ses
  fichiers. Des fichiers impossibles à effacer ne restent plus parmi les documents ; le
  worker réessaie toutes les heures (issue #166).
- Modification simultanée d'une fiche : enregistrer ou valider n'annule plus ce qu'une
  autre personne ou le traitement vient de modifier. La fiche n'envoie que les champs
  changés (issue #167).
- Lancer une commande `gedeon` pendant un dépôt ne fait plus échouer celui-ci. Les
  téléversements abandonnés sont supprimés par le worker après 24 heures (issue #173).
- Fusion, détachement et découpage : un fichier abîmé sur le disque est refusé au lieu
  d'être copié avec une nouvelle empreinte (issue #215).
- `metadata.json` : deux écritures simultanées pour un même document n'échouent plus, et
  le fichier décrit toujours le dernier état (issue #179).
- Ajouts simultanés de fichiers au même document : tous sont gardés, à la suite, même
  s'ils portent le même nom (issue #212).
- Fusion : elle s'applique en entier ou pas du tout. Si un fichier est ajouté à l'un des
  documents pendant la fusion, elle est refusée au lieu de le perdre (issue #211).
- Sauvegarde : une sauvegarde interrompue par un arrêt brutal du worker est signalée comme
  un échec, et l'alerte « aucune sauvegarde réussie depuis plus de deux jours » part aussi
  si aucune n'a jamais réussi (issue #171).
- `gedeon backup` lancé à la main affiche et journalise l'empreinte SHA-256 de l'archive,
  comme la sauvegarde planifiée (issue #172).
- Nouveau traitement d'un fichier : l'ancienne version OCR n'est supprimée qu'une fois la
  nouvelle enregistrée. Un arrêt entre les deux ne fait plus signaler un faux fichier
  manquant par la sauvegarde (issue #205).
- Restauration : `--key-out` et `--config-out` qui désignent le même fichier écrit de deux
  façons (`cle` et `./cle`) sont refusés avant l'import, et non après (issue #236).
- Sauvegarde incomplète : l'archive est signalée dans la liste des archives, avec le nombre
  de fichiers manquants. Une archive à qui il en manque davantage ne remplace plus la
  précédente (issue #231).
- Dossier surveillé : un fichier que Gedeon ne peut pas lire met la source en erreur au lieu
  d'être ignoré en silence. Un fichier daté dans le futur est importé (issue #168).
- Dossier surveillé en lecture seule : tous les fichiers sont importés, 100 par relève, et
  non plus seulement les 100 plus récents. L'erreur indique combien attendent encore
  (issue #232).
- Boîte IMAP : un objet de message contenant un caractère nul ne fait plus perdre le
  rapport de relève (issue #170).
- Boîte IMAP : cent messages en erreur permanente n'empêchent plus de relever les suivants
  (issue #201).
- Alerte de source : un message ou un fichier en erreur a sa propre alerte. Il ne masque
  plus une vraie panne de la source survenue ensuite (issue #204).
- `gedeon user reset-totp` ferme les sessions du compte, comme la réinitialisation depuis
  l'interface (issue #162).
- Changement de mot de passe : le mot de passe et la fermeture des sessions sont
  enregistrés ensemble. Une connexion en cours avec l'ancien mot de passe est refusée
  (issue #165).
- CI : l'audit des dépendances de l'interface porte sur toutes les dépendances ; il n'en
  contrôlait aucune (issue #184).
- Publication d'une version : refusée si le commit étiqueté n'est pas sur `master` ou si la
  CI n'y a pas réussi (issue #228).
- Guide de l'utilisateur : publié dans le wiki à chaque version, même s'il n'a pas changé
  (issue #238).
- Recherche : les mots répétés sont aussi retirés quand elle commence ou finit par « or »
  (issue #191).
- Découpage d'un PDF : la place occupée sur le disque pendant l'opération est limitée à
  1 Gio, ou trois fois la taille de l'original (issue #190).
- Détachement d'un fichier qui échoue : la copie déjà créée ne reste plus comme un document
  de plus (issue #176).
- Échecs partiels (issue #182) : une découpe qui échoue ne laisse plus de morceaux, un dépôt
  plus de fichiers sans document ; la purge automatique de la corbeille ne s'arrête plus à un
  document déjà supprimé.
- Fusion : une relecture par l'IA prête à valider n'est plus perdue avec le document réuni ;
  la fusion attend la fin d'une relecture en cours (issue #214).

## [0.0.6] - 2026-12-24

### Remarques de mise à jour

- Une sauvegarde est maintenant en échec si des fichiers de documents manquent sur le
  disque. Si cela arrive après la mise à jour, l'alerte signale un problème qui existait
  déjà : voir `docs/sauvegarde.md`.
- QR-factures numérisées déjà traitées : leur code n'est pas relu tout seul. Pour un
  document, « Relancer le traitement » sur sa fiche. Pour toutes les factures sans code
  lu, sans refaire l'OCR, une fois Gedeon à jour :

  ```bash
  docker compose exec -T db psql -U gedeon -d gedeon -c "INSERT INTO jobs (kind, document_id, priority) SELECT 'process_document', id, 100 FROM documents WHERE deleted_at IS NULL AND jsonb_typeof(extracted->'qr_bill') = 'null' AND gedeon_unaccent(content) ~* 'section paiement|zahlteil|payment part|sezione pagamento' ON CONFLICT DO NOTHING"
  ```

### Ajouté

- Interface en anglais, en plus du français. La langue suit celle du navigateur ; chacun
  peut en choisir une autre dans « Mon compte ». Les dates, nombres et montants suivent la
  langue, au format suisse. Les e-mails envoyés par Gedeon et les messages d'erreur du
  serveur restent en français (issue #138).
- Guide de l'utilisateur illustré, en français et en anglais, dans `docs/users/` : dépôt,
  classement, recherche, échéances, compte et administration. Il est publié dans le wiki
  du dépôt à chaque version (issue #137).

### Corrigé

- QR-factures numérisées : un code net que Gedeon ne trouvait pas, ou dont il relevait mal
  les points, est maintenant lu, et son QR de paiement reste identique à celui de la
  facture. Si aucun code n'est lu alors qu'une section de paiement est repérée, la fiche
  et les journaux le signalent (issue #136).
- Recherche : « 3ème », « 1ère » et les autres mots mêlant chiffres et accents sont de
  nouveau surlignés dans les extraits (issue #132).
- Recherche : l'extrait n'est plus lent quand la recherche et le document répètent les mêmes
  mots des milliers de fois (issue #132).
- Un très long texte fait de mots tous différents ne fait plus échouer l'indexation du
  document : seul son début est cherchable (issue #132).
- Le sélecteur de fichier du navigateur ne s'affiche plus sous la zone de dépôt ni sur la
  fiche, en double du bouton. Les choix du chiffrement (réglages de l'e-mail) et des
  fichiers à envoyer sont alignés avec leur texte.
- « Vider la corbeille » annonce le nombre réel de documents effacés, même quand la liste
  est filtrée (issue #140).
- Modification en lot avec « Valider » : seuls les documents cochés au départ sont
  confirmés (issue #199).
- Fiche : ajouter à un dossier, lier un document ou ajouter un fichier n'efface plus les
  modifications non enregistrées (issue #159). Une réponse en retard n'affiche plus un
  document à la place d'un autre (issue #160), et « Valider et suivant » suivi de
  « Passer » ne confirme plus le document suivant (issue #161). Ctrl+Entrée maintenu, ou
  derrière une boîte ouverte, ne valide plus rien (issue #198). Ce qui est saisi pendant
  l'enregistrement est gardé (issue #200). L'outil de découpage se
  ferme en changeant de document (issue #188).
- Fusion, détachement et découpage : aucun fichier n'est perdu s'il ne passe plus les
  contrôles actuels (issue #142), et les pages relues par l'IA sont conservées
  (issue #157).
- Un document restauré de la corbeille avant d'avoir été traité l'est maintenant
  (issue #156).
- Dossier surveillé : un fichier modifié ou remplacé pendant son import reste en place
  (issue #147). Un fichier ou un message en erreur ne bloque plus les suivants ; la source
  est signalée en erreur (issue #150), aussi quand Gedeon ne peut pas retirer un fichier
  importé (issue #195).
- IMAP, « Supprimer le message » : un message qui n'a pas été entièrement importé est
  marqué lu et laissé dans la boîte (issue #146), de même si la pièce n'existe plus que
  dans la corbeille (issue #193) ou si le texte à conserver n'a pas été enregistré. Le
  texte d'un message en plusieurs parties, ou en HTML, est conservé en entier (issues #194, #229).
- Sauvegarde : elle échoue, avec alerte, si des fichiers de documents manquent sur le
  disque ; l'archive est gardée à part et les précédentes ne sont pas supprimées
  (issue #148).
- Restauration : `--key-out` et `--config-out` sont vérifiés avant l'import (issue #149).
- Fusion de correspondants : les règles de classement suivent (issue #153). Fusion
  d'étiquettes : un refus de l'étiquette fusionnée ne retire plus l'autre (issue #155).
- Garde-fou de l'auto-confirmation : une fusion ou un recalcul ne compte plus comme une
  erreur (issue #154), et une catégorie corrigée à la main est toujours comptée
  (issue #196).
- Un document garde une valeur de liste renommée ou retirée du champ, et s'enregistre
  normalement (issue #197).
- Renommer ou fusionner un élément utilisé par plus de 50 documents répond tout de suite ;
  le worker met les documents à jour ensuite (issue #158).
- IA : une réponse coupée n'est plus prise pour une réponse vide, ce qui pouvait faire
  payer un lot deux fois (issue #145). Une réponse inutilisable ne bloque plus une reprise
  par lots (issue #151).

### Sécurité

- Désactivation de la double authentification : un code faux compte comme un mot de passe
  faux (session fermée au cinquième) et est journalisé (issue #141).
- Une modification va à son terme même si le navigateur coupe la connexion : un e-mail
  envoyé est toujours journalisé et compté (issue #144). Une archive ZIP abandonnée ne
  reste plus sur le disque (issue #143).
- Reprise par lots : un document confirmé depuis le lancement n'est plus envoyé au
  fournisseur d'IA (issue #152).
- La sortie des outils de lecture de PDF est plafonnée en mémoire : un PDF piégé ne peut
  plus faire arrêter le worker (issue #189).
- QR-factures : une image piégée, couverte de repères de QR-code, ne bloque plus le
  traitement des documents. La lecture du code s'arrête après quelques secondes par page
  (issue #139).

## [0.0.5] - 2026-12-23

### Remarques de mise à jour

- La mise à jour réindexe tous les documents pour la recherche ; Gedeon démarre ensuite.
  Comptez une à quelques minutes pour 8 000 documents.
- QR de paiement : les factures déjà lues gardent un code au même contenu, mais dessiné
  autrement que sur la facture. Pour obtenir le dessin identique, relancez le traitement
  du document.

### Ajouté

- Pied de page sur toutes les pages, une fois connecté : version de Gedeon (lien vers le
  journal des modifications), code source et licence. La version n'est plus affichée sur
  l'accueil seulement (issue #117).
- Format des pages générées : A4 (par défaut) ou Letter, au choix de l'administrateur
  (Paramètres › Pages générées), pour le PDF que Gedeon produit à partir d'un fichier
  texte. Il s'applique aux prochains rendus (issue #56).

### Modifié

- QR de paiement : le code affiché est désormais identique à celui de la facture, module
  pour module (même taille, même masque, même découpage), et peut donc se comparer à
  l'œil. Les erreurs de lecture d'un scan sont corrigées. Si un code sort de
  l'ordinaire, Gedeon affiche comme avant un code au même contenu (issue #115).
- Fiche d'une QR-facture : le bouton « Afficher le QR de paiement » est placé juste sous
  l'aperçu du document, au lieu de la carte « QR-facture » en bas de page (issue #116).
- CI et publication : les images de base sont de nouveau téléchargées depuis Docker Hub,
  avec un compte, au lieu du miroir `mirror.gcr.io` (issue #57).
- Recherche nettement plus rapide sur une grande base : les documents trouvés par
  tolérance aux fautes ne sont cherchés que s'il y a moins de 50 correspondances exactes
  (ils étaient de toute façon classés après), et une seule fois par requête
  (issue #118).
- Recherche d'un mot rare ou mal orthographié : moins d'une seconde au lieu de plusieurs
  sur quelques milliers de documents. Les résultats approchés changent (issue #118) :
  - ils contiennent chaque mot cherché, à deux fautes près au plus (une pour un mot de
    quatre lettres ; deux lettres inversées comptent pour une), ou un mot plus long qui le
    contient. Les mots simplement ressemblants ne sont plus proposés ;
  - les mots cherchés n'ont plus besoin de se suivre dans le document ;
  - un nombre est cherché tel quel, ou comme partie d'un numéro plus long ; les chiffres
    d'une référence (« FA2024001 ») ne tolèrent pas de faute.
- Une recherche est interrompue au bout de 30 secondes par étape (issue #123).

### Corrigé

- Recherche : un mot collé à un autre par une barre oblique (« Genève/Lausanne »),
  un guillemet ou un tiret long est trouvé (issue #124). Une date ou un terme
  avec une barre oblique (« 15/03/2024 ») reste cherché en entier.

### Sécurité

- Un texte contenant de très longues suites sans espace n'occupe plus Gedeon pendant
  plusieurs minutes à l'indexation et dans les recherches (issue #123).

## [0.0.4] - 2026-12-22

### Remarques de mise à jour

- Avec la recherche par le sens activée, le serveur web garde le modèle chargé : environ
  250 Mo de mémoire en plus, en permanence. Sur une petite machine, rétablissez la
  libération avec `GEDEON_SEMANTIC__IDLE_MINUTES=10`.
- Sans paramètre `sort`, l'API liste les documents par date du document (la plus
  récente d'abord) et non plus par date d'ajout. Un script qui comptait sur l'ordre
  d'ajout doit passer `sort=added`.

### Ajouté

- Fiche d'une QR-facture : « Afficher le QR de paiement » montre le code d'origine en
  grand (correction M, croix suisse), à scanner avec l'appli bancaire, avec le
  créancier, le compte, le montant et la référence à contrôler. Gedeon conserve
  désormais le contenu exact du code à la lecture ; pour une facture lue par une version
  antérieure, relancez le traitement du document (issue #107).
- Liste des documents : tri en cliquant sur l'en-tête d'une colonne (titre, date,
  catégorie, correspondant, date d'ajout ou de suppression), un second clic inverse le
  sens ; une flèche montre la colonne et le sens en cours. Chaque tri existe dans les
  deux sens, dans la liste déroulante comme dans l'API (`sort=title_desc`,
  `date_asc`, `category`, `correspondent_desc`, `deleted_asc`…) (issue #100).

### Modifié

- Liste des documents : tri par défaut sur la date du document, la plus récente
  d'abord (documents sans date à la fin), au lieu de la date d'ajout ; avec une
  recherche, la pertinence ; dans la corbeille, la date de suppression. Un appel de
  l'API sans `sort` suit ce nouveau défaut : passez `sort=added` pour l'ordre
  d'ajout (issue #100).
- Recherche par le sens : le serveur web charge le modèle dès le démarrage (ou dès qu'il
  est téléchargé) et le garde, au lieu de le libérer après 10 minutes sans recherche ;
  la première recherche n'attend plus son chargement. `semantic.idle_minutes` vaut
  désormais 0 (jamais) ; une valeur positive rétablit la libération, pour une petite
  machine. La durée de chaque étape d'une recherche est journalisée au niveau `debug`
  (issue #102).
- Construction du frontend (image Docker et CI) avec Node 24, la version LTS active, au
  lieu de Node 22. Dependabot ne propose plus de version majeure de Node (issue #106).

### Sécurité

- QR-facture : un caractère nul dans le code faisait échouer le traitement du document,
  qui restait sans texte cherchable ni classement. Il est désormais retiré (issue #109).
- QR de paiement : proposé seulement si le contenu du code est strictement conforme
  (montant bien formé, clé de l'IBAN juste, aucun caractère de contrôle ou invisible),
  pour que les données montrées soient celles que lira l'appli bancaire. Une facture au
  code non conforme reste lue et classée (issue #110).
- QR de paiement : la fenêtre avertit que Gedeon n'a pas vérifié le compte du créancier.
  SECURITY.md décrit ce risque, lié à la QR-facture comptée comme preuve à 100 %
  (issue #111).

### Corrigé

- Sources avec plusieurs workers : une même source pouvait être relevée par deux workers
  en même temps, et chaque fichier ou message importé deux fois. Chaque source est
  désormais réservée et relevée sous un verrou qui lui est propre (issue #99).
- Fiche d'un document en cours de traitement (juste après une découpe, par exemple) :
  « Aperçu en préparation… » au lieu d'un aperçu cassé, cartes « Échéances » et
  « Lecture du texte » affichées à la fin du traitement ; une erreur de chargement
  passagère disparaît au chargement suivant (issue #86).
- Fiche d'un document : « ← Documents » ramène à la liste telle qu'on l'a quittée (même
  onglet, filtres, recherche et tri) au lieu de l'onglet « Tous » (issue #89).

## [0.0.3] - 2026-12-17

### Remarques de mise à jour

- `compose.yaml` ne construit plus l'image : par défaut, il utilise l'image publiée de sa
  version (`ghcr.io/amigne/gedeon:X.Y.Z`). Si vous construisiez avec
  `docker compose up -d --build`, construisez l'image à part (`docker build -t gedeon:local
  -f docker/Dockerfile .`) et indiquez `GEDEON_IMAGE=gedeon:local` dans `.env`
  ([docs/exploitation.md](docs/users/fr/exploitation.md#construire-limage)).
- L'image de la base est désormais fixée par sa version et son empreinte
  (`pgvector/pgvector:1.0.0-pg18-trixie@sha256:…`, la même image que celle de la 0.0.2).
  Récupérez le nouveau `compose.yaml` ; si vous fixez l'image de `db` vous-même, voir
  [docs/exploitation.md](docs/users/fr/exploitation.md#image-de-la-base-fixée-par-son-empreinte-mise-à-jour-de-pgvector).
- Deux migrations, instantanées. La seconde crée les **envois** et y convertit les
  dossiers créés par le découpage d'un scan : dossiers sans notes, d'au moins deux
  documents, tous issus d'un découpage, et absents des recherches enregistrées. Le titre
  de ces dossiers n'est pas conservé ; les autres dossiers ne changent pas. Le worker
  réécrit ensuite le `metadata.json` des documents concernés.
- **Valeurs candidates (F-64)** : une migration **irréversible** convertit les états
  (`classé` → `confirmé`, `à classer` et `à vérifier` → `non confirmé`), reconstitue les
  candidates à partir des valeurs, suggestions et propositions existantes, puis supprime
  les anciennes colonnes. Sauvegardez avant la mise à jour. Détails :
  [docs/exploitation.md](docs/users/fr/classement-automatique.md#passage-au-modèle-des-candidats-migration-irréversible).
- Le créancier d'une QR-facture n'est plus reconnu « contenu dans » un nom : seul un nom
  ou un alias identique (sans accents, casse ni espaces) correspond ; sinon le
  correspondant est créé. Ajoutez des alias si besoin.
- **Connexion** : une migration instantanée ajoute la table `known_devices` (appareils
  connus) et trois colonnes à `users`. Chaque navigateur reçoit à la connexion un second
  cookie, `__Host-gedeon_device`, valable un an. Une activation de la double
  authentification commencée avant la mise à jour est à recommencer. Derrière un reverse
  proxy, vérifiez qu'il écrase ou complète l'en-tête `X-Forwarded-For` (voir
  [docs/installation.md](docs/users/fr/installation.md)).
- **Fichiers texte** : une migration instantanée ajoute la colonne `charset` à
  `document_files`. Un fichier texte qui contient un caractère de contrôle (séquences
  d'échappement d'un journal coloré, par exemple) au-delà de ses 8 premiers Kio, ou
  n'importe où en UTF-8, est désormais refusé au dépôt.
- **Correspondants** : créer ou renommer un correspondant avec le nom ou l'alias d'un
  autre (sans accents, casse ni espaces) est désormais refusé. Les correspondants
  existants ne changent pas ; fusionnez les doublons si besoin.
- **Boîtes IMAP** : par défaut, seuls les messages dont le serveur de réception
  authentifie l'expéditeur sont importés (`dmarc=pass` pour le domaine du `From`, ou
  SPF/DKIM alignés sur ce domaine) ; un message sans verdict, ou à plusieurs `From`, est
  ignoré avec son motif dans le rapport de la source. Si un expéditeur légitime est
  refusé, décochez **Exiger un expéditeur authentifié** dans les réglages de la boîte
  (**Paramètres › Sources** ; réglage par boîte, activé par défaut, y compris pour les
  boîtes existantes ; [docs/installation.md](docs/users/fr/installation.md)). Modifier le serveur, le port ou
  l'identifiant d'une boîte IMAP demande désormais de ressaisir son mot de passe.
- **Limites de mémoire** : récupérez le nouveau `compose.yaml`. Il plafonne la mémoire
  du serveur web à 1 Go et celle du worker à 4 Go (`mem_limit`), et le nombre de
  processus à 512 par conteneur (`pids_limit`). Ce sont des maximums, pas des
  réservations : une VM de 3 Go convient toujours. Pour les ajuster, définissez
  `GEDEON_APP_MEM_LIMIT` et `GEDEON_WORKER_MEM_LIMIT` dans `.env` (par exemple
  `GEDEON_WORKER_MEM_LIMIT=6g`), puis `docker compose up -d`. Gardez au moins 2,5 Go
  pour le worker, 400 Mo de plus avec la recherche par le sens. Détails :
  [docs/exploitation.md](docs/users/fr/exploitation.md#limites-de-mémoire-et-de-processus).
- Les images de plus de 100 Mpx ne sont plus analysées : leur traitement échoue avec
  « image trop grande ». Réduisez leur résolution et déposez-les de nouveau.
- **Secrets rechiffrés au premier démarrage** : une migration ajoute la table
  `secrets_format`, puis Gedeon rechiffre une fois les secrets en base (TOTP, mots de
  passe IMAP et SMTP, clé d'API de l'IA) au nouveau format, lié à leur emplacement. Le
  journal l'indique (`secrets rechiffrés au nouveau format`). Rien à faire, mais gardez la
  même clé maîtresse : avec une autre clé, les secrets restent tels quels (avertissement
  `secrets indéchiffrables…`) et le rechiffrement reprend au démarrage suivant. Une
  sauvegarde antérieure restaurée est rechiffrée de la même façon au démarrage. Un retour
  à une version précédente ne lit plus les secrets rechiffrés : il faudrait les ressaisir.
- `gedeon restore` demande désormais confirmation après avoir affiché le résumé de
  l'archive. Dans un script (sans terminal), ajoutez `--yes`.
- **HSTS** : avec le cookie sécurisé (`session.cookie_secure = true`, par défaut), Gedeon
  envoie désormais `Strict-Transport-Security: max-age=31536000`. Un navigateur qui a vu
  cet en-tête refusera HTTP pour ce nom d'hôte pendant un an : ne repassez pas une
  instance en HTTP sous le même nom. Un en-tête posé par votre reverse proxy reste
  prioritaire. Détails : [docs/installation.md](docs/users/fr/installation.md#5-https).
- **Boîtes IMAP** : une migration ajoute le réglage facultatif « serveur de confiance ».
  Renseignez-le pour chaque boîte (identifiant écrit par votre serveur de messagerie au
  début de l'en-tête `Authentication-Results`, par ex. `mx.example.ch`). Désormais, un
  courriel en échec SPF n'est plus sauvé par une signature DKIM d'un **autre** domaine que
  celui de l'expéditeur : des messages de listes de diffusion ou transférés, acceptés
  jusqu'ici, sont ignorés (ils figurent dans le compte rendu de la source). Autorisez
  plutôt l'adresse d'origine, ou relevez une boîte qui les reçoit directement.
- **Dossiers surveillés** : un sous-dossier surveillé qui est un lien symbolique est
  désormais refusé (erreur sur la source), de même que `erreurs/` et `doublons/` ;
  remplacez-les par de vrais dossiers.
- **Auto-confirmation** : l'accord de l'IA avec une méthode de Gedeon qui lit le même
  texte (nom reconnu, catégorie habituelle, documents semblables) ne compte plus que pour
  la plus forte des deux. Sans règle, QR-facture ou import qui les
  appuie, la catégorie et le correspondant ne sont plus auto-confirmés : moins de
  documents passent `auto-confirmé`. La date n'est pas concernée. Les documents non
  confirmés sont recalculés au fil des traitements ; pour tout recalculer, désactivez
  puis réactivez l'auto-confirmation.
- Correspondants « créés automatiquement » : leurs alias ne sont plus repris de l'IA, et
  tant qu'un humain ne les a pas modifiés, leur nom n'est plus recherché dans le texte des
  documents. Un alias identique (sans accents, casse ni espaces) au nom ou à l'alias d'un
  autre correspondant est refusé. Au plus 500 règles de classement.

- **Connexion par adresse** : une migration instantanée crée la table `login_failures`
  (échecs par compte et adresse d'origine) et ajoute une colonne à `sessions`. Les
  verrous en cours avant la mise à jour sont levés. Le verrouillage ne bloque plus le
  compte entier, seulement l'adresse d'où viennent les échecs. Un changement de mot de
  passe oblige désormais chaque navigateur à se reconnecter une fois pour redevenir
  « appareil connu ».
- **Administration des comptes** : un administrateur ne peut plus réinitialiser son
  propre mot de passe ni retirer sa propre double authentification depuis la page des
  utilisateurs ; il passe par **Mon compte** (mot de passe actuel demandé). Retirer la
  double authentification d'un compte ferme désormais ses sessions.
- **Retrait d'un fichier** : un fichier retiré d'un document n'est plus supprimé
  aussitôt ; il part dans la corbeille comme un document à part et y suit le délai de
  purge habituel.
- **Titre automatique** (issue #91) : migration rapide. Deux colonnes de réglage et une
  colonne `documents.title_source` (origine du titre) ; seule cette colonne est écrite
  pour les documents existants : `import` pour ceux de `gedeon-migrate-mayan` (ou ayant
  un identifiant d'origine), `file` si le titre est exactement celui tiré du nom du
  premier fichier, `user` sinon. Aucun titre n'est modifié, aucun traitement n'est
  relancé, et la fonction reste **désactivée** (modèle vide) tant qu'un administrateur
  ne règle pas de modèle. Les `metadata.json` existants ne reçoivent `title_source`
  qu'à leur prochaine réécriture ; `gedeon rebuild` déduit l'origine des anciens
  fichiers avec la même prudence.
- **Garde-fou de l'auto-confirmation** (issues #87, #88, #95) : migration instantanée
  (trois colonnes). L'étiquette `from:mayan` existante est marquée **technique** ; si
  vous aviez choisi un autre nom d'étiquette de provenance, cochez « Étiquette
  technique » dans **Paramètres › Étiquettes**. Les contrôles déjà validés gardent leur
  mesure d'origine (toute correction comptait comme une erreur) ; le garde-fou ne compte
  que ceux validés depuis la dernière activation ou reprise.

### Ajouté

- **Titre automatique d'après un modèle** (issue #91), réglé dans **Paramètres ›
  Classement automatique** : par exemple `{correspondant} : {catégorie} {date}` donne
  « EDL SA : Facture 14.10.2026 ». Calculé à l'auto-confirmation et à la validation, puis
  recalculé après correction de la catégorie, du correspondant ou de la date, tant que le
  titre est celui du nom du fichier ou déjà calculé ; un titre saisi ou importé n'est
  jamais remplacé, sauf par **Appliquer ce titre** sur la fiche. Action « Appliquer aux
  documents existants » (en tâche de fond). Génération inscrite au journal
  (`document.title_generated`) ; `metadata.json` indique l'origine du titre
  (`title_source`).

- `.env.example` : modèle commenté du fichier `.env` (`cp .env.example .env`), avec
  toutes les variables de `compose.yaml`.
- **Valeurs candidates et auto-confirmation** (F-64, issue #8) : chaque champ de
  classement reçoit des candidats (humain, import, Gedeon, IA) avec leur confiance ; la
  valeur retenue est écrite sur le document, avec sa provenance dans `metadata.json`.
  Nouveaux états `non confirmé`, `auto-confirmé`, `à contrôler` et `confirmé` ; **Valider**
  (aussi en lot) et **Renvoyer à classer** ; réglage de l'auto-confirmation (activée par
  défaut, seuil 85 %, écart 30 points), journalisé.
- **Candidats de Gedeon** (F-64, issue #9) : confiance réglable par règle (50 à 100 %,
  75 % par défaut) ; QR-facture à 100 %, créancier comparé à l'identique et créé s'il est
  absent (marque « créé automatiquement », filtre dans la liste des correspondants) ;
  action d'administration « réappliquer les règles aux documents non confirmés ».
- **Migration et reprise dans le modèle des candidats** (F-62, F-64, issue #13) :
  `gedeon-migrate-mayan` verse les valeurs de Mayan comme candidats `import` (75 %,
  réglable ; 50 % pour la date de création Mayan reprise par `date_fallback = "created"`)
  et n'attribue plus de statut (fin de la règle « classé si tout concorde ») ;
  l'état est calculé par Gedeon après la lecture, l'IA passant par l'appel direct (un
  document migré compte comme arrivé à sa date d'import). Estimation du coût de l'IA
  avant l'import, rapport final des états, option `--wait`. La reprise par lots devient
  « reproposer par lots » : documents non confirmés seulement, résultats versés comme
  candidats de l'IA ; marque `ai_gap`, son filtre et l'écran des écarts supprimés. La
  section `[check]` du fichier de correspondances est ignorée.
- **Candidats à l'écran** (F-64, issue #12) : sur la fiche, badge d'état, champs qui
  bloquent l'auto-confirmation, valeurs candidates de chaque champ avec sources et
  score, choix d'un clic, étiquettes proposées à ajouter, historique des propositions ;
  boutons **Valider**, **Enregistrer** et **Renvoyer à classer** (aussi pour un document
  à contrôler). Dans la liste, filtre « champs obligatoires manquants » et documents à
  contrôler mis en avant. Confiances des sources réglables. Textes du classement
  regroupés dans `frontend/src/lib/texts.ts`.
- **Échantillon « à contrôler »** (F-64, issue #11) : tirage au hasard parmi les
  documents qui seraient auto-confirmés (100 %, puis 10 %, puis 2 %, réglables, repris à
  chaque activation) ; taux d'erreur mesuré à la validation, par champ et par niveau de
  l'IA ; garde-fou qui suspend l'auto-confirmation au-delà de 5 % d'erreurs sur les 100
  derniers contrôles, avec alerte et reprise manuelle ; écran **Paramètres › Classement
  automatique**.
- **IA et candidats** (F-60, F-64, issue #10) : un niveau de confiance par valeur
  (élevé, moyen, faible : 75, 50 et 25 %, réglables) ; proposition pour tout nouveau
  document, migration comprise, sauf minimum déjà à 100 % ; état calculé après la
  réponse de l'IA ; correspondant nouveau créé quand il est retenu au niveau moyen ou
  élevé ; documents « en attente de l'IA » au plafond, rattrapés dans l'ordre
  d'arrivée ; remise à zéro du compteur du mois par un administrateur, journalisée.
- Commande `gedeon backup keygen` : génère une clé age post-quantique pour les
  sauvegardes, comme `age-keygen -pq`, sans installer age 1.3 (issue #1). La clé privée va
  dans un fichier (`-o`, mode 600, jamais écrasé) ou sur la sortie standard, la clé
  publique s'affiche sur la sortie d'erreur. La documentation des sauvegardes en fait la
  méthode principale (`docker run` ou `docker compose run -T`), `age-keygen -pq` restant
  une alternative.
- **Envois** : documents reçus ou expédiés ensemble, distincts des dossiers (issue #4).
  Les morceaux d'un scan découpé, un fichier détaché de son document et les documents
  issus d'un même courriel forment un envoi ; la fiche montre les autres documents du
  même envoi et permet d'en retirer le document. Repris par `gedeon rebuild`
  (`metadata.json`).
- « Vider la corbeille » (administrateurs) : supprime définitivement tout son contenu en
  une fois, après confirmation ; journalisé (issue #4).
- Reprise du fonds par l'IA : les documents en échec (refus du filtre de sécurité,
  réponse interrompue, erreur du lot) sont signalés pour un classement à la main
  (issue #7). Motif lisible dans un encadré de la fiche, filtre « Échec de l'IA » dans la
  liste, nombre d'échecs et lien « Voir les échecs » dans la carte de la reprise. L'échec
  s'efface à la proposition réussie suivante ou au classement du document ; il reste
  visible sur un document déjà classé.
- **Fichiers texte** (`text/plain`, issue #2) : un `.txt` (ou `.md`, affiché tel quel)
  en UTF-8, avec ou sans BOM, ou en Windows-1252 / Latin-1, est accepté par le dépôt, les
  dossiers surveillés, les boîtes e-mail et `gedeon-migrate-mayan` (corps de courriels
  enregistrés par Mayan). L'original est conservé ; le texte, converti en UTF-8, est lu
  sans OCR ; Gedeon écrit lui-même, sans outil externe, un rendu PDF (A4, Courier,
  lignes coupées, pagination) pour l'aperçu, la vignette, le ZIP et l'envoi par e-mail.
  5 Mo au plus par fichier texte (« fichier texte trop volumineux »), soit le texte
  conservé par fichier. Le HTML reste refusé. Les fichiers texte déjà stockés reçoivent
  leur rendu au prochain retraitement. Relancer `gedeon-migrate-mayan` importe les
  fichiers texte qui avaient échoué. Voir
  [docs/exploitation.md](docs/users/fr/exploitation.md#formats-acceptés).
- Mise à jour automatique de l'extension pgvector au démarrage (`ALTER EXTENSION vector
  UPDATE`) quand l'image de la base en apporte une version plus récente ; testée par
  `scripts/test-upgrade-db.sh` depuis pgvector 0.8.1.
- **Description des catégories** (F-24, issue #17) : description facultative par
  catégorie (une ligne, 300 caractères au plus, validée par le serveur), saisie dans
  **Paramètres › Catégories**. Elle suit le nom de la catégorie dans le catalogue envoyé
  à l'IA (F-60), neutralisée comme les noms, pour départager des catégories voisines
  (Information et Courrier, Quittance et Ticket de caisse…). Migration instantanée (une
  colonne facultative). `gedeon-migrate-mayan` : section facultative `[categories]` du
  fichier de correspondances, pour créer des catégories ou compléter leur description.
  `metadata.json` est inchangé.

### Modifié

- Découpage d'un scan : les morceaux forment un envoi au lieu d'être regroupés dans un
  nouveau dossier (option retirée ; `folder_title` n'est plus lu par l'API).
- Reprise du fonds par lots : les références du catalogue sont figées à l'envoi de chaque
  lot. Un catalogue modifié pendant la reprise ne fait plus renvoyer (ni repayer) les
  requêtes ; un élément supprimé entre-temps est écarté de la proposition.
- Accueil : « Derniers documents ajoutés » affiche la date du document au lieu de la date
  d'ajout (#92). Liste des documents : la colonne « Date » suit le titre, et « Ajouté le »
  passe en retrait, sans l'heure (visible en infobulle). Dans la corbeille, « Supprimé le »
  reste en évidence.
- **Auto-confirmation retenue avant les premiers contrôles** (issue #85) : après une
  activation ou une reprise, un document qui serait auto-confirmé sans être tiré au sort
  reste « non confirmé » tant que 20 contrôles (ou le premier palier, s'il est plus
  court) ne sont pas validés. Il est réévalué en tâche de fond dès que ce nombre est
  atteint. Un import massif n'est donc plus auto-confirmé avant le moindre contrôle.
  L'avancement est affiché dans **Paramètres › Classement automatique**. La réévaluation
  des documents non confirmés à la réactivation de l'auto-confirmation (issue #84) est
  documentée et testée.
- **Garde-fou de l'auto-confirmation** (issue #95) : il mesure l'erreur champ par champ
  et ne suspend que sur la catégorie, le correspondant ou la date, au-delà du seuil en
  pourcentage et à partir de 20 contrôles (et non plus sur un nombre d'erreurs fixe
  ramené à 100 contrôles). Les étiquettes et les champs de la catégorie restent mesurés
  et affichés, sans suspendre. Une valeur laissée vide puis remplie à la validation est
  comptée à part (« manquante »), pas comme une erreur. Une étiquette **technique**
  (nouvelle case du catalogue ; `gedeon-migrate-mayan` y range son étiquette de
  provenance, issue #88) ou supprimée du catalogue depuis le tirage n'est pas mesurée.
  Suspension douce : seuls les documents auto-confirmés redescendent à « non confirmé »,
  ceux « à contrôler » le restent ; l'écran et l'alerte disent quel champ, à quel taux,
  a déclenché la suspension. **Paramètres › Classement automatique** affiche la fenêtre
  du garde-fou par champ, à côté des mesures depuis toujours.
- File des tâches (issue #90) : la proposition de l'IA hérite de la priorité du
  traitement du document. Un document déposé, scanné ou reçu n'attend plus la fin d'un
  import pour être proposé par l'IA, puis auto-confirmé ou tiré « à contrôler ». En
  arrière-plan, l'IA, le rattrapage et les réévaluations (reprise, réactivation, nouveau
  palier) passent en priorité intermédiaire, devant l'OCR de masse.
- Liste des documents (issue #101) : recherche en deux temps, liste sans fin et filtres
  appliqués à l'affichage. Les résultats du plein texte s'affichent aussitôt ; ceux
  trouvés seulement par le sens arrivent ensuite, à la suite, sans réordonner ce qui est
  à l'écran. La pagination « Précédents / Suivants » laisse place à un chargement au
  défilement, par lots de 50. Un filtre qui restreint la liste s'applique d'abord aux
  documents déjà chargés, puis le serveur complète. Au retour depuis une fiche, la liste
  et la position sont retrouvées. API : paramètre `meaning=true` (documents trouvés par
  le sens seulement) ; la recherche hybride reste disponible.
- `scripts/test-upgrade-db.sh` exige l'image à tester (`GEDEON_IMAGE`) ; `scripts/e2e.sh`
  construit par défaut l'image `gedeon:e2e`, et non plus `gedeon:local`.

### Corrigé

- Garde-fou de l'auto-confirmation : après une reprise ou une réactivation, les erreurs
  d'avant ne comptent plus (issue #87) ; elles la faisaient suspendre de nouveau à la
  première validation. Les mesures « depuis toujours » les conservent.
- Relecture des pages par l'IA : chaque page est rendue plus finement, recadrée sur son
  contenu et, si l'impression est pâle, son contraste est renforcé avant la réduction à
  1568 pixels. Un petit ticket scanné sur une page entière n'est plus illisible pour le
  modèle (issue #5). L'aperçu indique ce qui a été fait et signale une page blanche, un
  contenu très petit ou très pâle.
- Relecture des pages : une réponse sans texte affiche « L'IA n'a pu lire aucun texte
  sur ces pages (image trop petite ou trop pâle ?) » au lieu de « réponse non conforme
  au format attendu ». Elle est journalisée à part (`nothing_read`) et n'est plus
  comptée comme une erreur de format.
- Fiche d'un document en écart avec l'IA : « Marquer comme examiné » enregistre d'abord
  les modifications en cours, dont les propositions appliquées, au lieu de les perdre sans
  avertissement (issue #6).
- Classer un document en écart avec l'IA (« Classer et suivant », « Valider et suivant »,
  « Enregistrer et classer », ou enregistrer un document déjà classé) efface l'écart : il
  quitte le filtre « Écart avec l'IA ».
- Relecture des pages : une page absente de la réponse de l'IA est signalée sur la fiche
  et dans le journal, au lieu d'être ignorée sans le dire.
- Relecture des pages : le texte relu validé est écrit dans `metadata.json` et n'est plus
  perdu par une reconstruction sans sauvegarde (`gedeon rebuild`).
- Relecture des pages : l'aperçu et le retour au texte de Tesseract refusent un document
  dans la corbeille.

### Sécurité

- `SECURITY.md` : la QR-facture comptée comme preuve à 100 % est décrite comme risque
  accepté (créancier et IBAN choisis par l'émetteur ; Gedeon n'exécute aucun paiement)
  (#63).
- Limitation des connexions (issue #59) : seuls les essais échoués comptent (10 par
  adresse, 100 par préfixe /64 en IPv6, sur 5 minutes) ; un navigateur qui présente un
  cookie d'appareil connu du compte n'est pas limité. Des utilisateurs derrière une même
  adresse publique ne se bloquent plus les uns les autres.
- Verrouillage par adresse (issue #60) : hors appareil connu, 5 échecs ne verrouillent
  le compte que pour l'adresse d'origine (ou son /64). Un jeton d'appareil inconnu
  présenté par le navigateur n'est plus adopté (un tiers ne peut plus en imposer un), et
  un changement de mot de passe révoque les appareils connus.
- Fichier retiré d'un document (issue #65) : placé dans la corbeille comme document à
  part au lieu d'être effacé sur-le-champ ; le journal d'audit garde son nom, son
  empreinte et le document créé dans la corbeille. Une erreur pendant le retrait ne
  laisse plus de copie orpheline.
- Son propre compte (issue #69) : les routes d'administration refusent de réinitialiser
  le mot de passe ou la double authentification de l'administrateur connecté ; retirer la
  double authentification d'un compte ferme ses sessions ; après 5 mots de passe actuels
  faux, la session est fermée (`auth.session_closed_password_failures`).
- Outils externes (OCR, rendu PDF, conversion HEIC) bornés (issue #29) : chacun est lancé
  sous `prlimit`, avec 2 Gio de mémoire par processus (RLIMIT_DATA) et un temps de calcul
  égal au délai de traitement ; `mem_limit` et `pids_limit` sur le serveur web et le
  worker dans `compose.yaml`. Un document piégé fait échouer son traitement au lieu
  d'épuiser la mémoire de l'hôte.
- Images de plus de 100 Mpx refusées avant tout décodage : les dimensions sont lues dans
  l'en-tête (PNG, JPEG, TIFF, WebP, HEIF), avec un message clair sur la fiche (issue #29).
- Rendu des pages pour la QR-facture limité à 16 Mpx : la résolution baisse pour une page
  démesurée (`MediaBox` de plusieurs mètres) ; les pages A4 et A3 sont rendues à 250 dpi
  comme avant (issue #29).
- Rendu des pages pour la QR-facture (issue #72) : `pdftoppm` rend la `CropBox`, celle
  que mesure `pdfinfo`, et non la `MediaBox`, qui pouvait être bien plus grande et
  déjouer le plafond de 16 Mpx ; le décodage du rendu est borné (côté de 16 384 pixels,
  64 Mio). Les vignettes et images de pages rendent aussi la `CropBox`.
- Images TIFF (issue #73) : les dimensions de chaque page sont lues quel que soit leur
  type entier (BYTE, SLONG…), et une page dont la largeur ou la hauteur est illisible
  fait refuser le fichier au lieu d'être ignorée.
- Fichiers texte (issue #74) : examinés en entier au dépôt, et non sur leurs 8 premiers
  Kio ; un caractère de contrôle (hors tabulation, sauts de ligne et de page) est refusé
  aussi en UTF-8. L'encodage trouvé est enregistré en base et sert à afficher
  l'original sans le relire ; le rendu PDF ne produit plus les lignes au-delà de la
  limite de pages.
- Boîtes IMAP, authentification de l'expéditeur (issues #61 et #62) : par défaut, un
  message n'est importé que si le serveur de réception l'authentifie pour le domaine de
  son `From` (`dmarc=pass` avec `header.from` égal à ce domaine, `spf=pass` avec
  `smtp.mailfrom` aligné, ou `dkim=pass` avec `header.d` aligné) ; un `From` falsifié
  envoyé depuis un domaine au SPF valide n'est plus accepté. Réglage par boîte,
  modifiable par un administrateur dans l'interface (« Exiger un expéditeur
  authentifié », activé par défaut) et journalisé. Dans tous les cas, un message à plusieurs
  `From` ou plusieurs adresses, un `dmarc=pass` pour un autre domaine, et un en-tête du
  serveur de confiance illisible (au lieu de passer à un en-tête plus bas) sont refusés.
- Boîtes IMAP (issue #66) : le mot de passe enregistré ne suit plus un changement de
  serveur, de port ou d'identifiant ; il doit être ressaisi, comme pour SMTP.
- Dossiers surveillés (issue #64) : le sous-dossier est ouvert composant par composant,
  relativement au descripteur du précédent et sans suivre de lien, au lieu d'un contrôle
  par `canonicalize` suivi d'une ouverture par chemin : un composant intermédiaire
  remplacé par un lien entre les deux n'est plus suivi.
- Version OCR d'un fichier : son chemin est construit à partir du nom validé, comme celui
  de l'original ; un nom invalide lu en base est refusé (issue #40).
- Verrouillage d'un compte (issue #24) : un inconnu ne peut plus bloquer un compte en
  permanence en envoyant un mot de passe faux chaque heure. Un navigateur qui s'est déjà
  connecté avec succès au compte (« appareil connu », cookie d'un an) n'est pas concerné
  par le verrou du compte ; il a son propre compteur. Les échecs sont oubliés 24 h après
  le dernier, et chaque verrouillage est inscrit au journal d'audit
  (`auth.account_locked`, `auth.device_locked`).
- Connexion (issue #30) : en IPv6, la limitation des tentatives porte sur le préfixe /64
  (un hôte peut changer d'adresse à volonté) ; au plus 4 vérifications de mot de passe
  (Argon2id, 19 Mio chacune) en même temps, et une tentative qui attend plus de 10 s est
  refusée (« serveur occupé »).
- Activation de la double authentification (issue #31) : la confirmation est soumise à la
  limitation des tentatives ; l'activation en attente expire après 10 minutes et est
  abandonnée après 5 codes faux.
- `X-Forwarded-For` (issue #32) : l'adresse est lue dans le **dernier** en-tête, et non
  plus dans le premier, que le client peut écrire lui-même derrière un proxy qui ajoute
  une ligne.
- Sessions (issue #44) : se reconnecter depuis le même navigateur ferme l'ancienne
  session ; changer de mot de passe, activer ou désactiver la double authentification
  renouvelle le jeton de la session courante et son jeton anti-CSRF.
- Secrets chiffrés liés à leur emplacement (issue #38) : la table, la colonne et la ligne
  servent de donnée associée au chiffrement (ChaCha20-Poly1305). Un secret chiffré
  recopié sur un autre compte ou dans une autre colonne (par exemple le secret TOTP d'un
  compte sur celui d'un administrateur, ou la clé d'API à la place du mot de passe SMTP)
  ne se déchiffre plus. Les secrets existants sont rechiffrés au démarrage, une seule
  fois ; l'ancien format est ensuite refusé.
- Mots de passe, clé d'API, haché du mot de passe, secrets TOTP et jeton anti-CSRF
  masqués dans l'affichage de débogage des structures (issue #39) : une trace ou une
  panique ne peut plus les écrire dans les journaux. Une erreur de téléchargement du
  modèle sémantique ne contient plus l'adresse du miroir (ni d'éventuels identifiants).
- Sauvegarde et restauration (issue #42) : les dossiers de travail (`/data/tmp/work-*`)
  sont créés en 0700 et l'export de la base qu'ils contiennent en 0600, au lieu de
  0755/0644. Les restes d'une sauvegarde interrompue sont supprimés au démarrage du worker
  (comportement existant, désormais documenté).
- Restauration (issue #41) : age n'authentifie pas l'émetteur d'une archive. Avant de
  valider l'import, `gedeon restore` affiche la date de la sauvegarde, le nombre de
  documents et les comptes administrateurs qu'elle contient, et demande confirmation ;
  refusée, elle ne laisse rien en base ni sur disque. La reconstruction redétecte le type
  MIME de chaque fichier d'après son contenu (un type inconnu est écarté, un type
  différent corrigé et signalé). La documentation demande une archive venue d'un
  emplacement de confiance.
- **Image Docker et CI** (issue #35) : images de base `node`, `rust` et `debian` fixées par
  leur empreinte d'index multi-architecture dans `docker/Dockerfile`, avec Dependabot
  (`.github/dependabot.yml`, écosystèmes `docker` et `github-actions`) ; pnpm installé
  par Corepack et vérifié par l'empreinte SHA-512 du champ `packageManager` de
  `frontend/package.json` et `e2e/package.json` (pnpm 12 l'inscrit aussi dans
  `pnpm-lock.yaml`), seule source de la version pour `pnpm/action-setup` ; version de
  `cargo-audit` fixée dans la CI.
- **CSP sans style en ligne** (issue #36) : `style-src 'self'` au lieu de
  `'self' 'unsafe-inline'`, conformément à SECURITY.md. L'attribut `style=` de
  `app.html` devient une classe ; celui de la zone d'annonce de SvelteKit
  (`#svelte-announcer`) est converti au build en directives `style:` (CSSOM) ; page
  d'erreur de dernier recours (`src/error.html`) sans `<style>`. Nouveau test de bout en
  bout : aucune violation de la CSP sur les pages principales.
- **HSTS** (issue #37) : `Strict-Transport-Security: max-age=31536000` émis quand le
  cookie de session est sécurisé, sans écraser un en-tête déjà posé.
- **Boîtes IMAP** : authentification de l'expéditeur plus stricte (issue #25). Seul
  l'en-tête `Authentication-Results` du serveur de réception compte : celui du nouveau
  réglage « serveur de confiance » (authserv-id), ou à défaut le plus haut du message ;
  ceux que l'expéditeur ajoute lui-même sont ignorés. L'en-tête est analysé selon la
  RFC 8601 au lieu d'une recherche de texte, et `dkim=pass` ne compte que si le domaine
  signataire est aligné sur celui du `From`. Un faux en-tête ou une signature DKIM de son
  propre domaine ne permet plus de faire importer un message usurpant un expéditeur
  autorisé.
- **Dossiers surveillés** : plus aucun lien symbolique suivi (issue #28). Sous-dossier
  surveillé, `erreurs/` et `doublons/` refusés s'ils sont des liens, ou si le chemin sort
  de la racine ; fichiers ouverts avec `O_NOFOLLOW` et contrôlés sur le descripteur ouvert
  (fichier régulier, taille et date inchangées), ce qui ferme la course entre contrôle et
  ouverture ; mise de côté sans écrasement (`renameat2(RENAME_NOREPLACE)`).
- Auto-confirmation (issue #27) : l'IA et les méthodes de Gedeon qui lisent le même texte
  ne comptent plus comme deux preuves indépendantes (seule la plus forte compte) ; la
  catégorie et le correspondant d'un document auto-confirmé doivent être appuyés par une
  règle, une QR-facture, la source d'arrivée, l'import ou un humain. La date, toujours
  lue dans le texte, fait exception. SECURITY.md décrit désormais l'auto-confirmation,
  ses seuils et le risque résiduel, au lieu d'affirmer que l'IA ne fait que pré-remplir.
- Injection de prompt persistante par le catalogue (issue #26) : les alias proposés par
  l'IA ne sont plus enregistrés ; un alias ne peut plus reprendre le nom ou l'alias d'un
  autre correspondant ; un correspondant créé automatiquement et non revu n'est plus
  recherché par son nom dans le texte ; le nom du créancier d'une QR-facture est borné
  (70 caractères) et nettoyé ; le catalogue envoyé au modèle est encadré (`<catalogue>`),
  neutralisé et signalé comme une donnée.
- Prompt de l'IA (issue #43) : texte et noms normalisés en NFKC, caractères de format
  invisibles retirés et balises fermantes neutralisées, y compris en pleine chasse ou
  avec un chevron d'apparence voisine ; le titre (nom du fichier, objet du courriel) est
  placé dans le bloc de données.
- Prompt de l'IA (issue #71) : une balise fermante est aussi neutralisée quand des
  marques invisibles (sélecteurs de variante, accents combinants, U+034F, remplissages
  invisibles) séparent le chevron de « / », avec un sosie de « / » (U+2215, U+2044,
  U+29F8…) ou avec « « », U+29FC ou U+2991. Le nom d'un correspondant créé ou renommé
  ne peut plus reprendre, à l'identique (sans accents, casse ni espaces), le nom ou un
  alias d'un autre ; la migration Mayan écarte de même un alias qui désigne déjà un
  correspondant.
- Règles de classement (issue #33) : 500 au plus ; expressions régulières compilées une
  fois au lieu de l'être pour chaque document.
- Règles de classement (issue #75) : le plafond de 500 tient aussi face à des créations
  simultanées (compte et insertion sous verrou) ; le cache des expressions régulières du
  worker ne garde que les motifs des règles en vigueur.
- Adresses de l'API d'IA et du miroir du modèle sémantique (issue #34) : analysées au lieu
  d'être comparées par préfixe ; `http://localhost:@hote.example/` (hôte réel ailleurs)
  et toute partie « utilisateur:mot de passe » sont refusés.
- Dockerfile : la directive `# syntax=docker/dockerfile:1`, une étiquette mobile que
  BuildKit téléchargeait et exécutait comme analyseur, est retirée ; l'analyseur intégré
  suffit (issue #68). Dependabot surveille aussi les images de `compose.yaml`.
- SECURITY.md et la documentation décrivent exactement l'auto-confirmation et la reprise
  par lots (issue #76) : la source d'arrivée ne fixe que des étiquettes et n'appuie ni la
  catégorie ni le correspondant ; un niveau élevé de l'IA réglé au seuil ou au-dessus
  laisse l'IA auto-confirmer seule ; la reprise par lots envoie tous les documents non
  confirmés choisis par ses filtres, pas seulement le fonds migré.
- Restauration (issue #70) : le résumé à confirmer affiche l'empreinte SHA-256 de
  l'archive, que le worker journalise désormais à chaque sauvegarde (« sauvegarde
  terminée », champ `sha256`), le nombre de documents réellement importés au lieu de
  celui du manifeste, et une version débarrassée des caractères de contrôle (séquences
  ANSI, retours à la ligne). La clé maîtresse (`--key-out`) et la configuration
  (`--config-out`, 1 Mio au plus) ne sont écrites qu'après la confirmation ; le volume
  extrait est borné par la place libre.
- `gedeon backup keygen` (issue #67) : la documentation passe par `-o`, dans un dossier
  monté, au lieu d'une redirection de la sortie standard, qui créait la clé privée
  lisible par tous (umask) et pouvait la laisser dans le journal de Docker (pilotes
  `journald`, `syslog`…). La variante par redirection ajoute `umask 077` et
  `--log-driver none`.

## [0.0.2] - 2026-12-14

Première version de la V2.

### Remarques de mise à jour

Procédure complète : [mise à jour de la 0.0.1 vers la 0.0.2](docs/users/fr/exploitation.md#mise-à-jour-de-la-001-vers-la-002).

- **Sauvegardez avant** (`docker compose run --rm worker backup`), et copiez la
  sauvegarde hors du serveur : un retour à la 0.0.1 passe par sa restauration.
- **Image de la base** : `postgres:18-alpine` est remplacée par
  `pgvector/pgvector:pg18-trixie` (même PostgreSQL 18, extension `vector` en plus).
  Récupérez le nouveau `compose.yaml` (`git checkout v0.0.2`) ou changez l'image de `db`
  dans votre propre fichier. Le volume de données est repris tel quel. Les migrations
  installent l'extension et reconstruisent tous les index, car l'ordre de tri des textes
  diffère entre Alpine et Debian. Avec l'ancienne image, Gedeon refuse de démarrer sans
  rien modifier.
- Neuf migrations s'appliquent au démarrage, en quelques secondes pour une base
  personnelle.
- Nouvelles options facultatives (`smtp.ca_file`, `[semantic]`, `[ai]`) ; une
  configuration 0.0.1 reste valide. Les nouvelles fonctions (recherche par le sens,
  classification par l'IA, relecture, reprise du fonds) sont désactivées par défaut.
- Mémoire : inchangée sans la recherche par le sens ; activée, environ 360 Mo de plus
  pour le worker et 250 Mo pour le serveur web pendant les recherches.
- L'OCR allemand est actif par défaut (`fra+deu+eng`) : un peu plus lent.

### Ajouté

- **Classification assistée par l'IA** (F-60), désactivée par défaut, réglée dans
  **Paramètres › Classification par l'IA** (administrateurs).
  - Après l'OCR, propositions de catégorie, correspondant (existant, ou nouveau avec ses
    alias), date, champs de la catégorie, étiquettes et points de découpage. Les règles
    priment ; l'IA complète. Rien n'est appliqué sans validation sur la fiche.
  - Seul le texte lu, tronqué, est envoyé, avec le catalogue ; jamais le fichier.
  - Fournisseur Anthropic, modèle par défaut Claude Haiku 5.5 ; réponse structurée et
    validée strictement, catalogue mis en cache, nouveaux essais sur 429 et 529.
    Mistral, OpenAI et les services compatibles OpenAI sont prévus.
  - Clé d'API chiffrée, jamais réaffichée ; test de connexion sans frais.
  - Plafond de dépense mensuel jamais dépassé, avec arrêt jusqu'au mois suivant et alerte
    aux administrateurs ; plafond de texte par document.
  - Suivi par mois : appels, tokens (entrée, cache, sortie) et coût estimé. Chaque envoi
    est journalisé, sans le texte.
  - Bouton « Proposer un classement par l'IA » sur la fiche (éditeurs).
- **Relecture des pages par l'IA** (F-63, issue #3), désactivée par défaut.
  - Qualité de lecture estimée par page, sans IA : badge « lecture douteuse » et filtre
    de la liste.
  - Sur la fiche, un éditeur choisit des pages (20 au plus), voit ce qui part (pages,
    taille, coût, avertissement : les images quittent l'instance) et confirme.
  - Texte relu comparé à celui de Tesseract, appliqué page par page après validation,
    réversible ; recherche et vecteurs recalculés ; couche texte du PDF inchangée.
- **Reprise du fonds migré par l'IA** (F-62), désactivée par défaut (administrateurs).
  - API Message Batches d'Anthropic, moitié prix : aperçu et filtres, lots de 100
    enchaînés, suivi, annulation, reprise après redémarrage du worker.
  - Coût maximal de chaque lot réservé sur le plafond mensuel ; pause sinon.
  - Aucun document migré modifié : marque « écart avec l'IA », filtre de la liste,
    différences appliquées ou ignorées champ par champ sur la fiche.
- **Recherche par le sens** (F-34, F-61), désactivée par défaut (`[semantic] enabled`).
  - Modèle local voyage-4-nano (ONNX 4 bits, 512 dimensions), téléchargé une fois et
    vérifié par son empreinte SHA-256. Aucun texte ne sort de la machine.
  - Le worker vectorise titre et texte par morceaux quand il n'a rien de plus urgent,
    reprend le fonds existant (le plus récent d'abord) et recalcule un document dont le
    texte ou le titre change. Avancement dans **Paramètres › Recherche par le sens**.
  - Recherche hybride : classements plein texte et par le sens fusionnés (RRF), extraits
    du plein texte ; case « Par le sens » pour revenir au plein texte seul.
  - Suggestions de classement d'après les documents classés les plus semblables.
- **Échéances** (F-50) : un champ de type date peut être marqué « échéance », avec un
  délai de rappel réglable par champ et par catégorie. Le champ « Échéance » d'origine
  l'est d'office (7 jours). Sur la fiche, une échéance se marque traitée ou se reporte.
- **Échéances à venir** (F-51) sur l'accueil, filtre « échéance avant le… » dans la
  liste et les recherches enregistrées, récapitulatif par e-mail quotidien ou
  hebdomadaire au choix de chaque compte (**Mon compte**). Une échéance n'est rappelée
  qu'une fois par compte ; celles dépassées depuis plus de 7 jours ne le sont jamais.
- **Envoi de documents par e-mail** (F-42) depuis la liste, la fiche ou un dossier :
  destinataires, objet, message, originaux ou PDF avec texte. Ouvert aux lecteurs.
  Plafonds : 10 destinataires, 50 documents, taille totale réglable, 20 envois par heure
  et par compte. Chaque envoi est journalisé.
- Réglages SMTP dans **Paramètres › E-mail** (administrateurs) : TLS implicite ou
  STARTTLS obligatoire, jamais en clair ; mot de passe chiffré ; e-mail de test. Nouvelle
  option `smtp.ca_file` pour un serveur à certificat interne.
- Alertes par e-mail aux administrateurs : échec de sauvegarde, sauvegarde sans réussite
  depuis deux jours, source en défaut. Un message à l'ouverture de l'incident, un à sa
  résolution.
- Extension PostgreSQL `vector` (pgvector), socle de la recherche par le sens.
- Test de mise à jour d'une base 0.0.1 (`scripts/test-upgrade-db.sh`), lancé en CI.
- Banc d'essai des modèles d'embeddings (`tools/embed-bench`, outil de développement) et
  [résultats](docs/embeddings.md).

### Modifié

- E-mails reçus (F-03) : avec l'option « Conserver aussi le texte du message », le texte
  devient un fichier `message.txt` de chaque document issu des pièces jointes, au lieu
  d'un document séparé. Sans pièce jointe, ou si la pièce jointe est refusée, il reste un
  document à part.
- OCR : l'allemand s'ajoute au français et à l'anglais (paquet `tesseract-ocr-deu` dans
  l'image, `processing.ocr_languages = "fra+deu+eng"` par défaut). L'OCR est un peu plus
  lent ; une installation qui n'en a pas besoin peut revenir à `"fra+eng"`.
- Les listes triées par nom (catégories, étiquettes, correspondants…) suivent l'ordre
  alphabétique usuel, sans distinction de casse ni d'accents au premier niveau.

## [0.0.1] - 2026-12-13

Première version publiée.

### Fonctionnalités

**Dépôt**

- Glisser-déposer dans l'interface.
- Dossier surveillé, pour un scanner.
- Boîte IMAP, avec expéditeurs autorisés et contrôle DMARC/SPF.
- Formats : PDF, images (JPEG, PNG, TIFF, HEIC, WebP), textes et documents bureautiques (DOCX,
  ODT).
- Détection des doublons par empreinte.

**Traitement en tâche de fond**

- OCR (OCRmyPDF, Tesseract), miniatures et extraction du texte.
- Date du document et lecture des QR-factures suisses.
- Suggestions de classement par règles et par similarité.

**Classement**

- Catégories, correspondants et alias, étiquettes, champs personnalisés.
- Dossiers, liens entre documents, notes.
- Corbeille « À classer » et écran de revue.
- Découpage, fusion, modification en lot.

**Recherche**

- Recherche plein texte en français, insensible aux accents et tolérante aux fautes.
- Filtres combinables, extraits surlignés, recherches enregistrées.

**Consultation**

- Aperçu, téléchargement d'un fichier ou d'un dossier en ZIP.

**Comptes**

- Rôles administrateur, éditeur et lecteur.
- Double authentification TOTP.
- Sessions révocables, journal d'audit.

**Sauvegarde**

- Archives chiffrées avec age, clés post-quantiques recommandées.
- Planification et rétention.
- Restauration testée en CI.
- Reconstruction de la base depuis les `metadata.json`.

**Migration**

- `gedeon-migrate-mayan` : import depuis Mayan EDMS 4.x.
- Correspondances configurables, simulation, import idempotent.

### Sécurité

- Revue complète du code et revue de sécurité avant publication.
- Rôles vérifiés avant la lecture du corps des requêtes.
- Limitation des tentatives de mot de passe, y compris en session.
- Désactivation de la double authentification soumise à un code valide.
- Arrêt de tous les sous-processus d'OCR au dépassement du délai.
- Dépendances à jour, sans vulnérabilité connue.
- Écoute par défaut sur `127.0.0.1`.
- Actions GitHub épinglées par empreinte.
- Images publiées avec attestation de provenance et SBOM.

### Documentation

- [Installation](docs/users/fr/installation.md), [exploitation](docs/users/fr/exploitation.md),
  [sauvegarde](docs/users/fr/sauvegarde.md), [migration depuis Mayan](docs/users/fr/migration-mayan.md),
  [sécurité](SECURITY.md).
