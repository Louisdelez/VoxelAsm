#!/bin/sh
# PKI d'essai, faite par l'openssl de macOS : pki.sh DOSSIER
# racine RSA 2048 -> intermédiaire P-384 -> feuille P-256 (monde.essai, *.ami.essai, 10.0.2.2)
# racine -> feuille RSA (rsa.essai) ; racine2 P-256 inconnue -> etrangere ; signatures de messages.
set -eu
D=$1; O=/usr/bin/openssl
rm -rf "$D"; mkdir -p "$D"; cd "$D"
cat > ext.cnf <<'X'
[req]
distinguished_name=dn
[dn]
[ca]
basicConstraints=critical,CA:TRUE
keyUsage=critical,keyCertSign,cRLSign
[feuille]
basicConstraints=CA:FALSE
subjectAltName=DNS:monde.essai,DNS:*.ami.essai,IP:10.0.2.2
[rsa]
basicConstraints=CA:FALSE
subjectAltName=DNS:rsa.essai
[pasca]
basicConstraints=CA:FALSE
X
$O genrsa -out racine.key 2048 2>/dev/null
$O req -x509 -new -key racine.key -sha256 -days 3650 -subj "/CN=Racine d'essai" -extensions ca -config ext.cnf -out racine.pem 2>/dev/null
$O ecparam -name secp384r1 -genkey -noout -out inter.key
$O req -new -key inter.key -subj "/CN=Intermediaire d'essai" -out inter.csr
$O x509 -req -in inter.csr -CA racine.pem -CAkey racine.key -CAcreateserial -sha384 -days 3650 -extfile ext.cnf -extensions ca -out inter.pem 2>/dev/null
$O ecparam -name prime256v1 -genkey -noout -out feuille.key
$O req -new -key feuille.key -subj "/CN=monde.essai" -out feuille.csr
$O x509 -req -in feuille.csr -CA inter.pem -CAkey inter.key -CAcreateserial -sha384 -days 30 -extfile ext.cnf -extensions feuille -out feuille.pem 2>/dev/null
$O genrsa -out rsa.key 2048 2>/dev/null
$O req -new -key rsa.key -subj "/CN=rsa.essai" -out rsa.csr
$O x509 -req -in rsa.csr -CA racine.pem -CAkey racine.key -CAcreateserial -sha512 -days 30 -extfile ext.cnf -extensions rsa -out rsa.pem 2>/dev/null
# Une feuille signée par un certificat qui n'est pas une autorité.
$O ecparam -name prime256v1 -genkey -noout -out faux.key
$O req -new -key faux.key -subj "/CN=faux.essai" -out faux.csr
$O x509 -req -in faux.csr -CA rsa.pem -CAkey rsa.key -CAcreateserial -sha256 -days 30 -extfile ext.cnf -extensions pasca -out faux.pem 2>/dev/null
$O ecparam -name prime256v1 -genkey -noout -out racine2.key
$O req -x509 -new -key racine2.key -sha256 -days 3650 -subj "/CN=Racine inconnue" -extensions ca -config ext.cnf -out racine2.pem 2>/dev/null
for f in racine inter feuille rsa faux racine2; do $O x509 -in $f.pem -outform der -out $f.der; done
# Clés publiques et signatures d'un message.
printf 'Le monde tourne.' > message
$O rsa -in rsa.key -pubout -outform der -out rsa.pub 2>/dev/null
$O ec -in feuille.key -pubout -outform der -out feuille.pub 2>/dev/null
$O ec -in inter.key -pubout -outform der -out inter.pub 2>/dev/null
for h in sha256 sha384 sha512; do
  $O dgst -$h -sign rsa.key -out rsa-pkcs1-$h.sig message
  $O dgst -$h -sign rsa.key -sigopt rsa_padding_mode:pss -sigopt rsa_pss_saltlen:-1 -out rsa-pss-$h.sig message
done
$O dgst -sha256 -sign feuille.key -out ec256.sig message
$O dgst -sha384 -sign inter.key -out ec384.sig message
# Tableau des dates (secondes depuis 1970) pour les essais.
for f in feuille; do $O x509 -in $f.pem -noout -enddate | sed 's/notAfter=//' > $f.fin; done
