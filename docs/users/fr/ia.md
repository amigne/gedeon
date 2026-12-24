[English](../en/ia.md) · **Français** · [Sommaire](index.md)

# Intelligence artificielle

Gedeon fonctionne entièrement sans IA. Trois fonctions facultatives peuvent être activées par un administrateur.

| Fonction | Ce qui quitte votre serveur |
|---|---|
| Propositions de classement | le texte lu du document (tronqué), son titre et votre catalogue |
| Relecture de pages | l'image des pages choisies, le texte lu et votre catalogue, après votre confirmation |
| Recherche par le sens | rien |

## Propositions de classement

Après la lecture d'un nouveau document, l'IA propose une catégorie, un correspondant, une date, des champs, des étiquettes et parfois un découpage. Ses propositions s'affichent avec les autres, avec la source « IA » et leur confiance : voir [Classement](classement.md#les-propositions).

Sur un document non confirmé, **Proposer un classement par l'IA** demande une proposition. Quand le plafond de dépense du mois est atteint, les nouveaux documents affichent « En attente de l'IA » et sont repris plus tard.

L'administrateur règle le fournisseur, la clé, le modèle et le plafond dans **Paramètres › Classification par l'IA** :

![Réglages de la classification par l'IA](../images/fr/classification-ia.png)

**Tester la connexion** vérifie la clé. La consommation du mois et le coût estimé s'affichent dans la même page.

### Reproposer par lots

Pour les documents déjà présents et non confirmés, l'administrateur peut lancer une reprise par lots, à moitié prix. **Estimer** donne le nombre de documents et le coût avant le lancement. Les documents confirmés ne sont jamais concernés.

![Reprise par lots](../images/fr/ia-lots.png)

## Faire relire une page mal lue

Quand une page est mal lue (ticket pâli, photo de travers), la section **Lecture du texte** propose **Faire relire par l'IA…**.

![Choix des pages à faire relire](../images/fr/relecture-ia.png)

1. Choisissez les pages. Gedeon indique ce qui sera envoyé, à qui, et le coût.
2. Confirmez l'envoi. Rien ne part avant.
3. Comparez le texte relu avec l'ancien, puis cochez les pages à garder et choisissez **Appliquer le texte relu**.

La recherche utilise alors le nouveau texte ; le fichier ne change pas. **Revenir au texte de Tesseract** annule.

## Recherche par le sens

Elle trouve aussi les documents qui ne contiennent pas les mots cherchés : « note de courant » trouve une facture d'électricité. Le modèle tourne sur votre serveur.

Quand elle est active, la case **Par le sens** apparaît dans la liste pendant une recherche. Décochez-la pour ne chercher que les mots.

![État de la recherche par le sens](../images/fr/recherche-sens.png)

L'activation se fait dans la configuration du serveur : voir la [documentation d'exploitation](../../exploitation.md).
