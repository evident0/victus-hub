// Notes when the frames of the focused window reach GNOME. Xwayland passes on
// no more than the monitor shows, so an X11 game never counts higher than that.
// victus-hub-overlay has the same arithmetic in frames.rs.

import GLib from 'gi://GLib';

/** The 1% low looks this far back, in milliseconds. */
const KEPT = 60000;
/** Without a frame for this long, nothing is being drawn. */
const STILL = 1500;
/** One percent of fewer frames would rest on a handful of them. */
const LEAST_FOR_LOW = 500;
/** Each slice of the graph is a tenth of a second. */
export const SLICES = 100;
const SLICE = 100;

/** When the last frames came, in milliseconds. */
export class FrameTimes {
    constructor() {
        this._times = [];
    }

    add(time) {
        this._times.push(time);
    }

    clear() {
        this._times = [];
    }

    /**
     * The frame rate, the rate that 99 % of the frames of the last minute
     * reach, and the slowest frame in each slice of the last ten seconds.
     */
    read(now) {
        const old = this._times.findIndex(time => time >= now - KEPT);
        if (old !== 0)
            this._times.splice(0, old < 0 ? this._times.length : old);
        const times = this._times;
        const newest = times.at(-1);
        if (times.length < 2 || now - newest > STILL)
            return {fps: null, low: null, graph: []};
        let first = times.length - 1;
        while (first > 0 && times[first - 1] >= newest - 1000)
            first--;
        const span = newest - times[first];
        const fps = span > 0 ? (times.length - 1 - first) * 1000 / span : null;

        const graph = new Array(SLICES).fill(null);
        const lengths = new Float64Array(times.length - 1);
        let count = 0;
        for (let i = 1; i < times.length; i++) {
            const length = times[i] - times[i - 1];
            // Longer is a loading screen, not a frame.
            if (length >= 1000)
                continue;
            lengths[count++] = length;
            const slice = SLICES - 1 - Math.floor((newest - times[i]) / SLICE);
            if (slice >= 0)
                graph[slice] = Math.max(graph[slice] ?? 0, length);
        }
        let low = null;
        if (count >= LEAST_FOR_LOW) {
            // Sorting numbers without a function of ours is fast.
            const length = lengths.subarray(0, count).sort()[Math.floor(count * 99 / 100)];
            low = length > 0 ? 1000 / length : null;
        }
        return {fps, low, graph};
    }
}

export class FrameCounter {
    constructor() {
        this._actor = null;
        this._frames = new FrameTimes();
        global.display.connectObject('notify::focus-window', () => this._follow(), this);
        this._follow();
    }

    destroy() {
        global.display.disconnectObject(this);
        this._actor?.disconnectObject(this);
        this._actor = null;
    }

    _follow() {
        const actor = global.display.focus_window?.get_compositor_private() ?? null;
        if (actor === this._actor)
            return;
        this._actor?.disconnectObject(this);
        this._actor = actor;
        this._frames.clear();
        this._actor?.connectObject(
            'damaged', () => this._frames.add(GLib.get_monotonic_time() / 1000),
            'destroy', () => (this._actor = null), this);
    }

    read() {
        // A new window can get the focus before it has an actor.
        this._follow();
        return this._frames.read(GLib.get_monotonic_time() / 1000);
    }
}
