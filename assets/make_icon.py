import sys
from PIL import Image, ImageDraw, ImageFont
font_path, out_ico, out_png = sys.argv[1:4]
RED = (224, 27, 36, 255)   # GNOME/Adwaita red (#e01b24)

def render(size):
    ss = 4                                    # supersample for smooth edges
    S = size * ss
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    pad = round(S * 0.04) if size >= 32 else 0
    d.rounded_rectangle([pad, pad, S - 1 - pad, S - 1 - pad], radius=round(S * 0.22), fill=RED)
    f = ImageFont.truetype(font_path, round(S * 0.70))
    try:
        f.set_variation_by_axes([32, 800])    # opsz, wght (fvar order)
    except Exception:
        pass
    box = d.textbbox((0, 0), "S", font=f)
    w, h = box[2] - box[0], box[3] - box[1]
    d.text(((S - w) / 2 - box[0], (S - h) / 2 - box[1]), "S", font=f, fill=(255, 255, 255, 255))
    return img.resize((size, size), Image.LANCZOS)

sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
imgs = [render(s) for s in sizes]
imgs[-1].save(out_ico, sizes=[(s, s) for s in sizes], append_images=imgs[:-1])
render(512).save(out_png)
