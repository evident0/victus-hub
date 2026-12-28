// Counts the frames that the focused window gives to GNOME. Xwayland passes on
// no more than the monitor shows, so an X11 game never counts higher than that.

import GLib from 'gi://GLib';

export class FrameCounter {
    constructor() {
        this._actor = null;
        global.display.connectObject('notify::focus-window', () => this._follow(), this);
        this._follow();
    }

    destroy() {
        global.display.disconnectObject(this);
        this._actor?.disconnectObject(this);
        this._actor = null;
    }

    _follow() {
        this._actor?.disconnectObject(this);
        this._actor = global.display.focus_window?.get_compositor_private() ?? null;
        this._actor?.connectObject(
            'damaged', () => this._frames++,
            'destroy', () => (this._actor = null), this);
        this._restart();
    }

    _restart() {
        this._frames = 0;
        this._since = GLib.get_monotonic_time();
    }

    /** Frames per second since the last call, or null if there were none. */
    take() {
        const seconds = (GLib.get_monotonic_time() - this._since) / 1e6;
        const fps = seconds > 0 ? Math.round(this._frames / seconds) : 0;
        if (this._actor)
            this._restart();
        else
            this._follow();
        return fps > 0 ? fps : null;
    }
}
