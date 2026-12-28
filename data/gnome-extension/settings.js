// The settings of the pinned readout and of the graphs, and what the readout
// says. victus-hub-overlay has the same in readout.rs and graphs.rs.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {EDGES, FREE} from './place.js';
import {SENSORS} from './sensors.js';

Gio._promisify(Gio.File.prototype, 'replace_contents_bytes_async', 'replace_contents_finish');

/** The places with a button. */
export const CORNERS = [
    ['top-left', '↖', 'Top left'],
    ['top', '↑', 'Top'],
    ['top-right', '↗', 'Top right'],
    ['bottom-left', '↙', 'Bottom left'],
    ['bottom', '↓', 'Bottom'],
    ['bottom-right', '↘', 'Bottom right'],
];
/** How solid the panel behind the numbers is, in percent. */
export const BACKGROUNDS = [0, 25, 50, 75, 100];
/** A big frame rate with a row for each part, or one slim strip. */
export const LAYOUTS = [['card', 'Card'], ['line', 'Line']];
export const SIZES = [['small', 'Small'], ['medium', 'Medium'], ['large', 'Large']];
export const SCALES = {small: 0.85, medium: 1, large: 1.25};
/** What the readout can show, in its order. */
export const ITEMS = [
    ['fps', 'FPS'],
    ['low', '1% low'],
    ['frame-time', 'Frame time'],
    ['cpu', 'CPU'],
    ['gpu', 'GPU'],
    ['clocks', 'Clocks'],
    ['fans', 'Fans'],
    ['ram', 'RAM'],
    ['vram', 'VRAM'],
    ['battery', 'Battery'],
    ['time', 'Time'],
];
const USUAL_ITEMS = ['fps', 'low', 'frame-time', 'cpu', 'gpu', 'fans', 'ram'];

const READOUT = 'readout';
const GRAPHS = 'graphs';

function path() {
    return GLib.build_filenamev([GLib.get_user_config_dir(), 'victus-hub', 'overlay.conf']);
}

/** What is in the file, so that the desktop reads it only once. */
let file = null;
let written = Promise.resolve();

/** Read the file again the next time, as another program may have changed it. */
export function forget() {
    file = null;
}

function open() {
    if (file)
        return file;
    file = new GLib.KeyFile();
    try {
        file.load_from_file(path(), GLib.KeyFileFlags.NONE);
    } catch {
        // Not saved yet.
    }
    return file;
}

/** Without making the desktop wait for a busy disk. Later changes come later. */
function write() {
    const [text] = file.to_data();
    const target = Gio.File.new_for_path(path());
    written = written.catch(() => {}).then(() => {
        GLib.mkdir_with_parents(GLib.path_get_dirname(path()), 0o700);
        return target.replace_contents_bytes_async(new GLib.Bytes(new TextEncoder().encode(text)), null, false, Gio.FileCreateFlags.NONE, null);
    });
    return written;
}

function read(get, valid, fallback) {
    try {
        const value = get();
        return valid(value) ? value : fallback;
    } catch {
        return fallback;
    }
}

export function load() {
    const file = open();
    const choice = (key, choices, fallback) =>
        read(() => file.get_string(READOUT, key), value => choices.some(([name]) => name === value), fallback);
    const number = key => read(() => file.get_integer(READOUT, key), () => true, null);
    // A place of its own needs both numbers.
    const [x, y] = [number('x'), number('y')];
    const corner = read(() => file.get_string(READOUT, 'corner'),
        value => value in EDGES || (value === FREE && x !== null && y !== null), 'top-left');
    const show = read(() => file.get_string(READOUT, 'show').split(','), () => true, USUAL_ITEMS);
    return {
        pinned: read(() => file.get_boolean(READOUT, 'pinned'), () => true, false),
        corner,
        x: x ?? 0,
        y: y ?? 0,
        background: read(() => file.get_integer(READOUT, 'background'), value => BACKGROUNDS.includes(value), 75),
        layout: choice('layout', LAYOUTS, 'card'),
        size: choice('size', SIZES, 'medium'),
        show: ITEMS.map(([key]) => key).filter(key => show.includes(key)),
    };
}

/** Resolves once it is on the disk. */
export function save({pinned, corner, x, y, background, layout, size, show}) {
    const file = open();
    file.set_boolean(READOUT, 'pinned', pinned);
    file.set_string(READOUT, 'corner', corner);
    if (corner === FREE) {
        file.set_integer(READOUT, 'x', x);
        file.set_integer(READOUT, 'y', y);
    }
    file.set_integer(READOUT, 'background', background);
    file.set_string(READOUT, 'layout', layout);
    file.set_string(READOUT, 'size', size);
    file.set_string(READOUT, 'show', show.join(','));
    return write();
}

/**
 * `shown` is whether the window opens with the overlay, which it does until it
 * is closed. `height` is that of one graph, so the window grows with each one.
 */
export function loadGraphs() {
    const file = open();
    const number = (key, least, fallback) => read(() => file.get_integer(GRAPHS, key), value => value >= least, fallback);
    const chosen = read(() => file.get_string(GRAPHS, 'sensors').split(','), () => true, []);
    const pinned = read(() => file.get_boolean(GRAPHS, 'pinned'), () => true, false);
    return {
        sensors: SENSORS.map(({key}) => key).filter(key => chosen.includes(key)),
        shown: read(() => file.get_boolean(GRAPHS, 'shown'), () => true, pinned),
        pinned,
        x: number('x', 0, 24),
        y: number('y', 0, 160),
        width: number('width', 260, 460),
        height: number('height', 40, 80),
    };
}

export function saveGraphs({sensors, shown, pinned, x, y, width, height}) {
    const file = open();
    file.set_string(GRAPHS, 'sensors', sensors.join(','));
    file.set_boolean(GRAPHS, 'shown', shown);
    file.set_boolean(GRAPHS, 'pinned', pinned);
    for (const [key, value] of Object.entries({x, y, width, height}))
        file.set_integer(GRAPHS, key, Math.round(value));
    return write();
}

/** Whether anything needs the frames of the focused window. */
export function wantsFrames(show) {
    return ['fps', 'low', 'frame-time'].some(item => show.includes(item));
}

/**
 * What the daemon has to read for these, and nothing else, so that the GPU can
 * sleep while none of its numbers are shown.
 */
export function sensorKeys(show) {
    const has = item => show.includes(item);
    return [
        ...has('cpu') ? ['cpu-temp', 'cpu-usage', 'cpu-power'] : [],
        ...has('gpu') ? ['gpu-temp', 'gpu-usage', 'gpu-power'] : [],
        ...has('fans') ? ['cpu-fan', 'gpu-fan'] : [],
        ...has('ram') ? ['ram-usage'] : [],
        // The temperature tells whether the GPU sleeps.
        ...has('vram') ? has('gpu') ? ['gpu-memory'] : ['gpu-temp', 'gpu-memory'] : [],
        ...has('battery') ? ['battery'] : [],
        ...has('clocks') && has('cpu') ? ['cpu-clock'] : [],
        ...has('clocks') && has('gpu') ? ['gpu-clock'] : [],
    ];
}

/**
 * The rows below the frame rate: a name, the number that matters, how it is
 * coloured, and quieter numbers. Dashes are better than old numbers, and what
 * the laptop does not report in the details is left out.
 */
export function readoutRows(show, sensors, time) {
    const text = (value, format) => value === null || value === undefined ? '—' : format(value);
    const detail = (value, format) => value === null || value === undefined ? '' : format(value);
    const number = reading => {
        const value = parseFloat(reading?.[0]);
        return Number.isFinite(value) ? value : null;
    };
    const row = (name, value, last = '', level = 'usual') => ({name, value, level, details: ['', '', last]});
    const part = (name, temp, clock, power, usage) => ({
        name,
        value: text(temp, value => `${Math.round(value)}°`),
        level: temp > 95 ? 'hot' : temp >= 90 ? 'warm' : 'usual',
        details: [
            detail(show.includes('clocks') ? clock : null, mhz => `${(mhz / 1000).toFixed(1)} GHz`),
            number(power) > 0 ? `${Math.round(number(power))} W` : '',
            detail(usage, value => `${Math.round(value)}%`),
        ],
    });
    const memory = (name, used, total) =>
        row(name, text(used, value => value.toFixed(1)), detail(total, value => `of ${Math.round(value)} GB`));
    const rest = {Suspended: 'asleep', Idle: 'asleep', Disabled: 'off'}[sensors?.gpu_temp?.[0]];
    const rows = {
        cpu: () => part('CPU', sensors?.cpu_temp_c, sensors?.cpu_clock_mhz, sensors?.cpu_power, sensors?.cpu_usage_pct),
        gpu: () => rest ? row('GPU', rest)
            : part('GPU', sensors?.gpu_temp_c, sensors?.gpu_clock_mhz, sensors?.gpu_power, sensors?.gpu_usage_pct),
        fans: () => {
            const speeds = [sensors?.cpu_fan, sensors?.gpu_fan].map(number).filter(speed => speed !== null);
            return speeds.length > 0 ? row('FAN', speeds.map(speed => `${Math.round(speed)}`).join(' · '), 'rpm') : row('FAN', '—');
        },
        ram: () => memory('RAM', sensors?.ram_used_gb, sensors?.ram_total_gb),
        vram: () => rest ? row('VRAM', rest) : memory('VRAM', sensors?.gpu_memory_used_gb, sensors?.gpu_memory_total_gb),
        battery: () => {
            const [charge, plugged] = [sensors?.battery_pct, sensors?.plugged_in];
            return row('BAT', text(charge, value => `${Math.round(value)}%`),
                plugged === true ? 'plugged in' : plugged === false ? 'on battery' : '',
                plugged === false && typeof charge === 'number' && charge <= 20 ? 'warm' : 'usual');
        },
        time: () => row('TIME', time),
    };
    return ITEMS.filter(([key]) => show.includes(key) && rows[key]).map(([key]) => rows[key]());
}
