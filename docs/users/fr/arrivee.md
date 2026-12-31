[English](../en/arrivee.md) · **Français** · [Sommaire](index.md)

# Arrivée des documents

Un document peut arriver de trois façons : vous le déposez, un scanner l'écrit dans un dossier surveillé, ou il est joint à un e-mail.

## Déposer des fichiers

Sur l'accueil ou dans **Documents**, glissez les fichiers sur la zone de dépôt ou cliquez sur **choisissez-les**. Chaque fichier devient un document. Pour réunir plusieurs fichiers (les photos des pages d'une lettre, par exemple), cochez **Regrouper tous les fichiers en un seul document**.

![Zone de dépôt et résultat de l'envoi](../images/fr/depot.png)

Après l'envoi, un compte rendu indique ce qui a été ajouté et ce qui a été refusé. **Classer maintenant** ouvre le nouveau document ; s'il y en a plusieurs, **Voir les documents non confirmés** en donne la liste.

## Formats acceptés

| Format | Texte cherchable | Aperçu |
|---|---|---|
| PDF | oui | oui |
| Photos et images : JPEG, PNG, TIFF, WebP, HEIC | oui, par lecture automatique (OCR) | oui |
| Texte : `.txt`, `.md` | oui | oui, sous forme de PDF |
| DOCX, ODT | oui | non : téléchargez l'original |

Gedeon reconnaît le format au contenu du fichier, pas à son nom. Un fichier peut faire 100 Mo au plus, sauf réglage différent de votre instance, et un fichier texte 5 Mo.

## Doublons

Un fichier déjà présent n'est pas ajouté une seconde fois. Le compte rendu donne un lien vers le document existant et précise s'il est dans la corbeille. La capture ci-dessus en montre un exemple.

## Dossier surveillé

Un administrateur peut faire surveiller un dossier du serveur, dans **Paramètres › Sources › Nouveau dossier surveillé**. C'est pratique pour un scanner qui envoie ses fichiers par le réseau.

![Réglage d'un dossier surveillé](../images/fr/source-dossier.png)

Un fichier est importé une fois écrit en entier, puis retiré du dossier. Les doublons sont rangés dans `doublons/` et les fichiers refusés dans `erreurs/`, avec une explication.

## Boîte e-mail

Un administrateur peut aussi faire relever une boîte e-mail (IMAP), dans **Paramètres › Sources › Nouvelle boîte e-mail**. Les pièces jointes des messages non lus deviennent des documents.

![Réglage d'une boîte e-mail](../images/fr/source-email.png)

- Seuls les **expéditeurs autorisés** sont acceptés. Les autres messages sont marqués comme lus et signalés dans la page, jamais importés.
- **Exiger un expéditeur authentifié** écarte les messages dont l'adresse d'expéditeur est usurpée. Gardez cette option cochée.
- **Après import** fixe le sort du message : déplacé, marqué comme lu ou supprimé. Un message dont une partie n'a pas pu être importée n'est jamais supprimé : il est marqué comme lu et signalé dans la page.
- Les **petites images insérées dans le texte** (moins de 15 Ko) ne sont pas importées, car ce sont presque toujours des logos de signature. Celle qui porte un nom de fichier et que le texte n'affiche pas est signalée dans la page.
- **Conserver aussi le texte du message** joint le texte de l'e-mail au document.

Pour les deux types de source, vous choisissez les étiquettes posées à l'arrivée et la fréquence de relève. **Relever maintenant** n'attend pas la prochaine relève.
