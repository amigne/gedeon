[English](../en/installation.md) · **Français** · [Sommaire](index.md)

# Installation

Ce guide installe Gedeon sur une machine virtuelle Debian avec Docker Compose, servi en
HTTPS sur le réseau local. Comptez une demi-heure.

## 1. Prérequis

- **Machine** : Debian 13 (trixie), 2 vCPU et 3 Go de RAM suffisent pour un foyer.
  La recherche par le sens, facultative, demande environ 600 Mo de mémoire de plus (voir
  [recherche par le sens](recherche-par-le-sens.md)). `compose.yaml` plafonne la
  mémoire du serveur web (1 Go) et du worker (4 Go) : ce sont des maximums, pas des
  réservations ; voir [limites de mémoire](exploitation.md#limites-de-mémoire-et-de-processus)
  pour les ajuster.
- **Classification par l'IA** (facultative, désactivée par défaut) : une clé d'API
  Anthropic et un accès sortant à `api.anthropic.com`. Le texte des documents est alors
  envoyé au fournisseur : lisez [exploitation de l'IA](ia-exploitation.md#ce-qui-est-envoyé)
  avant de l'activer.
- **Disque** : place pour les documents, environ 2,5 fois leur volume, plus les sauvegardes. Ce
  volume comprend les originaux, les versions OCR et les miniatures.
- **Docker Engine** avec le greffon Compose, installé depuis le
  [dépôt officiel de Docker](https://docs.docker.com/engine/install/debian/) :

  ```bash
  sudo apt install docker-ce docker-ce-cli containerd.io docker-compose-plugin
  ```

- **Réseau** : un nom pour la machine (par exemple `ged.maison.example`), résolu par le DNS
  du réseau local ou le fichier `hosts` des postes.

Gedeon n'a pas besoin d'être joignable depuis Internet. Pour un accès à distance, passez
par un VPN (WireGuard, Tailscale…) plutôt que par une redirection de port.

## 2. Récupérer Gedeon

Créez un utilisateur dédié, propriétaire des fichiers, puis récupérez la version publiée :

```bash
sudo useradd --system --create-home --home-dir /opt/gedeon --shell /usr/sbin/nologin gedeon
sudo -u gedeon git clone --branch v0.0.7 --depth 1 https://github.com/amigne/gedeon.git /opt/gedeon/app
sudo mkdir -p /srv/gedeon/data /srv/gedeon/inbox /srv/gedeon/backups
sudo chown -R gedeon:gedeon /srv/gedeon
```

Dans la suite, les commandes sont lancées dans `/opt/gedeon/app` sous l'utilisateur
`gedeon`, par exemple `sudo -u gedeon docker compose …`. Ajoutez cet utilisateur au groupe
`docker`, ou utilisez `sudo`.

> Le groupe `docker` donne l'équivalent d'un accès administrateur à la machine. Ne
> l'accordez qu'à des comptes de confiance.

## 3. Secrets

```bash
./scripts/init-secrets.sh
```

Le script crée trois fichiers dans `secrets/`, lisibles uniquement par l'utilisateur
`gedeon` sur l'hôte :

- le mot de passe de la base ;
- l'URL de connexion à la base ;
- la **clé maîtresse**, qui chiffre les secrets stockés en base (double authentification,
  mots de passe IMAP et SMTP, clé d'API du fournisseur d'IA).

Copiez `secrets/secret_key` en lieu sûr. Elle figure aussi dans chaque sauvegarde, mais
il vous la faudra si vous restaurez sur une autre machine.

## 4. Configuration

Créez le fichier `.env` à côté de `compose.yaml`, à partir du modèle commenté
[.env.example](../../../.env.example), qui décrit toutes les variables :

```bash
cp .env.example .env
```

Pour une installation dédiée, les valeurs typiques sont :

```bash
GEDEON_UID=…            # id -u gedeon
GEDEON_GID=…            # id -g gedeon
GEDEON_DATA_DIR=/srv/gedeon/data
GEDEON_INBOX_DIR=/srv/gedeon/inbox
GEDEON_BACKUP_DIR=/srv/gedeon/backups
TZ=Europe/Zurich
# Sauvegardes : voir docs/users/fr/sauvegarde.md
GEDEON_BACKUP_RECIPIENTS=
GEDEON_BACKUP_TIME=03:00
```

Les autres réglages ont des valeurs par défaut raisonnables. Ils se modifient par des
variables `GEDEON_<SECTION>__<CLÉ>`, décrites dans
[config/gedeon.example.toml](../../../config/gedeon.example.toml). Ces variables ne se placent pas
dans `.env`, qui ne sert qu'à `compose.yaml`. Elles vont dans `compose.override.yaml`, pour
les services `app` et `worker` :

```yaml
services:
  app:
    environment: &reglages
      GEDEON_STORAGE__TRASH_DAYS: "60"
  worker:
    environment: *reglages
```

## 5. HTTPS

Le cookie de session est réservé à HTTPS. Par défaut, Gedeon n'écoute que sur
`127.0.0.1:8080` : un reverse proxy doit fournir HTTPS devant lui. La façon la plus simple
est d'ajouter [Caddy](https://caddyserver.com/) à la pile.

`compose.override.yaml` (lu automatiquement par `docker compose`) :

```yaml
services:
  app:
    ports: !reset []          # plus de port publié : seul Caddy joint Gedeon
    environment:
      GEDEON_SERVER__TRUST_FORWARDED_FOR: "true"   # à ajouter aux réglages existants
  caddy:
    image: caddy:2
    restart: unless-stopped
    ports: ["443:443", "80:80"]
    volumes:
      - ./Caddyfile:/etc/caddy/Caddyfile:ro
      - caddy_data:/data
    networks: [frontend]
volumes:
  caddy_data:
```

`Caddyfile` :

```
ged.maison.example {
	# Certificat émis par l'autorité interne de Caddy (réseau local).
	tls internal
	encode zstd gzip
	# Facultatif : Gedeon émet déjà cet en-tête (voir plus bas).
	header Strict-Transport-Security "max-age=31536000"
	request_body {
		max_size 200MB
	}
	reverse_proxy app:8080
}
```

Avec `tls internal`, installez sur chaque poste et téléphone le certificat racine de Caddy.
Pour l'extraire :

```bash
docker compose cp caddy:/data/caddy/pki/authorities/local/root.crt ./caddy-root.crt
```

Si vous possédez un nom de domaine public, Caddy peut obtenir un certificat Let's Encrypt
par le défi DNS, sans exposer la machine.

Vous avez déjà un reverse proxy (Traefik, nginx…) ? Faites-le pointer sur `127.0.0.1:8080`.
Activez alors `GEDEON_SERVER__TRUST_FORWARDED_FOR=true` uniquement si ce proxy est le seul
à pouvoir joindre Gedeon. Sinon, n'importe qui pourrait se faire passer pour une autre
adresse. Le proxy doit **écraser** l'en-tête `X-Forwarded-For` (Caddy) ou y **ajouter**
l'adresse du client à la fin (nginx `$proxy_add_x_forwarded_for`, Traefik, Apache) :
Gedeon retient la dernière valeur du dernier en-tête. Un proxy qui ajoute une nouvelle
ligne d'en-tête convient aussi (HAProxy `option forwardfor`).

Quel que soit le proxy :

- **HSTS.** Avec le cookie sécurisé (`session.cookie_secure = true`, par défaut), Gedeon
  envoie `Strict-Transport-Security: max-age=31536000` : le navigateur refuse ensuite
  HTTP pour ce nom d'hôte pendant un an, même pour une adresse tapée sans `https://`, ce
  qui empêche une fausse page de connexion servie en HTTP sur le réseau local. Sans
  `includeSubDomains` : les autres services du domaine ne sont pas concernés. Si le proxy
  pose lui-même cet en-tête, sa valeur est conservée. Conséquence : ne repassez pas ce
  nom d'hôte en HTTP ; pour revenir en arrière, servez d'abord
  `Strict-Transport-Security: max-age=0` en HTTPS aux navigateurs concernés.
- Le proxy doit transmettre les en-têtes de sécurité de Gedeon (CSP, `X-Frame-Options`…)
  sans les remplacer.

**Sans HTTPS, sur un réseau de confiance uniquement**, vous pouvez désactiver l'attribut
`Secure` du cookie et publier le port directement :

```bash
GEDEON_PORT=0.0.0.0:8080
```

Ajoutez aux réglages de `compose.override.yaml` :
`GEDEON_SESSION__COOKIE_SECURE: "false"`. Les mots de passe circulent alors en clair sur
le réseau.

## 6. Démarrage

```bash
docker compose pull          # image publiée sur ghcr.io
docker compose up -d
docker compose ps            # db, app et worker « running » / « healthy »
docker compose run --rm app user create --role admin <identifiant>
```

Ouvrez `https://ged.maison.example`, connectez-vous, puis :

1. Activez la **double authentification**, dans **Mon compte**.
2. Créez les comptes des autres membres du foyer, dans **Administration › Utilisateurs**.
   Les rôles sont **Éditeur** (dépôt et classement) et **Lecteur** (consultation).
3. Configurez les **sauvegardes** : voir [Sauvegarde](sauvegarde.md). C'est
   indispensable avant d'y confier des documents.
4. Si besoin, ajoutez les **sources automatiques**, dans **Paramètres › Sources** :
   - **dossier surveillé** : un sous-dossier de `GEDEON_INBOX_DIR`, alimenté par le scanner
     (SMB, FTP…). Gedeon doit pouvoir y supprimer les fichiers importés. Les liens
     symboliques ne sont jamais suivis : un sous-dossier surveillé, `erreurs/` ou
     `doublons/` qui en est un est refusé (erreur affichée sur la source), un fichier qui
     en est un est laissé en place. Une relève traite au plus 100 fichiers ; ceux
     qu'elle ne peut pas retirer passent après les nouveaux ;
   - **boîte IMAP** : TLS obligatoire et liste des expéditeurs autorisés. Seuls les
     messages dont votre serveur de messagerie **authentifie l'expéditeur** sont
     importés, d'après son en-tête `Authentication-Results` : `dmarc=pass` pour le
     domaine du `From`, ou `spf=pass` / `dkim=pass` d'un domaine aligné sur celui du
     `From` (le même, ou un sous-domaine). Les autres sont ignorés, avec leur motif dans
     le rapport de la source. Renseignez le **serveur de confiance** : l'identifiant
     que votre serveur écrit au début de cet en-tête (par ex. `mx.example.ch`, visible
     dans la source d'un message reçu). Seul son verdict compte alors. Sans ce réglage,
     seul le premier en-tête du message (le plus haut) est lu.

     Si un expéditeur légitime est refusé comme « non authentifié » (il n'a ni
     signature DKIM ni SPF à son nom), demandez-lui de corriger sa configuration, ou
     décochez **Exiger un expéditeur authentifié** dans les réglages de la boîte
     (**Paramètres › Sources**, administrateurs ; changement inscrit au journal). Seuls les échecs explicites
     (`dmarc=fail`, `spf=fail` sans DKIM) sont alors refusés, et la liste des
     expéditeurs autorisés redevient la seule protection contre un `From` falsifié.

## 7. Pare-feu

N'ouvrez que le port 443 sur le réseau local, et le port 80 si Caddy l'utilise pour
rediriger vers HTTPS. Par exemple avec `nftables` ou le pare-feu de Proxmox. La base de
données n'est jamais exposée : elle est sur un réseau Docker interne, sans accès extérieur.

Suite : [exploitation](exploitation.md) (mises à jour, surveillance, dépannage).
