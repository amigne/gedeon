# embed-bench

Banc d'essai des modèles d'embeddings locaux (jalon V2.0). Résultats et décision :
[docs/embeddings.md](../../docs/embeddings.md).

Outil de développement : un projet Cargo autonome, hors du workspace de Gedeon et hors de
l'image Docker. ONNX Runtime est téléchargé à la compilation par la crate `ort`.

## Corpus

`corpus/documents.json` : 43 documents **fictifs** en français (factures, contrats,
courriers, tickets de caisse, fiches de salaire, attestations), dont plusieurs avec des
fautes d'OCR typiques (`rn` pour `m`, `1` pour `l`, `0` pour `O`, accents perdus).
`corpus/queries.json` : 30 questions, dont une en allemand, avec leurs documents attendus.

## Modèles

Les poids ne sont jamais dans le dépôt. Ils se téléchargent dans un dossier à part, par
défaut `~/.cache/gedeon-embed-bench` :

| Dossier | Dépôt Hugging Face | Fichiers |
|---|---|---|
| `e5-small/` | `intfloat/multilingual-e5-small` | `tokenizer.json`, `onnx/model.onnx` → `model.onnx`, `onnx/model_qint8_avx512_vnni.onnx` → `model_qint8.onnx` |
| `arctic-m-v2/` | `Snowflake/snowflake-arctic-embed-m-v2.0` | `tokenizer.json`, `onnx/model.onnx`, `onnx/model_int8.onnx` |
| `voyage-4-nano/` | `onnx-community/voyage-4-nano-ONNX` | `tokenizer.json`, `onnx/model.onnx` et `model.onnx_data`, `onnx/model_quantized.onnx` et `_data`, `onnx/model_q4.onnx` et `_data` |

Exemple : `curl -fL -o e5-small/model.onnx
https://huggingface.co/intfloat/multilingual-e5-small/resolve/main/onnx/model.onnx`.
Supprimez le dossier après usage si la place manque (environ 4,5 Go en tout).

## Lancer

```sh
./run.sh                 # 3 modèles × variantes, 2 cœurs, résultats JSON (une ligne par essai)
cargo run --release -- --model e5-small --models-dir ~/.cache/gedeon-embed-bench --verbose
```

`--verbose` affiche, pour chaque question, le rang du premier document attendu.

## Export ONNX de voyage-4-nano

`voyage-export/run.sh` lance `export.py` dans un conteneur Python jetable : embeddings de
référence avec le modèle PyTorch officiel (`MongoDB/voyage-4-nano`), export ONNX par
`torch.onnx` et comparaison des exports avec la référence.
