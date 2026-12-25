#!/usr/bin/python3
"""Serveur d'essai du réseau, sur le Mac (127.0.0.1), vu par la machine virtuelle à 10.0.2.2 (QEMU, réseau user).

    reseau-essai.py BASE [PORT_REDIRIGE]

Ports à partir de BASE :
  BASE+53 (UDP)  noms : monde.essai -> 10.0.2.2, ami.essai -> 10.0.2.15 (adresses IPv4 seulement) ; les autres
                 n'existent pas
  BASE+123 (UDP) heure (NTP), celle du Mac
  BASE+80 (TCP)  HTTP : /essai/N (N octets, l'octet i vaut (7i+3) mod 251), /bonjour, /fichier/NOM (dans
                 le dossier donné par la variable RESEAU_FICHIERS)
  BASE+7 (UDP)   écho
Avec PORT_REDIRIGE : se connecte à 127.0.0.1:PORT_REDIRIGE (redirigé par QEMU vers la machine), envoie une ligne
et note la réponse ; recommence jusqu'à une réponse.
Journal sur la sortie standard. S'arrête quand on le tue.
"""
import os
import socket
import socketserver
import struct
import sys
import threading
import time

BASE = int(sys.argv[1])
REDIRIGE = int(sys.argv[2]) if len(sys.argv) > 2 else 0
NOMS = {"monde.essai": "10.0.2.2", "ami.essai": "10.0.2.15"}


def noter(*t):
    print(time.strftime("%H:%M:%S"), *t, flush=True)


def dns():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.bind(("127.0.0.1", BASE + 53))
    while True:
        q, de = s.recvfrom(512)
        if len(q) < 12:
            continue
        i, nom = 12, []
        while i < len(q) and q[i]:
            nom.append(q[i + 1:i + 1 + q[i]].decode("ascii", "replace"))
            i += 1 + q[i]
        question = q[12:i + 5]
        nom = ".".join(nom).lower()
        ip = NOMS.get(nom)
        drapeaux = 0x8180 if ip else 0x8183
        # Un nom connu, mais une autre question (AAAA : IPv6) : pas de réponse, sans erreur.
        voulu = ip if question[-4:-2] == b"\0\1" else None
        r = q[:2] + struct.pack(">HHHHH", drapeaux, 1, 1 if voulu else 0, 0, 0) + question
        if voulu:
            r += b"\xc0\x0c" + struct.pack(">HHIH", 1, 1, 60, 4) + socket.inet_aton(ip)
        s.sendto(r, de)
        noter("dns", nom, "->", ip)


def ntp():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.bind(("127.0.0.1", BASE + 123))
    while True:
        q, de = s.recvfrom(512)
        if len(q) < 48:
            continue
        t = time.time() + 2208988800
        ts = struct.pack(">II", int(t), int((t % 1) * 2**32))
        r = bytes([0x24, 2, 6, 0xEC]) + bytes(12) + ts + q[40:48] + ts + ts
        s.sendto(r, de)
        noter("ntp", de)


def echo():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.bind(("127.0.0.1", BASE + 7))
    while True:
        q, de = s.recvfrom(2048)
        s.sendto(q, de)
        noter("udp echo", len(q), "octets")


class Http(socketserver.StreamRequestHandler):
    def handle(self):
        ligne = self.rfile.readline().decode("ascii", "replace").split()
        while self.rfile.readline() not in (b"\r\n", b"\n", b""):
            pass
        chemin = ligne[1] if len(ligne) > 1 else "/"
        corps, code = None, "200 OK"
        if chemin.startswith("/essai/"):
            n = int(chemin[7:])
            motif = bytes((i * 7 + 3) % 251 for i in range(251 * 7))
            corps = (motif * (n // len(motif) + 1))[:n]
        elif chemin == "/bonjour":
            corps = b"Bonjour du serveur d'essai"
        elif chemin.startswith("/fichier/") and os.environ.get("RESEAU_FICHIERS"):
            racine = os.path.realpath(os.environ["RESEAU_FICHIERS"])
            f = os.path.realpath(os.path.join(racine, chemin[9:].lstrip("/")))
            if f.startswith(racine + os.sep) and os.path.isfile(f):
                corps = open(f, "rb").read()
        if corps is None:
            code, corps = "404 Not Found", b"introuvable"
        self.wfile.write(f"HTTP/1.0 {code}\r\nContent-Length: {len(corps)}\r\nConnection: close\r\n\r\n".encode())
        self.wfile.write(corps)
        noter("http", chemin, code, len(corps), "octets")


def redirige():
    while True:
        try:
            with socket.create_connection(("127.0.0.1", REDIRIGE), timeout=3) as c:
                c.sendall(b"bonjour de l'hote\n")
                r = b""
                while not r.endswith(b"\n"):
                    m = c.recv(256)
                    if not m:
                        break
                    r += m
                if r:
                    noter("redirection : reponse", r.decode("utf-8", "replace").strip())
                    return
        except OSError:
            pass
        time.sleep(0.5)


socketserver.ThreadingTCPServer.allow_reuse_address = True
serveur = socketserver.ThreadingTCPServer(("127.0.0.1", BASE + 80), Http)
for f in (dns, ntp, echo, serveur.serve_forever) + ((redirige,) if REDIRIGE else ()):
    threading.Thread(target=f, daemon=True).start()
noter("pret, ports", BASE + 7, BASE + 53, BASE + 80, BASE + 123)
while True:
    time.sleep(3600)
