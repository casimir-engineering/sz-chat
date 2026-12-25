"""Whether Windows itself can say Chinese names as pinyin (its ICU), and whether its Chinese order gives their first letter."""

import ctypes
import sys
from ctypes import byref, c_int32, c_void_p, c_wchar_p, create_unicode_buffer

NAMES = ["张伟", "李娜", "王芳", "欧阳修", "曾国藩", "单田芳", "重庆", "长城", "陳大文", "Élodie", "Ångström", "Жанна", "佐藤", "김민수", "阿姨", "123"]
print(sys.getwindowsversion())
for dll in ("icu.dll", "icuin.dll"):
    try:
        icu = ctypes.WinDLL(dll)
    except OSError as error:
        print("RESULT", dll, "missing", error)
        continue
    for rule in ("Han-Latin", "Han-Latin/Names", "Any-Latin; Latin-ASCII", "Han-Latin/Names; Any-Latin; Latin-ASCII"):
        status = c_int32(0)
        icu.utrans_openU.restype = c_void_p
        made = icu.utrans_openU(c_wchar_p(rule), -1, 0, None, 0, None, byref(status))
        if status.value > 0 or not made:
            print("RESULT", dll, rule, "status", status.value)
            continue
        said = []
        for name in NAMES:
            text = create_unicode_buffer(name, 200)
            size, limit, status = c_int32(len(name)), c_int32(len(name)), c_int32(0)
            icu.utrans_transUChars(c_void_p(made), text, byref(size), 200, 0, byref(limit), byref(status))
            said.append(text[:size.value] if status.value <= 0 else f"!{status.value}")
        print("RESULT", dll, rule, ascii(said))
        icu.utrans_close(c_void_p(made))

kernel = ctypes.WinDLL("kernel32")
EDGES = "阿八嚓哒妸发旮哈讥咔垃痳拏噢妑七呥扨它穵夕丫帀"
LETTERS = "ABCDEFGHJKLMNOPQRSTWXYZ"


def after(a, b):
    return kernel.CompareStringEx("zh-CN", 0, a, len(a), b, len(b), None, None, None)


for name in NAMES:
    first = [l for e, l in zip(EDGES, LETTERS) if after(name[0], e) >= 2]
    print("RESULT order", ascii(name), first[-1] if first else "-")
print("RESULT edges in order:", all(after(a, b) == 1 for a, b in zip(EDGES, EDGES[1:])))
