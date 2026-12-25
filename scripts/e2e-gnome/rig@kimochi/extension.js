// Test rig only (session.sh installs it): what a headless session lacks for pointer tests.
import GLib from 'gi://GLib'
import { Extension } from 'resource:///org/gnome/shell/extensions/extension.js'
import * as Main from 'resource:///org/gnome/shell/ui/main.js'

export default class Rig extends Extension {
  enable() {
    this._showPointer()
    // Until the startup animation ends, an invisible cover takes every click, and the overview it
    // opens hides every window. Closing the overview any sooner can leave the cover up for good.
    const started = () => {
      Main.overview.hide()
      GLib.file_set_contents(`${GLib.getenv('RIG')}/started`, '')
    }
    if (Main.layoutManager._startingUp) this._startup = Main.layoutManager.connect('startup-complete', started)
    else started()
  }

  // Without a mouse, GNOME 49 and later hide the pointer, and a hidden one hovers over nothing:
  // windows get no pointer events (on 51, none at all from a RemoteDesktop pointer).
  _showPointer() {
    this._tracker = global.backend.get_cursor_tracker?.()
    if (!this._tracker?.uninhibit_cursor_visibility) return
    const show = () => {
      if (!this._tracker.get_pointer_visible()) this._tracker.uninhibit_cursor_visibility()
    }
    this._visibility = this._tracker.connect('visibility-changed', show)
    show()
  }

  disable() {
    if (this._visibility) this._tracker.disconnect(this._visibility)
    if (this._startup) Main.layoutManager.disconnect(this._startup)
    this._visibility = this._startup = this._tracker = null
  }
}
