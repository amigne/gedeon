"""Faux serveur SMTP pour les tests de bout en bout (aucun envoi réel).

Écoute sur 127.0.0.1, dans l'espace réseau de l'app et du worker. Propose
STARTTLS (certificat de test généré par scripts/e2e.sh), exige le chiffrement
avant AUTH et MAIL, accepte n'importe quel identifiant et range chaque message
reçu dans le dossier indiqué : <n>.eml (message brut) et <n>.json (enveloppe :
expéditeur, destinataires, identifiant, chiffrement).

Usage : python3 fake-smtp.py <port> <certificat.pem> <clé.pem> <dossier>
"""

import base64
import json
import os
import socketserver
import ssl
import sys
import threading

PORT = int(sys.argv[1])
CERT, KEY, OUT = sys.argv[2], sys.argv[3], sys.argv[4]
CTX = ssl.create_default_context(ssl.Purpose.CLIENT_AUTH)
CTX.load_cert_chain(CERT, KEY)
LOCK = threading.Lock()


def next_name():
    with LOCK:
        n = len([f for f in os.listdir(OUT) if f.endswith(".json")]) + 1
        return os.path.join(OUT, f"{n:03d}")


class Handler(socketserver.StreamRequestHandler):
    def send(self, line):
        self.wfile.write((line + "\r\n").encode())
        self.wfile.flush()

    def handle(self):
        tls, user, sender, rcpts = False, None, None, []
        self.send("220 fake-smtp ESMTP")
        while True:
            raw = self.rfile.readline()
            if not raw:
                return
            line = raw.decode("utf-8", "replace").rstrip("\r\n")
            verb = line[:4].upper()
            if verb in ("EHLO", "HELO"):
                ext = ["250-fake-smtp", "250-SIZE 104857600", "250-8BITMIME"]
                ext.append("250 AUTH PLAIN LOGIN" if tls else "250 STARTTLS")
                for e in ext:
                    self.send(e)
            elif line.upper() == "STARTTLS" and not tls:
                self.send("220 prêt")
                conn = CTX.wrap_socket(self.connection, server_side=True)
                self.connection = conn
                self.rfile = conn.makefile("rb")
                self.wfile = conn.makefile("wb")
                tls = True
            elif not tls and verb in ("AUTH", "MAIL", "RCPT", "DATA"):
                self.send("530 STARTTLS d'abord")
            elif verb == "AUTH":
                parts = line.split()
                if parts[1].upper() == "PLAIN":
                    blob = parts[2] if len(parts) > 2 else None
                    if blob is None:
                        self.send("334 ")
                        blob = self.rfile.readline().decode().strip()
                    user = base64.b64decode(blob).split(b"\0")[1].decode()
                else:
                    self.send("334 VXNlcm5hbWU6")
                    user = base64.b64decode(self.rfile.readline().strip()).decode()
                    self.send("334 UGFzc3dvcmQ6")
                    self.rfile.readline()
                self.send("235 accepté")
            elif verb == "MAIL":
                sender, rcpts = line.split(":", 1)[1].split()[0].strip("<>"), []
                self.send("250 OK")
            elif verb == "RCPT":
                rcpts.append(line.split(":", 1)[1].split()[0].strip("<>"))
                self.send("250 OK")
            elif verb == "DATA":
                self.send("354 fin par <CRLF>.<CRLF>")
                data = bytearray()
                while True:
                    chunk = self.rfile.readline()
                    if not chunk or chunk == b".\r\n":
                        break
                    data += chunk[1:] if chunk.startswith(b"..") else chunk
                name = next_name()
                with open(name + ".eml", "wb") as f:
                    f.write(data)
                with open(name + ".json", "w") as f:
                    json.dump({"from": sender, "to": rcpts, "user": user, "tls": tls}, f)
                self.send("250 reçu")
            elif verb == "RSET":
                sender, rcpts = None, []
                self.send("250 OK")
            elif verb == "QUIT":
                self.send("221 au revoir")
                return
            else:
                self.send("250 OK")


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True


Server(("127.0.0.1", PORT), Handler).serve_forever()
