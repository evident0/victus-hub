// The sensors that can be graphed, with the names and ranges of the Sensors
// page in Victus Hub, and one reader for all parts of the overlay.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import * as Daemon from './daemon.js';

const CPU = [0xf0, 0x4b, 0x4b];
const GPU = [0x3a, 0xae, 0xef];
const BOARD = [0x06, 0xb4, 0x8a];

const reading = (sensors, key) => sensors[key.replace('-', '_')]?.[0] ?? '';

function sensor(key, name, unit, max, color, field = null) {
    return {
        key, name, unit, max, color,
        value(sensors) {
            const value = field ? sensors[field] : parseFloat(reading(sensors, key));
            return Number.isFinite(value) ? value : null;
        },
        text(sensors) {
            const text = reading(sensors, key);
            return (unit === '°C' ? text.replace(' C', ' °C') : text) || '—';
        },
    };
}

export const SENSORS = [
    sensor('cpu-temp', 'CPU Temp', '°C', 100, CPU, 'cpu_temp_c'),
    sensor('cpu-usage', 'CPU Usage', '%', 100, CPU, 'cpu_usage_pct'),
    sensor('cpu-power', 'CPU Power', 'W', 80, CPU),
    sensor('gpu-temp', 'GPU Temp', '°C', 100, GPU, 'gpu_temp_c'),
    sensor('gpu-usage', 'GPU Usage', '%', 100, GPU, 'gpu_usage_pct'),
    sensor('gpu-power', 'GPU Power', 'W', 120, GPU),
    sensor('cpu-fan', 'CPU Fan', 'RPM', 6000, BOARD),
    sensor('gpu-fan', 'GPU Fan', 'RPM', 6000, BOARD),
    sensor('pwm-value', 'HP PWM Value', 'PWM', 255, BOARD),
    sensor('ram-usage', 'RAM Usage', 'GB', 64, CPU, 'ram_used_gb'),
];

/** What the panel and the readout show. */
export const OVERVIEW = ['cpu-temp', 'cpu-usage', 'cpu-power', 'gpu-temp', 'gpu-usage', 'gpu-power', 'cpu-fan', 'gpu-fan', 'ram-usage'];

/**
 * Asks for everything its users need in one request. The daemon works out the
 * CPU usage since the last request, and lets go of the GPU after a request
 * without it, so separate requests would disturb each other.
 */
export class Sampler {
    constructor() {
        this._users = new Map();
        this._timerId = 0;
        this._soonId = 0;
        this._ticks = 0;
        this._sampling = false;
        this._cancellable = null;
    }

    /** Call `show` with the sensors, or with null when they cannot be read. */
    set(user, keys, seconds, show) {
        this._users.set(user, {keys, seconds, show});
        this._cancellable ??= new Gio.Cancellable();
        this._timerId ||= GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 1, () => {
            this._ticks++;
            const seconds = Math.min(...[...this._users.values()].map(user => user.seconds));
            if (this._ticks % seconds === 0)
                this._sample();
            return GLib.SOURCE_CONTINUE;
        });
        this._soonId ||= GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            this._soonId = 0;
            this._sample();
            return GLib.SOURCE_REMOVE;
        });
    }

    delete(user) {
        if (!this._users.delete(user) || this._users.size > 0)
            return;
        GLib.source_remove(this._timerId);
        this._timerId = 0;
        if (this._soonId)
            GLib.source_remove(this._soonId);
        this._soonId = 0;
        this._cancellable.cancel();
        this._cancellable = null;
        Daemon.releaseSensors().catch(() => {});
    }

    async _sample() {
        if (this._sampling)
            return;
        this._sampling = true;
        const cancellable = this._cancellable;
        const keys = new Set([...this._users.values()].flatMap(user => user.keys));
        let sensors = null;
        try {
            sensors = await Daemon.readSensors([...keys], cancellable);
        } catch {
            // The users show that there is nothing.
        }
        this._sampling = false;
        if (cancellable.is_cancelled())
            return;
        for (const {show} of [...this._users.values()])
            show(sensors);
    }
}
