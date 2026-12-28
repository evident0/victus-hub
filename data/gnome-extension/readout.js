// The pinned readout: small numbers in a corner that stay while other apps are
// used. Nothing in it can be clicked. Its settings are shared with
// victus-hub-overlay.

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import * as Daemon from './daemon.js';
import * as Settings from './settings.js';

const SECONDS = 2;

/** A fullscreen window could otherwise go to the screen without the readout. */
function keepComposited(on) {
    // GNOME 48 moved these.
    if (global.compositor.disable_unredirect)
        on ? global.compositor.disable_unredirect() : global.compositor.enable_unredirect();
    else
        on ? Meta.disable_unredirect_for_display(global.display) : Meta.enable_unredirect_for_display(global.display);
}

export class Readout {
    constructor(settings) {
        this._cancellable = new Gio.Cancellable();
        this._sampling = false;
        // Not reactive, so clicks go to what is behind it.
        this._area = new St.Widget({layout_manager: new Clutter.BinLayout()});
        const grid = new Clutter.GridLayout();
        this._box = new St.Widget({style_class: 'victus-hub-readout', layout_manager: grid, x_expand: true, y_expand: true});
        this._area.add_child(this._box);
        this._rows = ['CPU', 'GPU', 'RAM'].map((name, row) => {
            const cells = ['name', 'temp', 'usage', 'power'].map((part, index) => {
                const cell = new St.Label({style_class: `victus-hub-readout-${part}`, y_align: Clutter.ActorAlign.CENTER});
                grid.attach(cell, index, row, 1, 1);
                return cell;
            });
            cells[0].text = name;
            return cells;
        });
        this._show(null);
        this.apply(settings);

        // On X11 the area would take clicks by itself. GNOME 51 has no X11
        // session, and no such parameter.
        const x11 = Meta.is_wayland_compositor?.() === false;
        Main.layoutManager.addTopChrome(this._area, x11 ? {affectsInputRegion: false} : {});
        this._placeId = global.display.connect('workareas-changed', () => this._place());
        this._place();
        keepComposited(true);
        this._sampleId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, SECONDS, () => {
            this._sample();
            return GLib.SOURCE_CONTINUE;
        });
        this._sample();
    }

    destroy() {
        this._cancellable.cancel();
        GLib.source_remove(this._sampleId);
        global.display.disconnect(this._placeId);
        keepComposited(false);
        Main.layoutManager.removeChrome(this._area);
        this._area.destroy();
        this._area = null;
    }

    apply({corner, background}) {
        const {START, END} = Clutter.ActorAlign;
        this._box.x_align = corner.endsWith('right') ? END : START;
        this._box.y_align = corner.startsWith('bottom') ? END : START;
        this._box.style = `background-color: rgba(22, 22, 22, ${background / 100});`;
    }

    /** Beside the top bar and docks, not under them. */
    _place() {
        const index = Main.layoutManager.primaryIndex;
        if (index < 0)
            return;
        const {x, y, width, height} = Main.layoutManager.getWorkAreaForMonitor(index);
        this._area.set_position(x, y);
        this._area.set_size(width, height);
    }

    _show(sensors) {
        Settings.readoutTexts(sensors).forEach((texts, row) => {
            texts.forEach((text, index) => {
                this._rows[row][index + 1].text = text;
            });
        });
        [sensors?.cpu_temp_c, sensors?.gpu_temp_c].forEach((temp, row) => {
            if (temp > 95)
                this._rows[row][1].add_style_class_name('victus-hub-hot');
            else
                this._rows[row][1].remove_style_class_name('victus-hub-hot');
        });
    }

    async _sample() {
        if (this._sampling)
            return;
        this._sampling = true;
        let sensors = null;
        try {
            sensors = await Daemon.readSensors(this._cancellable);
        } catch {
            // Dashes are better than old numbers.
        }
        this._sampling = false;
        if (this._area)
            this._show(sensors);
    }
}
