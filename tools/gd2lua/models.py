#!/usr/bin/env python3
"""models.py <game folder>: writes Content/data/models.json, the nodes, materials, bones and clips
of every .glb in Content/Models, for scripts that look inside an instantiated scene."""
import json, os, struct, sys

root = sys.argv[1]
def srgb(v): return round(v * 12.92 if v <= 0.0031308 else 1.055 * v ** (1 / 2.4) - 0.055, 4)
out = {}
for folder, _, files in os.walk(os.path.join(root, "Content/Models")):
    for name in sorted(files):
        if not name.endswith(".glb"): continue
        path = os.path.join(folder, name)
        data = open(path, "rb").read()
        size = struct.unpack("<I", data[12:16])[0]
        j = json.loads(data[20:20 + size])
        parent = {c: i for i, n in enumerate(j["nodes"]) for c in n.get("children", [])}
        joints = set(j["skins"][0]["joints"]) if j.get("skins") else set()
        nodes = []
        for i, n in enumerate(j["nodes"]):
            e = {"n": n.get("name", ""), "p": parent.get(i, -1) + 1}
            for k, short, usual in (("translation", "t", [0, 0, 0]), ("rotation", "r", [0, 0, 0, 1]), ("scale", "s", [1, 1, 1])):
                v = n.get(k, usual)
                if v != usual: e[short] = [round(x, 6) for x in v]
            if i in joints: e["b"] = 1
            if "mesh" in n:
                e["m"] = []
                for p in j["meshes"][n["mesh"]]["primitives"]:
                    m = j["materials"][p["material"]] if "material" in p else {}
                    b = m.get("pbrMetallicRoughness", {})
                    c = b.get("baseColorFactor", [1, 1, 1, 1])
                    e["m"].append([m.get("name", "")] + [srgb(x) for x in c[:3]] + [c[3], b.get("metallicFactor", 1), b.get("roughnessFactor", 1)])
            nodes.append(e)
        key = os.path.relpath(path, os.path.join(root, "Content/Models"))
        out[key] = {"nodes": nodes, "clips": [a["name"] for a in j.get("animations", [])], "skin": 1 if joints else 0}
json.dump(out, open(os.path.join(root, "Content/data/models.json"), "w"), ensure_ascii=False, separators=(",", ":"))
print(len(out), "models")
