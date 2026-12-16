"""compare-ppm.py A.ppm B.ppm : part (en %) des pixels du centre de l'image qui diffèrent nettement.

Sert aux tests QEMU : deux captures prises à une seconde d'écart sont presque identiques si le joueur
est immobile (la touche a bien été relâchée), très différentes s'il avance encore.
"""
import sys


def read_ppm(path):
    with open(path, "rb") as f:
        data = f.read()
    fields = []
    i = 0
    while len(fields) < 4:
        while data[i:i + 1].isspace():
            i += 1
        if data[i:i + 1] == b"#":
            while data[i:i + 1] != b"\n":
                i += 1
            continue
        j = i
        while not data[j:j + 1].isspace():
            j += 1
        fields.append(data[i:j])
        i = j
    width, height = int(fields[1]), int(fields[2])
    return width, height, data[i + 1:]


def main():
    wa, ha, a = read_ppm(sys.argv[1])
    wb, hb, b = read_ppm(sys.argv[2])
    if (wa, ha) != (wb, hb):
        print("100.0")
        return
    differ = total = 0
    for y in range(ha // 4, ha * 3 // 4, 2):
        row = y * wa * 3
        for x in range(wa // 4, wa * 3 // 4, 2):
            k = row + x * 3
            total += 1
            if max(abs(a[k] - b[k]), abs(a[k + 1] - b[k + 1]), abs(a[k + 2] - b[k + 2])) > 24:
                differ += 1
    print(f"{100.0 * differ / total:.1f}")


main()
