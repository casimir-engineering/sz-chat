"""What Windows hands a program for a link it opens."""
import os
import pathlib
import subprocess
import sys
import time
import winreg

out = pathlib.Path("handed.txt").resolve()
write = pathlib.Path("handed-write.py").resolve()
write.write_text(f"import sys\nopen({str(out)!r}, 'a', encoding='utf-8').write(repr(sys.argv[1:]) + '\\n')\n")
with winreg.CreateKey(winreg.HKEY_CURRENT_USER, r"Software\Classes\sztry") as key:
    winreg.SetValue(key, None, winreg.REG_SZ, "URL:try")
    winreg.SetValueEx(key, "URL Protocol", 0, winreg.REG_SZ, "")
with winreg.CreateKey(winreg.HKEY_CURRENT_USER, r"Software\Classes\sztry\shell\open\command") as key:
    winreg.SetValue(key, None, winreg.REG_SZ, f'"{sys.executable}" "{write}" --open "%1"')
link = "sztry://connect?v=1&name=Other%20Example&at=https%3A%2F%2Fexample.com&key=a~b"
os.startfile(link)
time.sleep(4)
subprocess.run(["rundll32", "url.dll,FileProtocolHandler", link])
time.sleep(4)
print("RESULT given ", link, flush=True)
for line in out.read_text(encoding="utf-8").splitlines():
    print("RESULT handed", line, flush=True)
os._exit(0)
