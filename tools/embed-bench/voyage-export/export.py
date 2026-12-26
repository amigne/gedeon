"""Faisabilité de l'export ONNX de voyage-4-nano (jalon V2.0).

1. Calcule des embeddings de référence avec le modèle PyTorch officiel (trust_remote_code).
2. Exporte le modèle en ONNX (torch.onnx, mean pooling et normalisation inclus).
3. Compare, par similarité cosinus, la référence avec cet export et avec l'export
   communautaire onnx-community/voyage-4-nano-ONNX (fp32 et int8) s'il est présent.

Usage (voir run.sh) : python -I export.py <dossier des modèles>
"""

import sys
import time
from pathlib import Path

import numpy as np
import onnxruntime as ort
import torch
from transformers import AutoModel, AutoTokenizer

REPO = "MongoDB/voyage-4-nano"
DOC = "Represent the document for retrieval: "
QUERY = "Represent the query for retrieving supporting documents: "
TEXTS = [
    QUERY + "combien a coûté l'électricité en mars 2025",
    DOC + "FACTURE D'ÉLECTRICITÉ N° 2025-031877. Consommation : 312 kWh. Montant total à payer 98.40 CHF.",
    DOC + "Decompte de sa1aire - Decernbre 2025. 13e salaire 7 200.00. Salaire net 13 535.15",
    DOC + "Contrat de bail à loyer : appartement de 4,5 pièces, résiliation moyennant un préavis de trois mois.",
    QUERY + "Wie hoch war die Stromrechnung?",
]


class Pooled(torch.nn.Module):
    """Modèle + moyenne sur les tokens présents + normalisation L2."""

    def __init__(self, model):
        super().__init__()
        self.model = model

    def forward(self, input_ids, attention_mask):
        hidden = self.model(input_ids=input_ids, attention_mask=attention_mask).last_hidden_state
        mask = attention_mask.unsqueeze(-1).to(hidden.dtype)
        pooled = (hidden * mask).sum(1) / mask.sum(1).clamp(min=1e-9)
        return torch.nn.functional.normalize(pooled, dim=-1)


def onnx_embed(path, tok, output=None):
    session = ort.InferenceSession(str(path), providers=["CPUExecutionProvider"])
    names = [o.name for o in session.get_outputs()]
    vectors = []
    for text in TEXTS:
        enc = tok(text, return_tensors="np")
        feeds = {"input_ids": enc["input_ids"].astype(np.int64),
                 "attention_mask": enc["attention_mask"].astype(np.int64)}
        out = dict(zip(names, session.run(None, feeds), strict=True))
        sentence = output == "sentence"
        v = out["sentence_embedding"][0] if sentence else out["last_hidden_state"][0].mean(0)
        vectors.append(v / np.linalg.norm(v))
    return np.stack(vectors)


def main():
    models = Path(sys.argv[1])
    cache = models / "hf"
    tok = AutoTokenizer.from_pretrained(REPO, cache_dir=cache)
    model = AutoModel.from_pretrained(
        REPO, cache_dir=cache, trust_remote_code=True, dtype=torch.float32,
        attn_implementation="eager",
    ).eval()
    pooled = Pooled(model)

    with torch.no_grad():
        ref = []
        for text in TEXTS:
            enc = tok(text, return_tensors="pt")
            ref.append(pooled(enc["input_ids"], enc["attention_mask"])[0].numpy())
        ref = np.stack(ref)
    print("dimension de référence :", ref.shape[1])
    print("similarités de référence (requête 0 / documents 1-3) :",
          np.round(ref[1:4] @ ref[0], 4).tolist())

    candidates = []
    community = models / "voyage-4-nano"
    for name, file in [("onnx-community fp32", "model.onnx"),
                       ("onnx-community int8", "model_quantized.onnx"),
                       ("onnx-community q4", "model_q4.onnx")]:
        if (community / file).exists():
            candidates.append((name, community / file, None))

    out = models / "voyage-4-nano-export"
    out.mkdir(exist_ok=True)
    path = out / "model.onnx"
    enc = tok(TEXTS[1], return_tensors="pt")
    # torch.export (dynamo) d'abord : l'exportateur historique (TorchScript) échoue sur le
    # vmap des masques d'attention de transformers.
    for dynamo in (True, False):
        start = time.time()
        try:
            torch.onnx.export(
                pooled, (enc["input_ids"], enc["attention_mask"]), str(path),
                input_names=["input_ids", "attention_mask"],
                output_names=["sentence_embedding"],
                dynamic_axes={"input_ids": {0: "batch", 1: "seq"},
                              "attention_mask": {0: "batch", 1: "seq"},
                              "sentence_embedding": {0: "batch"}},
                opset_version=18, dynamo=dynamo, external_data=True,
            )
        except Exception as e:  # noqa: BLE001 - on rend compte et on essaie l'autre voie
            print(f"export torch.onnx (dynamo={dynamo}) : échec, {type(e).__name__}: "
                  f"{str(e).splitlines()[0][:200] if str(e) else ''}")
            continue
        size = sum(f.stat().st_size for f in out.iterdir()) / 1e6
        print(f"export torch.onnx (dynamo={dynamo}) : {time.time() - start:.0f} s, {size:.0f} Mo")
        candidates.insert(0, (f"export maison (dynamo={dynamo})", path, "sentence"))
        break

    for name, file, output in candidates:
        emb = onnx_embed(file, tok, output)
        cos = (emb * ref).sum(1)
        print(f"{name:<24} cosinus avec la référence : min {cos.min():.5f}, "
              f"moyenne {cos.mean():.5f}")


if __name__ == "__main__":
    main()
