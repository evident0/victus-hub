// The pinned readout: small numbers in a corner that stay while other apps are
// used. Nothing in it can be clicked. Its settings are shared with
// victus-hub-overlay.

import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {FrameCounter} from './fps.js';
import {OVERVIEW} from './sensors.js';
import * as Settings from './settings.js';
import {addAbove, removeAbove} from './widgets.js';

const SECONDS = 2;

export class Readout {
    constructor(settings, sampler) {
        this._sampler = sampler;
        // Not reactive, so clicks go to what is behind it.
        this._area = new St.Widget({layout_manager: new Clutter.BinLayout()});
        const grid = new Clutter.GridLayout();
        this._box = new St.Widget({style_class: 'victus-hub-readout', layout_manager: grid, x_expand: true, y_expand: true});
        this._area.add_child(this._box);
        this._rows = ['CPU', 'GPU', 'RAM', 'FPS'].map((name, row) => {
            const cells = ['name', 'temp', 'usage', 'power'].map((part, index) => {
                const cell = new St.Label({style_class: `victus-hub-readout-${part}`, y_align: Clutter.ActorAlign.CENTER});
                grid.attach(cell, index, row, 1, 1);
                return cell;
            });
            cells[0].text = name;
            return cells;
        });
        this._show(null);
        this._rows[3][2].text = '—';
        this.apply(settings);

        addAbove(this._area);
        this._placeId = global.display.connect('workareas-changed', () => this._place());
        this._place();
        this._sampler.set(this, OVERVIEW, SECONDS, sensors => this._show(sensors));
        this._frames = new FrameCounter();
        this._framesId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 1, () => {
            this._rows[3][2].text = `${this._frames.take() ?? '—'}`;
            return GLib.SOURCE_CONTINUE;
        });
    }

    destroy() {
        this._sampler.delete(this);
        GLib.source_remove(this._framesId);
        this._frames.destroy();
        global.display.disconnect(this._placeId);
        removeAbove(this._area);
        this._area.destroy();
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
        // Dashes are better than old numbers.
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
}
