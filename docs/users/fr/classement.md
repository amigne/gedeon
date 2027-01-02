[English](../en/classement.md) · **Français** · [Sommaire](index.md)

# Classement

Classer un document, c'est lui donner une catégorie, une date, un correspondant et, au besoin, des champs et des étiquettes. Gedeon propose ces valeurs ; vous validez ou corrigez.

## Les états

| État | Signification |
|---|---|
| **Non confirmé** | Il manque une valeur sûre. Le document attend votre validation. |
| **Auto-confirmé** | Toutes les valeurs nécessaires sont sûres. Gedeon l'a classé seul. |
| **À contrôler** | Le document aurait été auto-confirmé, mais il a été tiré au sort pour vérification. |
| **Confirmé** | Quelqu'un l'a validé. Gedeon ne change plus son classement. |

L'état figure en haut de la fiche :

![État d'un document confirmé](../images/fr/statut-confirme.png)

## Classer un par un

Dans **Documents**, l'onglet **Non confirmé** montre ce qui reste à classer.

![Documents non confirmés](../images/fr/a-classer.png)

**Classer un par un** ouvre les documents à la suite, avec l'aperçu à côté des champs.

![Écran de classement](../images/fr/classement.png)

- **Valider et suivant** (ou `Ctrl`+`Entrée`) confirme et passe au suivant. Seules les valeurs que vous voyez deviennent finales : si Gedeon en a changé ou ajouté entre-temps, il les affiche et vous demande de valider de nouveau.
- **Passer** laisse le document pour plus tard.
- **Quitter** revient à la liste.

Sur un téléphone, l'image du document précède les champs et la barre de classement défile avec la page. Voir [Sur un téléphone](consultation.md#sur-un-téléphone).

![Écran de classement sur un téléphone](../images/fr/classement-telephone.png)

## Les propositions

Sous chaque champ, Gedeon affiche les valeurs candidates, leur source et leur confiance. La valeur retenue est mise en évidence ; un clic en choisit une autre.

![Champs et valeurs proposées](../images/fr/candidats.png)

Les sources possibles sont une [règle](catalogue.md#règles), la QR-facture, un nom reconnu dans le texte, la date du texte, des documents semblables, un import ou l'[IA](ia.md). Une valeur que vous saisissez l'emporte toujours. **Historique des propositions** garde la trace des valeurs remplacées.

La mention « À vérifier avant l'auto-confirmation » liste les champs qui empêchent Gedeon de classer seul.

Si un titre automatique est prévu, la fiche le montre. **Appliquer ce titre** le reprend tout de suite.

## Contrôler l'échantillon

Une partie des documents que Gedeon aurait classés seul passe **À contrôler**. L'onglet du même nom et le bouton **Contrôler un par un** fonctionnent comme le classement. Vos corrections mesurent la fiabilité du classement automatique : trop d'erreurs le suspendent. Voir [Administration](administration.md#classement-automatique).

## Renvoyer à classer

Sur un document déjà classé, **Renvoyer à classer** le remet dans l'état « Non confirmé ». Gedeon peut alors de nouveau proposer des valeurs.

## Découper un fichier

Un fichier peut réunir plusieurs documents, par exemple une pile numérisée d'un coup. Dans la section **Fichiers** de la fiche, **Découper…** montre ses pages.

![Découpage d'un fichier en trois documents](../images/fr/decoupage.png)

Cliquez entre deux pages pour poser une coupure ✂, puis validez. Chaque morceau devient un document et l'original va à la corbeille. Le découpage concerne les documents faits d'un seul PDF de plusieurs pages.

## Fusionner des documents

Pour réunir des documents arrivés séparément, cochez-les dans la liste, puis choisissez **Fusionner…**.

![Confirmation d'une fusion](../images/fr/fusion.png)

Les fichiers rejoignent le premier document de la liste, avec les étiquettes, dossiers et notes des autres. Depuis une fiche, le champ **Fusionner avec un autre document** fait de même. Une relecture par l'IA prête à valider est reprise aussi ; si elle est encore en cours, attendez qu'elle soit terminée.

La section **Fichiers** permet aussi d'ajouter un fichier, de le **détacher** (il devient un document à part) ou de le retirer.

![Fichiers d'un document](../images/fr/fichiers.png)

## Documents d'un même envoi

Les morceaux d'un découpage forment un **envoi**. La section **Même envoi** de chaque fiche montre les autres documents reçus avec celui-ci. **Retirer ce document de l'envoi** l'en sépare, sans rien supprimer.

![Documents d'un même envoi](../images/fr/envoi.png)

## Modifier en lot

Cochez des documents dans la liste pour afficher la barre de modification.

![Barre de modification en lot](../images/fr/modification-lot.png)

Vous pouvez changer la catégorie ou le correspondant, ajouter ou retirer une étiquette, ajouter à un dossier et valider, puis **Appliquer**. Un document refusé (champ obligatoire manquant, par exemple) reste sélectionné, avec la raison.
