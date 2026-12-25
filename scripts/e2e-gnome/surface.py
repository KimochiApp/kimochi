#!/usr/bin/python3
"""The annotation surface without the app: surface.py <sourceId> <the game's log>.
A transparent full-monitor window like Kimochi's overlay, leased to the extension with `Surface`
as ui/gnome-overlay.js does. Checks that every request succeeds and the surface stays up, then
changes its input region under a pointer that doesn't move and checks where real clicks land.
Prints a line per check; exits 1 when one fails."""
import json, os, sys, threading, time, traceback
import cairo, dbus, gi
gi.require_version('Gdk', '3.0'); gi.require_version('Gtk', '3.0')
from gi.repository import Gdk, GLib, Gtk
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from input import Input

source, game_log = sys.argv[1:3]
IFACE = 'dev.kimochi.GnomeOverlay'
bus = dbus.SessionBus()
shell = dbus.Interface(bus.get_object(IFACE, '/dev/kimochi/GnomeOverlay'), IFACE)
call = lambda method, **data: json.loads(getattr(shell, method)(json.dumps(data)) or 'null')

window = Gtk.Window(title='Kimochi · overlay', decorated=False, accept_focus=False)
window.set_visual(window.get_screen().get_rgba_visual())
window.set_app_paintable(True)
window.connect('draw', lambda _, cr: (cr.set_operator(cairo.OPERATOR_CLEAR), cr.paint(), False)[-1])
taken = [0]
window.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
window.connect('button-press-event', lambda *_: taken.__setitem__(0, taken[0] + 1))


def on_gtk(f):
    done = threading.Event()
    GLib.idle_add(lambda: (f(), done.set(), False)[-1])
    done.wait(5)


def take_input(everywhere):
    size = window.get_allocation()
    area = cairo.RectangleInt(0, 0, *((size.width, size.height) if everywhere else (0, 0)))
    window.input_shape_combine_region(cairo.Region(area))
    # GTK commits the region with a paint. A corner, away from the pointer: Clutter picks again by
    # itself where something redraws, and the point is the change it doesn't notice.
    window.queue_draw_area(0, size.height - 1, 1, 1)


game_clicks = lambda: open(game_log).read().count('\nclick ')
failed = False


def check(what, ok, detail=''):
    global failed
    failed |= not ok
    print('ok  ' if ok else 'FAIL', what, detail if not ok else '', flush=True)


def run():
    time.sleep(0.5)  # until the window is mapped, as the app's is long before its first text
    bounds = call('Track', operation='bind', sourceId=source)['bounds']
    x, y = bounds['x'] + bounds['width'] / 2, bounds['y'] + bounds['height'] / 3
    word = {'x': bounds['x'] + 40, 'y': bounds['y'] + 60, 'width': 200, 'height': 50, 'text': '今日'}
    errors, hidden = [], [0]

    def refresh():
        # The app publishes both once a second.
        try:
            shell.Present(json.dumps({'sourceKind': 'window', 'sourceId': source, 'referenceBounds': bounds, 'words': [word]}))
            call('Surface', operation='open', sourceKind='window', sourceId=source)
        except dbus.DBusException as e:
            errors.append(e.get_dbus_message())

    def settle(seconds=0.5):
        refresh()
        for _ in range(int(seconds / 0.1)):
            time.sleep(0.1)
            surface = json.loads(shell.Status())['surface']
            hidden[0] += not (surface and surface['mapped'] and surface['visible'])

    refresh()
    time.sleep(1)
    settle(2)
    check('the surface opens, and stays up', not errors and not hidden[0], f'{errors[:1]} hidden in {hidden[0]} samples')

    pointer = Input(bus)
    pointer.move(x, y)

    def click(what, everywhere, to_surface):
        on_gtk(lambda: take_input(everywhere))
        settle()
        before = taken[0], game_clicks()
        pointer.click()
        time.sleep(0.3)
        got = taken[0] - before[0], game_clicks() - before[1]
        check(what, (got[0] > 0, got[1] > 0) == (to_surface, not to_surface), f'surface got {got[0]}, game {got[1]}')

    click('a click goes through to the game', False, False)
    click('the surface takes a click once it asks for input, the pointer still', True, True)
    click('the game gets clicks back when the surface lets go, the pointer still', False, False)
    check('no request failed', not errors, errors[:1])
    call('Surface', operation='close')
    shell.Clear()


def main():
    global failed
    try:
        run()
    except Exception:
        failed = True
        traceback.print_exc()
    GLib.idle_add(Gtk.main_quit)


# Not maximized, nor left for Mutter to maximize: it keeps no maximized window above the others.
screen = window.get_screen()
window.set_size_request(screen.get_width(), screen.get_height())
window.set_resizable(False)
window.show_all()
take_input(False)
threading.Thread(target=main, daemon=True).start()
Gtk.main()
sys.exit(failed)
