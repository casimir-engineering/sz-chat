"""QR codes for a short text: byte mode, medium error correction (ISO 18004)."""

# Versions 1 to 25: error correction codewords per block, and blocks.
ECC = (10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28, 28, 28)
BLOCKS = (1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21)


def _raw_bits(version):
    bits = (16 * version + 128) * version + 64
    if version >= 2:
        count = version // 7 + 2
        bits -= (25 * count - 10) * count - 55
        if version >= 7:
            bits -= 36
    return bits


def _times(x, y):
    z = 0
    for i in range(7, -1, -1):
        z = (z << 1) ^ ((z >> 7) * 0x11D)
        z ^= ((y >> i) & 1) * x
    return z


def _remainder(data, degree):
    divisor = [0] * (degree - 1) + [1]
    root = 1
    for _ in range(degree):
        for j in range(degree):
            divisor[j] = _times(divisor[j], root)
            if j + 1 < degree:
                divisor[j] ^= divisor[j + 1]
        root = _times(root, 2)
    rest = [0] * degree
    for byte in data:
        factor = byte ^ rest.pop(0)
        rest.append(0)
        rest = [r ^ _times(d, factor) for r, d in zip(rest, divisor)]
    return rest


def _codewords(data):
    for version in range(1, 26):
        total = _raw_bits(version) // 8
        capacity = total - ECC[version - 1] * BLOCKS[version - 1]
        length_bits = 8 if version < 10 else 16
        if 4 + length_bits + 8 * len(data) <= 8 * capacity:
            break
    else:
        raise ValueError("Text too long for a QR code")
    bits = "0100" + format(len(data), f"0{length_bits}b") + "".join(format(b, "08b") for b in data)
    bits += "0" * min(4, 8 * capacity - len(bits))
    bits += "0" * (-len(bits) % 8)
    words = [int(bits[i:i + 8], 2) for i in range(0, len(bits), 8)]
    words += [(0xEC, 0x11)[i % 2] for i in range(capacity - len(words))]
    count, degree = BLOCKS[version - 1], ECC[version - 1]
    short, size = count - total % count, total // count - degree
    blocks, at = [], 0
    for i in range(count):
        block = words[at:at + size + (i >= short)]
        at += len(block)
        blocks.append((block, _remainder(block, degree)))
    result = [b[i] for i in range(size + 1) for b, _ in blocks if i < len(b)]
    return version, result + [e[i] for i in range(degree) for _, e in blocks]


def _penalty(m):
    n, score = len(m), 0
    for lines in (m, list(zip(*m))):
        for line in lines:
            text = "".join("1" if c else "0" for c in line)
            run = 1
            for a, b in zip(text, text[1:] + "x"):
                if a == b:
                    run += 1
                else:
                    score += run - 2 if run >= 5 else 0
                    run = 1
            for i in range(n - 10):
                score += 40 * (text[i:i + 11] in ("10111010000", "00001011101"))
    for y in range(n - 1):
        for x in range(n - 1):
            score += 3 * (m[y][x] == m[y][x + 1] == m[y + 1][x] == m[y + 1][x + 1])
    return score + 10 * int(abs(sum(map(sum, m)) * 20 / (n * n) - 10))


def matrix(text):
    """Rows of booleans, True is dark, without the quiet zone."""
    version, words = _codewords(text.encode())
    n = 17 + 4 * version
    m = [[False] * n for _ in range(n)]
    fixed = [[False] * n for _ in range(n)]

    def put(x, y, dark):
        m[y][x], fixed[y][x] = bool(dark), True

    for i in range(n):
        put(6, i, i % 2 == 0)
        put(i, 6, i % 2 == 0)
    for cx, cy in ((3, 3), (n - 4, 3), (3, n - 4)):
        for dy in range(-4, 5):
            for dx in range(-4, 5):
                if 0 <= cx + dx < n and 0 <= cy + dy < n:
                    put(cx + dx, cy + dy, max(abs(dx), abs(dy)) not in (2, 4))
    if version > 1:
        count = version // 7 + 2
        step = (version * 8 + count * 3 + 5) // (count * 4 - 4) * 2
        centers = [6] + [n - 7 - i * step for i in range(count - 2, -1, -1)]
        corners = ((6, 6), (6, n - 7), (n - 7, 6))
        for cx in centers:
            for cy in centers:
                if (cx, cy) not in corners:
                    for dy in range(-2, 3):
                        for dx in range(-2, 3):
                            put(cx + dx, cy + dy, max(abs(dx), abs(dy)) != 1)
    if version >= 7:
        rest = version
        for _ in range(12):
            rest = (rest << 1) ^ ((rest >> 11) * 0x1F25)
        for i in range(18):
            bit, a, b = (version << 12 | rest) >> i & 1, n - 11 + i % 3, i // 3
            put(a, b, bit)
            put(b, a, bit)

    def mark(mask):
        rest = mask  # medium level is 00
        for _ in range(10):
            rest = (rest << 1) ^ ((rest >> 9) * 0x537)
        bits = (mask << 10 | rest) ^ 0x5412
        for i in range(15):
            bit = bits >> i & 1
            put(8, i if i < 6 else i + 1 if i < 8 else n - 15 + i, bit)
            put(n - 1 - i if i < 8 else 7 if i == 8 else 14 - i, 8, bit)
        put(8, n - 8, True)

    mark(0)
    path = []
    right = n - 1
    while right > 0:
        right -= right == 6
        upward = (right + 1) & 2 == 0
        for i in range(n):
            y = n - 1 - i if upward else i
            path += [(x, y) for x in (right, right - 1) if not fixed[y][x]]
        right -= 2
    for i, (x, y) in enumerate(path[:8 * len(words)]):
        m[y][x] = bool(words[i >> 3] >> (7 - (i & 7)) & 1)
    masks = (lambda x, y: (x + y) % 2, lambda x, y: y % 2, lambda x, y: x % 3, lambda x, y: (x + y) % 3,
             lambda x, y: (x // 3 + y // 2) % 2, lambda x, y: x * y % 2 + x * y % 3,
             lambda x, y: (x * y % 2 + x * y % 3) % 2, lambda x, y: ((x + y) % 2 + x * y % 3) % 2)

    def flip(mask):
        for x, y in path:
            m[y][x] ^= masks[mask](x, y) == 0

    best = None
    for mask in range(8):
        mark(mask)
        flip(mask)
        score = _penalty(m)
        if best is None or score < best[0]:
            best = score, mask
        flip(mask)
    mark(best[1])
    flip(best[1])
    return m


def svg(text):
    m = matrix(text)
    n = len(m) + 8
    path = "".join(f"M{x + 4} {y + 4}h1v1h-1z" for y, row in enumerate(m) for x, dark in enumerate(row) if dark)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {n} {n}" shape-rendering="crispEdges">'
            f'<rect width="{n}" height="{n}" fill="#fff"/><path d="{path}" fill="#000"/></svg>')


def terminal(text):
    """Half blocks in explicit black on white, so a dark terminal shows it right."""
    m = matrix(text)
    blank = [[False] * (len(m) + 8)] * 4
    rows = blank + [[False] * 4 + row + [False] * 4 for row in m] + blank
    rows += [[False] * len(rows[0])] * (len(rows) % 2)
    lines = []
    for top, bottom in zip(rows[::2], rows[1::2]):
        lines.append("\x1b[30;107m" + "".join(" ▄▀█"[2 * a + b] for a, b in zip(top, bottom)) + "\x1b[0m")
    return "\n".join(lines)
