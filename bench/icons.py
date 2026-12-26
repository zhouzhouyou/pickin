"""Create a reproducible APK fixture with transparent, multi-density icons."""
import argparse
import struct
import zipfile
import zlib


def chunk(tag, data):
    return (struct.pack(">I", len(data)) + tag + data
            + struct.pack(">I", zlib.crc32(tag + data)))


def icon(index, size, badge):
    color = bytes((index * 71 % 256, index * 109 % 256, index * 31 % 256, 255))
    data = bytearray()
    for row in range(size):
        data.append(0)
        y = (row + .5) / size - .5
        for col in range(size):
            x = (col + .5) / size - .5
            radius = x*x + y*y
            visible = (
                .065 < radius < .16,
                abs(x) < .1 or abs(y) < .1,
                abs(x) + abs(y) < .45,
                abs(abs(x) - abs(y)) < .10,
                abs(x) < .34 and -.08 < y < .34 or abs(x) < y + .43 and y <= -.08,
                abs(x) < .38 and (abs(y) < .06 or abs(abs(y) - .28) < .06),
            )[index % 6]
            if badge and (x-.33)**2 + (y+.33)**2 < .015:
                data.extend(b"\xff\x20\x20\xff")
            else:
                data.extend(color if visible else bytes(4))
    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(data)) + chunk(b"IEND", b""))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("output")
    parser.add_argument("--count", type=int, default=48)
    args = parser.parse_args()
    with zipfile.ZipFile(args.output, "w") as archive:
        for i in range(args.count):
            for size, badge in [(32, False), (64, False), (32, True)]:
                name = f"r/{size}/{i}{'_badge' if badge else ''}.png"
                archive.writestr(zipfile.ZipInfo(name), icon(i, size, badge))
