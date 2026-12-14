# Embeddings locaux : banc d'essai et choix du modèle

Jalon V2.0 du [plan V2](plan-v2.md). Ce banc sert à choisir le modèle d'embeddings de la
recherche par le sens (F-34, F-61). Outil, corpus et mode d'emploi :
[tools/embed-bench](../tools/embed-bench/README.md).

**Décision** : `voyage-4-nano`, variante ONNX quantifiée en 4 bits (`model_q4`), vecteurs
tronqués à **512 dimensions**. Le second choix est `snowflake-arctic-embed-m-v2.0` en int8.
Voir [§ 5](#5-décision).

## 1. Modèles comparés

| | multilingual-e5-small | snowflake-arctic-embed-m-v2.0 | voyage-4-nano |
|---|---|---|---|
| Dépôt | `intfloat/multilingual-e5-small` | `Snowflake/snowflake-arctic-embed-m-v2.0` | `MongoDB/voyage-4-nano` (ex-`voyageai/`) |
| Licence | MIT | Apache 2.0 | Apache 2.0 |
| Paramètres | 118 M | 305 M (113 M hors embeddings) | 346 M (≈ 180 M hors embeddings) |
| Architecture | XLM-R (MiniLM, 12 couches) | GTE multilingue, RoPE | Qwen3 bidirectionnel, 12 couches, projection 1024 → 2048 |
| Contexte | 512 tokens | 8 192 tokens | 32 768 tokens |
| Dimensions | 384 | 768, Matryoshka 256 | 2048, Matryoshka 1024, 512, 256 |
| Pooling | moyenne | token CLS | moyenne |
| Préfixes | `query: ` / `passage: ` | `query: ` / aucun | `Represent the query for retrieving supporting documents: ` / `Represent the document for retrieval: ` |
| ONNX | officiel : fp32 470 Mo, int8 118 Mo | officiel : fp32 1,2 Go, int8 311 Mo | communautaire (`onnx-community/voyage-4-nano-ONNX`) : fp32 1,4 Go, int8 422 Mo, q4 243 Mo |

**Résultats publiés en français** (dépôt officiel `embeddings-benchmark/results` de MTEB,
nDCG@10) :

| Tâche | e5-small | arctic-m-v2.0 | voyage-4-nano |
|---|---|---|---|
| AlloprofRetrieval | 27,4 | 55,2 | — |
| MIRACL fr (dev) | 47,6 | 54,0 | — |
| MMTEB multilingue, recherche | 49,3 | 54,8 | — |

Voyage AI ne publie aucun chiffre en français pour voyage-4-nano. Ses évaluations
(billet du 15 janvier 2026 et tableur associé) portent sur huit domaines anglais : 76,4 de
moyenne en nDCG@10, contre 75,2 pour voyage-3.5-lite. Notre banc est donc la seule mesure en
français de ce modèle.

## 2. Méthode

- **Corpus entièrement fictif** : 43 documents en français (factures, contrats, courriers,
  tickets de caisse, fiches de salaire, attestations) pour une famille et des entreprises
  inventées. Sept d'entre eux contiennent des fautes d'OCR réalistes : `rn` pour `m`, `1`
  ou `I` pour `l`, `0` pour `O`, accents perdus.
- **30 questions** formulées comme un utilisateur les poserait, avec leurs documents
  attendus. Elles évitent souvent les mots du document (« treizième salaire » pour « 13e
  salaire », « troisième pilier » pour « pilier 3a »). L'une est en allemand.
- **Mesures de qualité** : rappel@1, @3 et @10, MRR (rang réciproque du premier document
  attendu), nDCG@10.
- **Exécution** : Rust, ONNX Runtime 1.31 (crate `ort` 2.0.0-rc.15), un texte à la fois
  comme le ferait le worker, au plus 512 tokens. Le processus est limité à **2 cœurs**
  (`taskset`) et à 2 fils ONNX Runtime, comme la VM cible.
- **Machine** : VM 6 vCPU Intel Haswell (AVX2, sans AVX-512 ni VNNI), partagée avec d'autres
  charges pendant la mesure (charge moyenne de 5 à 9). Les temps écoulés sont donc
  pessimistes. Le temps CPU, tous fils confondus, est moins sensible à cette charge. Chaque
  temps est le meilleur de 5 passes.
- **Mémoire** : pic de mémoire résidente du processus (`VmHWM`), modèle et tokenizer
  compris.

## 3. Résultats

### Qualité

| Modèle | Variante | Dim. | R@1 | R@3 | R@10 | MRR | nDCG@10 |
|---|---|---|---|---|---|---|---|
| e5-small | fp32 | 384 | 0,77 | 0,97 | 0,97 | 0,892 | 0,909 |
| e5-small | int8 | 384 | 0,81 | 0,96 | 0,97 | 0,914 | 0,924 |
| arctic-m-v2.0 | fp32 | 768 | 0,84 | 1,00 | 1,00 | 0,944 | 0,959 |
| arctic-m-v2.0 | int8 | 768 | 0,84 | 1,00 | 1,00 | 0,944 | 0,956 |
| arctic-m-v2.0 | int8 | 256 | 0,84 | 1,00 | 1,00 | 0,944 | 0,959 |
| voyage-4-nano | fp32 | 2048 | 0,91 | 1,00 | 1,00 | 0,983 | 0,988 |
| voyage-4-nano | fp32 | 512 | 0,91 | 0,99 | 1,00 | 0,983 | 0,987 |
| voyage-4-nano | int8 | 2048 | 0,91 | 1,00 | 1,00 | 0,983 | 0,988 |
| voyage-4-nano | q4 | 2048 | 0,91 | 1,00 | 1,00 | 0,978 | 0,983 |
| voyage-4-nano | q4 | 512 | 0,91 | 0,99 | 1,00 | 0,983 | 0,987 |
| voyage-4-nano | q4 | 256 | 0,91 | 0,99 | 1,00 | 0,983 | 0,987 |

- Le corpus est petit : 43 documents, donc le rappel@10 sature. Le **MRR** et le
  **rappel@1** départagent les modèles. Une question vaut environ 0,03 de rappel@1.
- e5-small manque « facture impayée, rappel avec frais » (rang 11, après la demande de
  pièces du fisc) et place le contrôle technique avant l'entretien de la voiture.
- arctic et voyage trouvent tous les documents attendus dans les trois premiers, à une
  exception près pour voyage à 512 dimensions. voyage place le bon document en tête plus
  souvent.
- Les fautes d'OCR ne gênent aucun des trois : la fiche de salaire de décembre (« Decernbre »,
  « sa1aire ») et la demande du fisc (« ADMlNlSTRATlON », « 1'exarnen ») sont trouvées.
- La question en allemand trouve les factures d'électricité françaises avec les trois
  modèles.
- La réduction des dimensions (Matryoshka) ne coûte rien ici : 512 dimensions pour voyage,
  256 pour arctic.

### Vitesse et mémoire (2 cœurs)

Documents du corpus : 136 tokens en moyenne avec le tokenizer XLM-R (e5, arctic) et 193
avec celui de Qwen3 (voyage), qui découpe le français plus finement.

| Modèle | Variante | Chargement | Document moyen | Morceau de 512 tokens | Requête | Mémoire (pic) |
|---|---|---|---|---|---|---|
| e5-small | fp32 | 2,7 s | 70 ms (CPU 115) | 0,30 s (CPU 0,53) | 11 ms | 1 124 Mo |
| e5-small | int8 | 1,5 s | 79 ms (CPU 117) | 0,35 s (CPU 0,64) | 10 ms | 515 Mo |
| arctic-m-v2.0 | fp32 | 5,5 s | 302 ms (CPU 572) | 1,12 s (CPU 2,14) | 59 ms | 2 210 Mo |
| arctic-m-v2.0 | int8 | 2,3 s | 284 ms (CPU 529) | 1,21 s (CPU 2,12) | 39 ms | 793 Mo |
| voyage-4-nano | fp32 | 5,7 s | 676 ms (CPU 1 308) | 1,81 s (CPU 3,63) | 99 ms | 1 028 Mo |
| voyage-4-nano | int8 | 0,8 s | 1 060 ms (CPU 2 099) | 2,25 s (CPU 4,34) | 471 ms | 526 Mo |
| voyage-4-nano | q4 | 1,3 s | 715 ms (CPU 1 354) | 2,13 s (CPU 3,84) | 115 ms | 391 Mo |

- **Sans VNNI, l'int8 n'accélère pas** : il réduit seulement la mémoire. L'int8 de voyage
  est même plus lent. Le q4 (`MatMulNBits`) garde la vitesse du fp32 avec 2,6 fois moins de
  mémoire.
- Le pic des versions fp32 d'e5 et d'arctic vient du chargement : la mémoire retombe
  ensuite à 842 et 1 695 Mo.
- **Reprise de l'existant** : pour 10 000 documents d'environ 1,5 morceau de 512 tokens,
  comptez environ 1,5 h avec e5, 5 h avec arctic et 9 h avec voyage, en tâche de fond.
  Ensuite, quelques documents par jour ne coûtent que quelques secondes.
- **Requêtes** : 10 à 115 ms, sauf voyage int8. C'est acceptable devant la recherche plein
  texte, d'autant que les requêtes sont courtes.

## 4. Export ONNX de voyage-4-nano

Voyage ne fournit pas d'ONNX. Le script
[`voyage-export`](../tools/embed-bench/voyage-export/export.py) compare les exports au modèle
PyTorch officiel (`trust_remote_code`, transformers 4.x, fp32), par la similarité cosinus de
cinq textes :

| Export | Cosinus avec la référence |
|---|---|
| Export maison, `torch.onnx.export(dynamo=True)`, 45 s, 1,4 Go | 1,00000 |
| `onnx-community` fp32 | 1,00000 |
| `onnx-community` int8 | 0,99992 |
| `onnx-community` q4 | 0,985 |

- **L'export est faisable**, et l'export communautaire est fidèle.
- L'exportateur historique (TorchScript, `dynamo=False`) échoue sur le `vmap` des masques
  d'attention de transformers. Il faut l'exportateur `torch.export`.
- Les graphes d'`onnx-community` utilisent des opérateurs `com.microsoft` (`MatMulNBits`,
  `RotaryEmbedding`…), fournis par ONNX Runtime sur CPU.
- Le q4 s'écarte un peu plus de la référence (0,985). Le classement n'en souffre pas :
  MRR 0,983 à 512 dimensions, comme le fp32. Les documents et les requêtes doivent
  simplement être encodés par la même variante.

## 5. Décision

**voyage-4-nano, variante q4, 512 dimensions.**

- **Meilleure qualité mesurée en français**, y compris sur du texte OCR abîmé.
- **Mémoire la plus faible** : 391 Mo. C'est décisif sur 3 Go de RAM, d'autant que le
  serveur web doit aussi encoder les requêtes.
- **512 dimensions sans perte** : 1 Ko par vecteur en `halfvec`, index HNSW compact.
- **Contexte de 32 K tokens** : moins de découpage pour les longs documents. La taille des
  morceaux sera fixée en V2.3.
- **Licence Apache 2.0**, compatible avec l'AGPL.

Prix à payer et précautions :

- **Le plus lent des trois** : environ 2 s par morceau de 512 tokens sur 2 cœurs. Le
  calcul tourne en tâche de fond de basse priorité. La reprise d'un fonds de 10 000
  documents prend une nuit.
- **Export communautaire** : on épinglera le fichier par son empreinte SHA-256, ou on
  publiera notre propre export (reproductible avec le script ci-dessus). Les poids sont
  téléchargés une fois, hors de l'image, et vérifiés.
- **Aucun chiffre public en français**, et notre corpus est petit : l'écart avec arctic
  tient à une ou deux questions. On garde la possibilité de changer de modèle. En V2.3, le
  modèle et sa variante seront enregistrés avec chaque vecteur, et un changement relancera
  la reprise.

**Second choix** : snowflake-arctic-embed-m-v2.0 en int8, à 256 dimensions. Il est 1,8 fois
plus rapide, a de bons résultats publiés en français, un ONNX officiel et un contexte de
8 K tokens. En revanche, il prend deux fois plus de mémoire (793 Mo).

**Écarté** : multilingual-e5-small. C'est le plus rapide (0,3 s par morceau) et il prend
515 Mo, mais il a la qualité la plus faible, ici comme dans les résultats publiés en
français. Son contexte de 512 tokens oblige aussi à découper davantage.

## 6. Reproduire

```sh
cd tools/embed-bench
# Télécharger les modèles dans ~/.cache/gedeon-embed-bench (voir README.md), puis :
./run.sh --repeat 5 > resultats.jsonl
./voyage-export/run.sh      # facultatif : export et comparaison avec PyTorch (Docker)
```
