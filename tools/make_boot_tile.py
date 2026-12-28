"""Makes the ink of the boot tile for the second boot stage, which has no font.

usage: python make_boot_tile.py <1080p screenshot of the boot screen> <tile.bin>
The tile must be fully hot in the screenshot and no electron may cover it."""
import sys
from PIL import Image

HOT = (0xE4, 0x61, 0x1C)
S, X, Y = 108, 960 - 54, 464 - 54
im = Image.open(sys.argv[1]).convert("RGB")
ink = [max(0, min(15, round((im.getpixel((X + x, Y + y))[2] - HOT[2]) * 15 / (255 - HOT[2])))) for y in range(S) for x in range(S)]
open(sys.argv[2], "wb").write(bytes(ink[i] | ink[i + 1] << 4 for i in range(0, S * S, 2)))
