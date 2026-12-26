**English** · [Français](../fr/sauvegarde.md) · [Contents](index.md)

# Backup, restore and rebuild

Gedeon produces **one archive per backup**, encrypted with [age](https://age-encryption.org/) and
a public key. The server only holds the public key: an archive that is stolen, or copied to
external storage, cannot be read without the private key, which is kept elsewhere.

## Contents of an archive

`gedeon-YYYYMMDD-HHMMSS.tar.zst.age` (UTC time) is a `tar` archive, compressed with zstd and then
encrypted with age. It contains:

| Entry | Content |
|---|---|
| `manifest.json` | format, date, version of Gedeon, migrations, number of rows per table |
| `secret_key` | master key (decrypts the secrets stored in the database: TOTP, IMAP and SMTP passwords, API key of the AI) |
| `config/gedeon.toml` | configuration file, if there is one |
| `db/<table>.copy` | export of each table (text format of `COPY`), consistent snapshot |
| `data/documents/…` | original files, OCR versions, `metadata.json` |
| `data/cache/thumbnails/…` | thumbnails |

Open sessions are not backed up: after a restore, everyone signs in again.

An archive can be opened without Gedeon:

```bash
age -d -i private-key.txt gedeon-20261212-030000.tar.zst.age | zstd -d | tar -t
```

## Setting up

1. **Create the key pair** with `gedeon backup keygen`. The command needs neither configuration
   nor database: the Gedeon image is enough (from 0.0.3 on), with nothing else to install.
   Preferably run it on a personal computer, because the private key must not stay on the server.
   The `-o` option writes the private key straight to a file created with mode 600, in the
   current folder mounted in the container:

   ```bash
   docker run --rm --log-driver none -v "$PWD:/out" -u "$(id -u):$(id -g)" \
     ghcr.io/amigne/gedeon:VERSION backup keygen -o /out/gedeon-backup.key
   ```

   From the folder of `compose.yaml`, the same command is:

   ```bash
   docker compose run --rm --no-deps -v "$PWD:/out" -u "$(id -u):$(id -g)" \
     app backup keygen -o /out/gedeon-backup.key
   ```

   `-u` makes the file belong to your account; `-o` refuses to overwrite an existing file. The
   private key goes neither to the screen nor to the standard output of the container: it cannot
   stay in Docker's log (`journald`, `syslog` or collection drivers, which keep the output of a
   container even once it is deleted; for `docker run`, `--log-driver none` rules it out as well).
   The public key (`age1pq1…`) is shown on the screen, on the error output, with a reminder: the
   public key goes in `GEDEON_BACKUP_RECIPIENTS`, the private key stays **off** the server.

   Without `-o`, the private key goes to the standard output. If you redirect it to a file,
   restrict its permissions and rule out Docker's log. Otherwise the file is created readable by
   everyone (usual umask) and the key may stay in the logs of the host:

   ```bash
   (umask 077; docker run --rm --log-driver none ghcr.io/amigne/gedeon:VERSION \
     backup keygen > gedeon-backup.key)
   ```

   If you run it on the server, then copy `gedeon-backup.key` to a personal computer and delete it
   from the server.

   With the binary, `gedeon backup keygen -o gedeon-backup.key` does the same, without Docker.

   If you prefer the `age` tool itself, `age-keygen -pq` (age 1.3 or later, which not all
   distributions provide yet) produces an equivalent key:

   ```bash
   age-keygen -pq -o gedeon-backup.key
   ```

   Both commands show the public key (`age1pq1…`). These post-quantum keys also protect the
   archives against a future quantum computer; classic keys (`age-keygen` without `-pq`, public
   key `age1…`) are still accepted, but the two kinds cannot be mixed. Keep `gedeon-backup.key` in
   a safe place, ideally in two copies (password manager, USB stick in a safe). **Without it, no
   backup can be restored.**

2. **On the server**, in the `.env` file next to `compose.yaml`:

   ```bash
   GEDEON_BACKUP_RECIPIENTS=age1pq1…     # several keys: separated by commas
   GEDEON_BACKUP_TIME=03:00              # local time; empty: no schedule
   TZ=Europe/Zurich
   GEDEON_BACKUP_DIR=/srv/gedeon/backups # default: ./backups
   ```

   The folder must belong to `GEDEON_UID:GEDEON_GID`. Then run `docker compose up -d`.

3. Check in **Settings › Backups** (administrators), or start a backup right away:

   ```bash
   docker compose run --rm worker backup
   ```

Retention (by default 7 daily, 4 weekly and 12 monthly archives) is applied after each successful
backup; it is set in the `[backup]` section of the configuration file (`keep_daily`,
`keep_weekly`, `keep_monthly`).

If a backup fails, the error is shown in Settings › Backups, reported on the home page of
administrators and written to the logs of the worker. If the outgoing server is set up, an [alert
by e-mail](exploitation.md#alerts-to-administrators) is sent too.

If files of documents recorded in the database are missing from the disk (volume not mounted,
files deleted by hand), the backup **fails**: the archive is kept under the name
`gedeon-…-incomplete-N.tar.zst.age` (N: number of missing files), and no good archive is deleted
as long as the problem lasts. At most two incomplete archives remain: the last one, and the one
that lacks the fewest files; they are marked in the list of archives and deleted at the next
successful backup. The error message gives the number of missing files and an example.

### Temporary files

During a backup, the database is first exported in clear text to a working folder,
`<data folder>/tmp/work-…` (`/data/tmp` in the container), then archived and encrypted. This
folder is created with mode 700 and the export files with mode 600: only Gedeon's account
(`GEDEON_UID`) can read them. It is deleted at the end of the backup, whether successful or not.
If the worker stops abruptly during a backup (power cut, `docker kill`), the folder stays on the
disk until the **next start of the worker**, which deletes all remaining `work-*` folders. A
backup started by hand (`docker compose run --rm worker backup`) and interrupted is cleaned up in
the same way at the next start of the worker; so is the incomplete archive (`.age.part`). Restoring
uses the same kind of working folder.

## Copy off the server

A backup that stays on the server does not protect against the loss of the server. Copy the
folder of archives elsewhere, for example with [rclone](https://rclone.org/) scheduled by cron on
the host:

```bash
rclone sync /srv/gedeon/backups remote:gedeon-backups
```

As the archives are encrypted, the remote storage does not need to be trusted. rclone never needs
the private key.

## Restore

Restoring is done **in a fresh installation**: a database without accounts or documents, a data
folder without documents. It never overwrites existing data.

1. Install Gedeon (same version as the backup, or later) and generate the secrets
   (`./scripts/init-secrets.sh`). **Only start the database**:

   ```bash
   docker compose up -d db
   ```

2. Copy the archive and the private key to a temporary folder, for example `./restore/`, readable
   **and writable** by the user of the containers (`--key-out` writes the master key there; the
   command checks this before it starts).

3. Restore:

   ```bash
   docker compose run --rm -v ./restore:/restore worker \
     restore --identity /restore/gedeon-backup.key \
             --key-out /restore/secret_key \
             /restore/gedeon-20261212-030000.tar.zst.age
   ```

   The command decrypts the archive, checks its integrity, recreates the schema at the level of
   the backup and imports the tables. Before committing the import, it shows the date and version
   declared by the archive, the number of imported documents, the **administrator accounts** it
   contains and the **SHA-256 fingerprint** of the archive, and asks for confirmation (`--yes` for
   a script, without a terminal). If you decline, the restore leaves nothing in the database or on
   the disk, and writes neither the master key nor the configuration. It then applies the later
   migrations and checks the SHA-256 fingerprint of each file.

   **Restore an archive that comes from a trusted place.** age encrypts without authenticating
   the sender: anyone who knows the public key (it is not secret) can make a valid archive, with
   their own accounts and settings. Check the date and the list of administrators before you
   confirm; an unknown account reveals a substituted archive. A forged archive may still reuse the
   real usernames of the household: the only reliable proof is the fingerprint. The worker writes
   it to its log at each backup:

   ```bash
   docker compose logs worker | grep "sauvegarde terminée"
   ```

   A backup started by hand shows its own at the end.

   To be able to compare it after a disaster, write it down off the server and off the backup disk
   (password manager, with the private key), or compute it when you copy the archive elsewhere
   (`sha256sum gedeon-….tar.zst.age`).

4. The master key of the new installation differs from that of the backup: `--key-out` wrote the
   latter to `./restore/secret_key`. Replace `secrets/secret_key` with this file (otherwise
   two-factor authentication and the IMAP sources no longer work):

   ```bash
   cp restore/secret_key secrets/secret_key && chmod 644 secrets/secret_key
   ```

5. Start Gedeon (`docker compose up -d`), check, then **delete `./restore/`** (the private key has
   no place on the server). The secrets of a backup made by a version that did not yet bind them
   to their location are encrypted again at this start, with the key installed in step 4.

If the database has already been initialized by a first start, the restore resets it as long as it
contains neither accounts nor documents.

Restoring is tested automatically at each change (CI): backup, refusal of a wrong key and of an
altered archive, restore in a fresh database, comparison table by table, sign-in and viewing on
the restored instance.

## Rebuild without a backup

If the database is lost and no backup is usable, `gedeon rebuild` rebuilds it from the
`metadata.json` files written next to each document:

```bash
docker compose up -d db
docker compose run --rm worker rebuild
docker compose run --rm app user create --role admin <username>
docker compose up -d
```

Rebuilt: documents and files (same identifiers), categories, correspondents, tags, fields and
their values, folders, shipments, links, trash. Lost: accounts, aliases of correspondents, rules,
sources, tag colors, fields required by category, dates and notes of folders, audit log. The text
of the documents is extracted again by the worker; the text re-read by the AI and confirmed is
taken from the `metadata.json` files and stays applied.
