// Notes when the frames of the focused window reach GNOME. Xwayland passes on
// no more than the monitor shows, so an X11 game never counts higher than that.
// victus-hub-overlay has the same arithmetic in frames.rs.

import GLib from 'gi://GLib';

/** The 1% low looks this far back, in milliseconds. */
const KEPT = 60000;
/** Without a frame for this long, nothing is being drawn. */
const STILL = 1500;
/** Longer is a loading screen, not a frame. */
const LONGEST = 1000;
/** One percent of fewer frames would rest on a handful of them. */
const LEAST_FOR_LOW = 500;
/** Each slice of the graph is a tenth of a second. */
export const SLICES = 100;
const SLICE = 100;
/** A minute at 600 FPS. Of a faster game, only the newest frames are kept. */
const MOST = 36000;
/** Frame lengths are counted in steps of a fiftieth of a millisecond. */
const STEPS = 50;

/**
 * When the last frames came, in milliseconds. The desktop cannot draw while
 * this runs, so nothing here goes through the whole minute: each length is
 * counted when its frame comes, and taken back when the frame is too old.
 */
export class FrameTimes {
    constructor() {
        // A ring, so that nothing is allocated for a frame.
        this._times = new Float64Array(MOST);
        this._counts = new Uint32Array(LONGEST * STEPS + 1);
        this.clear();
    }

    clear() {
        this._first = 0;
        this._size = 0;
        this._lengths = 0;
        this._counts.fill(0);
    }

    _at(index) {
        return this._times[(this._first + index) % MOST];
    }

    /** Count the length of the frame at `index`, or take it back. */
    _count(index, by) {
        const length = this._at(index) - this._at(index - 1);
        if (length < 0 || length >= LONGEST)
            return;
        this._counts[Math.round(length * STEPS)] += by;
        this._lengths += by;
    }

    _drop() {
        if (this._size > 1)
            this._count(1, -1);
        this._first = (this._first + 1) % MOST;
        this._size--;
    }

    add(time) {
        if (this._size === MOST)
            this._drop();
        this._times[(this._first + this._size) % MOST] = time;
        this._size++;
        if (this._size > 1)
            this._count(this._size - 1, 1);
    }

    /** The length that 99 % of the frames do not exceed. */
    _slow() {
        let left = this._lengths - Math.floor(this._lengths * 99 / 100);
        for (let step = this._counts.length - 1; step > 0; step--) {
            left -= this._counts[step];
            if (left <= 0)
                return step / STEPS;
        }
        return 0;
    }

    /**
     * The frame rate, the rate that 99 % of the frames of the last minute
     * reach, and the slowest frame in each slice of the last ten seconds.
     */
    read(now) {
        while (this._size > 0 && this._at(0) < now - KEPT)
            this._drop();
        const last = this._size - 1;
        const newest = last < 0 ? 0 : this._at(last);
        if (last < 1 || now - newest > STILL)
            return {fps: null, low: null, graph: []};
        let first = last;
        while (first > 0 && this._at(first - 1) >= newest - 1000)
            first--;
        const span = newest - this._at(first);
        const fps = span > 0 ? (last - first) * 1000 / span : null;

        const graph = new Array(SLICES).fill(null);
        for (let i = last; i > 0; i--) {
            const time = this._at(i);
            const slice = SLICES - 1 - Math.floor((newest - time) / SLICE);
            if (slice < 0)
                break;
            const length = time - this._at(i - 1);
            if (length < LONGEST)
                graph[slice] = Math.max(graph[slice] ?? 0, length);
        }
        const slow = this._lengths >= LEAST_FOR_LOW ? this._slow() : 0;
        return {fps, low: slow > 0 ? 1000 / slow : null, graph};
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
