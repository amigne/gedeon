# Gedeon — Cahier des charges

> Statut : version de travail, validée sur les grandes lignes avant le début du développement.
> Ce document est générique : il ne contient aucune donnée d'une installation particulière.

## 1. Contexte et objectifs

Gedeon est une GED (gestion électronique des documents) **personnelle**, destinée à conserver les documents d'un foyer : factures, contrats, courriers, fiches de salaire, documents fiscaux, garanties, etc.

Objectifs :

- **Classer vite** : un document doit pouvoir être déposé et classé en quelques secondes, idéalement en validant des suggestions d'un clic.
- **Retrouver vite** : la recherche plein texte doit être excellente, complétée par une recherche par le sens.
- **Rester simple** : aucune fonctionnalité d'entreprise (workflows d'approbation, ACL fines, multi-tenant…).
- **Être pérenne** : les fichiers restent lisibles et exploitables même sans Gedeon.
- **Être sobre** : fonctionner sur une petite VM (2 vCPU, 3 Go de RAM).
- **Être sûr** : la sécurité est une exigence de premier ordre.

Gedeon doit pouvoir remplacer une installation Mayan EDMS 4.x existante, grâce à un outil de migration dédié.

## 2. Principes directeurs

1. **Généricité** : ni Gedeon ni l'outil de migration ne contiennent de donnée propre à un utilisateur. Tout ce qui est spécifique (catégories, correspondants, règles de correspondance, identifiants) relève de la configuration ou de la base de données.
2. **Aucune donnée personnelle dans le dépôt** : les fichiers de configuration réels sont exclus du contrôle de version ; seuls des exemples fictifs sont commités. Les tests et la documentation n'utilisent que des données fictives.
3. **Simplicité d'usage** avant exhaustivité fonctionnelle.
4. **Sécurité par défaut** : configuration minimale exposée, secrets hors du code, dépendances auditées.
5. **Pérennité** : formats ouverts, fichiers originaux conservés intacts, métadonnées exportées à côté des fichiers.
6. **Licence** : AGPL-3.0.

## 3. Utilisateurs et rôles

Quelques comptes pour les membres du foyer. Trois rôles :

| Rôle | Droits |
|---|---|
| **Administrateur** | Tout, y compris la configuration, les comptes, les sauvegardes. Inclut les droits d'éditeur. |
| **Éditeur** | Déposer, classer, modifier, supprimer (corbeille) des documents ; gérer catégories, étiquettes, dossiers. |
| **Lecteur** | Rechercher, consulter, télécharger, envoyer par e-mail. |

Pas de droits par document : tous les comptes voient tous les documents.

## 4. Modèle de classement

Chaque notion a un rôle unique, pour éviter les recouvrements.

| Notion | Cardinalité par document | Rôle |
|---|---|---|
| **Catégorie** | 1, obligatoire pour confirmer | Ce qu'est le document (Facture, Contrat, Courrier…). Détermine les champs personnalisés. Liste plate, paramétrable. |
| **Correspondant** | 0 ou 1 | Émetteur ou destinataire (entreprise, administration, personne). Gère des **alias** pour fusionner les variantes d'un même nom. |
| **Date du document** | 1 | Date figurant sur le document, distincte de la date d'ajout. |
| **Champs personnalisés** | selon la catégorie | Données précises : n° de facture, montant, n° de police/contrat, référence, date d'échéance… Types : texte, nombre, montant, date, liste. Obligatoires ou facultatifs. |
| **Étiquettes** | 0..n | Critères transversaux pour filtrer (personne, animal, thème, année fiscale…). |
| **Familles d'étiquettes** | — | Rubriques pour ranger la liste des étiquettes. Convention : la partie avant `:` est la famille (`Impôts:2025` → famille *Impôts*). Facultatif. |
| **Dossiers** | 0..n | Ensembles de documents assemblés volontairement (un envoi, un sinistre, un voyage). Ont un titre, une date, une note. Un document peut appartenir à plusieurs dossiers. |
| **Liens libres** | 0..n | Relation entre deux documents précis (une facture ↔ le contrat correspondant). |
| **Notes** | 0..1 | Texte libre. |
| **Statut** | 1, géré par Gedeon | `non confirmé`, `auto-confirmé`, `à contrôler`, `confirmé` (F-64). Seul un humain confirme. |

**Recherches enregistrées** : filtres nommés, épinglables dans le menu, qui se comportent comme des dossiers virtuels se remplissant automatiquement (ex. « Déclaration 2025 » = étiquette `Impôts:2025`).

**Valeurs candidates** (F-64) : chaque champ peut recevoir plusieurs valeurs candidates, chacune avec sa source et sa confiance. La **valeur retenue** (meilleur score) est la valeur du document partout : fiche, liste, recherche, filtres, échéances, `metadata.json`. L'état dit si elle est confirmée.

**Document et fichiers** : un document contient un ou plusieurs fichiers (pages scannées séparément, annexes). Pas de gestion de versions.

**Volontairement exclu** : arborescence de dossiers imbriqués, catégories hiérarchiques (pourra être reconsidéré plus tard).

## 5. Fonctionnalités

Les identifiants (`F-xx`) servent de référence pour le développement.

### 5.1 Arrivée des documents (V1)

- **F-01 Glisser-déposer** dans l'interface web (un ou plusieurs fichiers).
- **F-02 Dossier surveillé** : relève périodique d'un dossier (alimenté par exemple par le FTP d'un scanner réseau). Un fichier n'est pris qu'une fois complètement écrit (taille stable). Les fichiers traités sont retirés du dossier ; les fichiers en erreur sont déplacés dans un sous-dossier d'erreurs.
- **F-03 Boîte e-mail** : relève IMAP (TLS) d'une boîte dédiée.
  - Liste d'expéditeurs autorisés ; les autres messages sont ignorés (et signalés).
  - Chaque pièce jointe exploitable devient un document ; le corps du message peut être conservé en option, comme **fichier du même document** (texte), jamais comme document distinct. Message à plusieurs pièces jointes : le texte est joint à chacun des documents qui en sont issus. Message sans pièce jointe : le texte devient le document.
  - Les messages traités sont déplacés ou supprimés selon la configuration.
  - Les identifiants sont stockés chiffrés ; compatibilité avec les mots de passe d'application.
- **F-04 Formats** : PDF, images (JPEG, PNG, TIFF, WebP, HEIC), texte brut (`.txt`, `.md` affiché tel quel ; UTF-8 ou Windows-1252/Latin-1 ; 5 Mo au plus ; original conservé, rendu PDF pour l'aperçu, la vignette et l'archive). HTML refusé (scripts, ressources distantes). Bureautique (DOCX, ODT) : stockée et indexée si possible, convertie en PDF pour l'aperçu en option.
- **F-05 Détection des doublons** stricts (empreinte SHA-256) à l'arrivée : le doublon est signalé, pas importé silencieusement.
- **F-06 Arrivée non confirmée** : tout document arrive `non confirmé` ; chaque champ reçoit des valeurs candidates (import, Gedeon, IA) avec leur confiance (F-64). Les métadonnées fournies à l'arrivée (étiquettes de la source, valeurs d'un import) sont des candidats.

### 5.2 Traitement (V1)

- **F-10 OCR automatique** (Tesseract via OCRmyPDF, langues configurables) produisant un PDF avec couche texte. L'original est conservé intact à côté.
- **F-11 Extraction de la date du document** depuis le texte (formats usuels).
- **F-12 Lecture des QR-factures suisses** (Swiss QR Code) : IBAN, créancier, montant, devise, référence, sans IA. La fiche affiche aussi le **QR de paiement** : le code de la facture redessiné à l'identique, module pour module (ou, à défaut, un code au même contenu), avec la croix suisse, à scanner avec l'appli bancaire, sans lien avec la banque. Les factures lues avant la 0.0.4 demandent de relancer le traitement ; celles lues par la 0.0.4 aussi, pour obtenir le dessin identique. Un second lecteur (`rxing`) relève les codes numérisés que le premier (`rqrr`) ne lit pas ; si une section de paiement est repérée sans code lisible, la fiche le signale.
- **F-13 Candidats de Gedeon** : catégorie, correspondant, date, étiquettes, à partir de règles configurables (mots-clés, IBAN, expressions régulières), de la QR-facture, du nom reconnu dans le texte, de la date extraite et de la similarité avec les documents **confirmés** (jamais les documents auto-confirmés, pour éviter l'auto-renforcement). Confiances : voir F-64.
  - Décision (QR-facture) : le nom du créancier est comparé à l'identique (sans accents, casse ni espaces) aux noms et alias du catalogue ; sans correspondance, le correspondant est créé. Plus de recherche « contenu dans » pour la QR-facture ; elle reste pour le nom trouvé dans le texte.
  - Décision (changement de règle) : une règle créée ou modifiée n'est pas réappliquée automatiquement ; un administrateur lance « réappliquer les règles aux documents non confirmés », après un aperçu du nombre de documents touchés.
- **F-14 Traitement en tâche de fond** avec file d'attente ; l'interface reste réactive pendant l'OCR.

### 5.3 Classement (V1)

- **F-20 Écran de classement** : aperçu du document à gauche, formulaire à droite rempli des valeurs retenues, candidats de chaque champ avec leur source et leur score, validation en un clic, passage au document suivant.
  - Choisir un candidat ou saisir une valeur, puis enregistrer : ces champs deviennent finals (100 %) et l'état est recalculé.
  - **Valider** : toutes les valeurs retenues (étiquettes et champs facultatifs compris) deviennent finales ; le document passe `confirmé`. Catégorie et champs obligatoires exigés. Validation possible en lot depuis la liste.
  - **Renvoyer à classer** : un document confirmé ou auto-confirmé repasse `non confirmé`, ses valeurs restent.
  - Les candidats sont toujours conservés : caducs après la confirmation, masqués, consultables dans un historique sur la fiche. Pas de réglage de purge.
- **F-21 Outil de découpage** : affichage des miniatures des pages ; un clic entre deux pages pose un séparateur ; chaque morceau devient un document distinct ; les morceaux forment un **envoi** (voir ci-dessous).
- **Envois** (issue #4) : documents reçus ou expédiés ensemble (morceaux d'un scan découpé, fichier détaché d'un document, pièces jointes d'un même courriel). Notion distincte du dossier, plus restreinte : un envoi ne place ses documents dans aucun dossier, et chacun peut être classé dans n'importe quel dossier, ou dans aucun. Sans métadonnées propres ; la fiche montre les autres documents du même envoi, et un document peut en être retiré. Un envoi réunit toujours au moins deux documents. Décisions validées par l'utilisateur : pas de métadonnées, dossiers créés par le découpage convertis, pièces jointes d'un même courriel regroupées.
- **F-22 Fusion** de documents (réunir plusieurs fichiers dans un seul document).
- **F-23 Dossiers et liens libres** : création, ajout/retrait de documents, navigation.
- **F-24 Paramétrage** des catégories, champs personnalisés par catégorie, correspondants (avec alias), étiquettes et familles.
  - Décision (description de catégorie, issue #17) : description facultative par catégorie, sur une ligne, 300 caractères au plus (validée par le serveur), saisie dans le paramétrage des catégories. Elle précise ce que recouvre la catégorie face à une catégorie voisine (exemple fictif : « Information : communication collective non nominative, par exemple une circulaire d'école ») et est transmise à l'IA (F-60). Elle appartient au catalogue : `metadata.json` est inchangé.
- **F-25 Modification en lot** : appliquer catégorie/étiquettes/correspondant à une sélection. Les valeurs appliquées deviennent finales pour ces champs, sans valider les documents.
- **F-26 Écran de revue** des documents `non confirmé` et `à contrôler` : valeur retenue, autres candidats, aperçu ; choisir, corriger, valider.

### 5.4 Recherche (V1, sémantique en V2)

- **F-30 Plein texte** sur le contenu OCR, le titre, les notes et les champs : langue française (racinisation), insensible aux accents et à la casse, tolérante aux fautes de frappe et d'OCR (trigrammes) quand la recherche a moins de 50 correspondances exactes, recherche d'expressions exactes.
- **F-31 Filtres combinables** : catégorie, correspondant, étiquettes, dossier, période (date du document ou d'ajout), statut, champs personnalisés (ex. montant > 100).
- **F-32 Résultats** classés par pertinence avec extraits surlignés ; tri par date possible.
- **F-33 Recherches enregistrées** (voir §4).
- **F-34 (V2) Recherche par le sens** : embeddings calculés localement, combinés à la recherche plein texte (recherche hybride).
  - Fusion des classements par Reciprocal Rank Fusion ; extraits surlignés du plein texte ; case « Par le sens » pour revenir au plein texte seul.
  - Un document trouvé seulement par le sens doit dépasser une similarité réglable (0,45 par défaut).
  - La similarité avec les documents confirmés fournit des candidats de classement (F-13).

### 5.5 Consultation et partage (V1, e-mail en V2)

- **F-40 Aperçu** dans le navigateur (PDF, images, texte par son rendu PDF), miniatures dans les listes.
- **F-41 Téléchargement** de l'original ou de la version OCRisée ; téléchargement groupé (ZIP) d'une sélection ou d'un dossier.
- **F-42 (V2) Envoi par e-mail** d'un ou plusieurs documents via un serveur SMTP configuré, avec message personnalisé.

### 5.6 Échéances et rappels (V2)

- **F-50** Champ d'échéance (fin de garantie, résiliation de contrat, durée de conservation).
  - Tout champ de type date peut être marqué « échéance », avec un délai de rappel (7 jours par défaut), précisable par catégorie.
  - Une échéance se marque « traitée » ou « reportée » (nouvelle date). Si la date du champ change, c'est une nouvelle échéance.
- **F-51** Rappel par e-mail et liste « échéances à venir » sur l'accueil.
  - Décision : récapitulatif hebdomadaire (lundi matin) activé par défaut pour tous les comptes actifs ayant une adresse e-mail, lecteurs compris ; chaque compte le règle dans Mon compte (quotidien, hebdomadaire ou désactivé).
  - Une échéance n'est rappelée qu'une fois par compte, sauf si sa date change (modification ou report).
  - Décision : aucun rappel pour une échéance dépassée de plus de 7 jours (fonds importé) ; elle reste visible « en retard » sur l'accueil (retards des 30 derniers jours ; le filtre « échéance avant le… » les retrouve toutes).

### 5.7 Intelligence artificielle (V2)

- **F-60 Classification assistée par LLM** : catégorie, correspondant, date, champs, étiquettes et points de découpage proposés à partir du texte OCR.
  - Fournisseur configurable (Anthropic, Mistral, OpenAI, compatible OpenAI…), désactivable. **Par défaut : Anthropic, Claude Haiku 5.5.**
  - Seul le texte OCR est envoyé, tronqué ; jamais le fichier. Seule exception : F-63.
  - Utilisation exclusive d'API dont les conditions excluent l'entraînement sur les données transmises.
  - La proposition fournit des candidats (F-64) : la valeur retenue s'applique au document sans validation, mais seul un humain confirme.
  - Décision (confiance) : un niveau par champ, `élevé` (la valeur figure explicitement dans le texte), `moyen` (elle se déduit du contenu sans y être écrite), `faible` (supposition) ; converti en 75 %, 50 % et 25 % (réglables d'après les mesures de F-64).
  - Décision (indépendance) : l'IA ne voit ni les candidats de Gedeon ni les valeurs importées.
  - Décision (correspondant nouveau) : un correspondant absent du catalogue est créé dès qu'il devient la valeur retenue, si le niveau est `moyen` ou `élevé`, avec la marque « créé automatiquement » (filtre dans la liste des correspondants) ; au niveau `faible`, il reste un candidat à choisir. La fusion des correspondants réattribue aussi les candidats.
  - Décision (déclenchement) : proposition automatique, par appel direct, pour **tout nouveau document**, quelle que soit sa source (migration comprise), arrivé après l'activation, sauf si tous les champs du minimum (F-64) sont déjà à 100 % ; tâche du worker distincte de l'OCR, à basse priorité. Pas d'appel pour un document confirmé. Proposition manuelle sur la fiche (éditeurs).
  - Décision (plafond) : coût maximal de chaque appel réservé avant l'envoi, plafond mensuel jamais dépassé ; une fois atteint, plus aucun appel, alerte aux administrateurs ; les documents restent `non confirmé`, marqués « en attente de l'IA ». Rattrapage automatique, à basse priorité et dans l'ordre d'arrivée, quand le plafond se libère : mois civil suivant (fuseau de l'instance), plafond relevé, ou remise à zéro manuelle du compteur du mois par un administrateur (dépense réelle conservée dans l'historique, action inscrite au journal d'audit).
  - Décision (prompt) : consignes fixes en français dans le code, catalogue trié et mis en cache (la description d'une catégorie, si elle existe, suit son nom ; la modifier invalide le cache, comme toute modification du catalogue), consignes supplémentaires facultatives de l'administrateur (500 caractères) ; effort `low`. Choix validés par l'utilisateur. Fournisseurs : Anthropic seul en V2.4, les autres prévus derrière la même interface. Détails : [exploitation](users/fr/ia-exploitation.md#classification-par-lia).
- **F-61 Embeddings locaux** (modèle multilingue léger, exécution CPU) pour la recherche sémantique et la similarité. **Modèle retenu : voyage-4-nano** (Apache 2.0), ONNX quantifié en 4 bits, vecteurs de 512 dimensions ; second choix : snowflake-arctic-embed-m-v2.0 en int8. Banc d'essai et justification : [embeddings.md](embeddings.md).
  - Décision (distribution des poids) : rien n'est publié par le projet. À l'activation, le worker télécharge les fichiers de `onnx-community/voyage-4-nano-ONNX` à une révision figée ; leurs empreintes SHA-256 sont inscrites dans le code. Miroir configurable et dépôt manuel hors ligne possibles, avec la même vérification.
  - Décision (ressources) : fonction désactivée par défaut. Modèle chargé en permanence dans le worker (environ 360 Mo), chargé à la demande dans le serveur web et libéré après 10 minutes sans recherche. Calcul en basse priorité, 2 fils par défaut (réglable), seulement quand la file de tâches est vide.
- **F-62 Reproposer par lots** : repasser l'IA sur des documents **non confirmés** déjà présents (changement de modèle, documents arrivés quand l'IA était désactivée), par l'**API Batch** d'Anthropic (asynchrone, coût réduit de moitié). Les résultats sont des candidats IA ordinaires et l'état est recalculé (F-64). Les documents confirmés ne sont jamais concernés. La marque « écart avec l'IA » (`ai_gap`) est abandonnée : un désaccord se voit dans les candidats.
  - Décision (lancement) : par un administrateur, réglage distinct désactivé par défaut ; aperçu (nombre de documents, lots, coût probable et maximal) ; filtres (sans catégorie, sans correspondant, période, documents déjà proposés) ; documents non confirmés, hors corbeille et avec du texte.
  - Décision (lots) : lots de 100 documents enchaînés, un seul à la fois ; coût maximal du lot réservé sur le plafond mensuel commun avec F-60 (tarif des lots), sinon pas d'envoi et campagne en pause ; identifiants des lots en base (reprise après redémarrage du worker) ; annulation ; requête expirée, annulée ou en erreur passagère renvoyée une fois.
- **F-63 Relecture par IA des pages mal reconnues** (tickets thermiques, photos de travers, petites polices ; issue #3) :
  - détection sans IA des lectures douteuses, signalées dans la liste et sur la fiche. Décision : heuristique sur le texte lu (part de mots plausibles, seuil 0,7), sans nouvel OCR ; le prétraitement renforcé d'OCRmyPDF est reporté ;
  - action « Relire avec l'IA » sur un document ou des pages choisies : **exception à F-60**, l'image des pages est envoyée au fournisseur, **uniquement sur action explicite de l'utilisateur, document par document**, jamais automatiquement ni en masse ; confirmation indiquant ce qui part et vers quel fournisseur ;
  - texte relu conservé à côté du texte Tesseract et utilisé pour la recherche et la classification ; la couche texte du PDF reste celle de Tesseract ;
  - propositions de classement versées comme candidats IA (F-64), l'état est recalculé, sauf pour un document confirmé ; journal d'audit (document, pages, fournisseur, date).
  - Décision (format) : un seul appel par relecture, qui renvoie le texte des pages et une proposition de classement (même schéma que F-60). Pages regénérées en JPEG (1568 pixels au plus sur le grand côté, qualité 85, sans métadonnées), 20 au plus ; aperçu avant l'envoi (pages, taille, coût probable et maximal, avertissement). Réglage distinct, désactivé par défaut, plafond commun avec F-60.
  - Décision (texte relu) : gardé par page à côté du texte de Tesseract, effectif après validation page par page (aperçu comparé) ; retour possible au texte de Tesseract ; recherche plein texte et vecteurs recalculés. Choix validés par l'utilisateur.
- **F-64 Valeurs candidates et auto-confirmation** : chaque document est classé automatiquement quand ses sources concordent ; seuls les cas incertains remontent à l'humain. Choix validés par l'utilisateur.
  - **Sources et confiances** (valeurs par défaut, réglables) :

    | Source / méthode | Confiance |
    |---|---|
    | Valeur humaine (saisie, choix, validation) | 100 %, finale |
    | Étiquette fixée par la source d'arrivée | 100 % |
    | QR-facture : montant ; correspondant au nom identique ou créé (F-13) | 100 % |
    | Règle de l'administrateur | 75 %, réglable par règle de 50 à 100 % |
    | Import (métadonnées fournies, migration) | 75 % |
    | Import : date de création d'origine (`date_fallback = "created"`) | 50 % (jamais plus que l'import) |
    | Gedeon : nom reconnu dans le texte, date extraite, documents semblables, catégorie habituelle du correspondant | 50 % |
    | IA : niveau `élevé`, `moyen`, `faible` (F-60) | 75 %, 50 %, 25 % |

  - **Combinaison** : les sources qui proposent la même valeur se combinent, score = 1 − ∏(1 − p). Au sein de Gedeon, on retient le meilleur score des méthodes, sans les combiner (elles lisent le même texte). Ne rien trouver n'est pas un candidat ; le candidat « aucune valeur » n'existe que si une source l'affirme (IA, import).
  - **Valeur retenue** : meilleur score pour un champ à valeur unique ; une étiquette est retenue à partir de 50 %, en dessous elle reste une proposition à ajouter d'un clic.
  - **Minimum** : catégorie, date, correspondant et champs obligatoires de la catégorie retenue. Un champ du minimum sans candidat vaut 0 %. Étiquettes, champs facultatifs et titre n'entrent pas dans le minimum.
  - **Champ auto-confirmable** : meilleur candidat à 85 % au moins et 30 points d'avance au moins sur le deuxième ; un candidat à 100 % l'emporte toujours. Document `auto-confirmé` si tous les champs du minimum sont auto-confirmables, sinon `non confirmé`.
  - **Calcul de l'état** : après la réponse de l'IA si elle est active ; sans elle seulement si elle est désactivée ou l'appel définitivement en échec (le plafond atteint fait attendre, F-60). Recalcul à chaque modification du document (saisie, nouveau candidat, retraitement, relecture F-63). Les documents `confirmé` sont exclus de tout recalcul.
  - **Confirmation** : toujours humaine, par document ou par lot (F-20) ; jamais automatique.
  - **Échantillon `à contrôler`** : tirage au hasard parmi les documents qui auraient été auto-confirmés : 100 % des 100 premiers, puis 10 % jusqu'à 300 contrôles, puis 2 % en permanence ; paliers repris du début à chaque activation. Mesure par champ : valider sans changement compte comme un succès, une correction comme une erreur ; taux affiché dans les réglages, par champ, par niveau de l'IA et au total. Garde-fou : plus de 5 % d'erreurs sur les 100 derniers contrôles suspend l'auto-confirmation et alerte les administrateurs ; reprise manuelle. Paliers et seuil d'alerte réglables.
  - **Réglage** « auto-confirmation », **activé par défaut**, indépendant de l'IA (sans IA, l'auto-confirmation reste possible par les sources à 100 % ou l'import et Gedeon d'accord). Désactivé : candidats et valeur retenue fonctionnent, aucun document ne passe `auto-confirmé` ni `à contrôler`.
  - **Catalogue** : un champ obligatoire ajouté à une catégorie laisse les documents confirmés confirmés (filtre « champs obligatoires manquants ») ; les autres sont recalculés.
  - **Journal d'audit** : auto-confirmations, confirmations humaines, correspondants créés automatiquement, activation et désactivation, suspension par le garde-fou, remise à zéro du plafond.
  - **Passage au modèle** (instances existantes) : `classé` → `confirmé` ; `à vérifier` et `à classer` → `non confirmé`, candidats reconstitués à partir des suggestions, des écarts et de la proposition IA existante (reprise au niveau `moyen`) ; ni appel à l'IA ni auto-confirmation à la migration du schéma.

### 5.8 Accès mobile (V3)

- **F-70 Relais externe aveugle** : Gedeon établit une connexion sortante vers un relais hébergé à l'extérieur ; aucun port entrant n'est ouvert sur le réseau domestique.
  - Le relais ne fait que transmettre les flux TLS sans les déchiffrer (TLS passthrough).
  - L'authentification mutuelle par certificats (mTLS) est vérifiée **par Gedeon** : sans certificat valide, la connexion est refusée pendant la négociation TLS, avant tout traitement applicatif.
  - Point d'entrée distinct, n'exposant que l'API mobile ; limitation de débit côté relais ; révocation individuelle des appareils.
  - Option à étudier : filtrage supplémentaire par WireGuard devant le relais.
- **F-71 Application mobile** (Android, iOS) : recherche, consultation, dépôt de documents (photo avec recadrage).

## 6. Stockage et pérennité (V1)

- Arborescence lisible : `data/documents/AAAA/MM/<id>/` (année et mois d'ajout, stables dans le temps), contenant :
  - les fichiers originaux, intacts, avec un nom lisible ;
  - la version PDF OCRisée ;
  - un fichier `metadata.json` (catégorie, correspondant, date, champs, étiquettes, dossiers, liens), tenu à jour, avec l'état du document (et la date et l'auteur de la confirmation) et, pour chaque valeur retenue, son origine (`humain`, `import`, `gedeon`, `ia`) et son score ; pas la liste des candidats.
- La base de données est la référence ; `metadata.json` est une copie destinée à la pérennité et à la reconstruction.
- **Commande de reconstruction** de la base à partir de l'arborescence (récupération en cas de perte de la base).
- **Corbeille** : suppression douce, purge automatique après un délai configurable (30 jours par défaut).

## 7. Sauvegarde et restauration (V1)

- Sauvegarde planifiée produisant **une archive par sauvegarde** (`tar.zst`) contenant : export de la base, fichiers, configuration (hors secrets en clair).
- **Chiffrement** avec [age](https://age-encryption.org/) par clé publique : la clé privée n'est pas stockée sur le serveur.
- Politique de rétention configurable (ex. 7 quotidiennes, 4 hebdomadaires, 12 mensuelles).
- Les archives sont déposées dans un dossier dédié, d'où un outil tiers (ex. `rclone`) peut les exporter vers un stockage externe (S3…), sans jamais accéder à la clé.
- Commande de **restauration** documentée et testée automatiquement (CI).
- Notification par e-mail en cas d'échec.

## 8. Migration depuis Mayan EDMS (V1)

Outil **séparé** (`gedeon-migrate-mayan`), livré dans le même dépôt, **entièrement générique** : toutes les correspondances propres à une installation sont décrites dans un fichier de configuration non commité (un exemple fictif est fourni).

### 8.1 Source

- API REST de Mayan EDMS 4.x (`/api/v4/`), avec un compte en lecture seule et un jeton.
- Éléments repris : fichiers originaux, titre, description, date de création, type de document, métadonnées, tags, cabinets, texte OCR.

### 8.2 Règles de correspondance (configurables)

- Types de document → catégories.
- Métadonnées → date du document, correspondant, champs personnalisés, notes.
- Tags → étiquettes, catégories, correspondants ou dossiers, par correspondance exacte, préfixe ou expression régulière ; renommage et fusion de tags.
- Cabinets → étiquettes, catégories ou dossiers.
- **Analyse des titres et noms de fichiers** par expressions régulières à groupes nommés (`date`, `code_categorie`, `correspondant`, `titre`), avec table de codes (ex. `FAC` → Facture).
- **Alias de correspondants** pour fusionner les variantes d'un même nom.
- Normalisation des dates (formats multiples, dates aberrantes signalées).

### 8.3 Traitement

- **Dédoublonnage** par empreinte : les documents identiques sont fusionnés en un seul, en réunissant leurs étiquettes et en retenant le titre le plus informatif selon une règle configurable.
- **Valeurs importées** : les valeurs issues de Mayan deviennent des candidats « import » (75 % ; 50 % pour la date de création d'origine, F-64), confrontés à ceux de Gedeon et de l'IA (appel direct, F-60) ; l'état de chaque document est calculé comme pour toute arrivée. Chaque document reçoit l'étiquette `from:mayan`. Avant l'import, l'outil affiche une estimation du coût IA (nombre de documents, coût probable et maximal).
- **Texte OCR** : les fichiers stockés par Mayan sont généralement les PDF d'origine, souvent de simples images sans couche texte (l'OCR de Mayan est conservé dans sa base, pas dans le fichier). En conséquence :
  - le texte OCR de Mayan est importé pour que la recherche fonctionne **dès la fin de la migration** ;
  - les PDF sans couche texte sont ensuite océrisés par Gedeon **en tâche de fond, à basse priorité** (de l'ordre de quelques heures pour 10 000 pages sur 2 vCPU), afin d'obtenir des PDF cherchables et pérennes ; le texte de Gedeon remplace alors celui de Mayan ;
  - les PDF disposant déjà d'une couche texte (PDF natifs) ne sont pas ré-océrisés.
- Conservation de l'identifiant Mayan d'origine (traçabilité).

### 8.4 Exécution

- **Mode simulation** : aucune écriture, rapport détaillé (correspondances appliquées, doublons, écarts, valeurs non reconnues).
- Import **idempotent et reprenable** : une interruption n'entraîne ni perte ni doublon.
- Rapport final (nombre de documents importés, fusionnés, auto-confirmés, non confirmés, en erreur).

## 9. Exigences non fonctionnelles

### 9.1 Ressources et performances

- Fonctionner avec **2 vCPU et 3 Go de RAM** (Gedeon, base, OCR), cible confortable de 10 000 documents et plus.
- Recherche : réponse en moins de 500 ms sur 10 000 documents.
- Interface utilisable sur ordinateur et sur smartphone (responsive).

### 9.2 Sécurité

- Backend en Rust (sûreté mémoire), TLS via `rustls`.
- Mots de passe hachés (Argon2id), 2FA TOTP optionnelle, verrouillage progressif après échecs.
- Sessions par cookie `HttpOnly`/`Secure`/`SameSite`, protection CSRF, en-têtes de sécurité (CSP stricte…).
- Secrets (identifiants IMAP/SMTP, clés d'API) chiffrés au repos ou fournis par variables d'environnement / fichiers de secrets ; jamais dans les journaux.
- Validation stricte des fichiers déposés (type réel, taille maximale) ; traitement des fichiers dans un environnement restreint.
- Conteneurs non root, système de fichiers en lecture seule hors volumes de données, privilèges minimaux.
- Audit des dépendances en CI (`cargo audit`, `npm audit`), images reconstruites régulièrement.
- Journal d'activité simple (connexions, suppressions, modifications de configuration).
- Aucune télémétrie.

### 9.3 Exploitation

- Déploiement par `docker compose` sur une VM Debian ; images construites par la CI et publiées sur un registre.
- Configuration par fichier + variables d'environnement ; un fichier d'exemple documenté est fourni.
- Mise à jour par changement de version d'image ; migrations de base automatiques.
- Point de santé (`/health`) et journaux structurés.

### 9.4 Interface

- En français (langue de référence) et en anglais (issue #138). Textes dans `frontend/messages/*.json`, compilés par Paraglide ; `pnpm run lint:texts` refuse un texte en dur ou une traduction manquante. Langue : préférence du compte, sinon celle du navigateur, sinon le français. Formats suisses dans les deux langues. E-mails et messages d'erreur du serveur : en français seulement pour l'instant.
- Thèmes clair et sombre.

## 10. Architecture technique

| Brique | Choix |
|---|---|
| Backend | Rust — axum, sqlx, tokio |
| Base de données | PostgreSQL + extensions `pg_trgm`, `unaccent`, `pgvector` (V2) |
| OCR | Tesseract via OCRmyPDF |
| Frontend | SvelteKit (génération statique, servie par le backend) |
| Embeddings (V2) | voyage-4-nano (Apache 2.0), ONNX quantifié 4 bits, 512 dimensions, exécution locale sur CPU (ONNX Runtime) — voir [embeddings.md](embeddings.md) |
| Chiffrement des sauvegardes | age |
| Déploiement | Docker, docker compose ; CI GitHub Actions |
| Mobile (V3) | Application native multiplateforme (Flutter envisagé) |

## 11. Découpage en versions

| Version | Contenu |
|---|---|
| **V1** | Arrivée (F-01 à F-06), traitement (F-10 à F-14), classement (F-20 à F-26), recherche plein texte (F-30 à F-33), consultation (F-40, F-41), stockage, sauvegarde, migration Mayan |
| **V2** | IA (F-60 à F-64), recherche sémantique (F-34), échéances (F-50, F-51), envoi par e-mail (F-42) |
| **V3** | Relais externe et application mobile (F-70, F-71) |

## 12. Hors périmètre

Workflows et circuits de validation, signature électronique, droits par document, multi-tenant, check-in/check-out, gestion de versions, rétention légale, annuaire LDAP/SSO, arborescence de dossiers imbriqués.

## 13. Questions ouvertes

- Conditions de confidentialité du fournisseur LLM par défaut (Anthropic) : non-entraînement sur les données transmises et durée de conservation, à vérifier avant la V2.
- Technologie exacte de l'application mobile et option WireGuard (V3).
