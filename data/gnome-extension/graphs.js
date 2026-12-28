// The window with sensor graphs. It belongs to the overlay, and stays on the
// screen after the overlay closes if it is pinned.

import Clutter from 'gi://Clutter';
import Pango from 'gi://Pango';
import St from 'gi://St';

import {CheckBox} from 'resource:///org/gnome/shell/ui/checkBox.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {SENSORS} from './sensors.js';
import * as Settings from './settings.js';
import {addAbove, column, label, removeAbove} from './widgets.js';

const SAMPLES = 500;
const LEAST_WIDTH = 260;
const LEAST_HEIGHT = 40;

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
    const steps = () => {
        cr.moveTo(xFor(known[0]), yFor(samples[known[0]]));
        for (let i = 1; i < known.length; i++) {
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
        this.actor = column({style_class: 'victus-hub-graph'});
        const head = new St.BoxLayout({style_class: 'victus-hub-graph-head'});
        head.add_child(label(sensor.name, 'victus-hub-graph-name'));
        this._value = label('—', 'victus-hub-graph-value');
        head.add_child(this._value);
        this.actor.add_child(head);

        const body = new St.BoxLayout();
        this._area = new St.DrawingArea({x_expand: true, height});
        this._area.connect('repaint', area => {
            const cr = area.get_context();
            const [width, areaHeight] = area.get_surface_size();
            const factor = scale();
            cr.scale(factor, factor);
            drawChart(cr, width / factor, areaHeight / factor, this._samples, this._max, sensor.color, sensor.unit, this._hover);
            cr.$dispose();
        });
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
        this._area.queue_repaint();
    }

    push(sensors) {
        if (this.sensor.key === 'ram-usage' && sensors?.ram_total_gb && this._max !== sensors.ram_total_gb) {
            this._max = sensors.ram_total_gb;
            this._most.text = `${Math.round(this._max)}`;
        }
        this._samples.shift();
        this._samples.push(sensors ? this.sensor.value(sensors) : null);
        this._value.text = sensors ? this.sensor.text(sensors) : '—';
        this._area.queue_repaint();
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
        layer.add_child(this._window);
        this._setInteractive(true);
        this._fit();
    }

    /**
     * The overlay is closing, and takes the window with it unless it is pinned.
     * Both come back together.
     */
    leave() {
        const window = this._window;
        if (window)
            this._layer.remove_child(window);
        this._layer = null;
        this._changed = null;
        if (!Main.layoutManager.monitors.includes(this._monitor))
            this._monitor = Main.layoutManager.primaryMonitor;
        if (window && this._settings.pinned)
            this._showAbove();
        else
            this._close();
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
        this._sampler.set(this, this.chosen, 1, sensors => {
            for (const graph of this._graphs.values())
                graph.push(sensors);
        });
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
        const {x, y, width, height} = this._monitor;
        this._above = new St.Widget({x, y, width, height});
        addAbove(this._above);
        this._above.add_child(this._window);
        this._fit();
        // The graphs stay where they are when the title goes.
        const title = this._title.get_preferred_height(-1)[1];
        this._setInteractive(false);
        this._window.translation_y = title;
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
        this._window.destroy();
        this._window = null;
        this._graphs.clear();
    }

    _save() {
        try {
            Settings.saveGraphs(this._settings);
            this._changed?.('');
        } catch (error) {
            this._changed?.(error.message);
        }
    }
}

/** The list of sensors with a check box for each. */
export function sensorPicker(graphs, close) {
    const box = column({style_class: 'victus-hub-picker', reactive: true, x_expand: false});
    const head = new St.BoxLayout({style_class: 'victus-hub-graphs-title'});
    head.add_child(label('Graph sensors', 'victus-hub-title', {x_expand: true}));
    const button = new St.Button({label: '✕', accessible_name: 'Close list', style_class: 'victus-hub-small', can_focus: true});
    button.connect('clicked', close);
    head.add_child(button);
    box.add_child(head);
    for (const {key, name} of SENSORS) {
        const check = new CheckBox(name);
        check.add_style_class_name('victus-hub-check');
        check.getLabelActor().ellipsize = Pango.EllipsizeMode.NONE;
        check.checked = graphs.chosen.includes(key);
        check.connect('clicked', () => graphs.choose(key, check.checked));
        box.add_child(check);
    }
    return box;
}
