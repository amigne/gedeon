[English](../en/recherche-par-le-sens.md) · **Français** · [Sommaire](index.md)

# Recherche par le sens

La recherche par le sens complète le plein texte : « note de courant » trouve une facture
d'électricité, une question en allemand trouve des documents en français. Elle est
**désactivée par défaut**. Le modèle tourne sur la machine : aucun texte n'en sort.

## Activation

Dans `compose.override.yaml`, pour `app` et `worker` (voir [Installation](installation.md#4-configuration)) :

```yaml
services:
  app:
    environment: &reglages
      GEDEON_SEMANTIC__ENABLED: "true"
  worker:
    environment: *reglages
```

Puis `docker compose up -d`. Au démarrage, le worker télécharge le modèle une seule fois :

- `voyage-4-nano` (licence Apache 2.0), variante ONNX quantifiée en 4 bits, environ 250 Mo ;
- fichiers du dépôt Hugging Face `onnx-community/voyage-4-nano-ONNX`, à une révision figée ;
- rangés dans `GEDEON_DATA_DIR/models/voyage-4-nano-q4-512/`.

Chaque fichier est vérifié par sa taille et son empreinte SHA-256, inscrites dans Gedeon. Un
fichier différent est supprimé, puis téléchargé de nouveau. En cas d'échec, le worker
réessaie toutes les heures ; l'erreur s'affiche dans **Paramètres › Recherche par le
sens**.

**Sans accès à Internet** : copiez les trois fichiers (`tokenizer.json`, `model_q4.onnx`,
`model_q4.onnx_data`, ces deux derniers pris dans le dossier `onnx/` du dépôt) dans ce
dossier, ou indiquez un miroir avec `GEDEON_SEMANTIC__DOWNLOAD_URL`. Ils sont vérifiés de
la même façon.

## Reprise du fonds et ressources

- Le worker vectorise les documents (titre et texte, par morceaux de 512 tokens, 16 au
  plus par document) **quand sa file de tâches est vide**. Il s'interrompt entre deux
  morceaux dès qu'un document arrive, et reprend ensuite où il en était. Le calcul tourne
  à basse priorité (`nice 10`) sur 2 fils.
- Ordre : les documents les plus récents d'abord. Un document en cours de traitement
  (OCR) attend la fin de celui-ci.
- **Durée** : environ 2 secondes par morceau de 512 tokens sur 2 vCPU, soit environ 1 s
  pour une lettre d'une page. Comptez une nuit pour 10 000 documents. L'avancement
  s'affiche dans **Paramètres › Recherche par le sens**, et sur l'accueil des
  administrateurs tant que la reprise n'est pas finie. Les documents pas encore pris en
  compte restent trouvables par le plein texte.
- Un document est recalculé quand son titre ou son texte change (OCR relancé, nouveau
  fichier). En cas d'échec, il est réessayé le lendemain.
- **Mémoire** : environ 360 Mo de plus pour le worker, qui garde le modèle chargé. Le
  serveur web charge aussi le modèle, dès le démarrage ou dès qu'il est téléchargé, et le
  garde : environ 250 Mo de plus (valeur `memoire_mo` du journal « modèle d'embeddings
  chargé »). Une recherche n'attend donc jamais son chargement (une à trois secondes).
  Sur une petite machine, `GEDEON_SEMANTIC__IDLE_MINUTES=10` le fait libérer après
  10 minutes sans recherche ; la recherche suivante le recharge.
- **Mesures** : au niveau `debug` (`GEDEON_LOG__FILTER: "info,gedeon=debug"`), le serveur
  journalise la durée de chaque étape d'une recherche (« recherche : encodage de la
  question », « plein texte », « par le sens », « plein texte et sens »).
- **Base** : environ 1 Ko par morceau (vecteurs de 512 dimensions en demi-précision),
  plus l'index HNSW, soit quelques dizaines de Mo pour 10 000 documents.

## Utilisation et réglages

- Dans la liste **Documents**, une recherche se fait en deux temps. Les résultats du
  plein texte s'affichent aussitôt. Ceux trouvés **seulement** par le sens arrivent
  ensuite et s'ajoutent à la suite, sans réordonner ce qui est déjà affiché (« + N par le
  sens », « recherche par le sens… » pendant l'attente). La case **Par le sens** revient
  au plein texte seul, y compris dans une recherche enregistrée. L'API garde la recherche
  hybride, où les classements plein texte et par le sens sont fusionnés (Reciprocal Rank
  Fusion) ; `meaning=true` ne renvoie que les documents trouvés par le sens et pas par
  le plein texte. Les extraits surlignés restent ceux du plein texte.
- La liste se charge par lots de 50 au défilement, sans pagination. D'abord les
  documents du plein texte, puis ceux trouvés par le sens. Un filtre qui restreint la
  liste (catégorie, correspondant, étiquette, état, période resserrée) s'applique tout
  de suite aux documents déjà chargés, puis le serveur complète la liste avec ce filtre.
  Retirer ou élargir un filtre, ou changer la recherche, relance la requête. Au retour
  depuis une fiche, la liste et la position de défilement sont retrouvées.
- Un document trouvé **seulement** par le sens doit dépasser une similarité de 0,45
  (`GEDEON_SEMANTIC__MIN_SIMILARITY`). Valeur choisie sur un corpus d'essai : 90 % des
  documents attendus la dépassent, les questions sans rapport restent en dessous de 0,4.
  Plus haut, moins de résultats ; plus bas, davantage de bruit.
- Les suggestions de classement tiennent compte des documents classés les plus
  semblables : une catégorie, un correspondant ou une étiquette partagés par au moins 3
  des 10 plus proches, et par 60 % d'entre eux, sont proposés (motif « N documents
  semblables sur M »). Les règles et les correspondants reconnus dans le texte priment.
- **Désactivation** : `GEDEON_SEMANTIC__ENABLED: "false"`, puis `docker compose up -d`.
  La recherche revient au plein texte seul. Les vecteurs restent en base ; supprimez le
  dossier `models/` pour libérer la place du modèle.
