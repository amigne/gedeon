**English** · [Français](../fr/arrivee.md) · [Contents](index.md)

# Adding documents

A document can arrive in three ways: you upload it, a scanner writes it to a watched folder, or it is attached to an e-mail.

## Uploading files

On the home page or in **Documents**, drag the files onto the upload area or click **choose them**. Each file becomes a document. To put several files together (photos of the pages of a letter, for example), tick **Combine all files into one document**.

![Upload area and upload result](../images/en/depot.png)

After the upload, a report shows what was added and what was rejected. **File now** opens the new document; if there are several, **View unconfirmed documents** lists them.

## Accepted formats

| Format | Searchable text | Preview |
|---|---|---|
| PDF | yes | yes |
| Photos and images: JPEG, PNG, TIFF, WebP, HEIC | yes, by automatic reading (OCR) | yes |
| Text: `.txt`, `.md` | yes | yes, as a PDF |
| DOCX, ODT | yes | no: download the original |

Gedeon recognises the format from the file's content, not its name. A file can be up to 100 MB, unless your instance is set differently, and a text file up to 5 MB.

## Duplicates

A file that is already present is not added a second time. The report links to the existing document and says whether it is in the trash. The screenshot above shows an example.

## Watched folder

An administrator can have a folder on the server watched, in **Settings › Sources › New watched folder**. This is handy for a scanner that sends its files over the network.

![Watched folder settings](../images/en/source-dossier.png)

A file is imported once it has been completely written, then removed from the folder. Duplicates go to `doublons/` and rejected files to `erreurs/`, with an explanation.

## Mailbox

An administrator can also have a mailbox (IMAP) checked, in **Settings › Sources › New mailbox**. Attachments of unread messages become documents.

![Mailbox settings](../images/en/source-email.png)

- Only **allowed senders** are accepted. Other messages are marked as read and reported on the page, never imported.
- **Require a sender authenticated by the receiving server** rejects messages with a forged sender address. Keep this option ticked.
- **After import** decides what happens to the message: moved, marked as read or deleted. A message with a part that could not be imported is never deleted: it is marked as read and reported on the page.
- **Small images inserted in the text** (under 15 KB) are not imported, because they are nearly always signature logos. One that has a file name and that the text does not show is reported on the page.
- **Also keep the message text** attaches the text of the e-mail to the document.

For both kinds of source, you choose the tags added on arrival and how often it is checked. **Check now** does not wait for the next check.
