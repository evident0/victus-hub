// The pinned readout: small numbers that stay while other apps are used.
// Clicks go through it, and the mouse moves it only in the open overlay.
// victus-hub-overlay draws the same in readout_view.rs.

import Cairo from 'cairo';
import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import Pango from 'gi://Pango';
import PangoCairo from 'gi://PangoCairo';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {FrameCounter, SLICES} from './fps.js';
import {beside, drag, LEAST, place} from './place.js';
import * as Settings from './settings.js';
import {addAbove, checkBox, column, label, mark, onDrag, removeAbove, scale, segment, sideBox} from './widgets.js';

const SECONDS = 2;
/** Around the readout. */
const MARGIN = 12;

const TEXT = [0xed, 0xed, 0xed];
const QUIET = [0xc4, 0xc4, 0xc4];
const NAME = [0xa8, 0xa8, 0xa8];
const CPU = [0xf0, 0x4b, 0x4b];
const GPU = [0x3a, 0xae, 0xef];
const LINE = [0x3f, 0x8c, 0xff];
const NAMES = {CPU, RAM: CPU, GPU, VRAM: GPU};
const LEVELS = {usual: TEXT, warm: [0xf3, 0x82, 0x1d], hot: [0xff, 0x44, 0x44]};

/** Size and weight of a text. */
const BIG = [40, Pango.Weight.SEMIBOLD];
const VALUE = [14.5, Pango.Weight.SEMIBOLD];
const DETAIL = [13, Pango.Weight.NORMAL];
const SMALL = [10.5, Pango.Weight.SEMIBOLD];

/** The widest usual values, so that the readout does not move with its numbers. */
const ROOMS = {CPU: '00°', GPU: '00°', FAN: '0000 · 0000', RAM: '00.0', VRAM: '00.0', BAT: '00%'};
const DETAIL_ROOMS = ['0.0 GHz', '000 W', '00%'];

const whole = value => value === null ? '—' : `${Math.round(value)}`;
/** The time a frame takes at this rate. */
const frameTime = ({fps}) => fps === null ? '—' : (1000 / fps).toFixed(1);
/** The clock, the power and the usage of these line up. */
const lined = row => row.name === 'CPU' || row.name === 'GPU';

function source(cr, color, alpha = 1) {
    cr.setSourceRGBA(...color.map(part => part / 255), alpha);
}

/**
 * Only measures unless it is told to draw. `widths` keeps what was measured,
 * because laying out text is slow and the desktop waits for it.
 */
class Pen {
    constructor(cr, font, widths, draws, outline) {
        this._cr = cr;
        this._widths = widths;
        this._draws = draws;
        this._outline = outline;
        this._layout = PangoCairo.create_layout(cr);
        this._font = font.copy();
        const attributes = new Pango.AttrList();
        attributes.insert(Pango.attr_font_features_new('tnum'));
        this._layout.set_attributes(attributes);
    }

    _set(text, [size, weight]) {
        this._font.set_absolute_size(size * Pango.SCALE);
        this._font.set_weight(weight);
        this._layout.set_font_description(this._font);
        this._layout.set_text(text, -1);
        return this._layout.get_size()[0] / Pango.SCALE;
    }

    /** All digits have the same width, so this is not measured for each number. */
    width(text, font) {
        const key = `${font} ${text.replace(/\d/g, '0')}`;
        let width = this._widths.get(key);
        if (width === undefined) {
            width = this._set(text, font);
            this._widths.set(key, width);
        }
        return width;
    }

    text(x, baseline, text, font, color) {
        if (this._draws) {
            this._set(text, font);
            this._show(x, baseline, color);
        }
        return this.width(text, font);
    }

    _show(x, baseline, color) {
        const cr = this._cr;
        const y = baseline - this._layout.get_baseline() / Pango.SCALE;
        if (this._outline) {
            // Readable on anything.
            cr.moveTo(x, y);
            PangoCairo.layout_path(cr, this._layout);
            cr.setSourceRGBA(0, 0, 0, 0.6);
            cr.setLineWidth(2.5);
            cr.setLineJoin(Cairo.LineJoin.ROUND);
            cr.stroke();
        }
        cr.moveTo(x, y);
        source(cr, color);
        PangoCairo.show_layout(cr, this._layout);
    }

    /** Text that ends at `right`. */
    _right(right, baseline, text, font, color) {
        if (!this._draws)
            return this.width(text, font);
        const width = this._set(text, font);
        this._show(right - width, baseline, color);
        return width;
    }

    /** A value and its unit that end at `right`. */
    _pair(right, baseline, value, unit) {
        const width = this._right(right, baseline, unit, DETAIL, QUIET);
        this._right(right - width - 5, baseline, value, VALUE, TEXT);
    }

    _rule(x, y, width, height) {
        if (!this._draws)
            return;
        this._cr.setSourceRGBA(1, 1, 1, 0.14);
        this._cr.rectangle(x, y, width, height);
        this._cr.fill();
    }

    /**
     * Frame times from zero up, so that a steady game is a flat line and a
     * stutter stands out of it.
     */
    _graph(x, y, width, height, graph) {
        if (!this._draws)
            return;
        const known = graph.filter(length => length !== null).sort((a, b) => a - b);
        if (known.length < 2) {
            this._rule(x, y + height - 1, width, 1);
            return;
        }
        const usual = known[Math.floor(known.length / 2)];
        const most = Math.max(usual * 2, Math.min(known.at(-1), usual * 5));
        const cr = this._cr;
        cr.newPath();
        let open = false;
        graph.forEach((length, index) => {
            if (length !== null) {
                const at = [x + width * index / (SLICES - 1), y + height * (1 - Math.min(1, length / most))];
                open ? cr.lineTo(...at) : cr.moveTo(...at);
            }
            open = length !== null;
        });
        cr.setLineJoin(Cairo.LineJoin.ROUND);
        if (this._outline) {
            cr.setSourceRGBA(0, 0, 0, 0.6);
            cr.setLineWidth(3.5);
            cr.strokePreserve();
        }
        source(cr, LINE);
        cr.setLineWidth(1.5);
        cr.stroke();
    }

    /** Returns the size, like `_line`. */
    _card({show, rows, rates}) {
        const PAD = 14;
        const ROW = 21;
        const GAP = 14;
        const [fps, low, time] = ['fps', 'low', 'frame-time'].map(item => show.includes(item));
        // A column that no row uses is left out.
        const columns = DETAIL_ROOMS.map((room, index) => Math.max(0, ...rows
            .filter(row => lined(row) && row.details[index])
            .map(row => GAP + Math.max(this.width(row.details[index], DETAIL), this.width(room, DETAIL)))));
        const names = Math.max(0, ...rows.map(row => this.width(row.name, SMALL))) + 12;
        const inner = Math.max(180, ...rows.map(row => {
            const details = lined(row) ? columns.reduce((sum, width) => sum + width, 0) : GAP + this.width(row.details[2], DETAIL);
            return names + Math.max(this.width(row.value, VALUE), this.width(ROOMS[row.name] ?? '', VALUE)) + details;
        }));
        const right = PAD + inner;
        let y = 11;
        if (fps || low || time) {
            if (fps || low) {
                const baseline = y + 32;
                const [text, unit] = fps ? [whole(rates.fps), 'fps'] : [whole(rates.low), '1% low'];
                const width = this.text(PAD - 1, baseline, text, BIG, TEXT);
                this.text(PAD + width + 4, baseline, unit, DETAIL, QUIET);
                if (fps && low)
                    this._pair(right, baseline - (time ? 18 : 0), whole(rates.low), '1% low');
                if (time)
                    this._pair(right, baseline, frameTime(rates), 'ms');
                y = baseline + 9;
            } else {
                this.text(PAD, y + 13, 'FRAME TIME', SMALL, NAME);
                this._pair(right, y + 13, frameTime(rates), 'ms');
                y += 21;
            }
            if (time) {
                this._graph(PAD, y, inner, 26, rates.graph);
                y += 32;
            }
            if (rows.length > 0) {
                this._rule(PAD, y + 2, inner, 1);
                y += 8;
            }
        }
        for (const row of rows) {
            const baseline = y + 15;
            this.text(PAD, baseline, row.name, SMALL, NAMES[row.name] ?? NAME);
            this.text(PAD + names, baseline, row.value, VALUE, LEVELS[row.level]);
            let end = right;
            for (const index of [2, 1, 0]) {
                this._right(end, baseline, row.details[index], DETAIL, QUIET);
                end -= columns[index];
            }
            y += ROW;
        }
        return [inner + 2 * PAD, y + 9];
    }

    _line({show, rows, rates}) {
        const PAD = 14;
        const HEIGHT = 34;
        const BASELINE = 22;
        let x = PAD;
        let first = true;
        const group = () => {
            if (!first) {
                this._rule(x + 11, 10, 1, HEIGHT - 20);
                x += 23;
            }
            first = false;
        };
        // Keeps its place while the numbers move.
        const put = (text, room, font, color) => {
            x += Math.max(this.text(x, BASELINE, text, font, color), this.width(room, font));
        };
        if (show.includes('fps')) {
            group();
            put(whole(rates.fps), '000', VALUE, TEXT);
            x += 5;
            put('FPS', '', SMALL, NAME);
        }
        if (show.includes('low')) {
            group();
            put('1%', '', SMALL, NAME);
            x += 6;
            put(whole(rates.low), '000', VALUE, TEXT);
        }
        if (show.includes('frame-time')) {
            group();
            this._graph(x, 9, 74, HEIGHT - 18, rates.graph);
            x += 82;
            put(`${frameTime(rates)} ms`, '00.0 ms', DETAIL, QUIET);
        }
        for (const row of rows) {
            group();
            put(row.name, '', SMALL, NAMES[row.name] ?? NAME);
            x += 7;
            put(row.value, row.name === 'FAN' ? '' : ROOMS[row.name] ?? '', VALUE, LEVELS[row.level]);
            row.details.forEach((detail, index) => {
                if (!detail)
                    return;
                x += 8;
                put(detail, lined(row) ? DETAIL_ROOMS[index] : '', DETAIL, QUIET);
            });
        }
        return [x + PAD, HEIGHT];
    }

    draw(content) {
        if (content.rows.length === 0 && !Settings.wantsFrames(content.show))
            return [0, 0];
        return content.layout === 'line' ? this._line(content) : this._card(content);
    }
}

function rounded(cr, width, height, radius) {
    cr.newSubPath();
    cr.arc(width - radius, radius, radius, -Math.PI / 2, 0);
    cr.arc(width - radius, height - radius, radius, 0, Math.PI / 2);
    cr.arc(radius, height - radius, radius, Math.PI / 2, Math.PI);
    cr.arc(radius, radius, radius, Math.PI, Math.PI * 1.5);
    cr.closePath();
}

export class Readout {
    constructor(settings, sampler) {
        this._sampler = sampler;
        this._sensors = null;
        this._frames = null;
        this._shown = '';
        this._fontName = '';
        this._widths = new Map();
        // The open overlay, and where the readout is while it is dragged.
        this._panel = null;
        this._dragged = null;
        this._outline = null;
        this._monitor = Main.layoutManager.primaryMonitor;
        // Not reactive, so clicks go to what is behind it.
        this._area = new St.Widget();
        this._canvas = new St.DrawingArea();
        this._canvas.connect('repaint', () => this._draw());
        this._area.add_child(this._canvas);
        this._makeMovable();
        this._measure = new Cairo.Context(new Cairo.ImageSurface(Cairo.Format.A8, 1, 1));

        addAbove(this._area);
        this._placeId = global.display.connect('workareas-changed', () => this._place());
        this._monitorsId = Main.layoutManager.connect('monitors-changed', () => {
            // The open overlay keeps its place too.
            if (!this._panel)
                this._monitor = Main.layoutManager.primaryMonitor;
            this._place();
        });
        this.apply(settings);
        this._timerId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 1, () => {
            this._refresh();
            return GLib.SOURCE_CONTINUE;
        });
    }

    destroy() {
        this._sampler.delete(this);
        GLib.source_remove(this._timerId);
        this._frames?.destroy();
        global.display.disconnect(this._placeId);
        Main.layoutManager.disconnect(this._monitorsId);
        this._showOutline(null);
        this._canvas.destroy();
        removeAbove(this._area);
        this._area.destroy();
        this._measure.$dispose();
    }

    apply(settings) {
        this._settings = settings;
        const {show} = settings;
        const keys = Settings.sensorKeys(show);
        if (keys.length > 0) {
            this._sampler.set(this, keys, SECONDS, sensors => {
                // Later ones are drawn with the frames, all in one picture.
                const first = !this._sensors;
                this._sensors = sensors;
                if (first)
                    this._refresh();
            });
        } else {
            this._sampler.delete(this);
        }
        if (!Settings.wantsFrames(show)) {
            this._frames?.destroy();
            this._frames = null;
        } else {
            this._frames ??= new FrameCounter();
        }
        this._refresh();
        this._place();
    }

    /**
     * The overlay opened, and `layer` covers its monitor. `boxes` tells what
     * the readout must not cover, and `moved` gets its new place.
     */
    enter(layer, monitor, boxes, moved) {
        this._panel = {layer, boxes, moved};
        this._monitor = monitor;
        this._area.remove_child(this._canvas);
        layer.add_child(this._canvas);
        this._canvas.reactive = true;
        this._place();
    }

    /** The overlay is closing. */
    leave() {
        if (!this._panel)
            return;
        this._dragged = null;
        this._canvas.reactive = false;
        this._panel.layer.remove_child(this._canvas);
        this._panel = null;
        this._showOutline(null);
        this._area.add_child(this._canvas);
        if (!Main.layoutManager.monitors.includes(this._monitor))
            this._monitor = Main.layoutManager.primaryMonitor;
        this._place();
    }

    /** Place it again, as something beside it changed. */
    arrange() {
        this._place();
    }

    /** The size with the margin, the monitor, and what bars and docks leave of it. */
    _space() {
        const factor = scale();
        const {x, y, width, height, index} = this._monitor;
        const free = Main.layoutManager.getWorkAreaForMonitor(index);
        const whole = numbers => numbers.map(number => Math.round(number / factor));
        return [
            [this._canvas.width, this._canvas.height].map(length => Math.ceil(length / factor) + 2 * MARGIN),
            whole([width, height]),
            whole([free.x - x, free.y - y, free.width, free.height]),
        ];
    }

    _shownAt() {
        if (this._dragged)
            return this._dragged.at;
        const [size, monitor, area] = this._space();
        const at = place(this._settings, size, monitor, area);
        // To know where the panel is, GNOME has to lay it out at once, which
        // takes longer than everything else here. It is always on the right.
        const near = this._panel && at[0] + size[0] > monitor[0] / 2;
        return near ? beside(at, size, this._panel.boxes().map(box => box.map(length => length / scale()))) : at;
    }

    _place() {
        if (!this._monitor)
            return;
        const {x, y, width, height} = this._monitor;
        this._area.set_position(x, y);
        this._area.set_size(width, height);
        this._canvas.set_position(...this._shownAt().map(length => Math.round((length + MARGIN) * scale())));
    }

    /** Shows the place at an edge that is close, or nothing for null. */
    _showOutline(at) {
        if (!at) {
            this._outline?.destroy();
            this._outline = null;
            return;
        }
        if (!this._outline) {
            this._outline = new St.Widget({style_class: 'victus-hub-outline'});
            this._panel.layer.insert_child_below(this._outline, this._canvas);
        }
        // Around the readout, and not under its edge.
        this._outline.set_position(...at.map(length => (length + MARGIN - 2) * scale()));
        this._outline.set_size(this._canvas.width + 4 * scale(), this._canvas.height + 4 * scale());
    }

    _makeMovable() {
        let start;
        onDrag(this._canvas, () => (start = this._shownAt()), (right, down) => {
            if (!this._dragged && Math.max(Math.abs(right), Math.abs(down)) < LEAST)
                return;
            this._dragged = drag(start, [right, down], ...this._space());
            this._place();
            this._showOutline(this._dragged.outline);
        }, () => {
            const dragged = this._dragged;
            this._dragged = null;
            this._showOutline(null);
            if (dragged)
                this._panel.moved({corner: dragged.corner, x: dragged.at[0], y: dragged.at[1]});
        });
    }

    /** Draw again if anything on the screen changes. */
    _refresh() {
        const {show, layout, size, background} = this._settings;
        const time = show.includes('time') ? GLib.DateTime.new_now_local().format('%H:%M') : '';
        const font = St.ThemeContext.get_for_stage(global.stage).get_font();
        if (this._fontName !== font.to_string()) {
            this._fontName = font.to_string();
            this._widths.clear();
            this._pen = new Pen(this._measure, font, this._widths, false, false);
        }
        const content = {
            font: this._fontName,
            show, layout, size, background,
            scale: Settings.SCALES[size] * scale(),
            rows: Settings.readoutRows(show, this._sensors, time),
            rates: this._frames?.read() ?? null,
        };
        const shown = JSON.stringify(content);
        if (shown === this._shown)
            return;
        this._shown = shown;
        this._content = content;
        content.area = this._pen.draw(content);
        this._canvas.set_size(...content.area.map(length => Math.ceil(length * content.scale)));
        this._canvas.visible = content.area[0] > 0;
        this._canvas.queue_repaint();
        this._place();
    }

    _draw() {
        const cr = this._canvas.get_context();
        const {area, background} = this._content;
        if (area[0] > 0) {
            cr.scale(this._content.scale, this._content.scale);
            rounded(cr, ...area, 12);
            source(cr, [22, 22, 22], background / 100);
            cr.fill();
            new Pen(cr, Pango.FontDescription.from_string(this._content.font), this._widths, true, background <= 50).draw(this._content);
        }
        cr.$dispose();
    }
}

/** What the readout looks like and shows. `change` gets the new settings. */
export class Choices {
    constructor(settings, change, close) {
        this._settings = settings;
        this.actor = sideBox('Readout', close);
        const add = (title, choices, key) => {
            this.actor.add_child(label(title, 'victus-hub-sub victus-hub-choices-title'));
            const [row, buttons] = segment(choices, value => change({[key]: value}));
            this.actor.add_child(row);
            return buttons;
        };
        this._buttons = {
            layout: add('Layout', Settings.LAYOUTS, 'layout'),
            size: add('Size', Settings.SIZES, 'size'),
            background: add('Background', Settings.BACKGROUNDS.map(value => [value, `${value}%`]), 'background'),
        };
        this.actor.add_child(label('Show', 'victus-hub-sub victus-hub-choices-title'));
        const columns = new St.Widget({layout_manager: new Clutter.BoxLayout({homogeneous: true}), x_expand: true});
        const halves = [column(), column()];
        Settings.ITEMS.forEach(([key, name], index) => {
            const check = checkBox(name, settings.show.includes(key), on => {
                const show = Settings.ITEMS.map(([item]) => item).filter(item => item === key ? on : this._settings.show.includes(item));
                change({show});
            });
            halves[index % 2].add_child(check);
        });
        for (const half of halves) {
            half.y_align = Clutter.ActorAlign.START;
            columns.add_child(half);
        }
        this.actor.add_child(columns);
        this.mark(settings);
    }

    mark(settings) {
        this._settings = settings;
        for (const [key, buttons] of Object.entries(this._buttons))
            mark(buttons, settings[key]);
    }
}
