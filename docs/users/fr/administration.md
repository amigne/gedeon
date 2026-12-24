[English](../en/administration.md) · **Français** · [Sommaire](index.md)

# Administration

Ces pages sont réservées aux administrateurs. L'installation, les mises à jour et la restauration se font sur le serveur : voir la [documentation d'exploitation](../../exploitation.md).

## Utilisateurs

![Comptes](../images/fr/utilisateurs.png)

**Nouveau compte** demande un identifiant, un nom affiché, un [rôle](premiers-pas.md#les-rôles) et un mot de passe initial. L'adresse e-mail est facultative, mais nécessaire pour les rappels.

![Création d'un compte](../images/fr/utilisateur-nouveau.png)

Pour chaque compte, vous pouvez changer le rôle, redéfinir le mot de passe, retirer la double authentification, déverrouiller et désactiver. Un compte désactivé ne peut plus se connecter ; il n'est pas supprimé.

## Journal

Le journal inscrit les connexions, les changements de comptes et de réglages et les actions importantes sur les documents, avec leur date et leur auteur.

![Journal d'activité](../images/fr/journal.png)

## Sources

**Paramètres › Sources** gère les dossiers surveillés et les boîtes e-mail : voir [Arrivée des documents](arrivee.md#dossier-surveillé).

![Réglage d'une source](../images/fr/source-dossier.png)

## Sauvegardes

La page indique quand ont lieu les sauvegardes, la dernière réussite, le dernier échec et les archives présentes. **Sauvegarder maintenant** en lance une.

![Sauvegardes](../images/fr/sauvegardes.png)

Les archives sont chiffrées et doivent être copiées hors du serveur. La mise en place et la restauration sont décrites dans [Sauvegarde et restauration](../../sauvegarde.md).

## E-mail

Le serveur d'envoi (SMTP) sert à envoyer des documents, les rappels et les alertes aux administrateurs.

![Serveur d'envoi](../images/fr/reglages-email.png)

Après l'enregistrement, **Envoyer un e-mail de test** vérifie le réglage.

## Classement automatique

![Réglages du classement automatique](../images/fr/classement-automatique.png)

- **Auto-confirmation** : Gedeon classe seul un document quand chaque valeur nécessaire atteint le seuil (85 % par défaut), avec assez d'avance sur la deuxième.
- **Échantillon à contrôler** : tous les premiers documents, puis une part de plus en plus faible, passent par un contrôle humain.
- **Garde-fou** : si les contrôles révèlent trop d'erreurs, l'auto-confirmation est suspendue et les administrateurs sont prévenus. **Reprendre l'auto-confirmation** la relance.
- **Confiances des sources** : poids donné à chaque source de propositions.
- **Titre automatique** : modèle du titre des documents classés. Un titre saisi à la main n'est pas remplacé.
- **Mesures** : taux d'erreur constaté pour chaque champ.

## Autres réglages

- **Classification par l'IA** et **Recherche par le sens** : voir [Intelligence artificielle](ia.md).
- **Pages générées** : format A4 ou Letter des PDF que Gedeon produit pour les fichiers texte.

![Format des pages générées](../images/fr/pages-generees.png)
