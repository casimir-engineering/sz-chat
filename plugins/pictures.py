"""Small pictures for a message, a chat or a person, with what this computer has: Pillow if it is installed, else `sips` of macOS."""
import io
import os
from pathlib import Path
import subprocess
import tempfile

MOST = 178956970  # pixels, as in Pillow: a larger picture could take all memory


def _pillow(source, side, quality):
    from PIL import Image, ImageOps
    with Image.open(source) as picture:
        picture.draft('RGB', (side * 2, side * 2))
        picture = ImageOps.exif_transpose(picture)
        size = picture.size
        picture.thumbnail((side, side))
        if picture.mode != 'RGB':
            rgba = picture.convert('RGBA')
            picture = Image.new('RGB', rgba.size, 'white')
            picture.paste(rgba, mask=rgba.getchannel('A'))
        out = io.BytesIO()
        picture.save(out, 'JPEG', quality=quality)
    return out.getvalue(), size


def _sips(source, side, quality):
    with tempfile.TemporaryDirectory() as folder:
        about = subprocess.run(['/usr/bin/sips', '-g', 'pixelWidth', '-g', 'pixelHeight', str(source)], check=True, timeout=30,
                               capture_output=True, text=True).stdout.split()
        size = int(about[-3]), int(about[-1])
        if size[0] * size[1] > MOST:
            raise ValueError('Too large')
        out = Path(folder) / 'small.jpg'
        subprocess.run(['/usr/bin/sips', '-Z', str(side), '-s', 'format', 'jpeg', '-s', 'formatOptions', str(quality),
                        str(source), '--out', str(out)], check=True, timeout=30, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return out.read_bytes(), size


def small(source, limit, side=320):
    """(JPEG up to `limit` bytes, (width, height) of the original), or (None, None) when this computer cannot make one."""
    source = os.path.realpath(source)
    for width, quality in ((side, 60), (side, 35), (side * 2 // 3, 35), (side // 3, 35)):
        for make in (_pillow, _sips):
            try:
                data, size = make(source, width, quality)
                break
            except Exception:  # whatever is wrong with a picture, the message goes on without it
                continue
        else:
            return None, None
        if len(data) <= limit:
            return data, size
    return None, None
