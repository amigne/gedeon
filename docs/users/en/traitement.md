**English** · [Français](../fr/traitement.md) · [Contents](index.md)

# Processing

Each new document is processed in the background. The document page updates by itself: you can carry on working.

![Page of a processed document](../images/en/fiche.png)

## Text reading

Gedeon takes the text from the file. If there is none (scan, photo), it reads it by optical character recognition (OCR). For an image or a scanned PDF, it also produces a PDF with selectable text. The original is never changed.

The text can be unfolded at the bottom of the document page:

![Text extracted from a document](../images/en/texte-extrait.png)

If some pages seem badly read, the document page shows “doubtful reading”. In the list, the **Doubtful reading** filter (**More filters**) finds these documents. A page can then be [re-read by the AI](ia.md#having-a-badly-read-page-re-read).

If processing fails, the document page gives the reason. **Run processing again** starts over.

## Date and suggestions

Gedeon looks in the text for the document date, the correspondent and the category. Under each field, it shows the values found, their source and their confidence. See [Filing](classement.md#suggestions).

## Swiss QR-bills

When a bill carries a Swiss payment QR code, Gedeon reads the creditor, account, amount and reference from it.

![Data read from a QR-bill](../images/en/qr-facture.png)

If the creditor is not among your correspondents, it is created automatically. If the payment section is found but its code cannot be read, the document page says so: pay using the original document.

### Paying a QR-bill

**Show the payment QR code**, under the preview, redraws the bill's code. Scan it with your bank's app.

![Payment QR code on screen](../images/en/qr-paiement.png)

Gedeon sends nothing to the bank and **does not check the creditor's account**. Before paying, compare the account with the one on an earlier bill, or ask the creditor through a channel you know.
