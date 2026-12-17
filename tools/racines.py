#!/usr/bin/python3
"""racines.py ENTREE.pem SORTIE : les certificats d'un paquet PEM, en DER mis bout à bout (VOXELASM/RACINES.BIN)."""
import base64
import sys

pem = open(sys.argv[1], encoding="utf-8").read()
sortie = bytearray()
n = 0
for bloc in pem.split("-----BEGIN CERTIFICATE-----")[1:]:
    b64 = bloc.split("-----END CERTIFICATE-----")[0]
    sortie += base64.b64decode("".join(b64.split()))
    n += 1
open(sys.argv[2], "wb").write(sortie)
print(f"racines : {n} certificats, {len(sortie)} octets")
