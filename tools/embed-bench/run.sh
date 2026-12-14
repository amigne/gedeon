#!/bin/sh
# Lance le banc sur les trois modèles, en fp32 et en int8 (et q4 pour voyage-4-nano),
# limité à 2 cœurs (taskset) et à 2 fils ONNX Runtime, comme la VM cible. Résultats JSON
# sur la sortie standard.
#   MODELS_DIR  dossier des modèles (par défaut : ~/.cache/gedeon-embed-bench)
#   CPUS        cœurs autorisés (par défaut : 0,1)
set -eu
cd "$(dirname "$0")"
cargo build --release --quiet
models_dir=${MODELS_DIR:-$HOME/.cache/gedeon-embed-bench}
for model in e5-small arctic-m-v2 voyage-4-nano; do
    variants="fp32 int8"
    [ "$model" = voyage-4-nano ] && variants="$variants q4"
    for variant in $variants; do
        taskset -c "${CPUS:-0,1}" target/release/embed-bench --model "$model" \
            --variant "$variant" --models-dir "$models_dir" --threads 2 "$@"
    done
done
