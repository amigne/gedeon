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
| **Catégorie** | 1, obligatoire une fois classé | Ce qu'est le document (Facture, Contrat, Courrier…). Détermine les champs personnalisés. Liste plate, paramétrable. |
| **Correspondant** | 0 ou 1 | Émetteur ou destinataire (entreprise, administration, personne). Gère des **alias** pour fusionner les variantes d'un même nom. |
| **Date du document** | 1 | Date figurant sur le document, distincte de la date d'ajout. |
| **Champs personnalisés** | selon la catégorie | Données précises : n° de facture, montant, n° de police/contrat, référence, date d'échéance… Types : texte, nombre, montant, date, liste. Obligatoires ou facultatifs. |
| **Étiquettes** | 0..n | Critères transversaux pour filtrer (personne, animal, thème, année fiscale…). |
| **Familles d'étiquettes** | — | Rubriques pour ranger la liste des étiquettes. Convention : la partie avant `:` est la famille (`Impôts:2025` → famille *Impôts*). Facultatif. |
| **Dossiers** | 0..n | Ensembles de documents assemblés volontairement (un envoi, un sinistre, un voyage). Ont un titre, une date, une note. Un document peut appartenir à plusieurs dossiers. |
| **Liens libres** | 0..n | Relation entre deux documents précis (une facture ↔ le contrat correspondant). |
| **Notes** | 0..1 | Texte libre. |
| **Statut** | 1, géré par Gedeon | `à classer`, `classé`, `à vérifier`. |

**Recherches enregistrées** : filtres nommés, épinglables dans le menu, qui se comportent comme des dossiers virtuels se remplissant automatiquement (ex. « Déclaration 2025 » = étiquette `Impôts:2025`).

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
- **F-04 Formats** : PDF, images (JPEG, PNG, TIFF, HEIC), texte. Bureautique (DOCX, ODT) : stockée et indexée si possible, convertie en PDF pour l'aperçu en option.
- **F-05 Détection des doublons** stricts (empreinte SHA-256) à l'arrivée : le doublon est signalé, pas importé silencieusement.
- **F-06 Corbeille « À classer »** : tout document arrive avec le statut `à classer`, accompagné de suggestions.

### 5.2 Traitement (V1)

- **F-10 OCR automatique** (Tesseract via OCRmyPDF, langues configurables) produisant un PDF avec couche texte. L'original est conservé intact à côté.
- **F-11 Extraction de la date du document** depuis le texte (formats usuels).
- **F-12 Lecture des QR-factures suisses** (Swiss QR Code) : IBAN, créancier, montant, devise, référence, sans IA.
- **F-13 Suggestions par règles** : catégorie, correspondant, étiquettes, à partir de règles configurables (mots-clés, IBAN, expressions régulières) et de la similarité avec les documents déjà classés.
- **F-14 Traitement en tâche de fond** avec file d'attente ; l'interface reste réactive pendant l'OCR.

### 5.3 Classement (V1)

- **F-20 Écran de classement** : aperçu du document à gauche, formulaire pré-rempli à droite, validation en un clic, passage au document suivant.
- **F-21 Outil de découpage** : affichage des miniatures des pages ; un clic entre deux pages pose un séparateur ; chaque morceau devient un document distinct ; les morceaux forment un **envoi** (voir ci-dessous).
- **Envois** (issue #4) : documents reçus ou expédiés ensemble (morceaux d'un scan découpé, fichier détaché d'un document, pièces jointes d'un même courriel). Notion distincte du dossier, plus restreinte : un envoi ne place ses documents dans aucun dossier, et chacun peut être classé dans n'importe quel dossier, ou dans aucun. Sans métadonnées propres ; la fiche montre les autres documents du même envoi, et un document peut en être retiré. Un envoi réunit toujours au moins deux documents. Décisions validées par l'utilisateur : pas de métadonnées, dossiers créés par le découpage convertis, pièces jointes d'un même courriel regroupées.
- **F-22 Fusion** de documents (réunir plusieurs fichiers dans un seul document).
- **F-23 Dossiers et liens libres** : création, ajout/retrait de documents, navigation.
- **F-24 Paramétrage** des catégories, champs personnalisés par catégorie, correspondants (avec alias), étiquettes et familles.
- **F-25 Modification en lot** : appliquer catégorie/étiquettes/correspondant à une sélection.
- **F-26 Écran de revue** des documents `à vérifier` : valeur actuelle, valeur proposée, aperçu ; accepter, corriger ou ignorer.

### 5.4 Recherche (V1, sémantique en V2)

- **F-30 Plein texte** sur le contenu OCR, le titre, les notes et les champs : langue française (racinisation), insensible aux accents et à la casse, tolérante aux fautes de frappe et d'OCR (trigrammes), recherche d'expressions exactes.
- **F-31 Filtres combinables** : catégorie, correspondant, étiquettes, dossier, période (date du document ou d'ajout), statut, champs personnalisés (ex. montant > 100).
- **F-32 Résultats** classés par pertinence avec extraits surlignés ; tri par date possible.
- **F-33 Recherches enregistrées** (voir §4).
- **F-34 (V2) Recherche par le sens** : embeddings calculés localement, combinés à la recherche plein texte (recherche hybride).
  - Fusion des classements par Reciprocal Rank Fusion ; extraits surlignés du plein texte ; case « Par le sens » pour revenir au plein texte seul.
  - Un document trouvé seulement par le sens doit dépasser une similarité réglable (0,45 par défaut).
  - La similarité entre documents complète les suggestions de classement (F-13).

### 5.5 Consultation et partage (V1, e-mail en V2)

- **F-40 Aperçu** dans le navigateur (PDF, images), miniatures dans les listes.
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
  - Les suggestions ne sont jamais appliquées sans validation, sauf règle explicite.
  - Décision (déclenchement) : proposition automatique seulement pour les documents arrivés après l'activation, à classer, jamais proposés, hors étiquette `from:mayan` (F-62) et hors retraitement, quand les règles n'ont pas tout trouvé ; tâche du worker distincte de l'OCR. Proposition manuelle sur la fiche (éditeurs).
  - Décision (plafond) : coût maximal de chaque appel réservé avant l'envoi, plafond mensuel jamais dépassé ; une fois atteint, plus aucun appel jusqu'au mois civil suivant (fuseau de l'instance), alerte aux administrateurs, suspension levée si le plafond est relevé ; pas de rattrapage automatique.
  - Décision (prompt) : consignes fixes en français dans le code, catalogue trié et mis en cache, consignes supplémentaires facultatives de l'administrateur (500 caractères) ; effort `low`. Choix validés par l'utilisateur. Fournisseurs : Anthropic seul en V2.4, les autres prévus derrière la même interface. Détails : [exploitation](exploitation.md#classification-par-lia).
- **F-61 Embeddings locaux** (modèle multilingue léger, exécution CPU) pour la recherche sémantique et la similarité. **Modèle retenu : voyage-4-nano** (Apache 2.0), ONNX quantifié en 4 bits, vecteurs de 512 dimensions ; second choix : snowflake-arctic-embed-m-v2.0 en int8. Banc d'essai et justification : [embeddings.md](embeddings.md).
  - Décision (distribution des poids) : rien n'est publié par le projet. À l'activation, le worker télécharge les fichiers de `onnx-community/voyage-4-nano-ONNX` à une révision figée ; leurs empreintes SHA-256 sont inscrites dans le code. Miroir configurable et dépôt manuel hors ligne possibles, avec la même vérification.
  - Décision (ressources) : fonction désactivée par défaut. Modèle chargé en permanence dans le worker (environ 360 Mo), chargé à la demande dans le serveur web et libéré après 10 minutes sans recherche. Calcul en basse priorité, 2 fils par défaut (réglable), seulement quand la file de tâches est vide.
- **F-62 Re-classification** des documents migrés (étiquette `from:mayan`) : les écarts alimentent l'écran de revue (F-26). Traitement en masse par l'**API Batch** d'Anthropic (asynchrone, coût réduit de moitié).
  - Décision (lancement) : par un administrateur, réglage distinct désactivé par défaut ; aperçu (nombre de documents, lots, coût probable et maximal) ; filtres (sans catégorie, sans correspondant, période, documents déjà proposés) ; documents `from:mayan` hors corbeille et avec du texte.
  - Décision (lots) : lots de 100 documents enchaînés, un seul à la fois ; coût maximal du lot réservé sur le plafond mensuel commun avec F-60 (tarif des lots), sinon pas d'envoi et campagne en pause ; identifiants des lots en base (reprise après redémarrage du worker) ; annulation ; requête expirée, annulée ou en erreur passagère renvoyée une fois.
  - Décision (écarts) : les documents migrés ne sont jamais modifiés. La proposition est gardée ; s'il y a une différence avec le classement, le document est marqué « écart avec l'IA » (filtre de la liste) et la fiche présente chaque différence, à appliquer ou ignorer champ par champ. Choix validés par l'utilisateur.
- **F-63 Relecture par IA des pages mal reconnues** (tickets thermiques, photos de travers, petites polices ; issue #3) :
  - détection sans IA des lectures douteuses, signalées dans la liste et sur la fiche. Décision : heuristique sur le texte lu (part de mots plausibles, seuil 0,7), sans nouvel OCR ; le prétraitement renforcé d'OCRmyPDF est reporté ;
  - action « Relire avec l'IA » sur un document ou des pages choisies : **exception à F-60**, l'image des pages est envoyée au fournisseur, **uniquement sur action explicite de l'utilisateur, document par document**, jamais automatiquement ni en masse ; confirmation indiquant ce qui part et vers quel fournisseur ;
  - texte relu conservé à côté du texte Tesseract et utilisé pour la recherche et la classification ; la couche texte du PDF reste celle de Tesseract ;
  - propositions de classement soumises à l'écran de revue ; journal d'audit (document, pages, fournisseur, date).
  - Décision (format) : un seul appel par relecture, qui renvoie le texte des pages et une proposition de classement (même schéma que F-60). Pages regénérées en JPEG (1568 pixels au plus sur le grand côté, qualité 85, sans métadonnées), 20 au plus ; aperçu avant l'envoi (pages, taille, coût probable et maximal, avertissement). Réglage distinct, désactivé par défaut, plafond commun avec F-60.
  - Décision (texte relu) : gardé par page à côté du texte de Tesseract, effectif après validation page par page (aperçu comparé) ; retour possible au texte de Tesseract ; recherche plein texte et vecteurs recalculés. Choix validés par l'utilisateur.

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
  - un fichier `metadata.json` (catégorie, correspondant, date, champs, étiquettes, dossiers, liens), tenu à jour.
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
- **Contrôle de cohérence** : les valeurs issues de Mayan sont comparées à celles déduites par l'analyse du contenu (règles, QR-facture, dates extraites). Chaque document reçoit :
  - l'étiquette `from:mayan` ;
  - le statut `classé` si tout concorde, `à vérifier` sinon, avec le détail des écarts (traité dans l'écran de revue F-26).
- Les documents non classés dans Mayan arrivent avec le statut `à classer`.
- **Texte OCR** : les fichiers stockés par Mayan sont généralement les PDF d'origine, souvent de simples images sans couche texte (l'OCR de Mayan est conservé dans sa base, pas dans le fichier). En conséquence :
  - le texte OCR de Mayan est importé pour que la recherche fonctionne **dès la fin de la migration** ;
  - les PDF sans couche texte sont ensuite océrisés par Gedeon **en tâche de fond, à basse priorité** (de l'ordre de quelques heures pour 10 000 pages sur 2 vCPU), afin d'obtenir des PDF cherchables et pérennes ; le texte de Gedeon remplace alors celui de Mayan ;
  - les PDF disposant déjà d'une couche texte (PDF natifs) ne sont pas ré-océrisés.
- Conservation de l'identifiant Mayan d'origine (traçabilité).

### 8.4 Exécution

- **Mode simulation** : aucune écriture, rapport détaillé (correspondances appliquées, doublons, écarts, valeurs non reconnues).
- Import **idempotent et reprenable** : une interruption n'entraîne ni perte ni doublon.
- Rapport final (nombre de documents importés, fusionnés, à vérifier, en erreur).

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

- En français ; textes externalisés pour permettre d'autres langues ultérieurement.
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
| **V2** | IA (F-60 à F-63), recherche sémantique (F-34), échéances (F-50, F-51), envoi par e-mail (F-42) |
| **V3** | Relais externe et application mobile (F-70, F-71) |

## 12. Hors périmètre

Workflows et circuits de validation, signature électronique, droits par document, multi-tenant, check-in/check-out, gestion de versions, rétention légale, annuaire LDAP/SSO, arborescence de dossiers imbriqués.

## 13. Questions ouvertes

- Conditions de confidentialité du fournisseur LLM par défaut (Anthropic) : non-entraînement sur les données transmises et durée de conservation, à vérifier avant la V2.
- Technologie exacte de l'application mobile et option WireGuard (V3).
