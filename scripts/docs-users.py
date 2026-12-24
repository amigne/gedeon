#!/usr/bin/env python3
"""Documentation utilisateur (docs/users) : contrôle et génération du wiki.

    scripts/docs-users.py check          plans FR et EN identiques, liens et images valides
    scripts/docs-users.py wiki DOSSIER   écrit les pages du wiki GitHub dans un dossier vide
"""

import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
USERS = ROOT / "docs" / "users"
LANGS = {"fr": "Français", "en": "English"}
BLOB = "https://github.com/amigne/gedeon/blob/master/"
LINK = re.compile(r"(!?)\[([^\]]*)\]\(([^)\s]+)\)")
HEADING = re.compile(r"^(#+) (.+)$", re.M)


def slug(title):
    """Ancre donnée par GitHub à un titre."""
    text = re.sub(r"[^\w\- ]", "", title.strip().lower())
    return text.replace(" ", "-")


def anchors(path):
    return {slug(t) for _, t in HEADING.findall(path.read_text(encoding="utf-8"))}


def pages(lang):
    return sorted(p.name for p in (USERS / lang).glob("*.md"))


def check():
    errors = []
    if pages("fr") != pages("en"):
        errors.append(f"pages différentes : fr {pages('fr')}, en {pages('en')}")
    used = set()
    outline = {}
    for lang in LANGS:
        other = "en" if lang == "fr" else "fr"
        for name in pages(lang):
            path = USERS / lang / name
            text = path.read_text(encoding="utf-8")
            where = f"{lang}/{name}"
            if f"](../{other}/{name})" not in text.splitlines()[0]:
                errors.append(f"{where} : pas de lien vers l'autre langue en tête")
            shape = []
            for image, _, target in LINK.findall(text):
                if target.startswith("https://"):
                    continue
                file, _, anchor = target.partition("#")
                dest = (path.parent / file).resolve() if file else path
                if not dest.is_file():
                    errors.append(f"{where} : cible absente, {target}")
                    continue
                if anchor and anchor not in anchors(dest):
                    errors.append(f"{where} : ancre absente, {target}")
                if image:
                    used.add(dest)
                    shape.append(dest.name)
            levels = [len(h) for h, _ in HEADING.findall(text)]
            outline.setdefault(name, []).append((levels, shape))
    for name, versions in outline.items():
        if len(versions) == 2 and versions[0] != versions[1]:
            errors.append(f"{name} : titres ou images différents entre fr et en")
    for image in sorted((USERS / "images").rglob("*.png")):
        if image not in used:
            errors.append(f"image inutilisée : {image.relative_to(USERS)}")
    for e in errors:
        print(e, file=sys.stderr)
    if errors:
        sys.exit(1)
    print(f"docs/users : {len(pages('fr'))} pages par langue, {len(used)} images, liens valides")


def wiki(out):
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        sys.exit(f"{out} n'est pas vide")

    def rewrite(lang):
        def one(match):
            image, label, target = match.groups()
            if target.startswith(("https://", "#")):
                return match.group(0)
            file, hash_, anchor = target.partition("#")
            dest = (USERS / lang / file).resolve()
            if image:
                target = dest.relative_to(USERS).as_posix()
            elif dest.is_relative_to(USERS):
                # Le wiki est à plat : une page « langue-nom », sans extension.
                target = f"{dest.parent.name}-{dest.stem}{hash_}{anchor}"
            else:
                target = f"{BLOB}{dest.relative_to(ROOT).as_posix()}{hash_}{anchor}"
            return f"{image}[{label}]({target})"

        return one

    for lang in LANGS:
        for name in pages(lang):
            text = (USERS / lang / name).read_text(encoding="utf-8")
            (out / f"{lang}-{name}").write_text(LINK.sub(rewrite(lang), text), encoding="utf-8")
    shutil.copytree(USERS / "images", out / "images")
    (out / "Home.md").write_text(
        "# Gedeon\n\n"
        "- [Guide de l'utilisateur (français)](fr-index)\n"
        "- [User guide (English)](en-index)\n",
        encoding="utf-8",
    )
    (out / "_Sidebar.md").write_text(
        "[Français](fr-index) · [English](en-index)\n", encoding="utf-8"
    )
    (out / "_Footer.md").write_text(
        "Pages générées depuis "
        f"[docs/users]({BLOB.replace('/blob/', '/tree/')}docs/users) : les modifications faites ici sont écrasées. "
        "Generated pages: edits made here are overwritten.\n",
        encoding="utf-8",
    )


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["check"]:
            check()
        case ["wiki", folder]:
            wiki(Path(folder))
        case _:
            sys.exit(__doc__)
