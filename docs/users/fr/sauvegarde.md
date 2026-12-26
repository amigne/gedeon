[English](../en/sauvegarde.md) · **Français** · [Sommaire](index.md)

# Sauvegarde, restauration et reconstruction

Gedeon produit **une archive par sauvegarde**, chiffrée avec [age](https://age-encryption.org/)
par clé publique. Le serveur ne détient que la clé publique : une archive volée ou copiée
sur un stockage externe est illisible sans la clé privée, conservée ailleurs.

## Contenu d'une archive

`gedeon-AAAAMMJJ-HHMMSS.tar.zst.age` (heure UTC) est une archive `tar`, compressée avec
zstd puis chiffrée avec age. Elle contient :

| Entrée | Contenu |
|---|---|
| `manifest.json` | format, date, version de Gedeon, migrations, nombre de lignes par table |
| `secret_key` | clé maîtresse (déchiffre les secrets stockés en base : TOTP, mots de passe IMAP et SMTP, clé d'API de l'IA) |
| `config/gedeon.toml` | fichier de configuration, s'il existe |
| `db/<table>.copy` | export de chaque table (format texte de `COPY`), instantané cohérent |
| `data/documents/…` | fichiers originaux, versions OCR, `metadata.json` |
| `data/cache/thumbnails/…` | miniatures |

Les sessions ouvertes ne sont pas sauvegardées : après une restauration, chacun se reconnecte.

Une archive peut être ouverte sans Gedeon :

```bash
age -d -i cle-privee.txt gedeon-20261212-030000.tar.zst.age | zstd -d | tar -t
```

## Mise en place

1. **Créez la paire de clés** avec `gedeon backup keygen`. La commande n'a besoin ni de
   configuration ni de base de données : l'image de Gedeon suffit (à partir de la
   0.0.3), sans rien installer d'autre. Lancez-la de préférence sur un poste
   personnel, car la clé privée ne doit pas rester sur le serveur. L'option `-o` écrit la
   clé privée directement dans un fichier créé en mode 600, dans le dossier courant monté
   dans le conteneur :

   ```bash
   docker run --rm --log-driver none -v "$PWD:/out" -u "$(id -u):$(id -g)" \
     ghcr.io/amigne/gedeon:VERSION backup keygen -o /out/gedeon-sauvegarde.key
   ```

   Depuis le dossier de `compose.yaml`, la même commande s'écrit :

   ```bash
   docker compose run --rm --no-deps -v "$PWD:/out" -u "$(id -u):$(id -g)" \
     app backup keygen -o /out/gedeon-sauvegarde.key
   ```

   `-u` fait appartenir le fichier à votre compte ; `-o` refuse d'écraser un fichier
   existant. La clé privée ne passe ni par l'écran ni par la sortie standard du
   conteneur : elle ne peut pas rester dans le journal de Docker (pilotes `journald`,
   `syslog` ou de collecte, qui gardent la sortie d'un conteneur même supprimé ;
   `--log-driver none` l'écarte en plus pour `docker run`). La clé publique (`age1pq1…`)
   s'affiche à l'écran, sur la sortie d'erreur, avec un rappel : la clé publique va dans
   `GEDEON_BACKUP_RECIPIENTS`, la clé privée reste **hors** du serveur.

   Sans `-o`, la clé privée part sur la sortie standard. Si vous la redirigez vers un
   fichier, restreignez ses droits et écartez le journal de Docker, sans quoi le fichier
   est créé lisible par tous (umask habituel) et la clé peut rester dans les journaux de
   l'hôte :

   ```bash
   (umask 077; docker run --rm --log-driver none ghcr.io/amigne/gedeon:VERSION \
     backup keygen > gedeon-sauvegarde.key)
   ```

   Si vous la lancez sur le serveur, copiez ensuite `gedeon-sauvegarde.key` sur un poste
   personnel et supprimez-le du serveur.

   Avec le binaire, `gedeon backup keygen -o gedeon-sauvegarde.key` fait de même, sans
   Docker.

   Si vous préférez l'outil `age` lui-même, `age-keygen -pq` (age 1.3 ou plus récent, que
   toutes les distributions ne fournissent pas encore) produit une clé équivalente :

   ```bash
   age-keygen -pq -o gedeon-sauvegarde.key
   ```

   Les deux commandes affichent la clé publique (`age1pq1…`). Ces clés
   post-quantiques protègent aussi les archives contre un futur ordinateur quantique ; les
   clés classiques (`age-keygen` sans `-pq`, clé publique `age1…`) restent acceptées, mais
   les deux types ne peuvent pas être mélangés. Conservez `gedeon-sauvegarde.key` en lieu
   sûr, idéalement en deux exemplaires (gestionnaire de mots de passe, clé USB au coffre).
   **Sans elle, aucune sauvegarde n'est restaurable.**

2. **Sur le serveur**, dans le fichier `.env` à côté de `compose.yaml` :

   ```bash
   GEDEON_BACKUP_RECIPIENTS=age1pq1…     # plusieurs clés : séparées par des virgules
   GEDEON_BACKUP_TIME=03:00              # heure locale ; vide : pas de planification
   TZ=Europe/Zurich
   GEDEON_BACKUP_DIR=/srv/gedeon/backups # par défaut : ./backups
   ```

   Le dossier doit appartenir à `GEDEON_UID:GEDEON_GID`. Puis `docker compose up -d`.

3. Vérifiez dans **Paramètres › Sauvegardes** (administrateurs), ou lancez une sauvegarde
   immédiate :

   ```bash
   docker compose run --rm worker backup
   ```

La rétention (par défaut 7 quotidiennes, 4 hebdomadaires, 12 mensuelles) s'applique après
chaque sauvegarde réussie ; elle se règle dans la section `[backup]` du fichier de
configuration (`keep_daily`, `keep_weekly`, `keep_monthly`).

En cas d'échec, l'erreur est affichée dans Paramètres › Sauvegardes, signalée sur l'accueil
des administrateurs et écrite dans les journaux du worker. Si l'envoi d'e-mails est réglé, une
[alerte](exploitation.md#alertes-aux-administrateurs) part aussi par e-mail.

Si des fichiers de documents enregistrés en base sont absents du disque (volume non monté,
fichiers effacés à la main), la sauvegarde est **en échec** : l'archive est gardée sous le
nom `gedeon-…-incomplete-N.tar.zst.age` (N : nombre de fichiers manquants), et aucune bonne
archive n'est supprimée tant que le problème dure. Restent au plus la dernière archive
incomplète et celle à qui il manque le moins de fichiers ; elles sont signalées dans la liste
des archives et supprimées à la prochaine sauvegarde réussie. Le message d'erreur
donne le nombre de fichiers manquants et un exemple.

### Fichiers temporaires

Pendant une sauvegarde, la base est d'abord exportée en clair dans un dossier de travail,
`<dossier de données>/tmp/work-…` (`/data/tmp` dans le conteneur), puis archivée et
chiffrée. Ce dossier est créé en mode 700 et les fichiers d'export en mode 600 : seul le
compte de Gedeon (`GEDEON_UID`) peut les lire. Il est supprimé à la fin de la sauvegarde,
réussie ou non. Si le worker s'arrête brutalement en cours de sauvegarde (coupure,
`docker kill`), le dossier reste sur le disque jusqu'au **démarrage suivant du worker**,
qui supprime tous les dossiers `work-*` restants. Une sauvegarde lancée à la main
(`docker compose run --rm worker backup`) et interrompue est nettoyée de la même façon au
prochain démarrage du worker ; l'archive incomplète (`.age.part`) l'est aussi. La
restauration utilise le même type de dossier de travail.

## Copie hors du serveur

Une sauvegarde qui reste sur le serveur ne protège pas contre la perte du serveur.
Copiez le dossier des archives ailleurs, par exemple avec [rclone](https://rclone.org/)
planifié par cron sur l'hôte :

```bash
rclone sync /srv/gedeon/backups distant:gedeon-backups
```

Les archives étant chiffrées, le stockage distant n'a pas besoin d'être de confiance.
rclone n'a jamais besoin de la clé privée.

## Restauration

La restauration se fait **dans une installation neuve** : base sans compte ni document,
dossier de données sans documents. Elle n'écrase jamais de données existantes.

1. Installez Gedeon (même version que la sauvegarde ou plus récente) et générez les secrets
   (`./scripts/init-secrets.sh`). **Ne démarrez que la base** :

   ```bash
   docker compose up -d db
   ```

2. Copiez l'archive et la clé privée dans un dossier temporaire, par exemple `./restore/`,
   lisible **et accessible en écriture** par l'utilisateur des conteneurs (`--key-out` y
   écrit la clé maîtresse ; la commande le vérifie avant de commencer).

3. Restaurez :

   ```bash
   docker compose run --rm -v ./restore:/restore worker \
     restore --identity /restore/gedeon-sauvegarde.key \
             --key-out /restore/secret_key \
             /restore/gedeon-20261212-030000.tar.zst.age
   ```

   La commande déchiffre l'archive, vérifie son intégrité, recrée le schéma au niveau de la
   sauvegarde et importe les tables. Avant de valider l'import, elle affiche la date et la
   version déclarées par l'archive, le nombre de documents importés, les **comptes
   administrateurs** qu'elle contient et l'**empreinte SHA-256** de l'archive, et demande
   confirmation (`--yes` pour un script, sans terminal). Refusée, la restauration ne
   laisse rien en base ni sur disque, et n'écrit ni la clé maîtresse ni la configuration. Elle applique ensuite les migrations
   plus récentes puis contrôle l'empreinte SHA-256 de chaque fichier.

   **Restaurez une archive venue d'un emplacement de confiance.** age chiffre sans
   authentifier l'émetteur : quiconque connaît la clé publique (elle n'est pas secrète)
   peut fabriquer une archive valide, avec ses propres comptes et réglages. Vérifiez la
   date et la liste des administrateurs avant de confirmer ; un compte inconnu signale une
   archive substituée. Une archive forgée peut toutefois reprendre les vrais identifiants
   du foyer : la seule preuve fiable est l'empreinte. Le worker l'écrit dans son journal à
   chaque sauvegarde :

   ```bash
   docker compose logs worker | grep "sauvegarde terminée"
   ```

   Une sauvegarde lancée à la main affiche la sienne à la fin.

   Pour pouvoir la comparer après un sinistre, notez-la hors du serveur et du disque de
   sauvegarde (gestionnaire de mots de passe, avec la clé privée), ou calculez-la au moment
   où vous copiez l'archive ailleurs (`sha256sum gedeon-….tar.zst.age`).

4. La clé maîtresse de la nouvelle installation diffère de celle de la sauvegarde :
   `--key-out` l'a écrite dans `./restore/secret_key`. Remplacez `secrets/secret_key` par ce
   fichier (sinon la double authentification et les sources IMAP ne fonctionnent plus) :

   ```bash
   cp restore/secret_key secrets/secret_key && chmod 644 secrets/secret_key
   ```

5. Démarrez Gedeon (`docker compose up -d`), vérifiez, puis **supprimez `./restore/`**
   (la clé privée n'a rien à faire sur le serveur). Les secrets d'une sauvegarde faite par
   une version antérieure à leur liaison à l'emplacement sont rechiffrés à ce démarrage,
   avec la clé installée à l'étape 4.

Si la base a déjà été initialisée par un premier démarrage, la restauration la réinitialise
tant qu'elle ne contient ni compte ni document.

La restauration est testée automatiquement à chaque modification (CI) : sauvegarde, refus
d'une mauvaise clé et d'une archive altérée, restauration dans une base neuve, comparaison
table par table, connexion et consultation sur l'instance restaurée.

## Reconstruction sans sauvegarde

Si la base est perdue et qu'aucune sauvegarde n'est exploitable, `gedeon rebuild` la
reconstruit à partir des `metadata.json` écrits à côté de chaque document :

```bash
docker compose up -d db
docker compose run --rm worker rebuild
docker compose run --rm app user create --role admin <identifiant>
docker compose up -d
```

Sont reconstruits : documents et fichiers (mêmes identifiants), catégories,
correspondants, étiquettes, champs et leurs valeurs, dossiers, envois, liens, corbeille. Sont
perdus : comptes, alias de correspondants, règles, sources, couleurs d'étiquettes, champs
requis par catégorie, dates et notes des dossiers, journal. Le texte des documents est
réextrait par le worker ; le texte relu par l'IA et validé est repris des `metadata.json`
et reste appliqué.
