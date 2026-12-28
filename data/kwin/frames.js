// Notes when the frames of the active window come, which only KWin sees. The
// overlay loads this while the readout shows them, and fills in the first two
// lines.
const SERVICE = "@SERVICE@";
const OVERLAY_PID = Number("@PID@");

let followed = null;
// Counts the windows followed, so that the overlay does not mix their frames.
let number = 0;
let times = [];

function note() {
    times.push(Date.now());
}

function follow(window) {
    // The overlay itself is active while its panel is open.
    if (window === followed || (window && window.pid === OVERLAY_PID))
        return;
    if (followed)
        followed.damaged.disconnect(note);
    followed = window;
    if (followed)
        followed.damaged.connect(note);
    number++;
    times = [];
}

workspace.windowActivated.connect(follow);
workspace.windowRemoved.connect(window => {
    if (window !== followed)
        return;
    followed = null;
    number++;
    times = [];
});
follow(workspace.activeWindow);

const timer = new QTimer();
timer.interval = 1000;
timer.timeout.connect(() => {
    const now = Date.now();
    // The clock can be set back.
    const ago = times.map(time => Math.max(0, now - time));
    times = [];
    callDBus(SERVICE, "/io/github/evident0/VictusHub/Frames", "io.github.evident0.VictusHub.Frames", "Show", [number, now, ...ago].join(" "));
});
timer.start();
