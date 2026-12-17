#!/bin/sh
# Télécharge les racines de confiance de Mozilla (paquet daté publié par curl.se, empreinte vérifiée) dans
# tools/racines/ : le client TLS du système s'y fie (make les écrit dans VOXELASM/RACINES.BIN).
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
V=2026-12-03
SHA256=e356a5219f234da64b8589947e3a6f1ed9fc0906358c8d354d804bf3c0ff2f12   # publiée par curl.se
D="$ROOT/tools/racines"
F="$D/cacert-$V.pem"
mkdir -p "$D"
if [ ! -f "$F" ]; then
    echo "téléchargement : cacert-$V.pem"
    curl -fL --proto '=https' -o "$F.part" "https://curl.se/ca/cacert-$V.pem"
    mv "$F.part" "$F"
fi
echo "$SHA256  $F" | shasum -a 256 -c - >/dev/null
ln -sf "cacert-$V.pem" "$D/cacert.pem"
echo "racines : $(grep -c 'BEGIN CERTIFICATE' "$F") certificats ($V)"
