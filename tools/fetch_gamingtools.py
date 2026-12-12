"""Données familiers et cartes de aion2.gaming.tools (lancer : python tools/fetch_gamingtools.py).

Mêmes règles que Soulcrest (autorisation donnée par l'auteur de gaming.tools à
Soulcrest : fichiers .d.json publics du CDN plutôt que les pages du site, une
requête par seconde au plus, rien d'autre ; lien « aion2.gaming.tools » visible
dans l'app). Les fichiers bruts sont gardés en cache dans %TEMP%\\claude\\gt-cache
pour ne jamais redemander deux fois la même chose.

Écrit src/data/pets.json :
- maps   : cartes de zone (id, nom, groupe, paquet de tuiles, taille, limites) ;
- pets   : familiers (id, nom, genre, âmes requises, portrait, monstres sources) ;
- spawns : par carte, positions des monstres qui donnent une âme de familier.
"""
import json
import os
import pathlib
import time
import urllib.request

CDN = "https://cdn-hosted.gaming.tools/aion2"
UA = "AION2-Companion/0.1 (usage perso; d.json; 1 req/s; attribution aion2.gaming.tools)"
LOCALE = "fr"
ROOT = pathlib.Path(__file__).resolve().parent.parent
CACHE = pathlib.Path(os.environ.get("TEMP", ".")) / "claude" / "gt-cache"
ZONE_GROUPS = {"elyos", "asmodian", "abyss"}
_last = [0.0]


def fetch(path):
    cached = CACHE / path.strip("/").replace("/", "_")
    if cached.exists():
        return cached.read_bytes()
    wait = 1.05 - (time.time() - _last[0])
    if wait > 0:
        time.sleep(wait)
    _last[0] = time.time()
    req = urllib.request.Request(CDN + path, headers={"User-Agent": UA})
    data = urllib.request.urlopen(req, timeout=60).read()
    CACHE.mkdir(parents=True, exist_ok=True)
    cached.write_bytes(data)
    return data


def decode(values):
    """Tableau « aplati » : chaque entier d'une liste/d'un objet renvoie à une case."""
    if not isinstance(values, list):
        return values
    memo = {}

    def resolve(i):
        if isinstance(i, bool) or not isinstance(i, int):
            return i
        if i < 0:
            return None
        if i in memo:
            return memo[i]
        v = values[i]
        if isinstance(v, list):
            out = []
            memo[i] = out
            out.extend(resolve(x) for x in v)
            return out
        if isinstance(v, dict):
            out = {}
            memo[i] = out
            out.update((k, resolve(x)) for k, x in v.items())
            return out
        return v

    return resolve(0)


def data(kind, entity_id=None):
    path = f"/data/{LOCALE}/{kind}" + (f"/{entity_id}" if entity_id is not None else "") + ".d.json"
    return decode(json.loads(fetch(path)))


def main():
    index = data("interactive-map")
    maps = [m for m in index["maps"] if m.get("group") in ZONE_GROUPS]
    pets = data("pets")
    out_pets = []
    wanted = {}
    for i, p in enumerate(pets):
        detail = data("pets", p["id"])
        soul = (detail.get("soulItem") or {}).get("id")
        npcs = []
        if soul:
            item = data("items", soul)
            for a in item.get("acquisition") or []:
                src = a.get("source") or {}
                if src.get("mainCategoryId") == "npcs" and src.get("id") and src["id"] not in npcs:
                    npcs.append(src["id"])
        for n in npcs:
            wanted.setdefault(n, []).append(p["id"])
        out_pets.append({
            "id": p["id"],
            "name": p["name"],
            "genus": (p.get("genus") or {}).get("name", ""),
            "souls": p.get("soulsRequired", 0),
            "maxLevel": len(detail.get("statLevels") or []),
            "icon": p.get("iconPath", ""),
            "npcs": npcs,
        })
        print(f"familier {i + 1}/{len(pets)} : {len(npcs)} monstre(s)", flush=True)

    out_maps, spawns, resources, points = [], {}, {}, {}
    for m in maps:
        detail = data("interactive-map", m["id"])
        mm = m["map"]
        out_maps.append({
            "id": m["id"], "name": m["name"], "group": m["group"],
            "tiles": mm["tilePackPath"], "width": mm["imageWidth"], "height": mm["imageHeight"],
            "tileSize": mm["tileSize"], "maxZoom": mm["maximumZoom"], "bounds": mm["bounds"],
        })
        groups = []
        for g in detail.get("groups") or []:
            ent = g.get("entity") or {}
            if ent.get("id") in wanted:
                groups.append({"npc": ent["id"], "name": ent.get("name", ""), "level": ent.get("level"),
                               "icon": ent.get("iconPath", ""), "pos": g.get("positions") or []})
        spawns[m["id"]] = groups
        # Ressources à récolter (minerais, gemmes, plantes…) et cubes cachés.
        res = []
        for g in detail.get("groups") or []:
            ent = g.get("entity") or {}
            kind = (g.get("types") or [""])[0]
            if ent.get("mainCategoryId") == "gatherables":
                res.append({"id": ent["id"], "name": ent.get("name", ""), "kind": kind.removeprefix("resource-"),
                            "icon": g.get("iconPath") or ent.get("iconPath", ""), "pos": g.get("positions") or []})
            elif kind == "hiddencube":
                res.append({"id": "hiddencube", "name": g.get("name", "Cube caché"), "kind": "cube",
                            "icon": "/images/ui/resource/texture/icon/ut_marker_hiddencube.webp", "pos": g.get("positions") or []})
        resources[m["id"]] = res
        # Repères posés (kibélisques, entrées de donjon, quêtes…) : nom + position,
        # pour nommer les objets vus dans le trafic (bibliothèque d'identifiants).
        points[m["id"]] = [{"name": p.get("name", ""), "type": (p.get("types") or [""])[0], "x": p.get("x"), "y": p.get("y")}
                           for p in detail.get("points") or [] if p.get("x") is not None]
        print(f"carte {m['name']} : {len(groups)} groupes de monstres à âme", flush=True)

    out = {"source": "aion2.gaming.tools", "fetched": time.strftime("%Y-%m-%d"), "maps": out_maps, "pets": out_pets, "spawns": spawns, "resources": resources, "points": points,
           "gatherables": {x["id"]: {"name": x["name"], "kind": x.get("kindName", "")} for x in data("gatherables")}}
    target = ROOT / "src" / "data" / "pets.json"
    target.write_text(json.dumps(out, ensure_ascii=False, separators=(",", ":")), encoding="utf-8")
    print("écrit", target, target.stat().st_size // 1024, "Ko")


if __name__ == "__main__":
    main()
