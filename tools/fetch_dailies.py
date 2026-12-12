"""Noms des compteurs d'entrées (journaliers / hebdomadaires) -> src/data/dailies.json.

Le jeu envoie à la connexion (message 0b61) la liste des compteurs du compte :
Énergie Od (60000001) et, pour chaque expédition, les récompenses de boss
restantes, dont le numéro est celui de la récompense « cube » de gaming.tools
(ex. 60000201 = Grotte de Krao, Exploration). Même source et mêmes règles que
fetch_gamingtools.py (1 requête/s, cache, attribution affichée dans l'app).
"""
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import fetch_gamingtools as g  # noqa: E402

SKIP = {"Donjon scellé", "Garnison"}


def main():
    names = {"60000001": {"name": "Énergie Od", "group": "Énergie", "kind": "energy",
                          "icon": "/images/ui/resource/texture/item/etc/icon_item_odenergy_a_001.webp"}}
    for act in g.data("activities"):
        if act["kindName"] in SKIP:
            continue
        d = g.data("activities", act["id"])
        for v in d.get("variants") or []:
            for c in v.get("cubeRewards") or []:
                cid = str(c.get("id"))
                if cid in names:
                    continue
                names[cid] = {
                    "name": act["name"],
                    "difficulty": v.get("difficultyName") or "",
                    "group": act["kindName"],
                    "kind": "boss",
                    "cost": c.get("ticketCost") or 0,
                    "icon": c.get("finalBossPortraitPath") or act.get("iconPath") or "",
                }
    out = pathlib.Path(__file__).resolve().parent.parent / "src" / "data" / "dailies.json"
    out.write_text(json.dumps({"counters": names}, ensure_ascii=False, indent=1), encoding="utf-8")
    print("écrit", out, len(names), "compteurs nommés")


if __name__ == "__main__":
    main()
