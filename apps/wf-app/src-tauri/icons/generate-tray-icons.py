#!/usr/bin/env python3
"""Génère les pastilles de la zone de notification (`tray-*.png`).

Les quatre icônes ne diffèrent que par leur couleur : les garder générées
depuis une définition unique évite qu'elles divergent en taille ou en
anticrénelage au fil des retouches.

Correspondance état → couleur (cf. `src/tray.rs`) :
    préparation    bleu   — le moteur charge : la dictée n'est pas possible
    repos          vert   — prêt, rien en cours
    enregistrement rouge  — le micro capte
    transcription  orange — le moteur travaille

Le bleu est la seule couleur qui ne dise pas « disponible » (vert) ni
« en train de traiter ta voix » (rouge/orange) : elle est réservée à ce qui
précède toute dictée possible.

Usage : python3 generate-tray-icons.py
"""

from pathlib import Path

from PIL import Image, ImageDraw

# Teintes Tailwind (500), déjà la famille de couleurs du reste de l'app.
COLORS = {
    "preparing": (0x3B, 0x82, 0xF6),  # blue-500
    "idle": (0x22, 0xC5, 0x5E),  # green-500
    "recording": (0xEF, 0x44, 0x44),  # red-500
    "transcribing": (0xF5, 0x9E, 0x0B),  # amber-500
}

SIZE = 64
DIAMETER = 53  # laisse ~5px de marge : les environnements de bureau
# rognent ou ajoutent leur propre padding autour de l'icône.
SUPERSAMPLE = 8  # tracé agrandi puis réduit : bords lisses sans dépendre
# de la qualité d'anticrénelage de PIL.


def draw_dot(color: tuple[int, int, int]) -> Image.Image:
    big = SIZE * SUPERSAMPLE
    image = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    radius = DIAMETER * SUPERSAMPLE / 2
    center = big / 2
    ImageDraw.Draw(image).ellipse(
        [center - radius, center - radius, center + radius, center + radius],
        fill=(*color, 255),
    )
    return image.resize((SIZE, SIZE), Image.LANCZOS)


def main() -> None:
    out_dir = Path(__file__).parent
    for name, color in COLORS.items():
        path = out_dir / f"tray-{name}.png"
        draw_dot(color).save(path, optimize=True)
        print(f"écrit {path.name} #{color[0]:02X}{color[1]:02X}{color[2]:02X}")


if __name__ == "__main__":
    main()
