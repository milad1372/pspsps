"""Prints the licences of everything that is built into Pspsps. The release workflow runs this."""
import json, pathlib, subprocess
data = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"]))
used, todo = set(), [data["resolve"]["root"]]
nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
while todo:
    at = todo.pop()
    if at not in used:
        used.add(at)
        # What is only needed to build or test is not in the program.
        todo += [d["pkg"] for d in nodes[at]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
texts = {}
for p in sorted((p for p in data["packages"] if p["id"] in used and p["source"]), key=lambda p: p["name"]):
    folder = pathlib.Path(p["manifest_path"]).parent
    found = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.lower().startswith(("license", "licence", "copying", "notice", "unlicense"))]
    # Where there is a choice, take the shortest one.
    found = [f for f in found if "mit" in f.name.lower()][:1] or found
    text = "\n\n".join(f.read_text(errors="replace").strip() for f in found) or "(No licence file. See the project's page.)"
    texts.setdefault(text, []).append(f'{p["name"]} {p["version"]} ({p["license"]}) {p["repository"] or ""}'.strip())
font = pathlib.Path("assets/code-font-license.txt").read_text().strip()
print("Pspsps is built with the work of others. These are their licences.\n")
for text, names in [*texts.items(), (font, ["The font in the code window, cut down and renamed from IBM Plex Mono"])]:
    print("=" * 78, *names, "-" * 78, text, "", sep="\n")
