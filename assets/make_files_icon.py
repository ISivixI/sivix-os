"""Renders the Sivix Files app icon (red tile, white folder) to assets/sivixfiles.ico."""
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


def rounded_mask(size, box, r):
    m = Image.new("L", size, 0)
    ImageDraw.Draw(m).rounded_rectangle(box, r, fill=255)
    return m


def render():
    img = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    # Tile
    tile = vgrad((N, N), (0xF2, 0x43, 0x4C), (0xC9, 0x14, 0x1D))
    img.paste(tile, (0, 0), rounded_mask((N, N), (0, 0, N - 1, N - 1), int(N * 0.24)))
    # Soft top highlight
    hl = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    ImageDraw.Draw(hl).rounded_rectangle((8, 8, N - 9, N // 2), int(N * 0.24), fill=(255, 255, 255, 46))
    hl = hl.filter(ImageFilter.GaussianBlur(18))
    img = Image.alpha_composite(img, hl)
    # Folder (same proportions as the A2 design)
    fw = N * 0.60
    fx, fy = (N - fw) / 2, N * 0.30
    r = fw * 0.09
    shadow = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle(
        (fx, fy + fw * 0.17 + 16, fx + fw, fy + fw * 0.8 + 16), r, fill=(90, 0, 8, 120)
    )
    img = Image.alpha_composite(img, shadow.filter(ImageFilter.GaussianBlur(22)))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((fx, fy, fx + fw * 0.42, fy + fw * 0.30), r, fill=(255, 208, 211, 255))
    body_box = (fx, fy + fw * 0.11, fx + fw, fy + fw * 0.8)
    body = vgrad((N, N), (255, 255, 255), (255, 227, 228))
    img.paste(body, (0, 0), rounded_mask((N, N), tuple(int(v) for v in body_box), int(r)))
    return img


def main():
    big = render()
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    big.resize((256, 256), Image.LANCZOS).save("assets/sivixfiles-256.png")
    big.save("assets/sivixfiles.ico", sizes=[(s, s) for s in sizes])
    print("wrote assets/sivixfiles.ico")


main()
