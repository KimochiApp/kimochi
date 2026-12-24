#!/usr/bin/python3
"""Pointer and keyboard input for the headless session, through org.gnome.Mutter.RemoteDesktop:
  input.py [move X Y | click | press | release | keydown KEYVAL | keyup KEYVAL | sleep MS]...
X and Y are desktop points. Keep the pointer out of the top left corner: the hot corner opens the
overview, which hides every window. KEYVAL is an X keysym (Shift 0xffe1). The session, and with
it anything held, ends with the command. surface.py imports `Input`."""
import sys, time
import dbus

BUTTON_LEFT = 0x110


class Input:
    def __init__(self, bus=None):
        bus = bus or dbus.SessionBus()
        at = lambda name, path, iface: dbus.Interface(bus.get_object(name, path), iface)
        rd, sc = 'org.gnome.Mutter.RemoteDesktop', 'org.gnome.Mutter.ScreenCast'
        self.session = at(rd, at(rd, '/org/gnome/Mutter/RemoteDesktop', rd).CreateSession(), f'{rd}.Session')
        remote = dbus.Interface(self.session, 'org.freedesktop.DBus.Properties').Get(f'{rd}.Session', 'SessionId')
        # Absolute motion is relative to a stream: the first monitor's.
        cast = at(sc, at(sc, '/org/gnome/Mutter/ScreenCast', sc).CreateSession({'remote-desktop-session-id': remote}), f'{sc}.Session')
        self.stream = cast.RecordMonitor('Meta-0', {})
        self.session.Start()
        time.sleep(0.3)

    def move(self, x, y):
        # Two steps: a pointer that is already there would send no motion.
        for dx in (3, 0):
            self.session.NotifyPointerMotionAbsolute(self.stream, float(x + dx), float(y))
            time.sleep(0.05)

    def button(self, down):
        self.session.NotifyPointerButton(BUTTON_LEFT, down)

    def click(self):
        # Held long enough for the extension's 20 ms pointer samples to see it.
        self.button(True)
        time.sleep(0.12)
        self.button(False)
        time.sleep(0.05)

    def key(self, keyval, down):
        self.session.NotifyKeyboardKeysym(dbus.UInt32(keyval), down)


if __name__ == '__main__':
    pointer, args = Input(), sys.argv[1:]
    while args:
        step = args.pop(0)
        if step == 'move':
            pointer.move(float(args.pop(0)), float(args.pop(0)))
        elif step == 'click':
            pointer.click()
        elif step in ('press', 'release'):
            pointer.button(step == 'press')
        elif step in ('keydown', 'keyup'):
            pointer.key(int(args.pop(0), 0), step == 'keydown')
        elif step == 'sleep':
            time.sleep(float(args.pop(0)) / 1000)
        else:
            sys.exit(f'unknown step {step}')
