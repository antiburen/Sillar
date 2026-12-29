"""Genera src/emoji_data.rs: las propiedades de cadenas de ECMA-262 (emoji recomendados por Unicode).

Uso: python gen_emoji.py <dir_ucd> <dir_cldr> <salida.rs>
<dir_ucd> lleva emoji-data.txt; <dir_cldr>, annotations/en.xml y annotationsDerived/en.xml.
"""
import os
import sys
import xml.etree.ElementTree as ET

ZWJ, KEYCAP, VS16, END_TAG = "\u200d", "\u20e3", "\ufe0f", 0xE007F
MODIFIERS = range(0x1F3FB, 0x1F400)
REGIONALS = range(0x1F1E6, 0x1F200)


def emoji_data(path):
    props = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.split("#")[0].strip()
            if not line:
                continue
            rng, prop = (x.strip() for x in line.split(";"))
            a, _, b = rng.partition("..")
            props.setdefault(prop, set()).update(range(int(a, 16), int(b or a, 16) + 1))
    return props


def ranges(cps):
    out = []
    for c in sorted(cps):
        if out and out[-1][1] + 1 == c:
            out[-1][1] = c
        else:
            out.append([c, c])
    return out


def main():
    ucd, cldr, outp = sys.argv[1:4]
    props = emoji_data(os.path.join(ucd, "emoji-data.txt"))
    emoji = props["Emoji"]
    text = emoji - props["Emoji_Presentation"]
    keycaps = [c for c in sorted(props["Emoji_Component"]) if c < 128]
    cps = set()
    for part in ("annotations", "annotationsDerived"):
        for a in ET.parse(os.path.join(cldr, part, "en.xml")).iter("annotation"):
            cps.add(a.get("cp"))

    def qualified(s):
        # CLDR quita U+FE0F: se repone tras lo que sin el se veria como texto.
        out = ""
        for i, ch in enumerate(s):
            out += ch
            if ord(ch) in text and not (i + 1 < len(s) and ord(s[i + 1]) in MODIFIERS):
                out += VS16
        return out

    zwj = sorted(qualified(s) for s in cps if ZWJ in s)
    flags = sorted(s for s in cps if len(s) == 2 and all(ord(c) in REGIONALS for c in s))
    tags = sorted(s for s in cps if len(s) > 2 and ord(s[-1]) == END_TAG)
    modified = {s for s in cps if len(s) == 2 and ord(s[1]) in MODIFIERS}
    bases = {ord(s[0]) for s in modified}
    assert len(modified) == 5 * len(bases) and bases <= props["Emoji_Modifier_Base"]
    assert all(ord(c) in emoji or ord(c) >= 0xE0000 or c in (ZWJ, VS16) for s in zwj for c in s)

    singles = props["Emoji_Presentation"] - set(REGIONALS)
    with_vs16 = text - set(keycaps) - set(REGIONALS)

    def table(name, doc, values, per):
        out.append(f"/// {doc}\n#[rustfmt::skip]\npub(crate) static {name}: &[u32] = &[\n")
        for i in range(0, len(values), per):
            out.append("    " + " ".join(f"0x{v:x}," for v in values[i:i + per]) + "\n")
        out.append("];\n\n")

    def pairs(name, doc, cps_):
        out.append(f"/// {doc}\n#[rustfmt::skip]\npub(crate) static {name}: &[(u32, u32)] = &[\n")
        rs = ranges(cps_)
        for i in range(0, len(rs), 8):
            out.append("    " + " ".join(f"(0x{a:x}, 0x{b:x})," for a, b in rs[i:i + 8]) + "\n")
        out.append("];\n\n")

    def sequences(name, doc, seqs):
        flat = []
        for s in seqs:
            flat.extend(map(ord, s))
            flat.append(0)
        table(name, doc + " Cada una acaba en 0.", flat, 16)

    out = [
        "//! Emoji recomendados por Unicode (UTS #51). Generado por `tools/gen_emoji.py`; no editar a mano.\n",
        "//! Datos: `emoji-data.txt` (UCD 17.0) y las anotaciones de CLDR 48.1. Copyright (c) 1991-2026\n",
        "//! Unicode, Inc.; Unicode License V3 (ver `THIRD-PARTY-NOTICES.txt`).\n\n",
    ]
    pairs("BASIC", "`Basic_Emoji` de un caracter.", singles)
    pairs("BASIC_VS16", "`Basic_Emoji` que necesitan U+FE0F detras.", with_vs16)
    table("KEYCAP_BASES", "Lo que puede llevar la tecla (U+FE0F U+20E3).", keycaps, 16)
    pairs("MODIFIER_BASES", "Los que admiten los cinco tonos de piel.", bases)
    sequences("FLAGS", "Banderas de region.", flags)
    sequences("TAGS", "Banderas con etiquetas.", tags)
    sequences("ZWJ", "Secuencias unidas con U+200D.", zwj)
    with open(outp, "w", encoding="utf-8", newline="\n") as f:
        f.write("".join(out).rstrip("\n") + "\n")
    print(f"basic {len(singles) + len(with_vs16)} keycap {len(keycaps)} modifier {len(modified)} "
          f"flag {len(flags)} tag {len(tags)} zwj {len(zwj)}")


if __name__ == "__main__":
    main()
