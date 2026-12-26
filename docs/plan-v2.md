# Gedeon — Plan de développement V2

Référence fonctionnelle : [perimetre.md](perimetre.md), §5.4 à §5.7. La V2 couvre :

- l'IA : F-60 à F-63 ;
- la recherche par le sens : F-34 ;
- les échéances : F-50 et F-51 ;
- l'envoi par e-mail : F-42.

Les principes de travail de la V1 restent valables : voir [plan-v1.md](plan-v1.md).

## Principes propres à la V2

- **Tout ce qui sort de la machine est explicite.**
  - L'IA est désactivée par défaut. Rien n'est envoyé tant qu'un administrateur n'a pas configuré un fournisseur.
  - Seul le texte OCR est envoyé, tronqué. La seule exception est F-63 : l'image de pages, sur action de l'utilisateur.
  - Chaque envoi est inscrit au journal d'audit : document, fournisseur, volume.
- **L'IA propose, l'utilisateur décide.** Les propositions passent par l'écran de revue (F-26). Elles ne sont jamais appliquées sans validation, sauf règle explicite.
- **Fonctionnement sans IA garanti.**
  - Chaque fonction de la V2 a un comportement dégradé correct : fournisseur absent, quota épuisé, API indisponible.
  - Les suggestions par règles et par similarité de la V1 restent en place.
- **Les embeddings restent locaux** : aucun texte ne part pour la recherche par le sens.
- **Tests sans réseau.** Les fournisseurs sont simulés en CI : faux serveur HTTP, réponses enregistrées. Aucune clé d'API n'est nécessaire pour tester.
- **Ressources.** La VM cible reste à 2 vCPU et 3 Go de RAM. Chaque jalon mesure la mémoire et le temps du worker, et les traitements lourds tournent en basse priorité.

## Choix techniques

- **Fournisseur LLM par défaut** : Anthropic, Claude Haiku 5.5 (`claude-haiku-5-5`).
  - Prix : 0,10 $ en entrée et 0,50 $ en sortie par million de tokens, pour un prompt de moins de 100K tokens.
  - Appels directs à l'API Messages par HTTP (`reqwest`), faute de SDK Rust officiel. Réponse structurée par `output_config.format`, avec un schéma JSON validé à la réception.
  - **API Batch** pour les traitements en masse (F-62) : asynchrone, coût réduit de moitié.
  - Autres fournisseurs possibles derrière une interface commune : Mistral, OpenAI, API compatible OpenAI (Ollama…).
- **Embeddings** : modèle local exécuté sur CPU. Choix fait au jalon V2.0 parmi multilingual-e5-small, voyage-4-nano et snowflake-arctic-embed-m-v2.0 : **voyage-4-nano**, ONNX quantifié en 4 bits, 512 dimensions (voir [embeddings.md](embeddings.md)).

  Moteur : ONNX Runtime (crate `ort`). Les poids ne sont pas dans l'image : ils sont téléchargés une fois et leur empreinte est vérifiée.
- **Base** : extension `pgvector`. L'image officielle `postgres:18` ne la contient pas : passage à `pgvector/pgvector:pg18-trixie` (même PostgreSQL, extension en plus).
- **E-mail sortant** : SMTP avec TLS obligatoire (`lettre`). Identifiants chiffrés par la clé maîtresse, comme ceux des boîtes IMAP.

## Jalons

### V2.0 — Socle et prototype des embeddings

- Image de base `pgvector/pgvector:pg18-trixie`.
  - Procédure de mise à jour depuis la 0.0.1, en place sans restauration (même version majeure de PostgreSQL).
  - Test en CI : mise à jour d'une base 0.0.1 existante.
- Banc d'essai des trois modèles d'embeddings sur un corpus **fictif** en français : factures, contrats, courriers, tickets, avec des fautes d'OCR réalistes.
  - Mesures : qualité de recherche (rappel@10 sur des questions préparées), vitesse d'indexation et de requête sur 2 vCPU, RAM du worker.
  - Faisabilité de l'export ONNX de voyage-4-nano.
- Décision consignée dans le cahier des charges, qui clôt cette question ouverte.

### V2.1 — Envoi d'e-mails (SMTP)

- Configuration SMTP dans **Paramètres** : hôte, port, TLS, expéditeur, identifiants chiffrés. Bouton « Envoyer un e-mail de test ».
- **F-42** : envoyer un ou plusieurs documents sélectionnés, ou un dossier, avec destinataires, objet et message.
  - Le choix se fait entre originaux et versions OCR.
  - La taille totale est plafonnée.
  - L'envoi est inscrit au journal d'audit.
- Notifications aux administrateurs, en attente depuis M8 : échec ou retard de sauvegarde, source en défaut.
- E-mails reçus (F-03) : le corps devient un fichier texte du même document, au lieu d'un document séparé. Message à plusieurs pièces jointes : le texte est joint à chacun des documents qui en sont issus (décision de l'utilisateur).

### V2.2 — Échéances

- **F-50** : échéance portée par les champs de type date marqués « échéance ». Le champ « Échéance » existant en fait partie.
  - Délai de rappel par champ ou par catégorie, par exemple 60 jours avant une résiliation.
  - Action « traitée » ou « reportée ».
- **F-51** :
  - liste « Échéances à venir » sur l'accueil ;
  - rappel par e-mail aux comptes concernés, au plus une fois par échéance, avec un récapitulatif quotidien ou hebdomadaire au choix ;
  - filtre « échéance avant le… » dans la recherche.

### V2.3 — Recherche par le sens

- **F-61** :
  - le worker calcule les embeddings en tâche de fond de basse priorité, par morceaux de texte selon le contexte du modèle retenu ;
  - stockage `pgvector` avec dimensions réduites et index HNSW ;
  - reprise de l'existant, au fond Mayan compris, sans bloquer le reste.
- **F-34** :
  - recherche hybride, fusion des classements plein texte et vectoriel (Reciprocal Rank Fusion) ;
  - un réglage pour revenir au plein texte seul ;
  - les extraits surlignés restent ceux du plein texte.
- La similarité entre documents alimente les suggestions de classement de la V1 (F-13).
- Décisions de l'utilisateur : poids téléchargés depuis `onnx-community/voyage-4-nano-ONNX` à une révision figée et vérifiés par SHA-256, rien n'est publié par le projet ; modèle permanent dans le worker, à la demande dans le serveur web (libéré après 10 minutes), basse priorité, désactivé par défaut. Détails : [exploitation](users/fr/recherche-par-le-sens.md).

### V2.4 — Classification assistée par IA

- Réglages du fournisseur pour les administrateurs :
  - activation, fournisseur, modèle, clé chiffrée ;
  - plafond de dépense mensuel, avec arrêt automatique une fois atteint ;
  - test de connexion.
- **F-60** : après l'OCR, proposition de catégorie, correspondant, date, champs, étiquettes et points de découpage.
  - Le prompt contient la liste des catégories, des correspondants et des étiquettes existants. Il est mis en cache, car il est stable d'un document à l'autre.
  - Le texte est tronqué selon un plafond configurable.
  - Les propositions passent par l'écran de revue. Les règles de la V1 priment ; l'IA complète.
- Suivi : nombre d'appels, tokens et coût estimé par mois, dans **Paramètres**.
- Tests : fournisseur simulé, réponses malformées, refus, quota dépassé, panne.
- Réalisé : Anthropic seul (Mistral, OpenAI, compatible OpenAI prévus derrière la même interface), Claude Haiku 5.5 en effort `low`, réponse structurée validée strictement, catalogue mis en cache, plafond jamais dépassé par réservation du coût maximal. Détails : [exploitation](users/fr/ia-exploitation.md#classification-par-lia).

### V2.5 — Relecture par IA et reprise du fonds migré

- **F-63** (issue #3) :
  - Mesure de la confiance OCR à partir du TSV Tesseract. Les documents douteux portent le statut « lecture douteuse » : filtre dans la liste, badge sur la fiche.
  - Action « Relire avec l'IA » sur un document ou des pages choisies. Une confirmation indique ce qui part et vers quel fournisseur.
  - Les images envoyées ont une résolution limitée et ne portent plus de métadonnées.
  - Le texte relu est conservé à côté du texte Tesseract et sert à la recherche et à la classification. La couche texte du PDF reste celle de Tesseract.
  - Essai sans IA : prétraitement OCRmyPDF renforcé (`--clean`, `--deskew`, `--oversample`), gain à mesurer.
- **F-62** : reclassification des documents `from:mayan` par l'**API Batch**.
  - Estimation du coût avant lancement.
  - Lots de taille limitée, suivi et reprise après interruption.
  - Les résultats sont lus par identifiant de requête, car ils arrivent dans un ordre quelconque.
  - Les écarts avec le classement existant alimentent l'écran de revue.
- Réalisé : détection par heuristique sur le texte (pas de TSV Tesseract ni de prétraitement OCRmyPDF, reportés), relecture en un appel (texte des pages et proposition), texte relu validé page par page et réversible ; reprise par lots de 100 enchaînés avec réservation du coût, reprise après redémarrage, annulation, documents migrés marqués « écart avec l'IA » sans modification. Détails : [exploitation](users/fr/ia-exploitation.md#relecture-des-pages-par-lia) et [reprise](users/fr/ia-exploitation.md#reproposer-par-lots).

### V2.6 — Release V2

- Revue du code, revue de sécurité (surface IA et SMTP), audit des dépendances.
- Tests de bout en bout étendus : envoi d'e-mail avec un faux serveur SMTP, échéances, recherche hybride, revue des propositions de l'IA.
- Documentation :
  - configuration de l'IA, avec ce qui est envoyé, le coût et la désactivation ;
  - configuration SMTP ;
  - mise à jour depuis la V1.
- Publication : fusion dans `master`, étiquette et images, avec un numéro de version décidé à ce moment.

## Ordre et dépendances

- V2.3 dépend de V2.0 : `pgvector` et le choix du modèle.
- V2.2 dépend de V2.1 : les rappels partent par e-mail.
- V2.5 dépend de V2.4 : même client IA, mêmes réglages.

Ordre proposé : V2.0, V2.1, V2.2, V2.3, V2.4, V2.5, V2.6.

- V2.1 et V2.2 sont utiles tout de suite, sans dépendance externe.
- V2.4 profite de la similarité de V2.3.
- Chaque jalon peut faire l'objet d'une version publiée.
