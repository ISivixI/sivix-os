"""Renders the Sivix Settings app icon (slate tile, white gear) to assets/sivixsettings.ico."""
import math
from PIL import Image, ImageDraw, ImageFilter

N = 1024


def lerp(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))


def vgrad(size, top, bottom):
    img = Image.new("RGBA", size)
    px = img.load()
    for y in range(size[1]):
        c = lerp(top, bottom, y / max(1, size[1] - 1))
        for x in range(size[0]):
            px[x, y] = (*c, 255)
    return img


def render():
    img = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    m = Image.new("L", (N, N), 0)
    ImageDraw.Draw(m).rounded_rectangle((0, 0, N - 1, N - 1), int(N * 0.24), fill=255)
    img.paste(vgrad((N, N), (0x7a, 0x7a, 0x88), (0x3a, 0x3a, 0x46)), (0, 0), m)
    hl = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    ImageDraw.Draw(hl).rounded_rectangle((8, 8, N - 9, N // 2), int(N * 0.24), fill=(255, 255, 255, 40))
    img = Image.alpha_composite(img, hl.filter(ImageFilter.GaussianBlur(18)))
    cx = cy = N / 2
    gear = Image.new("L", (N, N), 0)
    g = ImageDraw.Draw(gear)
    teeth, r_out, r_in = 8, N * 0.33, N * 0.265
    for k in range(teeth):
        a = 2 * math.pi * k / teeth
        pts = []
        for da, rr in ((-0.20, r_in), (-0.13, r_out), (0.13, r_out), (0.20, r_in)):
            pts.append((cx + rr * math.cos(a + da), cy + rr * math.sin(a + da)))
        g.polygon(pts, fill=255)
    g.ellipse((cx - r_in, cy - r_in, cx + r_in, cy + r_in), fill=255)
    g.ellipse((cx - N * 0.12, cy - N * 0.12, cx + N * 0.12, cy + N * 0.12), fill=0)
    shadow = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    shadow.paste((10, 10, 20, 120), (0, 14), gear)
    img = Image.alpha_composite(img, shadow.filter(ImageFilter.GaussianBlur(20)))
    white = Image.new("RGBA", (N, N), (255, 255, 255, 255))
    img.paste(white, (0, 0), gear)
    return img


def main():
    big = render()
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    big.save("assets/sivixsettings.ico", sizes=[(s, s) for s in sizes])
    big.resize((256, 256), Image.LANCZOS).save("assets/sivixsettings-256.png")
    print("wrote assets/sivixsettings.ico")


main()
