**English** · [Français](../fr/installation.md) · [Contents](index.md)

# Installation

This guide installs Gedeon on a Debian virtual machine with Docker Compose, served over HTTPS
on the local network. Allow half an hour.

## 1. Requirements

- **Machine**: Debian 13 (trixie); 2 vCPUs and 3 GB of RAM are enough for a household. Semantic
  search, which is optional, needs about 600 MB of additional memory (see [Semantic
  search](recherche-par-le-sens.md)). `compose.yaml` caps the memory of the web server (1 GB)
  and of the worker (4 GB): these are maximums, not reservations; see [memory
  limits](exploitation.md#memory-and-process-limits) to adjust them.
- **AI classification** (optional, off by default): an Anthropic API key and outgoing access to
  `api.anthropic.com`. The text of the documents is then sent to the provider: read [Operating
  the AI features](ia-exploitation.md#what-is-sent) before turning it on.
- **Disk**: room for the documents, about 2.5 times their size, plus the backups. This covers
  the originals, the OCR versions and the thumbnails.
- **Docker Engine** with the Compose plugin, installed from [Docker's official
  repository](https://docs.docker.com/engine/install/debian/):

  ```bash
  sudo apt install docker-ce docker-ce-cli containerd.io docker-compose-plugin
  ```

- **Network**: a name for the machine (for example `ged.maison.example`), resolved by the DNS of
  the local network or by the `hosts` file of each computer.

Gedeon does not need to be reachable from the Internet. For remote access, use a VPN (WireGuard,
Tailscale…) rather than port forwarding.

## 2. Get Gedeon

Create a dedicated user, who owns the files, then fetch the published version:

```bash
sudo useradd --system --create-home --home-dir /opt/gedeon --shell /usr/sbin/nologin gedeon
sudo -u gedeon git clone --branch v0.0.8 --depth 1 https://github.com/amigne/gedeon.git /opt/gedeon/app
sudo mkdir -p /srv/gedeon/data /srv/gedeon/inbox /srv/gedeon/backups
sudo chown -R gedeon:gedeon /srv/gedeon
```

From here on, the commands are run in `/opt/gedeon/app` as the `gedeon` user, for example
`sudo -u gedeon docker compose …`. Add this user to the `docker` group, or use `sudo`.

> The `docker` group gives the equivalent of administrator access to the machine. Only grant it
> to accounts you trust.

## 3. Secrets

```bash
./scripts/init-secrets.sh
```

The script creates three files in `secrets/`, readable only by the `gedeon` user on the host:

- the database password;
- the database connection URL;
- the **master key**, which encrypts the secrets stored in the database (two-factor
  authentication, IMAP and SMTP passwords, API key of the AI provider).

Copy `secrets/secret_key` to a safe place. It is also part of every backup, but you will need it
if you restore on another machine.

## 4. Configuration

Create the `.env` file next to `compose.yaml`, from the commented template
[.env.example](../../../.env.example), which describes every variable:

```bash
cp .env.example .env
```

For a dedicated installation, the typical values are:

```bash
GEDEON_UID=…            # id -u gedeon
GEDEON_GID=…            # id -g gedeon
GEDEON_DATA_DIR=/srv/gedeon/data
GEDEON_INBOX_DIR=/srv/gedeon/inbox
GEDEON_BACKUP_DIR=/srv/gedeon/backups
TZ=Europe/Zurich
# Backups: see docs/users/en/sauvegarde.md
GEDEON_BACKUP_RECIPIENTS=
GEDEON_BACKUP_TIME=03:00
```

The other settings have sensible defaults. They are changed with `GEDEON_<SECTION>__<KEY>`
variables, described in [config/gedeon.example.toml](../../../config/gedeon.example.toml) (in
French). These variables do not go in `.env`, which only serves `compose.yaml`. They go in
`compose.override.yaml`, for the `app` and `worker` services:

```yaml
services:
  app:
    environment: &settings
      GEDEON_STORAGE__TRASH_DAYS: "60"
  worker:
    environment: *settings
```

## 5. HTTPS

The session cookie is restricted to HTTPS. By default, Gedeon only listens on `127.0.0.1:8080`: a
reverse proxy must provide HTTPS in front of it. The simplest way is to add
[Caddy](https://caddyserver.com/) to the stack.

`compose.override.yaml` (read automatically by `docker compose`):

```yaml
services:
  app:
    ports: !reset []          # no published port: only Caddy reaches Gedeon
    environment:
      GEDEON_SERVER__TRUST_FORWARDED_FOR: "true"   # add to the existing settings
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

`Caddyfile`:

```
ged.maison.example {
	# Certificate issued by Caddy's internal authority (local network).
	tls internal
	encode zstd gzip
	# Optional: Gedeon already sends this header (see below).
	header Strict-Transport-Security "max-age=31536000"
	request_body {
		max_size 200MB
	}
	reverse_proxy app:8080
}
```

With `tls internal`, install Caddy's root certificate on every computer and phone. To extract it:

```bash
docker compose cp caddy:/data/caddy/pki/authorities/local/root.crt ./caddy-root.crt
```

If you own a public domain name, Caddy can obtain a Let's Encrypt certificate through the DNS
challenge, without exposing the machine.

Do you already have a reverse proxy (Traefik, nginx…)? Point it at `127.0.0.1:8080`. In that case,
turn on `GEDEON_SERVER__TRUST_FORWARDED_FOR=true` only if that proxy is the only one able to
reach Gedeon. Otherwise, anyone could pass themselves off as another address. The proxy must
**overwrite** the `X-Forwarded-For` header (Caddy) or **append** the client's address at the end
of it (nginx `$proxy_add_x_forwarded_for`, Traefik, Apache): Gedeon uses the last value of the
last header. A proxy that adds a new header line is fine too (HAProxy `option forwardfor`).

Whatever the proxy:

- **HSTS.** With the secure cookie (`session.cookie_secure = true`, the default), Gedeon sends
  `Strict-Transport-Security: max-age=31536000`: from then on the browser refuses HTTP for this
  host name for a year, even for an address typed without `https://`, which prevents a fake
  sign-in page served over HTTP on the local network. There is no `includeSubDomains`: the other
  services of the domain are not affected. If the proxy sets this header itself, its value is
  kept. As a consequence, do not move this host name back to HTTP; to go back, first serve
  `Strict-Transport-Security: max-age=0` over HTTPS to the browsers concerned.
- The proxy must pass on Gedeon's security headers (CSP, `X-Frame-Options`…) without replacing
  them.

**Without HTTPS, on a trusted network only**, you can turn off the `Secure` attribute of the
cookie and publish the port directly:

```bash
GEDEON_PORT=0.0.0.0:8080
```

Add `GEDEON_SESSION__COOKIE_SECURE: "false"` to the settings of `compose.override.yaml`. Passwords
then travel over the network in clear text.

## 6. Start

```bash
docker compose pull          # image published on ghcr.io
docker compose up -d
docker compose ps            # db, app and worker "running" / "healthy"
docker compose run --rm app user create --role admin <username>
```

Open `https://ged.maison.example`, sign in, then:

1. Turn on **two-factor authentication**, in **My account**.
2. Create the accounts of the other members of the household, in **Administration › Users**. The
   roles are **Editor** (adding and filing) and **Reader** (viewing).
3. Set up the **backups**: see [Backup](sauvegarde.md). This is essential before you entrust
   documents to Gedeon.
4. If needed, add the **automatic sources**, in **Settings › Sources**:
   - **watched folder**: a subfolder of `GEDEON_INBOX_DIR`, filled by the scanner (SMB, FTP…).
     Gedeon must be able to delete the imported files from it. Symbolic links are never
     followed: a watched subfolder, `erreurs/` or `doublons/` that is one is refused (error shown
     on the source), and a file that is one is left in place. A check handles 100 files at most;
     those it cannot remove come after the new ones;
   - **IMAP mailbox**: TLS is mandatory, and so is the list of allowed senders. Only messages
     whose **sender is authenticated** by your mail server are imported, according to its
     `Authentication-Results` header: `dmarc=pass` for the domain of the `From`, or `spf=pass` /
     `dkim=pass` for a domain aligned with that of the `From` (the same one, or a subdomain). The
     others are ignored, and the report of the source says why. Fill in the **trusted server**:
     the identifier your server writes at the start of this header (for example `mx.example.ch`,
     visible in the source of a received message). Only its verdict then counts. Without this
     setting, only the first header of the message (the topmost one) is read.

     If a legitimate sender is refused as not authenticated (it has neither a DKIM signature nor
     SPF in its own name), ask them to fix their configuration, or untick **Require a sender
     authenticated by the receiving server** in the settings of the mailbox (**Settings ›
     Sources**, administrators; the change is recorded in the audit log). Only explicit failures
     (`dmarc=fail`, `spf=fail` without DKIM) are then refused, and the list of allowed senders is
     again the only protection against a forged `From`.

## 7. Firewall

Only open port 443 on the local network, and port 80 if Caddy uses it to redirect to HTTPS. For
example with `nftables` or the Proxmox firewall. The database is never exposed: it is on an
internal Docker network, without outside access.

Next: [Operations](exploitation.md) (updates, monitoring, troubleshooting).
