"""Converts resources/app-icon.png into resources/app.ico.

The PNG is 512x512 RGBA; the ICO holds 256, 48, 32 and 16 pixel images. Each
image is a plain 32-bit bottom-up DIB (BITMAPINFOHEADER + BGRA rows) followed by
a 1-bit AND mask, which is what Windows' resource compiler requires; without the
mask rc.exe rejects the file with "old DIB".

Run with: python scripts/make_icon.py
"""

from PIL import Image
import struct

PNG = "resources/app-icon.png"
ICO = "resources/app.ico"
SIZES = [256, 48, 32, 16]

im = Image.open(PNG).convert("RGBA")
X, Y = im.size
pixels = im.load()


def dib(width, height):
    row_bytes = (width * 4 + 3) & ~3
    xor_bytes = row_bytes * height
    mask_row = ((width + 31) // 32) * 4
    mask_bytes = mask_row * height

    out = bytearray()
    out += struct.pack(
        "<IiiHHIIiiII",
        40,              # biSize
        width,           # biWidth
        height * 2,      # biHeight: XOR image + AND mask
        1,               # biPlanes
        32,              # biBitCount
        0,               # biCompression: BI_RGB
        xor_bytes,       # biSizeImage
        0,               # biXPelsPerMeter
        0,               # biYPelsPerMeter
        0,               # biClrUsed
        0,               # biClrImportant
    )

    # Bottom-up BGRA rows.
    for y in range(height - 1, -1, -1):
        sy = min(int(y * Y / height + 0.5), Y - 1)
        line = bytearray()
        for x in range(width):
            sx = min(int(x * X / width + 0.5), X - 1)
            r, g, b, a = pixels[sx, sy]
            line += struct.pack("BBBB", b, g, r, a)
        line += bytes(row_bytes - width * 4)
        out += line

    # AND mask: 0 means "use the alpha channel".
    out += bytes(mask_bytes)
    return bytes(out)


images = [(size, dib(size, size)) for size in SIZES]

file = bytearray()
file += struct.pack("<HHH", 0, 1, len(images))  # reserved, type = ICO, count

cursor = 6 + len(images) * 16
for size, blob in images:
    file += struct.pack(
        "<BBBBHHII",
        0 if size >= 256 else size,
        0 if size >= 256 else size,
        0,               # colours in the palette
        0,               # reserved
        1,               # planes
        32,              # bits per pixel
        len(blob),
        cursor,
    )
    cursor += len(blob)

for _, blob in images:
    file += blob

with open(ICO, "wb") as handle:
    handle.write(file)

print(f"wrote {len(file)} bytes -> {ICO}")
