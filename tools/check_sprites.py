from PIL import Image
import os

d = r"C:\WoS_AI\pi-agent\assets\frames"
names = ["idle", "blink", "tilt_l", "tilt_r", "squash"]
imgs = [Image.open(os.path.join(d, n + ".png")).convert("RGB") for n in names]
w = sum(i.width for i in imgs) + 20 * (len(imgs) - 1)
h = max(i.height for i in imgs)
sheet = Image.new("RGB", (w, h), (40, 40, 40))
x = 0
for i in imgs:
    sheet.paste(i, (x, h - i.height))
    x += i.width + 20
sheet.save(os.path.join(d, "contact_sheet.png"))
print("sheet", sheet.size)

im = imgs[0].load()
W, H = imgs[0].size
exact = 0
near = 0
for y in range(H):
    for x in range(W):
        r, g, b = im[x, y]
        if (r, g, b) == (255, 0, 255):
            exact += 1
        elif r > 200 and b > 200 and g < 60:
            near += 1
print("exact magenta:", exact, " near-magenta halo:", near)
