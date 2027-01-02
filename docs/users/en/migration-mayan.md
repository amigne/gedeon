**English** · [Français](../fr/migration-mayan.md) · [Contents](index.md)

# Migration from Mayan EDMS

`gedeon-migrate-mayan` takes over the documents of a Mayan EDMS 4.x installation: files, titles, types, metadata, tags, cabinets and OCR text. The tool is delivered in Gedeon's Docker image.

Everything specific to your installation is in a **mapping file** (TOML): types → categories, metadata → fields, rules for tags, parsing of titles, variants of the names of correspondents. This file describes your data: do not put it under version control. The full syntax is commented in [`config/mayan.example.toml`](../../../config/mayan.example.toml) (fictitious example, in French).

## What the tool does

- **Read-only on the Mayan side**: the tool only uses the REST API (`/api/v4/`) and changes nothing in Mayan. A read-only Mayan account is enough.
- **File**: only the most recent file of each document is taken over. The report lists the documents that have several.
- **Duplicates**: identical Mayan documents (same SHA-256 fingerprint) become a single Gedeon document.
  - Tags, folders, notes and fields are brought together.
  - The title kept is the most informative one: a scanner file name (`scan.pdf`…) gives way to a real title.
  - If the duplicates have contradictory values (category, correspondent, date), each one becomes a candidate value: the document cannot be auto-confirmed until a person has decided.
- **Mappings**: document type → category; metadata → date, correspondent, custom field, notes or tag; tags and cabinets → tags, categories, correspondents or folders. Rules use an exact value, a prefix or a regular expression, with renaming (`+tax2021` → `Impôts:2021`).
- **Described categories**: the optional `[categories]` section creates categories, even without documents, or completes the existing categories with their description (300 characters at most, sent to the AI, see [Operating the AI features](ia-exploitation.md#ai-classification)). Names are compared ignoring case and accents. A description is only written if the category does not have one yet: one typed in Gedeon is never replaced.
- **Titles and file names**: expressions with named groups (`date`, `code`, `correspondent`, `title`) extract the date, the category (table of codes, e.g. `FAC` → Facture), the correspondent and a clean title from them.
- **Dates**: several formats are recognized. Dates that are unreadable or absurd (before `dates.min_year`, or more than a year in the future) are not taken over and are reported.
- **Candidate values** (see [Candidate values and auto-confirmation](classement-automatique.md)): the values deduced from Mayan (types, metadata, tags, cabinets, parsing of titles) are not imposed. They become candidates from the `import` source, with the confidence of the import (75% by default, can be set in **Settings › Automatic filing**). Exception: the Mayan creation date used for want of a better one (`date_fallback = "created"`) gets 50% (never more than the import); it confirms a date read in the text without blocking it.
- **Auto-confirmation during the import**: the first documents that would be auto-confirmed become “to check”. The next ones stay “unconfirmed” until 20 of these checks are confirmed, then are evaluated again. So check the first documents during the import. You can also turn auto-confirmation off during the import: turning it back on evaluates all unconfirmed documents again.
- **Status**: each document arrives `unconfirmed`. Gedeon then reads it like any arrival: OCR, rules, QR-bill, recognized correspondents, similar documents, then the AI if it is on (direct call, document by document). The status is calculated after this reading: a document is `auto-confirmed` (or picked at random `to check`) when its sources agree, `unconfirmed` otherwise. The tool confirms no document: only a person does.
- **Tag**: each imported document gets the `from:mayan` tag (set by `[import] tag`; `tag = ""` adds none). It is marked as **technical** in the catalogue: removing it when confirming a “to check” document does not count as an error for the safeguard of auto-confirmation.
- **OCR text**:
  - Mayan's text is imported: the search works as soon as the migration is finished;
  - Gedeon then processes each document in the background, at low priority. PDFs without a text layer go through OCR and Gedeon's text replaces Mayan's; native PDFs do not go through OCR again;
  - if Gedeon's OCR finds no text, Mayan's is kept.
- **Traceability**: the Mayan identifier is kept. It is shown at the bottom of the document page and written in its `metadata.json`.
- **Date added**: each document keeps its Mayan creation date. For the AI, it counts as arrived on the date of the import: it gets a suggestion if the AI was turned on before the import.

## Resuming and idempotence

Each document is imported in its own transaction, and its Mayan identifiers are recorded at the same time. Running the command again:

- ignores the documents already imported;
- completes an existing document if a new duplicate has appeared in Mayan, or if the file was already in Gedeon (trash excluded): identifiers, tags and folders are added, nothing is duplicated;
- does not import again a document that was imported and then permanently deleted in Gedeon;
- resumes after an interruption (Ctrl-C: the imports in progress finish cleanly, then the tool stops).

## Procedure

The commands below are run in Gedeon's deployment folder (the one with `compose.yaml`). Gedeon must have been started at least once, so that the database exists.

### 1. Prepare a working folder

```sh
mkdir -p migration && chmod 700 migration
# Mayan API token (from your Mayan user profile), readable by Gedeon only.
printf '%s' 'YOUR_TOKEN' > migration/mayan_token
chmod 600 migration/mayan_token
```

The files in this folder must belong to the user of the Gedeon containers (`GEDEON_UID`, 1000 by default).

Create `migration/mayan.toml` with the access section only:

```toml
[mayan]
url = "https://mayan.example.org"
token_file = "/migration/mayan_token"
# ca_file = "/migration/ca.pem"      # private certificate authority
```

To shorten the following commands:

```sh
alias migrate='docker compose run --rm -v "$PWD/migration:/migration" --entrypoint gedeon-migrate-mayan worker -m /migration/mayan.toml'
```

### 2. Inventory

```sh
migrate inventory -o /migration/mayan.toml
```

The file is rewritten as a skeleton. It lists your document types, your metadata and, as comments, your tags and cabinets with their number of documents. Complete it with the help of `config/mayan.example.toml`.

### 3. Simulation

```sh
migrate plan -r /migration/plan.json
```

Nothing is written. The summary shows:

- the number of documents to create;
- the estimated cost of the AI for these documents: likely cost (one page of text per document, or the actual text with `--with-text`) and maximum cost, compared with the monthly cap and the spending of the month;
- the merged duplicates;
- the catalogue to create (categories, correspondents, tags, fields, folders) and the category descriptions to write;
- the Mayan values without a rule, sorted by frequency;
- the errors.

The JSON report details each document: values kept, conflicting values, Mayan identifiers.

`--with-text` also reads Mayan's OCR text to refine the estimated cost of the AI. This is much slower: one request per page.

The former `[check]` section of the mapping file (consistency check against the text) is still accepted but **ignored**: Gedeon now compares its own candidate values with those of the import itself.

Adjust the rules and run the simulation again until the result suits you.

### 4. Import

Start with a few documents and check them in Gedeon:

```sh
migrate import --limit 20 -r /migration/import-1.json
```

Then import the rest. The command resumes where it stopped:

```sh
migrate import -r /migration/import.json
```

Before the import, the tool shows the estimated cost of the AI. When the monthly cap is reached, the remaining documents stay “Waiting for the AI” and are taken up in order of arrival as soon as the cap is freed (next month, raised cap or counter reset).

The final report gives the status of the documents created: being read, waiting for the AI, auto-confirmed, to check, unconfirmed. Without an option, most are still being read: Gedeon reads them in the background. `--wait` waits for the end of this reading (the worker must be running) before the report:

```sh
migrate import --wait -r /migration/import.json
```

Unconfirmed documents are handled from the list (“Unconfirmed” tab, “File one by one”); on each document page, Mayan's values appear with their source and their score, next to those of Gedeon and of the AI.

Gedeon's OCR then takes in the order of a few hours for 10,000 pages on 2 vCPUs. It comes after the documents uploaded in the meantime.

To have the AI suggest again later for the documents that stayed unconfirmed (for example after a change of the catalogue), an administrator uses **Suggest again in batches**, at half price (see [Operating the AI features](ia-exploitation.md#suggest-again-in-batches)).

### 5. After the migration

Delete the `migration` folder: it contains the API token and reports that quote your documents. Revoke the token in Mayan as well.

## Network access

The tool must be able to reach Mayan from the Gedeon container. If Mayan's name is not resolved by the DNS (internal name, tunnel), `connect_address` gives the IP address to reach. The certificate is still checked against the name in the URL:

```toml
[mayan]
url = "https://mayan.example.org"
connect_address = "192.0.2.10"
```

In a container, `127.0.0.1` means the container itself, not the host.

An `http://` URL is accepted, but the token then travels in clear text: keep it for a local machine.
