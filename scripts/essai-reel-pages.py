# Pages fictives dégradées pour l'essai réel de la relecture par l'IA (V2.5).
# Aucune donnée réelle. À lancer dans l'image Gedeon (Pillow, polices, Tesseract), sans réseau :
#
#   mkdir -p /tmp/pages && docker run --rm --network none -v "$PWD/scripts/essai-reel-pages.py:/pages.py:ro" \
#     -v /tmp/pages:/out --user "$(id -u)" --entrypoint sh gedeon:e2e \
#     -c 'python3 /pages.py && cd /out && for p in page1 page2; do tesseract $p.jpg $p -l fra; done'
#
# Produit page1.jpg (ticket thermique pâli), page2.jpg (facture de travers, floue) et le texte
# lu par Tesseract (page1.txt, page2.txt), qui sert de « texte précédent ».
import random
from PIL import Image, ImageDraw, ImageFilter, ImageFont
random.seed(7)
mono = "/usr/share/fonts/opentype/urw-base35/NimbusMonoPS-Regular.otf"
sans = "/usr/share/fonts/opentype/urw-base35/NimbusSans-Regular.otf"

def page(lines, font, size, w, h, fg, bg):
    img = Image.new("L", (w, h), bg)
    d = ImageDraw.Draw(img)
    f = ImageFont.truetype(font, size)
    y = 60
    for l in lines:
        # Impression thermique inégale : certaines lignes plus pâles.
        d.text((50 + random.randint(-3, 3), y), l, fill=fg + random.randint(0, 50), font=f)
        y += int(size * 1.45)
    return img

ticket = [
    "   BOULANGERIE DU PONT FICTIF",
    "   Rue des Essais 12, 1000 Lausanne",
    "   TVA CHE-000.000.000",
    "",
    "Date 2026-10-05        Caisse 2",
    "--------------------------------",
    "Pain complet 500g          4.20",
    "Croissant x3               5.40",
    "Tarte aux pommes          12.90",
    "Tuyau d'arrosage 15m      24.50",
    "--------------------------------",
    "TOTAL CHF                 47.00",
    "Carte                     47.00",
    "Merci de votre visite",
]
a = page(ticket, mono, 30, 700, 900, 120, 225)
a = a.rotate(2.5, expand=True, fillcolor=225).filter(ImageFilter.GaussianBlur(1.6))
px = a.load()
for _ in range(60000):
    x, y = random.randrange(a.width), random.randrange(a.height)
    px[x, y] = random.choice((150, 245))
a = a.resize((a.width // 2, a.height // 2)).resize((1100, 1450))
a.save("/out/page1.jpg", quality=40)

facture = [
    "Electricite du Lac SA - Service clients",
    "Case postale 99, 1000 Lausanne",
    "",
    "FACTURE No 2026-48213",
    "Date de facture : 3 novembre 2026",
    "Periode : 01.08.2026 - 31.10.2026",
    "",
    "Consommation    812 kWh    0.2150   174.58",
    "Abonnement                             27.00",
    "Taxes                                  11.62",
    "Montant a payer CHF                   213.20",
    "Echeance : 3 decembre 2026",
]
b = page(facture, sans, 30, 1240, 1754, 40, 235)
b = b.rotate(-4, expand=True, fillcolor=235).filter(ImageFilter.GaussianBlur(1.2))
b = b.resize((b.width // 3, b.height // 3)).resize((1100, 1560))
b.save("/out/page2.jpg", quality=35)
