"""Small pictures for a message, a chat or a person, with what this computer has: Pillow if it is installed, else `sips` of macOS."""
import io
import os
from pathlib import Path
import subprocess
import tempfile

PREVIEW = 65536   # bytes: the largest small picture there is, that of a chat or a person
MOST = 178956970  # pixels, as in Pillow: a larger picture could take all memory


def _pillow(source, side, quality, clear):
    from PIL import Image, ImageOps
    with Image.open(source) as picture:
        picture.draft('RGB', (side * 2, side * 2))
        picture = ImageOps.exif_transpose(picture)
        size = picture.size
        picture.thumbnail((side, side))
        out = io.BytesIO()
        if clear:
            picture.convert('RGBA').save(out, 'WEBP', quality=quality)
            return out.getvalue(), size
        if picture.mode != 'RGB':
            rgba = picture.convert('RGBA')
            picture = Image.new('RGB', rgba.size, 'white')
            picture.paste(rgba, mask=rgba.getchannel('A'))
        picture.save(out, 'JPEG', quality=quality)
    return out.getvalue(), size


def _pillow_clear(source):
    from PIL import Image
    with Image.open(source) as picture:
        if picture.mode in ('RGB', 'L', 'CMYK', 'YCbCr') and 'transparency' not in picture.info:
            return False
        picture.thumbnail((64, 64))
        return picture.convert('RGBA').getchannel('A').getextrema()[0] < 255


def _about(source):
    """((width, height), whether each pixel says how clear it is)"""
    said = subprocess.run(['/usr/bin/sips', '-g', 'pixelWidth', '-g', 'pixelHeight', '-g', 'hasAlpha', str(source)], check=True, timeout=30,
                          capture_output=True, text=True).stdout
    about = dict(line.split(': ', 1) for line in said.splitlines() if line.startswith('  '))
    size = int(about['  pixelWidth']), int(about['  pixelHeight'])
    if size[0] * size[1] > MOST:
        raise ValueError('Too large')
    return size, about.get('  hasAlpha') == 'yes'


def _made(source, side, *how):
    with tempfile.TemporaryDirectory() as folder:
        out = Path(folder) / 'small'
        subprocess.run(['/usr/bin/sips', '-Z', str(side), '-s', 'format', *how, str(source), '--out', str(out)], check=True, timeout=30,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return out.read_bytes()


def _sips(source, side, quality, clear):
    size, _ = _about(source)
    return _made(source, side, *(('png',) if clear else ('jpeg', '-s', 'formatOptions', str(quality)))), size


def _sips_clear(source):
    if not _about(source)[1]:
        return False
    data = _made(source, 64, 'bmp')  # four bytes for each pixel, the last says how clear it is
    return data[28] == 32 and min(data[int.from_bytes(data[10:14], 'little') + 3::4]) < 255


def _either(first, second, *args):
    for make in (first, second):
        try:
            return make(*args)
        except Exception:  # whatever is wrong with a picture, the message goes on without it
            continue


def small(source, limit, side=320):
    """(picture up to `limit` bytes, (width, height) of the original), or (None, None) when this computer cannot make one.
    A picture one can see through, as most stickers are, stays so if it is for SZ Chat (up to PREVIEW, `side` 320 or more):
    WebP, or PNG without Pillow. All else becomes a JPEG."""
    source = os.path.realpath(source)
    ways = [(width, quality, False) for width, quality in ((side, 60), (side, 35), (side * 2 // 3, 35), (side // 3, 35))]
    # What a connector sends to its app counts on a JPEG: a photo, which is larger, or the tiny picture that goes with a file.
    if limit <= PREVIEW and side >= 320 and _either(_pillow_clear, _sips_clear, source):
        ways[:0] = [(width, quality, True) for width, quality in
                    ((side, 60), (side, 35), (side * 2 // 3, 35), (side // 2, 35), (side // 3, 35), (side // 5, 35))]
    for way in ways:
        data, size = _either(_pillow, _sips, source, *way) or (None, None)
        if data is None and not way[2]:
            break
        if data and len(data) <= limit:
            return data, size
    return None, None
