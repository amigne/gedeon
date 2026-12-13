#!/bin/sh
# Faisabilité de l'export ONNX de voyage-4-nano : lance export.py dans un conteneur Python
# jetable (PyTorch CPU), sur les cœurs 2 à 5 pour ne pas gêner le banc. Les paquets Python
# et les poids sont rangés dans MODELS_DIR, hors du dépôt.
#   MODELS_DIR  dossier des modèles (par défaut : ~/.cache/gedeon-embed-bench)
set -eu
cd "$(dirname "$0")"
models_dir=${MODELS_DIR:-$HOME/.cache/gedeon-embed-bench}
mkdir -p "$models_dir/py"
docker run --rm --cpuset-cpus "${CPUS:-2-5}" --memory 7g -u "$(id -u):$(id -g)" \
    -e HOME=/tmp -e HF_HUB_DISABLE_TELEMETRY=1 \
    -v "$models_dir:/models" -v "$models_dir/py:/py" -v "$(pwd):/script:ro" \
    python:3.12-slim sh -c '
    set -e
    if [ ! -d /py/torch ]; then
        pip install -q --no-cache-dir --target /py \
            --index-url https://download.pytorch.org/whl/cpu torch
        pip install -q --no-cache-dir --target /py \
            "transformers>=4.56,<5" onnx onnxscript onnxruntime numpy
    fi
    PYTHONPATH=/py python /script/export.py /models'
