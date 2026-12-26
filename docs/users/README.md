# Documentation utilisateur

Guide de l'interface web et de l'administration du serveur (installation, exploitation, sauvegarde, migration), en deux langues : [français](fr/index.md) (langue de référence) et [anglais](en/index.md). Dans [`docs/`](../), des pages courtes occupent les anciens emplacements des guides d'administration et renvoient ici : des migrations SQL publiées et des liens externes les citent.

## Organisation

- `fr/` et `en/` ont les mêmes noms de fichiers, le même plan et les mêmes images. La première ligne de chaque page renvoie à l'autre langue.
- `images/fr/` et `images/en/` contiennent les captures d'écran de l'interface dans chaque langue, sous le même nom.
- Une nouvelle fonctionnalité de l'interface se décrit dans les deux langues, avec au moins une capture.
- Toutes les données sont **fictives**. Aucune capture ne vient d'une instance réelle.

`python3 scripts/docs-users.py check` vérifie le plan, les liens et les images ; la CI le lance aussi.

## Régénérer les captures

```bash
./scripts/captures.sh
```

Le script demande Docker et pnpm. Il construit l'image de Gedeon, démarre une pile éphémère sur `127.0.0.1:8099`, la remplit, prend toutes les captures en français puis en anglais, les copie dans `images/` et détruit la pile. Avec `GEDEON_IMAGE=gedeon:e2e`, il réutilise une image déjà construite.

- Jeu de données : `e2e/captures/foyer.ts` (personnes, entreprises et documents inventés).
- Scénario et noms des images : `e2e/captures/captures.spec.ts`, et `e2e/captures/0-tutorial.spec.ts` pour le tutoriel, pris en premier sur une instance vide. La fenêtre fait 1200 pixels de large ; chaque capture est cadrée sur la zone utile.
- L'IA et l'envoi d'e-mails sont simulés par les mêmes faux serveurs que les tests de bout en bout : rien ne sort de la machine.

Relisez les images avant de les committer : les dates et quelques valeurs changent à chaque passage.

## Wiki

À chaque version (`push` sur `master`), le workflow `wiki.yml` publie ces pages dans le [wiki du dépôt](https://github.com/amigne/gedeon/wiki). Le wiki est un miroir : une modification faite dans le wiki est écrasée à la publication suivante.

Une seule fois, au départ, le wiki doit être activé dans les réglages du dépôt GitHub (**Settings › General › Features › Wikis**) et une première page créée à la main : sans elle, le dépôt du wiki n'existe pas et la publication échoue. Son contenu est remplacé à la publication suivante, ou tout de suite en lançant le workflow **Wiki** sur `master` (**Actions › Wiki › Run workflow**).
