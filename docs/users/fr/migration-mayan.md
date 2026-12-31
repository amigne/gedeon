[English](../en/migration-mayan.md) · **Français** · [Sommaire](index.md)

# Migration depuis Mayan EDMS

`gedeon-migrate-mayan` reprend les documents d'une installation Mayan EDMS 4.x : fichiers, titres, types, métadonnées, tags, cabinets et texte OCR. L'outil est livré dans l'image Docker de Gedeon.

Tout ce qui est propre à votre installation se trouve dans un **fichier de correspondances** (TOML) : types → catégories, métadonnées → champs, règles pour les tags, analyse des titres, variantes de noms des correspondants. Ce fichier décrit vos données : ne le versionnez pas. La syntaxe complète est commentée dans [`config/mayan.example.toml`](../../../config/mayan.example.toml) (exemple fictif).

## Ce que fait l'outil

- **Lecture seule côté Mayan** : l'outil n'utilise que l'API REST (`/api/v4/`) et ne modifie rien dans Mayan. Un compte Mayan en lecture seule suffit.
- **Fichier** : seul le fichier le plus récent de chaque document est repris. Le rapport liste les documents qui en ont plusieurs.
- **Doublons** : les documents Mayan identiques (même empreinte SHA-256) deviennent un seul document Gedeon.
  - Les étiquettes, dossiers, notes et champs sont réunis.
  - Le titre retenu est le plus informatif : un nom de fichier de scanner (`scan.pdf`…) cède la place à un vrai titre.
  - Si les doublons portent des valeurs contradictoires (catégorie, correspondant, date), chacune devient une valeur candidate : le document ne peut pas être auto-confirmé tant qu'un humain n'a pas tranché.
- **Correspondances** : type de document → catégorie ; métadonnées → date, correspondant, champ personnalisé, notes ou étiquette ; tags et cabinets → étiquettes, catégories, correspondants ou dossiers. Les règles se font par valeur exacte, préfixe ou expression régulière, avec renommage (`+tax2021` → `Impôts:2021`).
- **Catégories décrites** : la section facultative `[categories]` crée des catégories, même sans document, ou complète les catégories existantes avec leur description (300 caractères au plus, transmise à l'IA, voir [Exploitation de l'IA](ia-exploitation.md#classification-par-lia)). Les noms sont comparés sans casse ni accents. Une description n'est écrite que si la catégorie n'en a pas encore : celle saisie dans Gedeon n'est jamais remplacée.
- **Titres et noms de fichiers** : des expressions à groupes nommés (`date`, `code`, `correspondent`, `title`) en extraient la date, la catégorie (table de codes, ex. `FAC` → Facture), le correspondant et un titre propre.
- **Dates** : plusieurs formats sont reconnus. Les dates illisibles ou aberrantes (avant `dates.min_year`, ou plus d'un an dans le futur) ne sont pas reprises et sont signalées.
- **Valeurs candidates** (voir [Valeurs candidates et auto-confirmation](classement-automatique.md)) : les valeurs déduites de Mayan (types, métadonnées, tags, cabinets, analyse des titres) ne sont pas imposées. Elles deviennent des candidats de source `import`, à la confiance de l'import (75 % par défaut, réglable dans **Paramètres › Classement automatique**). Exception : la date de création Mayan reprise faute de mieux (`date_fallback = "created"`) reçoit 50 % (jamais plus que l'import) ; elle confirme une date lue dans le texte sans la bloquer.
- **Auto-confirmation pendant l'import** : les premiers documents qui seraient auto-confirmés passent « à contrôler ». Les suivants restent « non confirmés » tant que 20 de ces contrôles ne sont pas validés, puis sont réévalués. Contrôlez donc les premiers documents pendant l'import. Vous pouvez aussi désactiver l'auto-confirmation pendant l'import : sa réactivation réévalue tous les documents non confirmés.
- **État** : chaque document arrive `non confirmé`. Gedeon le lit ensuite comme toute arrivée : OCR, règles, QR-facture, correspondants reconnus, documents semblables, puis l'IA si elle est activée (appel direct, document par document). L'état est calculé après cette lecture : un document est `auto-confirmé` (ou tiré au sort `à contrôler`) quand ses sources concordent, `non confirmé` sinon. Aucun document n'est confirmé par l'outil : seul un humain confirme.
- **Étiquette** : chaque document importé reçoit l'étiquette `from:mayan` (configurable par `[import] tag` ; `tag = ""` n'en pose aucune). Elle est marquée **technique** dans le catalogue : la retirer en validant un document « à contrôler » ne compte pas comme une erreur pour le garde-fou de l'auto-confirmation.
- **Texte OCR** :
  - le texte de Mayan est importé : la recherche fonctionne dès la fin de la migration ;
  - Gedeon traite ensuite chaque document en tâche de fond, à basse priorité. Les PDF sans couche texte sont océrisés et le texte de Gedeon remplace celui de Mayan ; les PDF natifs ne sont pas ré-océrisés ;
  - si l'OCR de Gedeon ne trouve aucun texte, celui de Mayan est conservé.
- **Traçabilité** : l'identifiant Mayan est conservé. Il est affiché en bas de la fiche du document et inscrit dans son `metadata.json`.
- **Date d'ajout** : chaque document garde sa date de création Mayan. Pour l'IA, il compte comme arrivé à la date de l'import : il est proposé si l'IA était activée avant l'import.

## Reprise et idempotence

Chaque document est importé dans sa propre transaction, et ses identifiants Mayan sont enregistrés en même temps. Relancer la commande :

- ignore les documents déjà importés ;
- complète un document existant si un nouveau doublon est apparu dans Mayan, ou si le fichier était déjà dans Gedeon (hors corbeille) : identifiants, étiquettes et dossiers sont ajoutés, rien n'est dupliqué ;
- ne réimporte pas un document importé puis supprimé définitivement dans Gedeon ;
- reprend après une interruption (Ctrl-C : les imports en cours se terminent proprement, puis l'outil s'arrête).

## Procédure

Les commandes ci-dessous s'exécutent dans le dossier de déploiement de Gedeon (celui de `compose.yaml`). Gedeon doit être démarré au moins une fois, pour que la base soit créée.

### 1. Préparer un dossier de travail

```sh
mkdir -p migration && chmod 700 migration
# Jeton d'API Mayan (Mayan : Profil › Jeton d'API), lisible par Gedeon seulement.
printf '%s' 'VOTRE_JETON' > migration/mayan_token
chmod 600 migration/mayan_token
```

Les fichiers de ce dossier doivent appartenir à l'utilisateur des conteneurs Gedeon (`GEDEON_UID`, 1000 par défaut).

Créez `migration/mayan.toml` avec la seule section d'accès :

```toml
[mayan]
url = "https://mayan.example.org"
token_file = "/migration/mayan_token"
# ca_file = "/migration/ca.pem"      # autorité de certification privée
```

Pour alléger les commandes suivantes :

```sh
alias migrate='docker compose run --rm -v "$PWD/migration:/migration" --entrypoint gedeon-migrate-mayan worker -m /migration/mayan.toml'
```

### 2. Inventaire

```sh
migrate inventory -o /migration/mayan.toml
```

Le fichier est réécrit sous forme de squelette. Il liste vos types de document, vos métadonnées, et en commentaire vos tags et cabinets avec leur nombre de documents. Complétez-le en vous aidant de `config/mayan.example.toml`.

### 3. Simulation

```sh
migrate plan -r /migration/plan.json
```

Aucune écriture. Le résumé affiche :

- le nombre de documents à créer ;
- l'estimation du coût de l'IA pour ces documents : coût probable (une page de texte par document, ou le texte réel avec `--with-text`) et coût maximal, comparés au plafond mensuel et à la dépense du mois ;
- les doublons fusionnés ;
- le catalogue à créer (catégories, correspondants, étiquettes, champs, dossiers) et les descriptions de catégorie à écrire ;
- les valeurs Mayan sans règle, triées par fréquence ;
- les erreurs.

Le rapport JSON détaille chaque document : valeurs retenues, valeurs en conflit, identifiants Mayan.

`--with-text` lit aussi le texte OCR de Mayan pour affiner l'estimation du coût de l'IA. C'est nettement plus lent : une requête par page.

L'ancienne section `[check]` du fichier de correspondances (contrôle de cohérence avec le texte) est encore acceptée mais **ignorée** : Gedeon compare désormais lui-même ses propres valeurs candidates à celles de l'import.

Ajustez les règles et relancez la simulation jusqu'à ce que le résultat vous convienne.

### 4. Import

Commencez par quelques documents et vérifiez-les dans Gedeon :

```sh
migrate import --limit 20 -r /migration/import-1.json
```

Puis importez le reste. La commande reprend là où elle s'était arrêtée :

```sh
migrate import -r /migration/import.json
```

Avant l'import, l'outil affiche l'estimation du coût de l'IA. Au plafond mensuel, les documents restants attendent « en attente de l'IA » et sont repris dans l'ordre d'arrivée dès que le plafond se libère (mois suivant, plafond relevé ou compteur remis à zéro).

Le rapport final donne l'état des documents créés : en cours de lecture, en attente de l'IA, auto-confirmés, à contrôler, non confirmés. Sans option, la plupart sont encore « en cours de lecture » : la lecture par Gedeon se fait en tâche de fond. `--wait` attend la fin de cette lecture (le worker doit tourner) avant le rapport :

```sh
migrate import --wait -r /migration/import.json
```

Les documents non confirmés se traitent depuis la liste (onglet « Non confirmé », « Classer un par un ») ; sur chaque fiche, les valeurs de Mayan apparaissent avec leur source et leur score, à côté de celles de Gedeon et de l'IA.

L'océrisation par Gedeon prend ensuite de l'ordre de quelques heures pour 10 000 pages sur 2 vCPU. Elle passe après les documents déposés entre-temps.

Pour faire reproposer plus tard par l'IA les documents restés non confirmés (par exemple après un changement de catalogue), un administrateur utilise **Reproposer par lots**, à moitié prix (voir [Exploitation de l'IA](ia-exploitation.md#reproposer-par-lots)).

### 5. Après la migration

Supprimez le dossier `migration` : il contient le jeton d'API et des rapports qui citent vos documents. Révoquez aussi le jeton dans Mayan.

## Accès réseau

L'outil doit joindre Mayan depuis le conteneur Gedeon. Si le nom de Mayan n'est pas résolu par le DNS (nom interne, tunnel), `connect_address` indique l'adresse IP à joindre. Le certificat reste vérifié pour le nom de l'URL :

```toml
[mayan]
url = "https://mayan.example.org"
connect_address = "192.0.2.10"
```

Dans un conteneur, `127.0.0.1` désigne le conteneur lui-même, pas l'hôte.

Une URL en `http://` est acceptée, mais le jeton circule alors en clair : réservez-la à une machine locale.
