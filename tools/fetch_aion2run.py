"""Instantané des données d'aion2.run utilisées par l'app (lancer : python tools/fetch_aion2run.py).

Pour chaque classe : builds recommandés (champs utiles au calcul Daevanion et à
l'import), liste des compétences (slug -> numéro du jeu, nom FR) et plateaux
Daevanion (cases : position, rareté, coût, compétence/stat). Écrit
src/data/aion2run.json. Les fichiers du site sont des modules JS contenant
JSON.parse(`...`) : on en extrait le JSON.
"""
import json
import pathlib
import re
import urllib.request

BASE = "https://aion2.run"
UA = {"User-Agent": "AION2-Companion/0.1 (instantane des donnees)"}


def get(url):
    return urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=60).read().decode("utf-8")


def template_json(src, var):
    """Contenu de `<var>=JSON.parse(`...`)` dans un module JS."""
    m = re.search(r"(?:^|[,;\s])" + re.escape(var) + r"=JSON\.parse\(`", src)
    if not m:
        return None
    i = m.end()
    out = []
    while True:
        ch = src[i]
        if ch == "\\":
            nxt = src[i + 1]
            # Sémantique des gabarits JS : \\ -> \, \` -> `, \n -> saut de ligne…
            out.append({"n": "\n", "t": "\t", "r": "\r"}.get(nxt, nxt))
            i += 2
            continue
        if ch == "`":
            break
        out.append(ch)
        i += 1
    return json.loads("".join(out), strict=False)


def export_var(src, name):
    exp = src[src.rindex("export{"):]
    m = re.search(r"(\w+) as " + name + r"\b", exp)
    return m.group(1) if m else None


def main():
    home = get(BASE + "/classes/rodeur")
    index = re.search(r'/assets/index-[A-Za-z0-9_\-]+\.js', home).group(0)
    idx = get(BASE + index)
    class_chunks = dict(re.findall(r'"\./classes/([a-z]+)/class\.json":\(\)=>\w+\(\(\)=>import\("\./([^"]+)"\)', idx))
    dae_mod = re.search(r'assets/(useDaevanion-[A-Za-z0-9_\-]+\.js)', idx).group(1)
    dae_src = get(f"{BASE}/assets/{dae_mod}")
    dae_chunks = dict(re.findall(r'"\.\./data/classes/([a-z]+)/daevanion\.json":\(\)=>\w+\(\(\)=>import\("\./([^"]+)"\)', dae_src))

    data = {"source": f"aion2.run ({index})", "classes": {}}
    for cls in ["aede", "gladiateur", "templier", "clerc", "assassin", "rodeur", "sorcier", "spiritualiste"]:
        src = get(f"{BASE}/assets/{class_chunks[cls]}")
        builds = template_json(src, export_var(src, "builds")) or []
        skills = template_json(src, export_var(src, "skills")) or []
        dsrc = get(f"{BASE}/assets/{dae_chunks[cls]}")
        boards = template_json(dsrc, export_var(dsrc, "boards")) or []
        data["classes"][cls] = {
            "skills": [{"id": s["id"], "ncId": s.get("ncId"), "fr": s.get("fr") or s.get("nameFr") or "", "kind": s.get("kind", "")} for s in skills],
            "builds": [
                {
                    "id": b["id"],
                    "nameFr": b.get("nameFr", ""),
                    "activities": b.get("activities", []),
                    "coreSkills": b.get("coreSkills", []),
                    "skillTargets": [{"skill": t["skill"], "level": t.get("level", 0)} for t in b.get("skillTargets") or []],
                    "stigmas": {"core": (b.get("stigmas") or {}).get("core", []), "flex": (b.get("stigmas") or {}).get("flex", [])},
                    "passives": {"order": (b.get("passives") or {}).get("order", [])},
                    "stats": [p.get("stat", p) if isinstance(p, dict) else p for p in ((b.get("stats") or {}).get("priority") or [])],
                    "daevanionOrder": (b.get("daevanion") or {}).get("order", []),
                }
                for b in builds
            ],
            "boards": [
                {
                    "id": bd["id"],
                    "name": bd["name"],
                    "needLevel": bd.get("needLevel", 0),
                    "nodes": [
                        {k: n[k] for k in ("id", "r", "c", "g", "cost", "skill", "stat", "name", "value") if k in n}
                        for n in bd["nodes"]
                    ],
                }
                for bd in boards
            ],
        }
        print(cls, len(builds), "builds,", len(skills), "competences,", len(boards), "plateaux")
    out = pathlib.Path(__file__).resolve().parent.parent / "src" / "data" / "aion2run.json"
    out.parent.mkdir(exist_ok=True)
    out.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":")), encoding="utf-8")
    print("ecrit", out, out.stat().st_size // 1024, "Ko")


if __name__ == "__main__":
    main()
