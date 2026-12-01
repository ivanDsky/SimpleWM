#!/usr/bin/env python3
"""Render packaging/macos/icon-1024.png (needs Pillow). Run: python3 scripts/make-icon.py"""
import os
from PIL import Image, ImageChops, ImageDraw, ImageFilter

S = 4  # supersampling
N = 1024
W = N * S
out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "packaging", "macos", "icon-1024.png")


def rrect_mask(box, radius):
    m = Image.new("L", (W, W), 0)
    ImageDraw.Draw(m).rounded_rectangle([v * S for v in box], radius=radius * S, fill=255)
    return m


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


canvas = Image.new("RGBA", (W, W), (0, 0, 0, 0))

# macOS-style icon plate: 824px rounded square centred in the 1024 canvas
pad = 100
plate = (pad, pad, N - pad, N - pad)
plate_mask = rrect_mask(plate, 185)

# drop shadow
shadow = Image.new("RGBA", (W, W), (0, 0, 0, 0))
shadow.paste((0, 0, 0, 120), (0, 12 * S), plate_mask)
shadow = shadow.filter(ImageFilter.GaussianBlur(14 * S))
canvas = Image.alpha_composite(canvas, shadow)

# dark vertical gradient
grad = Image.new("RGB", (1, W))
top, bot = (44, 48, 62), (14, 16, 24)
for y in range(W):
    grad.putpixel((0, y), lerp(top, bot, y / (W - 1)))
grad = grad.resize((W, W)).convert("RGBA")
plate_img = Image.new("RGBA", (W, W), (0, 0, 0, 0))
plate_img.paste(grad, (0, 0), plate_mask)
canvas = Image.alpha_composite(canvas, plate_img)

# slots 1/4 · 1/2 · 1/4
inner = 160
gap = 28
x0, x1 = pad + inner, N - pad - inner
y0, y1 = pad + inner, N - pad - inner
total = x1 - x0 - 2 * gap
w_side = total / 4
w_mid = total / 2
r = 34
xs = [
    (x0, x0 + w_side),
    (x0 + w_side + gap, x0 + w_side + gap + w_mid),
    (x1 - w_side, x1),
]
accent = (10, 132, 255)
white = (235, 240, 250)

layer = Image.new("RGBA", (W, W), (0, 0, 0, 0))
d = ImageDraw.Draw(layer)
stroke = 14
for i, (a, b) in enumerate(xs):
    box = [a * S, y0 * S, b * S, y1 * S]
    if i == 1:
        # glow
        glow = Image.new("RGBA", (W, W), (0, 0, 0, 0))
        ImageDraw.Draw(glow).rounded_rectangle(box, radius=r * S, fill=accent + (150,))
        glow = glow.filter(ImageFilter.GaussianBlur(30 * S))
        canvas = Image.alpha_composite(canvas, glow)
        # filled gradient middle slot
        mg = Image.new("RGB", (1, W))
        for y in range(W):
            t = min(max((y - y0 * S) / ((y1 - y0) * S), 0), 1)
            mg.putpixel((0, y), lerp((64, 168, 255), (10, 110, 240), t))
        mg = mg.resize((W, W)).convert("RGBA")
        mm = Image.new("L", (W, W), 0)
        ImageDraw.Draw(mm).rounded_rectangle(box, radius=r * S, fill=255)
        mid = Image.new("RGBA", (W, W), (0, 0, 0, 0))
        mid.paste(mg, (0, 0), mm)
        layer = Image.alpha_composite(layer, mid)
        d = ImageDraw.Draw(layer)
    else:
        d.rounded_rectangle(box, radius=r * S, outline=white + (235,), width=stroke * S)

canvas = Image.alpha_composite(canvas, layer)

# subtle top highlight on the plate edge
hl = Image.new("RGBA", (W, W), (0, 0, 0, 0))
ImageDraw.Draw(hl).rounded_rectangle([v * S for v in plate], radius=185 * S, outline=(255, 255, 255, 40), width=3 * S)
hl = Image.composite(hl, Image.new("RGBA", (W, W), (0, 0, 0, 0)), plate_mask)
canvas = Image.alpha_composite(canvas, hl)

canvas = canvas.resize((N, N), Image.LANCZOS)
os.makedirs(os.path.dirname(out), exist_ok=True)
canvas.save(out)
print("wrote", os.path.normpath(out))

# Windows: the plate without the macOS margin, at the sizes Explorer and the
# notification area ask for.
ico = os.path.join(os.path.dirname(out), "..", "windows", "simplewm.ico")
os.makedirs(os.path.dirname(ico), exist_ok=True)
canvas.crop((pad - 8, pad - 8, N - pad + 8, N - pad + 8)).save(
    ico, sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (256, 256)]
)
print("wrote", os.path.normpath(ico))
