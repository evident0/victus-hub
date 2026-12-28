// KWin keeps a fullscreen window above the panels only while it is active, and
// the overlay is active while it is open. This keeps a game above them until
// the overlay closes. It also tells the overlay how much of each monitor the
// panels leave, which Wayland does not.
const SERVICE = "@SERVICE@";
const OVERLAY_PID = Number("@PID@");

let last = null;
let raised = null;

function isOverlay(window) {
    return window && window.pid === OVERLAY_PID;
}

function restore() {
    if (raised)
        raised.keepAbove = false;
    raised = null;
}

function tellAreas() {
    const areas = workspace.screens.map(screen => {
        const area = workspace.clientArea(KWin.MaximizeArea, screen, workspace.currentDesktop);
        return [screen.name, area.x - screen.geometry.x, area.y - screen.geometry.y, area.width, area.height].join("\t");
    });
    callDBus(SERVICE, "/io/github/evident0/VictusHub/Stacking", "io.github.evident0.VictusHub.Script", "Show", areas.join("\n"));
}

function activated(window) {
    if (isOverlay(window))
        tellAreas();
    if (!isOverlay(window)) {
        // There is none for a moment while the overlay closes.
        if (window) {
            restore();
            last = window;
        }
        return;
    }
    if (raised || !last || !last.fullScreen || last.keepAbove || last.output !== window.output)
        return;
    raised = last;
    raised.keepAbove = true;
    workspace.raiseWindow(raised);
}

workspace.windowActivated.connect(activated);
workspace.windowRemoved.connect(window => {
    if (window === last)
        last = null;
    if (window === raised)
        raised = null;
    if (isOverlay(window) && !isOverlay(workspace.activeWindow))
        restore();
});

tellAreas();
if (isOverlay(workspace.activeWindow)) {
    // The overlay was faster. The window it covers is the highest one.
    last = workspace.stackingOrder.filter(window => window.normalWindow && !isOverlay(window) && !window.minimized).pop() || null;
}
activated(workspace.activeWindow);
