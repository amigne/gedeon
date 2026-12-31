**English** · [Français](../fr/classement.md) · [Contents](index.md)

# Filing

Filing a document means giving it a category, a date, a correspondent and, if needed, fields and tags. Gedeon suggests these values; you confirm or correct them.

## Statuses

| Status | Meaning |
|---|---|
| **Unconfirmed** | A certain value is missing. The document is waiting for you to confirm it. |
| **Auto-confirmed** | All the necessary values are certain. Gedeon filed it by itself. |
| **To check** | The document would have been auto-confirmed, but was drawn at random for checking. |
| **Confirmed** | Someone confirmed it. Gedeon no longer changes how it is filed. |

The status is shown at the top of the document page:

![Status of a confirmed document](../images/en/statut-confirme.png)

## Filing one by one

In **Documents**, the **Unconfirmed** tab shows what is left to file.

![Unconfirmed documents](../images/en/a-classer.png)

**File one by one** opens the documents in turn, with the preview next to the fields.

![Filing screen](../images/en/classement.png)

- **Confirm and next** (or `Ctrl`+`Enter`) confirms and moves on to the next one. Only the values you see become final: if Gedeon has changed or added some in the meantime, it shows them and asks you to confirm again.
- **Skip** leaves the document for later.
- **Exit** goes back to the list.

On a phone, the image of the document comes before the fields, and the filing bar scrolls with the page. See [On a phone](consultation.md#on-a-phone).

![Filing screen on a phone](../images/en/classement-telephone.png)

## Suggestions

Under each field, Gedeon shows the candidate values, their source and their confidence. The selected value is highlighted; one click chooses another.

![Fields and suggested values](../images/en/candidats.png)

Possible sources are a [rule](catalogue.md#rules), the QR-bill, a name recognised in the text, the date in the text, similar documents, an import or the [AI](ia.md). A value you enter always wins. **Suggestion history** keeps a record of replaced values.

The note “To check before auto-confirmation” lists the fields that prevent Gedeon from filing by itself.

If an automatic title is planned, the document page shows it. **Apply this title** uses it straight away.

## Checking the sample

Some of the documents Gedeon would have filed by itself become **To check**. The tab of the same name and the **Check one by one** button work like filing. Your corrections measure how reliable automatic filing is: too many errors suspend it. See [Administration](administration.md#automatic-filing).

## Sending back for filing

On a document that is already filed, **Send back for filing** returns it to the “Unconfirmed” status. Gedeon can then suggest values again.

## Splitting a file

A file may contain several documents, for example a pile scanned in one go. In the **Files** section of the document page, **Split…** shows its pages.

![Splitting a file into three documents](../images/en/decoupage.png)

Click between two pages to place a cut ✂, then confirm. Each piece becomes a document and the original goes to the trash. Splitting applies to documents made of a single PDF with several pages.

## Merging documents

To put together documents that arrived separately, tick them in the list, then choose **Merge…**.

![Confirming a merge](../images/en/fusion.png)

The files join the first document in the list, with the tags, folders and notes of the others. On a document page, the **Merge with another document** field does the same. An AI reread waiting for your approval is carried over too; if it is still running, wait until it is finished.

The **Files** section also lets you add a file, **detach** it (it becomes a separate document) or remove it.

![Files of a document](../images/en/fichiers.png)

## Documents from the same shipment

The pieces of a split file form a **shipment**. The **Same shipment** section of each document page shows the other documents received with it. **Remove this document from the shipment** separates it, without deleting anything.

![Documents from the same shipment](../images/en/envoi.png)

## Editing in bulk

Tick documents in the list to show the editing bar.

![Bulk editing bar](../images/en/modification-lot.png)

You can change the category or correspondent, add or remove a tag, add to a folder and confirm, then **Apply**. A rejected document (missing required field, for example) stays selected, with the reason.
