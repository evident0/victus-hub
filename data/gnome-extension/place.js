// Where the readout goes. victus-hub-overlay has the same rules in
// readout_place.rs. Everything is in whole pixels before the monitor's scale,
// and counted from its top left corner.

/** The readout takes a place at an edge when it is dragged this close to it. */
const SNAP = 30;
/** The outline of that place is shown from here on. */
const NEAR = 120;
/** A shorter movement is a click. */
export const LEAST = 4;

/** Across and down, -1 is left or top, 0 the middle, and 1 right or bottom. */
export const EDGES = {
    'top-left': [-1, -1],
    'top': [0, -1],
    'top-right': [1, -1],
    'left': [-1, 0],
    'right': [1, 0],
    'bottom-left': [-1, 1],
    'bottom': [0, 1],
    'bottom-right': [1, 1],
};
/** The corner of a readout that was dropped somewhere else. */
export const FREE = 'free';

/** Keeps a readout of this size on the monitor. */
function keep([x, y], [width, height], monitor) {
    return [Math.max(0, Math.min(x, monitor[0] - width)), Math.max(0, Math.min(y, monitor[1] - height))];
}

/** `area` is the monitor without the top bar and docks: x, y, width, height. */
function atEdge([across, down], [width, height], area) {
    // Half a pixel goes up, as in KWin.
    const part = (free, side) => Math.floor((free * (side + 1) + 1) / 2);
    return [area[0] + part(area[2] - width, across), area[1] + part(area[3] - height, down)];
}

/** The closest place at an edge, and the square of the distance. */
function closest(at, size, area) {
    let best = null;
    for (const [corner, sides] of Object.entries(EDGES)) {
        const [x, y] = atEdge(sides, size, area);
        const distance = (x - at[0]) ** 2 + (y - at[1]) ** 2;
        if (!best || distance < best.distance)
            best = {corner, at: [x, y], distance};
    }
    return best;
}

/** Left of what it would cover, so that both can be used. */
export function beside([left, y], [width, height], others) {
    let x = left;
    for (const other of others.map(box => box.map(Math.round))) {
        if (x < other[0] + other[2] && other[0] < x + width && y < other[1] + other[3] && other[1] < y + height)
            x = other[0] - width;
    }
    return [Math.max(0, x), y];
}

export function place({corner, x, y}, size, monitor, area) {
    return corner === FREE ? keep([x, y], size, monitor) : atEdge(EDGES[corner], size, area);
}

/**
 * Where a readout goes that was at `start` and is dragged this far. `outline`
 * is the place at an edge it has or is close to, or null.
 */
export function drag(start, [right, down], size, monitor, area) {
    const at = keep([Math.round(start[0] + right), Math.round(start[1] + down)], size, monitor);
    const edge = closest(at, size, area);
    const outline = edge.distance <= NEAR ** 2 ? edge.at : null;
    if (edge.distance <= SNAP ** 2)
        return {corner: edge.corner, at: edge.at, outline};
    return {corner: FREE, at, outline};
}
