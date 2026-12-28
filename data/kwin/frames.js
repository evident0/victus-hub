// Counts the frames of the active window, which only KWin sees. The overlay
// loads this while the readout is pinned, and fills in the first two lines.
const SERVICE = "@SERVICE@";
const OVERLAY_PID = Number("@PID@");

let followed = null;
let frames = 0;
let since = Date.now();

function count() {
    frames++;
}

function follow(window) {
    // The overlay itself is active while its panel is open.
    if (window && window.pid === OVERLAY_PID)
        return;
    if (followed)
        followed.damaged.disconnect(count);
    followed = window;
    if (followed)
        followed.damaged.connect(count);
    frames = 0;
    since = Date.now();
}

workspace.windowActivated.connect(follow);
workspace.windowRemoved.connect(window => {
    if (window === followed)
        followed = null;
});
follow(workspace.activeWindow);

const timer = new QTimer();
timer.interval = 1000;
timer.timeout.connect(() => {
    const now = Date.now();
    const fps = followed ? Math.round(frames * 1000 / Math.max(1, now - since)) : 0;
    callDBus(SERVICE, "/io/github/evident0/VictusHub/Frames", "io.github.evident0.VictusHub.Frames", "Show", String(fps));
    frames = 0;
    since = now;
});
timer.start();
