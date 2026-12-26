[English](../en/traitement.md) · **Français** · [Sommaire](index.md)

# Traitement

Chaque nouveau document est traité en arrière-plan. La fiche se met à jour d'elle-même : vous pouvez continuer à travailler.

![Fiche d'un document traité](../images/fr/fiche.png)

## Lecture du texte

Gedeon reprend le texte du fichier. S'il n'y en a pas (numérisation, photo), il le lit par reconnaissance de caractères (OCR). Pour une image ou un PDF numérisé, il produit aussi un PDF au texte sélectionnable. L'original n'est jamais modifié.

Le texte lu se déplie en bas de la fiche :

![Texte extrait d'un document](../images/fr/texte-extrait.png)

Si des pages semblent mal lues, la fiche affiche « lecture douteuse ». Dans la liste, le filtre **Lecture douteuse** (**Plus de filtres**) retrouve ces documents. Une page peut alors être [relue par l'IA](ia.md#faire-relire-une-page-mal-lue).

Si le traitement échoue, la fiche en donne la raison. **Relancer le traitement** recommence.

## Date et propositions

Gedeon cherche dans le texte la date du document, le correspondant et la catégorie. Sous chaque champ, il montre les valeurs trouvées, leur source et leur confiance. Voir [Classement](classement.md#les-propositions).

## QR-factures suisses

Quand une facture porte un QR-code de paiement suisse, Gedeon en lit le créancier, le compte, le montant et la référence.

![Données lues sur une QR-facture](../images/fr/qr-facture.png)

Si le créancier n'est pas dans vos correspondants, il est créé automatiquement. Si la section de paiement est repérée mais que son code est illisible, la fiche le dit : payez alors avec le document d'origine.

### Payer une QR-facture

**Afficher le QR de paiement**, sous l'aperçu, redessine le code de la facture. Scannez-le avec l'application de votre banque.

![QR de paiement affiché à l'écran](../images/fr/qr-paiement.png)

Gedeon n'envoie rien à la banque et **ne vérifie pas le compte du créancier**. Avant de payer, comparez le compte à celui d'une facture précédente, ou demandez-le au créancier par un canal connu.
