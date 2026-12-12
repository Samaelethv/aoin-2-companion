"""Empreintes des icônes de compétences (lancer : python tools/fetch_icons.py).

Pour chaque classe, télécharge l'icône de chaque compétence sur aion2.run et
garde une empreinte : partie centrale de l'icône (sans le texte « Niv. » ni la
lettre de raccourci) réduite en 12 × 9 pixels RGB par moyenne. L'app fait la
même réduction sur l'écran et compare. Écrit src/data/icons.json.
"""
import base64
import io
import json
import pathlib
import re
import urllib.request

from PIL import Image

UA = {"User-Agent": "AION2-Companion/0.1 (empreintes d'icones)"}
ROOT = pathlib.Path(__file__).resolve().parent.parent
SIG_W, SIG_H = 12, 9


def get(u):
    return urllib.request.urlopen(urllib.request.Request(u, headers=UA), timeout=60).read()


def signature(im):
    """Doit rester identique à skillread.rs::signature."""
    w, h = im.size
    c = im.convert("RGB").crop((int(w * 0.18), int(h * 0.12), int(w * 0.82), int(h * 0.66)))
    return bytes(v for p in c.resize((SIG_W, SIG_H), Image.BOX).getdata() for v in p)


def main():
    data = json.loads((ROOT / "src" / "data" / "aion2run.json").read_text(encoding="utf-8"))["classes"]
    out = {}
    for cls, cd in data.items():
        html = get(f"https://aion2.run/classes/{cls}").decode("utf-8")
        idx = re.search(r"/assets/index-[A-Za-z0-9_\-]+\.js", html).group(0)
        text = html + get("https://aion2.run" + idx).decode("utf-8")
        urls = {}
        for m in re.finditer(r"/?assets/([a-z0-9\-]+?)-[A-Za-z0-9_\-]{8}\.webp", text):
            urls.setdefault(m.group(1), "https://aion2.run/" + m.group(0).lstrip("/"))
        kinds = {s["id"]: s.get("kind", "") for s in cd["skills"]}
        out[cls] = {}
        for sid, kind in kinds.items():
            if sid in urls:
                sig = signature(Image.open(io.BytesIO(get(urls[sid]))))
                out[cls][sid] = {"kind": kind, "sig": base64.b64encode(sig).decode(), "url": urls[sid]}
        print(cls, len(out[cls]), "/", len(kinds), "icones")
    (ROOT / "src" / "data" / "icons.json").write_text(json.dumps(out, separators=(",", ":")), encoding="utf-8")


if __name__ == "__main__":
    main()
