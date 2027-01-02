**English** · [Français](../fr/classement-automatique.md) · [Contents](index.md)

# Candidate values and auto-confirmation

Each filing field of a document (category, correspondent, date, tags, fields of the category) receives
**candidate values** from four sources: `human` (typed or confirmed), `import` (original software, folder
or address of arrival), `gedeon` (rules, QR-bill, recognized name, extracted date, similar documents) and
`ai`. Each candidate has a confidence from 0 to 100%.

- **Selected value**: the one with the best score. When several sources suggest the same value, their
  confidences are combined (1 − ∏(1 − p)); within `gedeon`, the best method is kept, without combining. The
  AI and the `gedeon` methods that read the same text as the AI (recognized name, usual category, similar
  documents) are not independent evidence: with them, only the strongest counts (AI 75% + name 50% = 75%).
  The AI is combined, however, with a rule, a QR-bill or the import (AI 75% + rule 75% = 93.75%); the
  source of arrival only sets tags. The date is an exception: extracted from the text for want of another
  witness, it is combined with the AI (75% + 50% = 87.5%). A tag is selected from 50% on. A value typed or
  confirmed by a person is final.
- **Statuses**: `unconfirmed`, `auto-confirmed`, `to check`, `confirmed`. Only a person confirms (**Confirm**
  button, also for several documents from the list); **Send back for filing** returns a confirmed or
  auto-confirmed document to `unconfirmed`: its values stay, and it is no longer auto-confirmed before it is
  next confirmed.
- **Auto-confirmation**: a document becomes `auto-confirmed` when each field of the minimum (category, date,
  correspondent — an existing one or “none” —, required fields of the category) has a candidate at 85% or
  more with a lead of 30 points over the second one, or at 100% (two candidates at 100% that disagree block
  it). Confirmed documents are never recalculated.
- **Settings** (administrators, **Settings › Automatic filing**): auto-confirmation, **on by default**,
  threshold (50 to 100), lead (0 to 100), levels of the AI, stages of the sample and safeguard. A high AI
  level equal to or above the threshold lets the AI auto-confirm a document alone, without other evidence:
  avoid it. Turning auto-confirmation off returns the `auto-confirmed` and `to check` documents to
  `unconfirmed` at once; turning it back on, or changing the threshold or the lead, starts the calculation
  again in the background. Each change is recorded in the audit log.
- **Source confidence** (default values, which can be set in **Settings › Automatic filing**): tag set by the
  source of arrival (watched folder, mailbox) 100%; QR-bill (amount, creditor) 100%, an accepted risk
  described in [SECURITY.md](../../../SECURITY.md#limites-connues) (in French); import (metadata provided,
  migration) 75%; rule 75%, which can be set per rule from 50 to 100%; name recognized in the text, extracted
  date, similar documents and usual category of the correspondent 50%; AI 75, 50 and 25% depending on its
  level. A change applies to the candidates of unconfirmed documents, then the status is recalculated (audit
  log `classification.source_confidences_changed`). Similar documents and usual category only rely on
  **confirmed** documents, never on auto-confirmed ones.
- **On the document page**: a badge gives the status (and “Waiting for the AI”); for an unconfirmed document,
  the page names the fields that prevent auto-confirmation. Under each field, the candidate values are shown
  with their sources and their score, the current value highlighted; a click selects another one (a new
  correspondent is then created). The tags suggested below 50% are added with a click. **Confirm** makes the
  values shown final; **Save** makes the changed fields final. The history of replaced suggestions is folded
  at the bottom of the page.
- **In the list**: filter by status, “Missing required fields” filter (advanced filters), confirmation of
  several documents (bulk action on the status); the documents to check are announced at the top of the list,
  with direct access to their queue.
- **QR-bill**: the name of the creditor is compared exactly (ignoring accents, case and spaces) with the names
  and aliases of the correspondents. Without a match, the correspondent is **created** with the “created
  automatically” mark (filter in **Settings › Correspondents**, creation recorded in the audit log); the mark
  disappears when an editor saves the correspondent. The amount is only suggested for the fields in the
  currency of the QR-bill.
- **Changed rules** (500 at most): they only apply to documents processed afterwards. For unconfirmed
  documents, an administrator uses **Settings › Rules › Re-apply the rules to unconfirmed documents…**:
  preview of the number of documents, then recalculation in the background (logged). Confirmed documents do
  not change.
- **Provenance**: the `metadata.json` of each document gives, for each selected value, its source and its
  score (`values`), as well as the date and the author of the confirmation. `gedeon rebuild` reads them again.

## Automatic title

The title of a new document comes from the name of its first file, often a technical name (scanner,
attachment). An administrator can have it generated from the selected values (**Settings › Automatic filing ›
Automatic title**, issue #91):

- **Template**: free text with the variables `{correspondant}`, `{catégorie}` (or `{categorie}`) and `{date}`,
  200 characters at most. The names of the variables are in French. **Empty by default: the feature is off**,
  and nothing changes on an existing installation; the **Suggest a template** button fills in
  `{correspondant} : {catégorie} {date}`.
- **Date format**: `JJ.MM.AAAA` by default; tokens `JJ` (day), `MM` (month), `MMMM` (month in letters), `AAAA`
  and `AA` (year); the rest is copied.
- **Missing value**: the variable disappears with the separator that follows it (at the end of the template,
  the one before it): “Facture 14.10.2026” without a correspondent. The text placed before the first variable
  and after the last one stays. Without any value, the current title stays.
- **When**: as soon as the values are settled (auto-confirmation, document picked “to check”, confirmation by a
  person), then again after each correction of the category, the correspondent or the date. An unconfirmed
  document keeps its title; the page shows the title the template would give.
- **Never on a chosen title**: the origin of the title is recorded (`title_source`: `file` file name,
  `generated` template, `user` typed, `import` taken from another software). Only `file` and `generated` are
  replaced automatically; as soon as a person changes the title, it no longer is. A title given when uploading
  is `user`; the parts of a split keep the origin of the original. On the document page, **Apply this title**
  replaces any title (explicit request, logged).
- **Existing documents**: “Apply to existing documents (N)” queues, in the background, the title of the
  auto-confirmed, to check or confirmed documents whose title is `file` or `generated` (audit log
  `classification.title_template_applied`). When updating, the origin of existing documents is deduced
  cautiously: `import` for migrated documents, `file` if the title is exactly that of the name of the first
  file, `user` otherwise. Renaming a correspondent or a category, or changing the template, does not generate
  again the titles already generated: this same action updates them.
- **Traceability**: each generated title is recorded in the audit log (`document.title_generated`, old and new
  title) and `metadata.json` is written again. A change of title computes the vectors of the document again if
  semantic search is on.

## “To check” sample and safeguard

To measure the actual error rate of auto-confirmation, a share of the documents that would have been
auto-confirmed is picked at random and becomes **to check** (filter of the list, “To check” queue from the home
page). A document whose values were all set by a person is never picked: there is nothing to measure.

- **Stages** (can be set): all documents up to 100 checks, then 10% up to 300 checks, then 2% permanently. They
  start over each time auto-confirmation is turned on and each time it resumes after a suspension.
- **Holding back before the first checks**: after each activation or resumption, as long as 20 checks (or the
  first stage, if it is shorter) are not confirmed, a document that would be auto-confirmed without being picked
  stays `unconfirmed`. As soon as the number is reached, these documents are evaluated again in the background.
  Thus, during a massive import, auto-confirmation does not handle most of the batch before the first check. A
  document whose values were all set by a person is not held back. **Settings › Automatic filing** shows the
  progress.
- **Turning back on**: turning auto-confirmation back on (or changing the threshold or the lead) evaluates again,
  in the background, all the documents that are unconfirmed and were not sent back; they go through the random
  pick, with stages that start over.
- **Measurement**: when a document is picked, Gedeon records the value selected automatically for each field
  (category, correspondent, date, tags as a set, fields of the category), with the level of the AI when it
  suggested it and the sources involved. On confirmation, each field is compared with the confirmed value:
  - unchanged: success;
  - left empty, then filled in (for tags: completed without removing any): **missing**, counted separately,
    neither success nor error;
  - corrected: error.

  **Technical** tags (checkbox of the catalogue, **Settings › Tags**; for example the provenance tag of an import)
  and those deleted from the catalogue since the pick are not measured. A field already set by a person when picked
  is not measured. A check is in error when the category, the correspondent or the date was corrected. Sending the
  document back for filing abandons the check.
- **Measurements** (**Settings › Automatic filing**): current stage; window of the safeguard per field (checks,
  errors, missing values, rate); all-time measurements, per field and per level of the AI (`high`, `medium`,
  `low`).
- **Safeguard**: it covers the **decisive fields** (category, correspondent, date), each one separately, among the
  last 100 checks confirmed since the last activation or resumption. When a field has at least 20 checks and more
  than 5% (can be set) of errors, auto-confirmation is suspended. Tags and fields of the category are measured and
  shown without suspending. The suspension is soft: `auto-confirmed` documents go back to `unconfirmed` and no more
  are auto-confirmed, but the `to check` documents stay so (confirming them continues to measure). Administrators
  are notified (banner, and e-mail if SMTP is set up), with the field and the rate concerned.
- **Resumption**: by hand, by an administrator (button in **Settings › Automatic filing**); the documents are
  recalculated in the background. Resuming and turning back on reset the count of the safeguard: the checks
  confirmed before no longer count, but stay in the all-time measurements.
- **Audit log**: pick (`document.sampled`), suspension (`classification.auto_confirm_suspended`) and resumption
  (`classification.auto_confirm_resumed`).

## Move to the candidate model (irreversible migration)

The `20261229000001_candidates` migration converts an existing database at startup, in a few seconds for a few
thousand documents, without calling the AI or auto-confirming:

- statuses: “classé” (filed) becomes `confirmed` (confirmation date: last change); “à classer” (to file) and “à
  vérifier” (to review) become `unconfirmed`;
- current values: `human` candidates at 100% for a document that was filed or created in Gedeon, `import` at 75%
  for an imported document that was not filed;
- saved suggestions: `gedeon` candidates; AI suggestions: `ai` candidates; discrepancies of the migration from
  Mayan: `import` candidates at 75%, while remarks without a value are added to the notes of the document
  (“Migration : …”);
- saved searches: `status=filed` becomes `status=confirmed`, `status=inbox` and `status=review` become
  `status=unconfirmed`.

The old columns (`suggestions`, `review_notes`, `ai_suggestions`) are deleted: **there is no way back**. Make a
backup before updating; if there is a problem, restore it in an installation of the previous version.
