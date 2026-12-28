// The settings of the pinned readout and of the graphs, and the readout's
// texts. victus-hub-overlay has the same in readout.rs and graphs.rs.

import GLib from 'gi://GLib';

import {SENSORS} from './sensors.js';

export const CORNERS = [
    ['top-left', '↖', 'Top left'],
    ['top-right', '↗', 'Top right'],
    ['bottom-left', '↙', 'Bottom left'],
    ['bottom-right', '↘', 'Bottom right'],
];
/** How solid the panel behind the numbers is, in percent. */
export const BACKGROUNDS = [0, 25, 50, 75, 100];

const READOUT = 'readout';
const GRAPHS = 'graphs';

function path() {
    return GLib.build_filenamev([GLib.get_user_config_dir(), 'victus-hub', 'overlay.conf']);
}

function open() {
    const file = new GLib.KeyFile();
    try {
        file.load_from_file(path(), GLib.KeyFileFlags.NONE);
    } catch {
        // Not saved yet.
    }
    return file;
}

function write(file) {
    GLib.mkdir_with_parents(GLib.path_get_dirname(path()), 0o700);
    file.save_to_file(path());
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
    return {
        pinned: read(() => file.get_boolean(READOUT, 'pinned'), () => true, false),
        corner: read(() => file.get_string(READOUT, 'corner'), value => CORNERS.some(([key]) => key === value), 'top-left'),
        background: read(() => file.get_integer(READOUT, 'background'), value => BACKGROUNDS.includes(value), 75),
    };
}

export function save({pinned, corner, background}) {
    const file = open();
    file.set_boolean(READOUT, 'pinned', pinned);
    file.set_string(READOUT, 'corner', corner);
    file.set_integer(READOUT, 'background', background);
    write(file);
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
    write(file);
}

/** Temperature, usage and a third number for the CPU, the GPU and the memory. */
export function readoutTexts(sensors) {
    const number = (value, unit) => value === null || value === undefined ? '—' : `${Math.round(value)}${unit}`;
    const watts = power => parseFloat(power?.[0]) > 0 ? `${Math.round(parseFloat(power[0]))} W` : '';
    const used = sensors?.ram_used_gb;
    return [
        [number(sensors?.cpu_temp_c, '°'), number(sensors?.cpu_usage_pct, '%'), watts(sensors?.cpu_power)],
        [number(sensors?.gpu_temp_c, '°'), number(sensors?.gpu_usage_pct, '%'), watts(sensors?.gpu_power)],
        ['', number(sensors?.ram_usage_pct, '%'), used === null || used === undefined ? '' : `${used.toFixed(1)} GB`],
    ];
}
