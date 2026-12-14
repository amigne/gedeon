"""Faux fournisseur d'IA pour les tests de bout en bout (aucun appel réel).

Imite l'API Messages d'Anthropic : vérifie la clé et la forme de la requête, puis
propose la catégorie « Facture », le correspondant « Électricité du Lac » (nouveau,
ou existant s'il figure au catalogue), la date et le montant lus dans le texte.
Écoute sur 127.0.0.1 seulement, dans l'espace réseau du conteneur Gedeon.
"""

import json
import re
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

KEY = "sk-ant-e2e-cle-fictive"
PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 18080


def ref(catalog, prefix, name):
    m = re.search(rf"^({prefix}\d+) \| {re.escape(name)}(?: \||$)", catalog, re.M)
    return m.group(1) if m else ""


def answer(body):
    catalog = body["system"][1]["text"]
    text = body["messages"][0]["content"]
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
        "fields": [{"field": montant, "value": amount.group(1)}] if amount and montant else [],
        "tags": [],
        "split_after_pages": [],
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
        if self.path.startswith("/v1/models/"):
            self.reply(200, {"type": "model", "id": self.path.rsplit("/", 1)[1]})
        else:
            self.reply(404, {"type": "error", "error": {"type": "not_found_error", "message": "?"}})

    def do_POST(self):
        if not self.authorized():
            return
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))))
        fmt = body.get("output_config", {}).get("format", {})
        if self.path != "/v1/messages" or fmt.get("type") != "json_schema" or "temperature" in body:
            self.reply(400, {"type": "error", "error": {"type": "invalid_request_error", "message": "requête inattendue"}})
            return
        self.reply(200, {
            "id": "msg_e2e", "type": "message", "role": "assistant", "model": body["model"],
            "content": [{"type": "text", "text": json.dumps(answer(body), ensure_ascii=False)}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 900, "output_tokens": 120,
                      "cache_creation_input_tokens": 700, "cache_read_input_tokens": 0},
        })

    def log_message(self, *args):
        pass


ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
