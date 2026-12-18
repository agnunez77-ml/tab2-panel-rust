"""Convierte Roboto (Apache 2.0) e iconos propios en mapas de opacidad.

Escribe arte/arte.bin (un byte de opacidad por pixel) y src/arte.rs (tablas).
Uso: python arte/generar.py
"""
import math
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).parent
blob = bytearray()
out = ["//! Generado por arte/generar.py. No editar a mano.", "use crate::draw::{Font, Glyph, Icon};", ""]

ALL = "".join(chr(c) for c in range(32, 127)) + "ÁÉÍÓÚÑÜáéíóúñü°·¿¡"
FONTS = [
    ("CLOCK", "Light", 106, "0123456789:-"),
    ("BIG", "Light", 58, "0123456789-.,°C "),
    ("T30", "Regular", 30, ALL),
    ("T22", "Regular", 22, ALL),
    ("B21", "Bold", 21, ALL),
    ("T18", "Regular", 18, ALL),
    ("B18", "Bold", 18, ALL),
    ("T15", "Regular", 15, ALL),
]


def add(img):
    off = len(blob)
    blob.extend(img.tobytes())
    return off


for name, face, size, chars in FONTS:
    f = ImageFont.truetype(str(HERE / f"Roboto-{face}.ttf"), size)
    rows = []
    for ch in sorted(set(chars)):
        x0, y0, x1, y1 = f.getbbox(ch, anchor="ls")
        w, h = max(x1 - x0, 0), max(y1 - y0, 0)
        off = 0
        if w and h:
            im = Image.new("L", (w, h), 0)
            ImageDraw.Draw(im).text((-x0, -y0), ch, 255, font=f, anchor="ls")
            off = add(im)
        rows.append(f"    Glyph {{ c: {ord(ch)}, off: {off}, w: {w}, h: {h}, dx: {x0}, dy: {y0}, adv: {round(f.getlength(ch) * 64)} }},")
    out += [f"pub static {name}: Font = Font {{ size: {size}, g: &[", *rows, "] };"]

SS = 8  # sobremuestreo


class Pen:
    """Dibuja en una grilla de 24x24 con trazo redondeado."""

    def __init__(self, size, stroke):
        self.k = size * SS / 24
        self.im = Image.new("L", (size * SS, size * SS), 0)
        self.d = ImageDraw.Draw(self.im)
        self.s = stroke

    def dot(self, x, y, r, v=255):
        k = self.k
        self.d.ellipse([(x - r) * k, (y - r) * k, (x + r) * k, (y + r) * k], fill=v)

    def line(self, *pts, s=None, v=255):
        s = s or self.s
        for (ax, ay), (bx, by) in zip(pts, pts[1:]):
            n = max(int(math.hypot(bx - ax, by - ay) * 12), 1)
            for i in range(n + 1):
                self.dot(ax + (bx - ax) * i / n, ay + (by - ay) * i / n, s / 2, v)

    def arc(self, x, y, r, a, b, s=None, v=255):
        """Grados, 0 a la derecha, sentido horario."""
        n = max(int(abs(b - a) / 2), 2)
        self.line(*[(x + r * math.cos(math.radians(a + (b - a) * i / n)), y + r * math.sin(math.radians(a + (b - a) * i / n))) for i in range(n + 1)], s=s, v=v)

    def ring(self, x, y, r):
        self.arc(x, y, r, 0, 360)

    def poly(self, *pts, v=255):
        self.d.polygon([(x * self.k, y * self.k) for x, y in pts], fill=v)


def bulb(p):
    p.arc(12, 9.5, 6, 130, 410)
    p.line((8.1, 14.1), (9, 16.6), (15, 16.6), (15.9, 14.1))
    p.line((10, 20), (14, 20))


def flood(p):
    p.line((5, 4), (14, 4), (14, 13), (5, 13), (5, 4))
    p.line((9.5, 13), (9.5, 20))
    p.line((6, 20), (13, 20))
    p.line((17.5, 5), (20.5, 3.6))
    p.line((17.5, 8.5), (21, 8.5))
    p.line((17.5, 12), (20.5, 13.4))


def garage(p):
    p.line((3.5, 20), (3.5, 9.5), (12, 4), (20.5, 9.5), (20.5, 20))
    p.line((7.5, 20), (7.5, 12), (16.5, 12), (16.5, 20))
    p.line((7.5, 16), (16.5, 16))


def waves(p):
    for y in (8, 13, 18):
        p.line(*[(3 + i * 0.5, y + 1.5 * math.sin(i * 0.5 * math.pi / 4.5)) for i in range(37)])


def sun(p, x=12, y=12, r=4.2, a=6.8, b=9):
    p.ring(x, y, r)
    for i in range(8):
        c, s = math.cos(i * math.pi / 4), math.sin(i * math.pi / 4)
        p.line((x + a * c, y + a * s), (x + b * c, y + b * s))


def heater(p):
    sun(p, 12, 7.5, 2.8, 4.9, 6)
    for x in (6.5, 12, 17.5):
        p.line(*[(x + 0.9 * math.sin(i * math.pi / 5), 15.8 + i * 0.55) for i in range(11)])


def auto(p):
    p.arc(12, 12, 8, 200, 340)
    p.arc(12, 12, 8, 20, 160)
    p.line((20.2, 4.8), (19.6, 9.3), (15.2, 8.6))
    p.line((3.8, 19.2), (4.4, 14.7), (8.8, 15.4))


def pump(p):
    p.ring(10.5, 12.5, 6)
    p.line((10.5, 6.5), (20.5, 6.5), (20.5, 10.5))
    p.line((6.5, 20.5), (14.5, 20.5))
    for i in range(3):
        a = math.radians(i * 120 - 90)
        p.line((10.5, 12.5), (10.5 + 3 * math.cos(a), 12.5 + 3 * math.sin(a)))


def valve(p):
    p.line((8, 4), (16, 4))
    p.line((12, 4), (12, 9))
    p.line((3, 9.5), (3, 18.5), (12, 14), (3, 9.5))
    p.line((21, 9.5), (21, 18.5), (12, 14), (21, 9.5))


def sprout(p):
    p.line((12, 20.5), (12, 11))
    p.arc(5.5, 11.5, 6.5, -80, 0)
    p.arc(12, 5.1, 6.5, 90, 176)
    p.arc(18.5, 8.5, 6.5, 180, 262)
    p.arc(12, 2, 6.5, 0, 90)
    p.line((7.5, 20.5), (16.5, 20.5))


CLOUD = [(8, 14, 4.2), (13, 11.2, 5.4), (17.6, 14.6, 3.6)]


def cloud(p, dy=0):
    for grow, v in ((p.s / 2, 255), (-p.s / 2, 0)):
        for x, y, r in CLOUD:
            p.dot(x, y + dy, r + grow, v)
        p.d.rectangle([8 * p.k, (13 + dy) * p.k, 17.6 * p.k, (18.2 + dy + grow) * p.k], fill=v)


def moon(p):
    p.dot(12, 12, 8.4 + p.s / 2)
    p.dot(12, 12, 8.4 - p.s / 2, 0)
    cut = 7.2
    p.dot(16.6, 8, cut, 0)
    # Borde interior, solo dentro del disco.
    for i in range(360):
        a = math.radians(i)
        x, y = 16.6 + cut * math.cos(a), 8 + cut * math.sin(a)
        if math.hypot(x - 12, y - 12) <= 8.4:
            p.dot(x, y, p.s / 2)


def drops(p):
    for x in (8, 12.5, 17):
        p.line((x, 18.8), (x - 1.3, 22))


def bolt(p):
    p.poly((13.6, 2.5), (5.5, 13.6), (11, 13.6), (10, 21.5), (18.5, 10), (12.8, 10))


def fog(p):
    for y, a, b in ((7, 6, 18), (11, 3.5, 20.5), (15, 5, 19), (19, 8, 16)):
        p.line((a, y), (b, y))


def wind(p):
    p.line((3, 9.5), (14, 9.5))
    p.arc(14, 6.7, 2.8, 90, -150)
    p.line((3, 13.5), (18, 13.5))
    p.arc(18, 10.9, 2.6, 90, -120)
    p.line((5, 17.5), (12.5, 17.5))
    p.arc(12.5, 19.6, 2.1, -90, 120)


def wifi(p):
    for r in (4.6, 8.6, 12.6):
        p.arc(12, 18.5, r, 226, 314)
    p.dot(12, 18.5, 1.5)


def leave(p):
    p.line((12, 3.5), (12, 11.5))
    p.arc(12, 12.8, 7.6, -52, 232)


def drop(p):
    p.line((12, 3.5), (7.3, 10.6))
    p.line((12, 3.5), (16.7, 10.6))
    p.arc(12, 13.8, 5.7, -34, 214)


def partly_sun(p):
    sun(p, 8.5, 8.5, 3.6, 5.6, 7.4)
    for grow in (p.s * 2.0,):  # hueco para que la nube quede delante
        for x, y, r in CLOUD:
            p.dot(x + 1.5, y + 2, r + grow, 0)
        p.d.rectangle([5 * p.k, 15 * p.k, 19 * p.k, 24 * p.k], fill=0)


def partly_cloud(p):
    global CLOUD
    old, CLOUD = CLOUD, [(x + 1.5, y, r) for x, y, r in CLOUD]
    for grow, v in ((p.s / 2, 255), (-p.s / 2, 0)):
        for x, y, r in CLOUD:
            p.dot(x, y + 2, r + grow, v)
        p.d.rectangle([9.5 * p.k, 15 * p.k, 19.1 * p.k, (20.2 + grow) * p.k], fill=v)
    CLOUD = old


ICONS = [(22, 2.0, [bulb, flood, garage, waves, heater, auto, pump, valve, sprout]), (30, 1.9, [leave, drop]),
         (24, 2.1, [wifi]), (18, 2.2, [bolt]),
         (92, 1.25, [sun, moon, cloud, drops, fog, wind, partly_sun, partly_cloud])]
for size, stroke, group in ICONS:
    for f in group:
        p = Pen(size, stroke)
        f(p)
        off = add(p.im.resize((size, size), Image.BOX))
        out.append(f"pub static {f.__name__.upper()}: Icon = Icon {{ off: {off}, n: {size} }};")
# Rayo grande para tormenta.
p = Pen(40, 1.5)
bolt(p)
out.append(f"pub static STORM: Icon = Icon {{ off: {add(p.im.resize((40, 40), Image.BOX))}, n: 40 }};")
# Brillo: sol con rayos largos y sol chico.
for name, args in (("BRIGHT", (12, 12, 4.0, 7.0, 9.8)), ("DIM", (12, 12, 3.0, 5.4, 6.8))):
    p = Pen(30, 1.9)
    sun(p, *args)
    out.append(f"pub static {name}: Icon = Icon {{ off: {add(p.im.resize((30, 30), Image.BOX))}, n: 30 }};")

(HERE / "arte.bin").write_bytes(blob)
(HERE.parent / "src" / "arte.rs").write_text("\n".join(out) + "\n", encoding="utf-8")
print(len(blob), "bytes")
