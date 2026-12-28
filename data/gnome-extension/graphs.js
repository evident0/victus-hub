// The window with sensor graphs. It belongs to the overlay, and stays on the
// screen after the overlay closes if it is pinned.

import Cairo from 'cairo';
import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {SENSORS} from './sensors.js';
import * as Settings from './settings.js';
import {addAbove, checkBox, column, label, removeAbove, sideBox} from './widgets.js';

const SAMPLES = 500;
const LEAST_WIDTH = 260;
const LEAST_HEIGHT = 40;
/** Between two graphs, in milliseconds. At least one picture of a 60 Hz monitor. */
const APART = 17;

const scale = () => St.ThemeContext.get_for_stage(global.stage).scale_factor;
const clamp = (value, least, most) => Math.max(least, Math.min(value, Math.max(least, most)));

/** Same drawing as `sensor_chart` in Victus Hub. */
function drawChart(cr, width, height, samples, max, color, unit, hover) {
    const rgb = color.map(part => part / 255);
    const xFor = index => index / (samples.length - 1) * width;
    const yFor = value => height - clamp(value / max, 0, 1) * height;

    cr.setSourceRGB(0.125, 0.125, 0.125);
    cr.rectangle(0, 0, width, height);
    cr.fill();
    cr.setLineWidth(1);
    for (const part of [0, 0.2, 0.4, 0.6, 0.8, 1]) {
        const shade = part === 0 || part === 1 ? 0.267 : 0.227;
        cr.setSourceRGB(shade, shade, shade);
        cr.moveTo(0, part * height);
        cr.lineTo(width, part * height);
        cr.stroke();
    }

    const known = [...samples.keys()].filter(index => samples[index] !== null);
    if (known.length < 2)
        return;
    // All lines are level or upright, so they are sharp without smoothing, and
    // are drawn in less than half the time.
    cr.setAntialias(Cairo.Antialias.NONE);
    const steps = () => {
        cr.moveTo(xFor(known[0]), yFor(samples[known[0]]));
        for (let i = 1; i < known.length; i++) {
            // A flat part is one line.
            if (samples[known[i]] === samples[known[i - 1]] && i < known.length - 1)
                continue;
            cr.lineTo(xFor(known[i]), yFor(samples[known[i - 1]]));
            cr.lineTo(xFor(known[i]), yFor(samples[known[i]]));
        }
    };
    steps();
    cr.lineTo(xFor(known.at(-1)), height);
    cr.lineTo(xFor(known[0]), height);
    cr.closePath();
    cr.setSourceRGBA(...rgb, 0.5);
    cr.fill();
    steps();
    cr.setSourceRGB(...rgb);
    cr.setLineWidth(2);
    cr.stroke();

    cr.setAntialias(Cairo.Antialias.DEFAULT);
    const at = hover === null ? undefined : known.findLast(index => index <= hover);
    if (at === undefined || hover > known.at(-1))
        return;
    const text = `${samples[at].toFixed(1)} ${unit}`;
    cr.selectFontFace('sans-serif', 0, 0);
    cr.setFontSize(11);
    const boxWidth = cr.textExtents(text).width + 14;
    let x = xFor(hover) + 12;
    if (x + boxWidth > width)
        x = xFor(hover) - boxWidth - 4;
    const y = clamp(yFor(samples[at]) - 28, 4, height - 26);
    cr.setSourceRGB(0.188, 0.188, 0.188);
    cr.rectangle(x, y, boxWidth, 22);
    cr.fillPreserve();
    cr.setSourceRGB(...rgb);
    cr.setLineWidth(1);
    cr.stroke();
    cr.setSourceRGB(1, 1, 1);
    cr.moveTo(x + 7, y + 15);
    cr.showText(text);
}

class Graph {
    constructor(sensor, height) {
        this.sensor = sensor;
        this._samples = new Array(SAMPLES).fill(null);
        this._max = sensor.max;
        this._hover = null;
        // The finished picture, or null when something in it changed.
        this._picture = null;
        this.actor = column({style_class: 'victus-hub-graph'});
        const head = new St.BoxLayout({style_class: 'victus-hub-graph-head'});
        head.add_child(label(sensor.name, 'victus-hub-graph-name'));
        this._value = label('—', 'victus-hub-graph-value');
        head.add_child(this._value);
        this.actor.add_child(head);

        const body = new St.BoxLayout();
        this._area = new St.DrawingArea({x_expand: true, height});
        this._area.connect('repaint', () => this._draw());
        this._area.connect('motion-event', (area, event) => {
            const [, x] = area.transform_stage_point(...event.get_coords());
            this._setHover(clamp(Math.round(x / area.width * (SAMPLES - 1)), 0, SAMPLES - 1));
            return Clutter.EVENT_PROPAGATE;
        });
        this._area.connect('leave-event', () => {
            this._setHover(null);
            return Clutter.EVENT_PROPAGATE;
        });
        body.add_child(this._area);
        const range = column({style_class: 'victus-hub-graph-range', x_expand: false});
        this._most = label(`${sensor.max}`, 'victus-hub-graph-name', {y_expand: true, y_align: Clutter.ActorAlign.START});
        range.add_child(this._most);
        range.add_child(label('0', 'victus-hub-graph-name', {y_align: Clutter.ActorAlign.END}));
        body.add_child(range);
        this.actor.add_child(body);
    }

    /** GNOME also asks for this when only the style around it changed. */
    _draw() {
        const cr = this._area.get_context();
        const [width, height] = this._area.get_surface_size();
        if (this._picture?.getWidth() !== width || this._picture?.getHeight() !== height)
            this._picture = this._paint(width, height);
        cr.setSourceSurface(this._picture, 0, 0);
        cr.paint();
        cr.$dispose();
    }

    _paint(width, height) {
        const picture = new Cairo.ImageSurface(Cairo.Format.ARGB32, width, height);
        const cr = new Cairo.Context(picture);
        const factor = scale();
        cr.scale(factor, factor);
        const {color, unit} = this.sensor;
        drawChart(cr, width / factor, height / factor, this._samples, this._max, color, unit, this._hover);
        cr.$dispose();
        return picture;
    }

    _changed() {
        this._picture = null;
        this._area.queue_repaint();
    }

    setHeight(height) {
        this._area.height = height;
    }

    setInteractive(on) {
        this._area.reactive = on;
        this._setHover(null);
    }

    _setHover(index) {
        if (this._hover === index)
            return;
        this._hover = index;
        this._changed();
    }

    push(sensors) {
        this._samples.shift();
        this._samples.push(sensors ? this.sensor.value(sensors) : null);
    }

    show(sensors) {
        if (this.sensor.key === 'ram-usage' && sensors?.ram_total_gb && this._max !== sensors.ram_total_gb) {
            this._max = sensors.ram_total_gb;
            this._most.text = `${Math.round(this._max)}`;
        }
        this._value.text = sensors ? this.sensor.text(sensors) : '—';
        this._changed();
    }
}

/** Call `move` with the distance while an actor is dragged, and then `done`. */
function onDrag(actor, begin, move, done) {
    let from = null;
    let grab = null;
    const end = () => {
        grab?.dismiss();
        grab = null;
        from = null;
    };
    actor.connect('button-press-event', (_actor, event) => {
        if (event.get_button() !== Clutter.BUTTON_PRIMARY || grab)
            return Clutter.EVENT_PROPAGATE;
        from = event.get_coords();
        grab = global.stage.grab(actor);
        begin();
        return Clutter.EVENT_STOP;
    });
    actor.connect('motion-event', (_actor, event) => {
        if (!grab)
            return Clutter.EVENT_PROPAGATE;
        const [x, y] = event.get_coords();
        move((x - from[0]) / scale(), (y - from[1]) / scale());
        return Clutter.EVENT_STOP;
    });
    actor.connect('button-release-event', () => {
        if (!grab)
            return Clutter.EVENT_PROPAGATE;
        end();
        done();
        return Clutter.EVENT_STOP;
    });
    // The overlay can be closed with a key in the middle of a drag.
    actor.connect('notify::mapped', end);
    actor.connect('destroy', end);
}

export class Graphs {
    constructor(sampler) {
        this._sampler = sampler;
        this._settings = Settings.loadGraphs();
        this._graphs = new Map();
        this._window = null;
        this._above = null;
        this._layer = null;
        this._drawId = 0;
        this._monitor = Main.layoutManager.primaryMonitor;
        this._monitorsId = Main.layoutManager.connect('monitors-changed', () => this._monitorsChanged());
        if (this._settings.pinned) {
            this._build();
            this._showAbove();
        }
    }

    destroy() {
        Main.layoutManager.disconnect(this._monitorsId);
        this._close();
    }

    get chosen() {
        return this._settings.sensors;
    }

    /** The overlay opened. `layer` covers its monitor. */
    enter(layer, monitor, changed) {
        this._layer = layer;
        this._monitor = monitor;
        this._changed = changed;
        if (!this._window) {
            if (this._settings.shown)
                this.open();
            return;
        }
        this._hideAbove();
        // Before it is shown, as GNOME would style it a second time.
        this._setInteractive(true);
        layer.add_child(this._window);
        this._fit();
    }

    /**
     * The overlay is closing, and takes the window with it unless it is pinned.
     * Both come back together.
     */
    leave() {
        const stay = this._window && this._settings.pinned;
        const title = this._window ? this._title.height : 0;
        if (this._window)
            this._layer.remove_child(this._window);
        this._layer = null;
        this._changed = null;
        if (!stay) {
            this._close();
        } else if (Main.layoutManager.monitors.includes(this._monitor)) {
            this._setInteractive(false);
            this._addAbove(title);
        } else {
            this._monitor = Main.layoutManager.primaryMonitor;
            this._showAbove();
        }
    }

    open() {
        if (this._window || !this._layer)
            return;
        this._build();
        if (!this._window)
            return;
        this._layer.add_child(this._window);
        this._setInteractive(true);
        this._fit();
        if (!this._settings.shown) {
            this._settings.shown = true;
            this._save();
        }
    }

    choose(key, on) {
        const sensors = SENSORS.map(sensor => sensor.key).filter(name => name === key ? on : this.chosen.includes(name));
        this._settings.sensors = sensors;
        if (sensors.length === 0) {
            this._settings.shown = false;
            this._settings.pinned = false;
            this._close();
        } else if (this._window) {
            this._syncGraphs();
            this._setInteractive(true);
            this._fit();
        } else {
            this.open();
        }
        this._save();
    }

    contains(actor) {
        return this._window?.contains(actor) ?? false;
    }

    _build() {
        if (this.chosen.length === 0)
            return;
        this._window = column({style_class: 'victus-hub-graphs', reactive: true, x_expand: false});
        this._title = new St.BoxLayout({style_class: 'victus-hub-graphs-title'});
        // Beside the buttons, which would not get their clicks inside it.
        const handle = label('Graphs', 'victus-hub-title', {x_expand: true, reactive: true});
        this._title.add_child(handle);
        this._pin = new St.Button({label: 'Pin', style_class: 'victus-hub-small', can_focus: true});
        this._pin.connect('clicked', () => {
            this._settings.pinned = !this._settings.pinned;
            this._markPin();
            this._save();
        });
        this._title.add_child(this._pin);
        const close = new St.Button({label: '✕', accessible_name: 'Close graphs', style_class: 'victus-hub-small', can_focus: true});
        close.connect('clicked', () => {
            this._settings.shown = false;
            this._settings.pinned = false;
            this._close();
            this._save();
            this._changed?.('');
        });
        this._title.add_child(close);
        this._window.add_child(this._title);
        this._rows = column();
        this._window.add_child(this._rows);
        this._foot = new St.BoxLayout({x_expand: true});
        this._foot.add_child(label('Drag the title to move', 'victus-hub-graph-name', {x_expand: true}));
        this._grip = label('◢', 'victus-hub-grip', {reactive: true});
        this._foot.add_child(this._grip);
        this._window.add_child(this._foot);

        let start;
        const begin = () => (start = {...this._settings, height: this._height});
        onDrag(handle, begin, (x, y) => {
            this._settings.x = start.x + x;
            this._settings.y = start.y + y;
            this._fit();
            this._keepPlace();
        }, () => this._save());
        onDrag(this._grip, begin, (x, y) => {
            const count = this._graphs.size;
            this._settings.width = clamp(start.width + x, LEAST_WIDTH, this._monitor.width / scale() - this._settings.x);
            const most = (this._monitor.height / scale() - this._settings.y - this._extra) / count;
            this._settings.height = clamp(start.height + y / count, LEAST_HEIGHT, most);
            this._fit();
        }, () => this._save());

        this._height = this._settings.height;
        this._markPin();
        this._syncGraphs();
    }

    _markPin() {
        this._pin.label = this._settings.pinned ? 'Pinned' : 'Pin';
        if (this._settings.pinned)
            this._pin.add_style_pseudo_class('checked');
        else
            this._pin.remove_style_pseudo_class('checked');
    }

    /** One graph for each chosen sensor. Those already there keep their past. */
    _syncGraphs() {
        for (const [key, graph] of this._graphs) {
            if (this.chosen.includes(key))
                continue;
            graph.actor.destroy();
            this._graphs.delete(key);
        }
        this.chosen.forEach((key, index) => {
            if (this._graphs.has(key))
                return;
            const graph = new Graph(SENSORS.find(sensor => sensor.key === key), this._height * scale());
            this._graphs.set(key, graph);
            this._rows.insert_child_at_index(graph.actor, index);
        });
        this._sampler.set(this, this.chosen, 1, sensors => this._push(sensors));
    }

    /**
     * Draws one graph at a time. The desktop, and a game in it, would have to
     * wait for all of them together.
     */
    _push(sensors) {
        this._stopDrawing();
        for (const graph of this._graphs.values())
            graph.push(sensors);
        const left = [...this._graphs.keys()];
        const draw = () => {
            // It can have been closed since.
            this._graphs.get(left.shift())?.show(sensors);
            return left.length > 0;
        };
        if (draw()) {
            this._drawId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, APART, () => {
                if (draw())
                    return GLib.SOURCE_CONTINUE;
                this._drawId = 0;
                return GLib.SOURCE_REMOVE;
            });
        }
    }

    _stopDrawing() {
        if (this._drawId)
            GLib.source_remove(this._drawId);
        this._drawId = 0;
    }

    _setInteractive(on) {
        this._window.reactive = on;
        this._title.visible = on;
        this._foot.visible = on;
        for (const graph of this._graphs.values())
            graph.setInteractive(on);
    }

    /** Size and place the window. Graphs get lower when the monitor is too small. */
    _fit() {
        const factor = scale();
        const count = this._graphs.size;
        const {width, height} = this._settings;
        const space = {width: this._monitor.width / factor, height: this._monitor.height / factor};
        this._window.width = Math.min(width, space.width) * factor;
        const natural = () => this._window.get_preferred_height(-1)[1] / factor;
        this._extra = natural() - count * this._height;
        this._height = Math.max(8, Math.min(height, Math.floor((space.height - this._extra) / count)));
        for (const graph of this._graphs.values())
            graph.setHeight(this._height * factor);
        this._x = clamp(this._settings.x, 0, space.width - this._window.width / factor);
        this._y = clamp(this._settings.y, 0, space.height - this._extra - count * this._height);
        this._window.set_position(Math.round(this._x * factor), Math.round(this._y * factor));
    }

    _keepPlace() {
        this._settings.x = this._x;
        this._settings.y = this._y;
    }

    _showAbove() {
        if (!this._window || !this._monitor)
            return;
        this._addAbove(0);
        this._fit();
        const title = this._title.get_preferred_height(-1)[1];
        this._setInteractive(false);
        this._window.translation_y = title;
    }

    /** The graphs stay where they are when the title above them goes. */
    _addAbove(title) {
        const {x, y, width, height} = this._monitor;
        this._above = new St.Widget({x, y, width, height});
        addAbove(this._above);
        this._window.translation_y = title;
        this._above.add_child(this._window);
    }

    _hideAbove() {
        if (!this._above)
            return;
        this._window.translation_y = 0;
        this._above.remove_child(this._window);
        removeAbove(this._above);
        this._above.destroy();
        this._above = null;
    }

    _monitorsChanged() {
        // The open overlay keeps its place too.
        if (this._layer)
            return;
        this._monitor = Main.layoutManager.primaryMonitor;
        if (!this._window)
            return;
        this._hideAbove();
        this._setInteractive(true);
        this._showAbove();
    }

    _close() {
        if (!this._window)
            return;
        this._hideAbove();
        this._sampler.delete(this);
        this._stopDrawing();
        this._window.destroy();
        this._window = null;
        this._graphs.clear();
    }

    _save() {
        Settings.saveGraphs(this._settings).then(() => this._changed?.(''), error => this._changed?.(error.message));
    }
}

/** The list of sensors with a check box for each. */
export function sensorPicker(graphs, close) {
    const box = sideBox('Graph sensors', close);
    for (const {key, name} of SENSORS)
        box.add_child(checkBox(name, graphs.chosen.includes(key), on => graphs.choose(key, on)));
    return box;
}
