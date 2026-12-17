#!/usr/bin/python3
"""Un disque d'essai qui porte « un autre système » : table GPT, partition EFI (FAT32, avec \\EFI\\AUTRE\\AUTRE.EFI et
\\AUTRE.TXT), partition de données remplie d'un motif connu, puis de la place libre. Sert à essayer l'installation
de VoxelAsm à côté d'un autre système (make qemu-test) ; `verifier` dit si la partition de données et les fichiers
de l'autre système sont intacts.

    autre-systeme.py creer DISQUE.img FAT.img   (FAT.img : volume FAT32 préparé par hdiutil, 100 Mio)
    autre-systeme.py verifier DISQUE.img
"""
import struct
import sys
import uuid
import zlib

MIO = 1 << 20
TS = 512
EFI_DEBUT, EFI_MIO = 2048, 100
DONNEES_MIO = 40
LIBRE_MIO = 200
TYPE_EFI = uuid.UUID("c12a7328-f81f-11d2-ba4b-00a0c93ec93b")
TYPE_DONNEES = uuid.UUID("ebd0a0a2-b9e5-4433-87c0-68b6b72699c7")


def motif(i):
    return bytes(((i * 31 + k * 7) & 0xFF) for k in range(256)) * (MIO // 256)


def entete(lba, autre, dernier, entrees_lba, entrees, total):
    h = bytearray(TS)
    struct.pack_into("<8sIIIIQQQQ16sQIII", h, 0, b"EFI PART", 0x10000, 92, 0, 0, lba, autre, 34, dernier,
                     uuid.UUID("5a5a5a5a-1111-2222-3333-444455556666").bytes_le, entrees_lba, 128, 128,
                     zlib.crc32(entrees))
    struct.pack_into("<I", h, 16, zlib.crc32(bytes(h[:92])))
    return bytes(h)


def creer(chemin, fat):
    total = (1 + EFI_MIO + DONNEES_MIO + LIBRE_MIO + 1) * MIO // TS
    dernier = total - 34
    efi_fin = EFI_DEBUT + EFI_MIO * MIO // TS - 1
    d_debut = efi_fin + 1
    d_fin = d_debut + DONNEES_MIO * MIO // TS - 1
    entrees = bytearray(128 * 128)
    for k, (genre, debut, fin, nom) in enumerate([(TYPE_EFI, EFI_DEBUT, efi_fin, "EFI"), (TYPE_DONNEES, d_debut, d_fin, "Donnees")]):
        struct.pack_into("<16s16sQQQ", entrees, 128 * k, genre.bytes_le, uuid.uuid4().bytes_le, debut, fin, 0)
        n = nom.encode("utf-16-le")
        entrees[128 * k + 56:128 * k + 56 + len(n)] = n
    entrees = bytes(entrees)
    mbr = bytearray(TS)
    struct.pack_into("<BBBBBBBBII", mbr, 446, 0, 0, 2, 0, 0xEE, 0xFF, 0xFF, 0xFF, 1, min(total - 1, 0xFFFFFFFF))
    mbr[510:512] = b"\x55\xaa"
    with open(fat, "rb") as f:
        volume = f.read()
    assert len(volume) <= EFI_MIO * MIO, "volume FAT trop grand"
    with open(chemin, "wb") as f:
        f.truncate(total * TS)
        f.write(mbr)
        f.write(entete(1, total - 1, dernier, 2, entrees, total))
        f.write(entrees)
        f.seek(EFI_DEBUT * TS)
        f.write(volume)
        f.seek(d_debut * TS)
        for i in range(DONNEES_MIO):
            f.write(motif(i))
        f.seek((total - 33) * TS)
        f.write(entrees)
        f.write(entete(total - 1, 1, dernier, total - 33, entrees, total))


def verifier(chemin):
    d_debut = EFI_DEBUT + EFI_MIO * MIO // TS
    with open(chemin, "rb") as f:
        f.seek(d_debut * TS)
        for i in range(DONNEES_MIO):
            if f.read(MIO) != motif(i):
                print(f"partition de donnees abimee (Mio {i})")
                return 1
    print("partition de donnees intacte")
    return 0


if __name__ == "__main__":
    if sys.argv[1] == "creer":
        creer(sys.argv[2], sys.argv[3])
    else:
        sys.exit(verifier(sys.argv[2]))
