from PIL import Image
from pathlib import Path

src = Path(r"C:\Users\103298\.cursor\projects\c-Work-BotFlow\assets")
outs = [
    Path(r"c:\Work\BotFlow\crates\desktop\assets\brand"),
    Path(r"c:\Work\BotFlow\branding"),
]

mapping = {
    "otto1890-flow-wordmark-dark.jpg": "wordmark-dark.png",
    "otto1890-flow-wordmark-light.jpg": "wordmark-light.png",
    "otto1890-flow-stacked-dark.jpg": "stacked-dark.png",
    "otto1890-flow-stacked-light.jpg": "stacked-light.png",
    "otto1890-flow-app-icon-dark.jpg": "app-icon-dark.png",
    "otto1890-flow-app-icon-light.jpg": "app-icon-light.png",
    "otto1890-flow-menu-icon-dark.jpg": "menu-icon-dark.png",
    "otto1890-flow-menu-icon-light.jpg": "menu-icon-light.png",
}

uploads = {
    "otto1890logo-695dd26b-dc9d-4b5f-b1bd-9d4e6ac1c43a.webp": "source-wordmark.webp",
    "Logo-dark-21cd7cda-6cee-4816-9648-a717d42f5438.png": "source-flow-mark-dark.png",
    "logo-light-a07a4a2c-a847-4dd4-aa65-8edc0fe3505b.png": "source-emblem.png",
}

for d in outs:
    d.mkdir(parents=True, exist_ok=True)

for src_name, out_name in mapping.items():
    p = src / src_name
    if not p.exists():
        print("missing", p)
        continue
    im = Image.open(p).convert("RGBA")
    for d in outs:
        dest = d / out_name
        im.save(dest, "PNG", optimize=True)
        print("wrote", dest, im.size)

for src_name, out_name in uploads.items():
    p = src / src_name
    if p.exists():
        (Path(r"c:\Work\BotFlow\branding") / out_name).write_bytes(p.read_bytes())
        print("copied source", out_name)

app = Path(r"c:\Work\BotFlow\crates\desktop\assets\brand\app-icon-dark.png")
im = Image.open(app).convert("RGBA")
sizes = [(256, 256), (128, 128), (64, 64), (48, 48), (32, 32), (16, 16)]
icons = [im.resize(s, Image.Resampling.LANCZOS) for s in sizes]
ico = Path(r"c:\Work\BotFlow\crates\desktop\assets\icon.ico")
icons[0].save(ico, format="ICO", sizes=[(i.width, i.height) for i in icons])
print("ico", ico)
im.resize((512, 512), Image.Resampling.LANCZOS).save(
    r"c:\Work\BotFlow\crates\desktop\assets\icon.png"
)
print("icon.png ok")
