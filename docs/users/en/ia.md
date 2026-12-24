**English** · [Français](../fr/ia.md) · [Contents](index.md)

# Artificial intelligence

Gedeon works entirely without AI. An administrator can turn on three optional features.

| Feature | What leaves your server |
|---|---|
| Filing suggestions | the text read from the document (shortened), its title and your catalogue |
| Re-reading pages | the image of the chosen pages, the text read and your catalogue, after you confirm |
| Semantic search | nothing |

## Filing suggestions

After a new document has been read, the AI suggests a category, a correspondent, a date, fields, tags and sometimes a split. Its suggestions are shown with the others, with “AI” as their source and their confidence: see [Filing](classement.md#suggestions).

On an unconfirmed document, **Get an AI filing suggestion** asks for one. When the month's spending limit is reached, new documents show “Waiting for the AI” and are picked up later.

The administrator sets the provider, key, model and limit in **Settings › AI classification**:

![AI classification settings](../images/en/classification-ia.png)

**Test connection** checks the key. The month's usage and estimated cost are shown on the same page.

### Suggesting again in batches

For unconfirmed documents that are already present, the administrator can start a batch run, at half price. **Estimate** gives the number of documents and the cost before starting. Confirmed documents are never affected.

![Batch run](../images/en/ia-lots.png)

## Having a badly read page re-read

When a page is badly read (faded receipt, crooked photo), the **Text reading** section offers **Have AI re-read…**.

![Choosing the pages to re-read](../images/en/relecture-ia.png)

1. Choose the pages. Gedeon shows what will be sent, to whom, and the cost.
2. Confirm. Nothing is sent before that.
3. Compare the new text with the old one, then tick the pages to keep and choose **Apply the re-read text**.

The search then uses the new text; the file does not change. **Revert to the Tesseract text** undoes this.

## Semantic search

It also finds documents that do not contain the words you searched for: “note de courant” (power bill) finds an electricity bill. The model runs on your server.

When it is on, the **By meaning** box appears in the list during a search. Untick it to search for the words only.

![Semantic search status](../images/en/recherche-sens.png)

It is turned on in the server configuration: see the [operations documentation](../../exploitation.md) (in French).
