**English** · [Français](../fr/administration.md) · [Contents](index.md)

# Administration

These pages are for administrators only. Installation, updates and restoring are done on the server: see the [operations documentation](../../exploitation.md) (in French).

## Users

![Accounts](../images/en/utilisateurs.png)

**New account** asks for a username, a display name, a [role](premiers-pas.md#roles) and an initial password. The e-mail address is optional, but needed for reminders.

![Creating an account](../images/en/utilisateur-nouveau.png)

For each account, you can change the role, reset the password, remove two-factor authentication, unlock and disable. A disabled account can no longer sign in; it is not deleted.

## Audit log

The log records sign-ins, changes to accounts and settings, and important actions on documents, with their date and author.

![Audit log](../images/en/journal.png)

## Sources

**Settings › Sources** manages watched folders and mailboxes: see [Adding documents](arrivee.md#watched-folder).

![Source settings](../images/en/source-dossier.png)

## Backups

The page shows when backups take place, the last success, the last failure and the available archives. **Back up now** starts one.

![Backups](../images/en/sauvegardes.png)

Archives are encrypted and must be copied off the server. Setting up and restoring are described in [Backup and restore](../../sauvegarde.md) (in French).

## E-mail

The outgoing server (SMTP) is used to send documents, reminders and alerts to administrators.

![Outgoing server](../images/en/reglages-email.png)

After saving, **Send a test e-mail** checks the settings.

## Automatic filing

![Automatic filing settings](../images/en/classement-automatique.png)

- **Auto-confirmation**: Gedeon files a document by itself when each necessary value reaches the threshold (85% by default), with enough of a lead over the second one.
- **“To check” sample**: all the first documents, then a smaller and smaller share, are checked by a person.
- **Safeguard**: if the checks reveal too many errors, auto-confirmation is suspended and administrators are notified. **Resume auto-confirmation** starts it again.
- **Source confidence**: the weight given to each source of suggestions.
- **Automatic title**: the template for the titles of filed documents. A title typed by hand is not replaced.
- **Measurements**: the error rate found for each field.

## Other settings

- **AI classification** and **Semantic search**: see [Artificial intelligence](ia.md).
- **Generated pages**: A4 or Letter format of the PDFs Gedeon produces for text files.

![Format of generated pages](../images/en/pages-generees.png)
