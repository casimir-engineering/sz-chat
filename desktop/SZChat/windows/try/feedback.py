"""The picture that would go with a feedback message. Nothing is sent."""

import time

from pywinauto import keyboard

from screen import click, shot

click("feedback")
time.sleep(1.5)
shot("feedback")
keyboard.send_keys("{ESC}")
