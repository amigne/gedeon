[English](../en/classement-automatique.md) · **Français** · [Sommaire](index.md)

# Valeurs candidates et auto-confirmation

Chaque champ de classement d'un document (catégorie, correspondant, date, étiquettes,
champs de la catégorie) reçoit des **valeurs candidates** de quatre sources : `humain`
(saisie ou validation), `import` (logiciel d'origine, dossier ou adresse d'arrivée),
`gedeon` (règles, QR-facture, nom reconnu, date extraite, documents semblables) et `ia`.
Chaque candidat porte une confiance de 0 à 100 %.

- **Valeur retenue** : celle qui a le meilleur score. Quand plusieurs sources proposent
  la même valeur, leurs confiances se combinent (1 − ∏(1 − p)) ; au sein de `gedeon`, on
  garde la meilleure méthode sans combiner. L'IA et les méthodes de `gedeon` qui lisent le
  même texte qu'elle (nom reconnu, catégorie habituelle, documents semblables) ne sont
  pas des preuves indépendantes : avec elles, seule la plus forte compte (IA 75 % + nom
  50 % = 75 %). L'IA se combine en revanche avec une règle, une QR-facture ou l'import
  (IA 75 % + règle 75 % = 93,75 %) ; la source d'arrivée ne fixe que des étiquettes. La date fait exception : extraite
  du texte faute d'autre témoin, elle se combine avec l'IA (75 % + 50 % = 87,5 %). Une
  étiquette est retenue à partir de 50 %.
  Une valeur saisie ou validée par un humain est finale.
- **États** : `non confirmé`, `auto-confirmé`, `à contrôler`, `confirmé`. Seul un humain
  confirme (bouton **Valider**, aussi en lot depuis la liste) ; **Renvoyer à classer**
  ramène un document confirmé ou auto-confirmé à `non confirmé`, ses valeurs restent, et
  il n'est plus auto-confirmé avant sa prochaine validation.
- **Auto-confirmation** : un document passe `auto-confirmé` quand chaque champ du minimum
  (catégorie, date, correspondant — existant ou « aucun » —, champs obligatoires de la
  catégorie) a un candidat à 85 % au moins avec 30 points d'avance sur le deuxième, ou à
  100 % (deux candidats à 100 % en désaccord bloquent). Les documents confirmés ne sont
  jamais recalculés.
- **Réglage** (administrateurs, **Paramètres › Classement automatique**) :
  auto-confirmation **activée par défaut**, seuil (50 à 100), écart (0 à 100), niveaux de
  l'IA, paliers de l'échantillon et garde-fou. Un niveau élevé de l'IA égal ou supérieur
  au seuil permet à l'IA d'auto-confirmer seule un document, sans autre preuve : à
  éviter. La désactiver ramène aussitôt les documents `auto-confirmé` et `à contrôler`
  à `non confirmé` ; la réactiver, ou changer le seuil ou l'écart, relance le calcul en
  tâche de fond. Chaque changement est inscrit au journal.
- **Confiances des sources** (valeurs par défaut, réglables dans **Paramètres ›
  Classement automatique**) : étiquette fixée par la source d'arrivée (dossier surveillé,
  boîte e-mail) 100 % ; QR-facture (montant, créancier) 100 %, risque accepté décrit dans
  [SECURITY.md](../../../SECURITY.md#limites-connues) ; import (métadonnées
  fournies, migration) 75 % ; règle 75 %, réglable par règle de 50 à 100 % ; nom reconnu
  dans le texte, date extraite, documents semblables et catégorie habituelle du
  correspondant 50 % ; IA 75, 50 et 25 % selon son niveau. Un changement s'applique aux
  candidats des documents non confirmés, puis l'état est recalculé (journal
  `classification.source_confidences_changed`). Documents semblables et catégorie
  habituelle ne s'appuient que sur les documents **confirmés**, jamais sur les
  auto-confirmés.
- **Sur la fiche** : un badge donne l'état (et « en attente de l'IA ») ; pour un document
  non confirmé, la fiche nomme les champs qui empêchent l'auto-confirmation. Sous chaque
  champ, les valeurs candidates s'affichent avec leurs sources et leur score, la valeur
  actuelle en surbrillance ; un clic en choisit une autre (un correspondant nouveau est
  alors créé). Les étiquettes proposées sous 50 % s'ajoutent d'un clic. **Valider** rend
  finales les valeurs affichées ; **Enregistrer** rend finals les champs modifiés.
  L'historique des propositions remplacées est replié en bas de la fiche.
- **Dans la liste** : filtre par état, filtre « champs obligatoires manquants » (filtres
  avancés), validation en lot (action groupée « État : Valider ») ; les documents à
  contrôler sont signalés en tête de liste, avec un accès direct à leur file.
- **QR-facture** : le nom du créancier est comparé à l'identique (sans accents, casse ni
  espaces) aux noms et alias des correspondants. Sans correspondance, le correspondant est
  **créé** avec la marque « créé automatiquement » (filtre dans **Paramètres ›
  Correspondants**, création inscrite au journal) ; la marque disparaît quand un rédacteur
  enregistre le correspondant. Le montant n'est proposé que pour les champs dont la devise
  est celle de la QR-facture.
- **Règles modifiées** (500 au plus) : elles ne s'appliquent qu'aux documents traités ensuite. Pour les
  documents non confirmés, un administrateur lance **Paramètres › Règles › Réappliquer les
  règles aux documents non confirmés** : aperçu du nombre de documents, puis recalcul en
  tâche de fond (journalisé). Les documents confirmés ne changent pas.
- **Provenance** : le `metadata.json` de chaque document indique, pour chaque valeur
  retenue, sa source et son score (`values`), ainsi que la date et l'auteur de la
  confirmation. `gedeon rebuild` les relit.

## Titre automatique

Le titre d'un nouveau document vient du nom de son premier fichier, souvent un nom
technique (scanner, pièce jointe). Un administrateur peut le faire calculer d'après les
valeurs retenues (**Paramètres › Classement automatique › Titre automatique**, issue #91) :

- **Modèle** : texte libre avec les variables `{correspondant}`, `{catégorie}` (ou
  `{categorie}`) et `{date}`, 200 caractères au plus. **Vide par défaut : fonction
  désactivée**, rien ne change sur une installation existante ; le bouton « Proposer un
  modèle » remplit `{correspondant} : {catégorie} {date}`.
- **Format de la date** : `JJ.MM.AAAA` par défaut ; jetons `JJ`, `MM`, `MMMM` (mois en
  lettres), `AAAA`, `AA`, le reste est recopié.
- **Valeur manquante** : la variable disparaît avec le séparateur qui la suit (en fin de
  modèle, celui qui la précède) : « Facture 14.10.2026 » sans correspondant. Le texte
  placé avant la première variable et après la dernière reste. Sans aucune valeur, le
  titre en place reste.
- **Quand** : dès que les valeurs sont arrêtées (auto-confirmation, document tiré « à
  contrôler », validation par un humain), puis de nouveau après chaque correction de la
  catégorie, du correspondant ou de la date. Un document non confirmé garde son titre ;
  la fiche affiche le titre que donnerait le modèle.
- **Jamais sur un titre choisi** : l'origine du titre est mémorisée (`title_source` :
  `file` nom du fichier, `generated` modèle, `user` saisi, `import` repris d'un autre
  logiciel). Seuls `file` et `generated` sont remplacés automatiquement ; dès qu'un
  humain modifie le titre, il ne l'est plus. Un titre donné au dépôt est `user` ; les
  morceaux d'un découpage gardent l'origine de l'original. Sur la fiche, **Appliquer ce
  titre** remplace n'importe quel titre (demande explicite, journalisée).
- **Documents existants** : « Appliquer aux documents existants (N) » met en file, en
  tâche de fond, le calcul du titre des documents auto-confirmés, à contrôler ou
  confirmés dont le titre est `file` ou `generated` (journal
  `classification.title_template_applied`). À la mise à jour, l'origine des documents
  existants est déduite avec prudence : `import` pour les documents migrés, `file` si le
  titre est exactement celui du nom du premier fichier, `user` sinon. Renommer un
  correspondant ou une catégorie, ou changer le modèle, ne recalcule pas les titres déjà
  calculés : cette même action les met à jour.
- **Traçabilité** : chaque titre calculé est inscrit au journal
  (`document.title_generated`, ancien et nouveau titre) et `metadata.json` est réécrit.
  Un changement de titre relance la vectorisation du document si la recherche par le
  sens est activée.

## Échantillon « à contrôler » et garde-fou

Pour mesurer le taux d'erreur réel de l'auto-confirmation, une part des documents qui
auraient été auto-confirmés est tirée au sort et passe **à contrôler** (filtre de la
liste, file « À contrôler » depuis l'accueil). Un document dont toutes les valeurs ont
été fixées par un humain n'est jamais tiré : il n'y a rien à mesurer.

- **Paliers** (réglables) : tous les documents jusqu'à 100 contrôles, puis 10 % jusqu'à
  300 contrôles, puis 2 % en permanence. Ils repartent du début à chaque activation de
  l'auto-confirmation et à chaque reprise après suspension.
- **Retenue avant les premiers contrôles** : après chaque activation ou reprise, tant que
  20 contrôles (ou le premier palier, s'il est plus court) ne sont pas validés, un
  document qui serait auto-confirmé sans être tiré reste `non confirmé`. Dès que le
  nombre est atteint, ces documents sont réévalués en tâche de fond. Ainsi, pendant un
  import massif, l'auto-confirmation ne traite pas l'essentiel du lot avant le moindre
  contrôle. Un document dont toutes les valeurs ont été fixées par un humain n'est pas
  retenu. **Paramètres › Classement automatique** affiche l'avancement.
- **Réactivation** : réactiver l'auto-confirmation (ou changer le seuil ou l'écart)
  réévalue en tâche de fond tous les documents non confirmés et non renvoyés ; ils passent
  par le tirage, avec des paliers repris du début.
- **Mesure** : au tirage, Gedeon note la valeur retenue automatiquement pour chaque champ
  (catégorie, correspondant, date, étiquettes comme un ensemble, champs de la catégorie),
  avec le niveau de l'IA quand elle la proposait et les sources en jeu. À la validation,
  chaque champ est comparé à la valeur confirmée :
  - inchangé : succès ;
  - laissé vide puis rempli (pour les étiquettes : complété sans en retirer) :
    **manquant**, compté à part, ni succès ni erreur ;
  - corrigé : erreur.

  Les étiquettes **techniques** (case du catalogue, **Paramètres › Étiquettes** ; par
  exemple l'étiquette de provenance d'un import) et celles supprimées du catalogue depuis
  le tirage ne sont pas mesurées. Un champ déjà fixé par un humain au tirage n'est pas
  mesuré. Un contrôle est en erreur quand la catégorie, le correspondant ou la date a été
  corrigé. Renvoyer le document à classer abandonne le contrôle.
- **Mesures** (**Paramètres › Classement automatique**) : palier en cours ; fenêtre du
  garde-fou par champ (contrôles, erreurs, valeurs manquantes, taux) ; mesures depuis
  toujours, par champ et par niveau de l'IA (`élevé`, `moyen`, `faible`).
- **Garde-fou** : il porte sur les **champs décisifs** (catégorie, correspondant, date),
  chacun séparément, parmi les 100 derniers contrôles validés depuis la dernière
  activation ou reprise. Quand un champ compte au moins 20 contrôles et plus de 5 %
  (réglable) d'erreurs, l'auto-confirmation est suspendue. Les étiquettes et les champs
  de la catégorie sont mesurés et affichés sans suspendre. Suspension douce : les
  documents `auto-confirmé` redescendent à `non confirmé` et plus aucun n'est
  auto-confirmé, mais les documents `à contrôler` le restent (leur validation continue de
  mesurer). Les administrateurs sont prévenus (bandeau, e-mail si le SMTP est réglé), avec
  le champ et le taux en cause.
- **Reprise** : manuelle, par un administrateur (bouton dans **Paramètres › Classement
  automatique**) ; les documents sont recalculés en tâche de fond. Reprise et
  réactivation remettent le décompte du garde-fou à zéro : les contrôles validés avant ne
  comptent plus, mais restent dans les mesures depuis toujours.
- **Journal** : tirage (`document.sampled`), suspension
  (`classification.auto_confirm_suspended`) et reprise
  (`classification.auto_confirm_resumed`).

## Passage au modèle des candidats (migration irréversible)

La migration `20261229000001_candidates` convertit une base existante au démarrage, en
quelques secondes pour quelques milliers de documents, sans appel à l'IA ni
auto-confirmation :

- états : `classé` devient `confirmé` (date de confirmation : dernière modification) ;
  `à classer` et `à vérifier` deviennent `non confirmé` ;
- valeurs actuelles : candidats `humain` à 100 % pour un document classé ou créé dans
  Gedeon, `import` à 75 % pour un document importé non classé ;
- suggestions enregistrées : candidats `gedeon` ; propositions de l'IA : candidats `ia` ;
  écarts de la migration depuis Mayan : candidats `import` à 75 %, les remarques sans
  valeur sont ajoutées aux notes du document (« Migration : … ») ;
- recherches enregistrées : `status=filed` devient `status=confirmed`, `status=inbox` et
  `status=review` deviennent `status=unconfirmed`.

Les anciennes colonnes (`suggestions`, `review_notes`, `ai_suggestions`) sont supprimées :
**il n'y a pas de retour en arrière**. Faites une sauvegarde avant la mise à jour ; en cas
de problème, restaurez-la dans une installation de la version précédente.
