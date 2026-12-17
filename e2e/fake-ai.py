"""Faux fournisseur d'IA pour les tests de bout en bout (aucun appel réel).

Imite l'API Messages d'Anthropic : vérifie la clé et la forme de la requête, puis
propose la catégorie « Facture », le correspondant « Électricité du Lac » (nouveau,
ou existant s'il figure au catalogue), la date et le montant lus dans le texte.
Relecture de pages : chaque image doit être un JPEG ; le texte « relu » de la page N
est « Texte relu par l'IA, page N ». Lots (Message Batches) : terminés dès la
première interrogation, résultats en JSONL. Écoute sur 127.0.0.1 seulement, dans
l'espace réseau du conteneur Gedeon.
"""

import base64
import json
import re
import sys
import threading
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

KEY = "sk-ant-e2e-cle-fictive"
PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 18080


def ref(catalog, prefix, name):
    m = re.search(rf"^({prefix}\d+) \| {re.escape(name)}(?: \||$)", catalog, re.M)
    return m.group(1) if m else ""


def user_text(content):
    """Texte du message ; vérifie les images (JPEG en base64) et renvoie leurs numéros."""
    if isinstance(content, str):
        return content, []
    pages, texts = [], []
    for i, block in enumerate(content):
        if block["type"] == "image":
            src = block["source"]
            data = base64.b64decode(src["data"])
            if src["type"] != "base64" or src["media_type"] != "image/jpeg" or data[:2] != b"\xff\xd8":
                raise ValueError("image invalide")
            pages.append(int(re.search(r"(\d+)", content[i - 1]["text"]).group(1)))
        else:
            texts.append(block["text"])
    return texts[-1], pages


def answer(body):
    catalog = body["system"][1]["text"]
    text, pages = user_text(body["messages"][0]["content"])
    corr = ref(catalog, "K", "Électricité du Lac")
    date = re.search(r"\b(\d{4}-\d{2}-\d{2})\b", text.split("<document>", 1)[1])
    amount = re.search(r"Montant\s*:?\s*(\d+[.,]\d{2})", text)
    montant = ref(catalog, "F", "Montant")
    return {
        "category": ref(catalog, "C", "Facture"),
        "correspondent": corr,
        "new_correspondent": {
            "name": "" if corr else "Électricité du Lac",
            "aliases": [] if corr else ["EDL SA"],
        },
        "document_date": date.group(1) if date else "",
        "confidence": {"category": "moyen", "correspondent": "moyen", "document_date": "élevé"},
        "fields": [{"field": montant, "value": amount.group(1), "confidence": "élevé"}]
        if amount and montant else [],
        "tags": [],
        "split_after_pages": [],
    } | ({"pages": [{"page": n, "text": f"Texte relu par l'IA, page {n}"} for n in pages]}
         if "pages" in body["output_config"]["format"]["schema"]["properties"] else {})


def message(body):
    return {
        "id": "msg_e2e", "type": "message", "role": "assistant", "model": body["model"],
        "content": [{"type": "text", "text": json.dumps(answer(body), ensure_ascii=False)}],
        "stop_reason": "end_turn",
        "usage": {"input_tokens": 900, "output_tokens": 120,
                  "cache_creation_input_tokens": 700, "cache_read_input_tokens": 0},
    }


def valid(body):
    fmt = body.get("output_config", {}).get("format", {})
    return fmt.get("type") == "json_schema" and "temperature" not in body


BATCHES = {}
LOCK = threading.Lock()


def batch_info(bid):
    b = BATCHES[bid]
    n = len(b["results"])
    ended = b["status"] == "ended"
    return {
        "id": bid, "type": "message_batch", "processing_status": b["status"],
        "request_counts": {"processing": 0 if ended else n, "succeeded": n if ended else 0,
                           "errored": 0, "canceled": 0, "expired": 0},
        "results_url": f"/v1/messages/batches/{bid}/results" if ended else None,
    }


class Handler(BaseHTTPRequestHandler):
    def reply(self, status, payload):
        data = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def authorized(self):
        if self.headers.get("x-api-key") != KEY or not self.headers.get("anthropic-version"):
            self.reply(401, {"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}})
            return False
        return True

    def do_GET(self):
        if not self.authorized():
            return
        m = re.fullmatch(r"/v1/messages/batches/([\w-]+)(/results)?", self.path)
        if self.path.startswith("/v1/models/"):
            self.reply(200, {"type": "model", "id": self.path.rsplit("/", 1)[1]})
        elif m and m.group(1) in BATCHES:
            with LOCK:
                b = BATCHES[m.group(1)]
                if not m.group(2):
                    # Le lot se termine à la première interrogation.
                    b["status"] = "ended"
                    self.reply(200, batch_info(m.group(1)))
                    return
                lines = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in b["results"]).encode()
            self.send_response(200)
            self.send_header("content-type", "application/binary")
            self.send_header("content-length", str(len(lines)))
            self.end_headers()
            self.wfile.write(lines)
        else:
            self.reply(404, {"type": "error", "error": {"type": "not_found_error", "message": "?"}})

    def do_POST(self):
        if not self.authorized():
            return
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        cancel = re.fullmatch(r"/v1/messages/batches/([\w-]+)/cancel", self.path)
        try:
            if self.path == "/v1/messages":
                if not valid(body):
                    raise ValueError
                self.reply(200, message(body))
            elif self.path == "/v1/messages/batches":
                reqs = body["requests"]
                if not reqs or any(not valid(r["params"]) or "stream" in r["params"] for r in reqs):
                    raise ValueError
                results = [{"custom_id": r["custom_id"],
                            "result": {"type": "succeeded", "message": message(r["params"])}} for r in reqs]
                bid = f"msgbatch_e2e_{uuid.uuid4().hex[:12]}"
                with LOCK:
                    BATCHES[bid] = {"status": "in_progress", "results": results}
                    self.reply(200, batch_info(bid))
            elif cancel and cancel.group(1) in BATCHES:
                with LOCK:
                    BATCHES[cancel.group(1)]["status"] = "canceling"
                    self.reply(200, batch_info(cancel.group(1)))
            else:
                raise ValueError
        except (ValueError, KeyError, TypeError, AttributeError):
            self.reply(400, {"type": "error", "error": {"type": "invalid_request_error", "message": "requête inattendue"}})

    def log_message(self, *args):
        pass


ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
