[English](../en/catalogue.md) · **Français** · [Sommaire](index.md)

# Catalogue

Le catalogue rassemble les listes qui servent au classement. Il se gère dans **Paramètres**, par les éditeurs et les administrateurs.

## Catégories

La catégorie dit ce qu'**est** un document : facture, contrat, attestation. Un document en a une seule.

![Liste des catégories](../images/fr/categories.png)

**Nouvelle catégorie** demande un nom et, si vous le souhaitez, une description.

![Création d'une catégorie](../images/fr/categorie-nouvelle.png)

- La **description** précise ce que recouvre la catégorie. Elle aide surtout l'IA à distinguer deux catégories voisines.
- Les **champs proposés** apparaissent sur les documents de cette catégorie. Un champ **obligatoire pour classer** doit être rempli avant la validation.

Supprimer une catégorie ne supprime aucun document : ils deviennent « sans catégorie ».

## Champs

Les champs personnalisés complètent un document : montant, numéro de contrat, échéance.

![Liste des champs](../images/fr/champs.png)

Un champ est un texte, un nombre, un montant, une date, une liste de choix ou un oui / non. Un champ de date peut être marqué **Échéance** : voir [Échéances et rappels](echeances.md). Supprimer un champ efface ses valeurs dans tous les documents.

## Correspondants

Le correspondant est l'émetteur ou le destinataire du document.

![Liste des correspondants](../images/fr/correspondants.png)

- Les **alias** sont les autres formes du nom, par exemple « EDL SA » pour « Électricité du Lac SA ». Gedeon les reconnaît dans le texte.
- La marque **créé automatiquement** signale un correspondant ajouté par Gedeon ou par l'IA. Relisez-le ; la marque disparaît quand vous le modifiez.
- **Fusionner dans** réunit deux fiches de la même entité. L'ancien nom devient un alias.

## Étiquettes

Les étiquettes sont libres, et un document peut en porter plusieurs.

![Liste des étiquettes](../images/fr/etiquettes.png)

Un préfixe suivi de « : » crée une **famille** : `Personne:Marie` et `Personne:Paul` sont regroupées sous « Personne ». Une étiquette se crée ici ou directement sur une fiche. Deux étiquettes peuvent être fusionnées.

Une **étiquette technique** (provenance d'un import, par exemple) n'est pas prise en compte dans les contrôles du classement automatique.

## Règles

Une règle propose un classement quand un document remplit une condition.

![Liste des règles](../images/fr/regles.png)

![Création d'une règle](../images/fr/regle-nouvelle.png)

La condition peut être un **mot-clé**, une **expression régulière** ou un **IBAN**. La règle propose alors une catégorie, un correspondant ou des étiquettes, avec la confiance que vous fixez : 75 % par défaut. À partir de 85 %, elle peut suffire à classer le document sans intervention.

Une règle modifiée ne concerne que les documents traités ensuite. Un administrateur peut choisir **Réappliquer les règles aux documents non confirmés…**. Les documents confirmés ne changent pas.
