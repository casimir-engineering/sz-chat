"""The raw data of a QR code in a picture of the screen, as a phone's camera hands it over before it becomes text."""

from qrcode import QRCode, base, util


def raw(image):
    """(text, data bytes) of the one upright code in the picture, which has nothing else that is dark."""
    grey = image.convert("L")
    left, top, right, bottom = grey.point(lambda v: 255 if v < 100 else 0).getbbox()
    run = next(x for x in range(left, right) if grey.getpixel((x, top)) >= 100) - left  # The upper edge of the corner sign: seven squares.
    n = round((right - left) * 7 / run)
    side = (right - left) / n
    dark = [[grey.getpixel((int(left + (c + 0.5) * side), int(top + (r + 0.5) * side))) < 100 for c in range(n)] for r in range(n)]
    bits = 0
    for i in range(15):
        row = i if i < 6 else i + 1 if i < 8 else n - 15 + i
        bits |= dark[row][8] << i
    data = (bits ^ 0x5412) >> 10
    level, mask = data >> 3, data & 7
    plan = QRCode(version=(n - 17) // 4, error_correction=level)
    plan.modules_count = n
    plan.modules = [[None] * n for _ in range(n)]
    for place in ((0, 0), (n - 7, 0), (0, n - 7)):
        plan.setup_position_probe_pattern(*place)
    plan.setup_position_adjust_pattern()
    plan.setup_timing_pattern()
    plan.setup_type_info(True, mask)
    if plan.version >= 7:
        plan.setup_type_number(True)
    turned, stream, up = util.mask_func(mask), [], True
    for col in range(n - 1, 0, -2):
        col -= col <= 6
        for row in (range(n - 1, -1, -1) if up else range(n)):
            for c in (col, col - 1):
                if plan.modules[row][c] is None:
                    stream.append(dark[row][c] ^ turned(row, c))
        up = not up
    words = [int("".join("01"[b] for b in stream[i:i + 8]), 2) for i in range(0, len(stream) // 8 * 8, 8)]
    sizes = [block.data_count for block in base.rs_blocks(plan.version, level)]
    blocks, at = [[] for _ in sizes], 0
    for i in range(max(sizes)):
        for block, size in zip(blocks, sizes):
            if i < size:
                block.append(words[at])
                at += 1
    found = bytes(b for block in blocks for b in block)
    line, text, at = "".join(f"{b:08b}" for b in found), b"", 0
    while line[at:at + 4] == "0100":  # Pieces of plain bytes, up to the end mark.
        wide = 8 if plan.version < 10 else 16
        size = int(line[at + 4:at + 4 + wide], 2)
        at += 4 + wide
        text += bytes(int(line[at + 8 * i:at + 8 * i + 8], 2) for i in range(size))
        at += 8 * size
    return text.decode("utf-8", "replace"), found, (plan.version, level, mask)
