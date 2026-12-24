**English** · [Français](../fr/catalogue.md) · [Contents](index.md)

# Catalogue

The catalogue holds the lists used for filing. Editors and administrators manage it in **Settings**.

## Categories

The category says what a document **is**: bill, contract, certificate. A document has only one.

![List of categories](../images/en/categories.png)

**New category** asks for a name and, if you wish, a description.

![Creating a category](../images/en/categorie-nouvelle.png)

- The **description** says what the category covers. It mainly helps the AI tell two similar categories apart.
- The **fields offered** appear on documents in this category. A field **required to file** must be filled in before confirming.

Deleting a category deletes no documents: they become “uncategorised”.

## Fields

Custom fields complete a document: amount, contract number, deadline.

![List of fields](../images/en/champs.png)

A field is a text, a number, an amount, a date, a choice list or a yes / no. A date field can be marked as a **deadline**: see [Deadlines and reminders](echeances.md). Deleting a field erases its values in all documents.

## Correspondents

The correspondent is the sender or the recipient of the document.

![List of correspondents](../images/en/correspondants.png)

- **Aliases** are the other forms of the name, for example “EDL SA” for “Électricité du Lac SA”. Gedeon recognises them in the text.
- The **created automatically** mark shows a correspondent added by Gedeon or by the AI. Review it; the mark disappears when you edit it.
- **Merge into** joins two entries for the same entity. The old name becomes an alias.

## Tags

Tags are free-form, and a document can have several.

![List of tags](../images/en/etiquettes.png)

A prefix followed by “:” creates a **family**: `Personne:Marie` and `Personne:Paul` are grouped under “Personne”. A tag is created here or directly on a document page. Two tags can be merged.

A **technical tag** (where an import came from, for example) is ignored by the checks of automatic filing.

## Rules

A rule suggests how to file a document that meets a condition.

![List of rules](../images/en/regles.png)

![Creating a rule](../images/en/regle-nouvelle.png)

The condition can be a **keyword**, a **regular expression** or an **IBAN**. The rule then suggests a category, a correspondent or tags, with the confidence you set: 75% by default. From 85% up, it can be enough to file the document without anyone stepping in.

A changed rule only affects documents processed afterwards. An administrator can choose **Re-apply the rules to unconfirmed documents…**. Confirmed documents do not change.
