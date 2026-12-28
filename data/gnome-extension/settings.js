// The pinned readout's settings and texts. victus-hub-overlay has the same in
// readout.rs.

import GLib from 'gi://GLib';

export const CORNERS = [
    ['top-left', '↖', 'Top left'],
    ['top-right', '↗', 'Top right'],
    ['bottom-left', '↙', 'Bottom left'],
    ['bottom-right', '↘', 'Bottom right'],
];
/** How solid the panel behind the numbers is, in percent. */
export const BACKGROUNDS = [0, 25, 50, 75, 100];

const GROUP = 'readout';

function path() {
    return GLib.build_filenamev([GLib.get_user_config_dir(), 'victus-hub', 'overlay.conf']);
}

export function load() {
    const file = new GLib.KeyFile();
    const read = (get, valid, fallback) => {
        try {
            const value = get();
            return valid(value) ? value : fallback;
        } catch {
            return fallback;
        }
    };
    try {
        file.load_from_file(path(), GLib.KeyFileFlags.NONE);
    } catch {
        // Not saved yet.
    }
    return {
        pinned: read(() => file.get_boolean(GROUP, 'pinned'), () => true, false),
        corner: read(() => file.get_string(GROUP, 'corner'), value => CORNERS.some(([key]) => key === value), 'top-left'),
        background: read(() => file.get_integer(GROUP, 'background'), value => BACKGROUNDS.includes(value), 75),
    };
}

export function save({pinned, corner, background}) {
    const file = new GLib.KeyFile();
    file.set_boolean(GROUP, 'pinned', pinned);
    file.set_string(GROUP, 'corner', corner);
    file.set_integer(GROUP, 'background', background);
    GLib.mkdir_with_parents(GLib.path_get_dirname(path()), 0o700);
    file.save_to_file(path());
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
