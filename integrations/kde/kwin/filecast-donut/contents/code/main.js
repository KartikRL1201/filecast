// KWin 6 script: centers the FileCast Donut window on the cursor, removes its frame,
// pins it to the current Activity and virtual desktop, and keeps it above the file manager.

function isDonut(w) {
    return (
        String(w.resourceClass).toLowerCase() === "filecast-donut" ||
        w.caption === "FileCast Donut"
    );
}

function centreOnCursor(w) {
    var p = workspace.cursorPos;
    var g = w.frameGeometry;
    var x = Math.round(p.x - g.width / 2);
    var y = Math.round(p.y - g.height / 2);
    if (g.x !== x || g.y !== y) {
        w.frameGeometry = { x: x, y: y, width: g.width, height: g.height };
    }
}

function moveToCurrentSpace(w) {
    var activity = workspace.currentActivity;
    if (activity) {
        w.activities = [activity];
    }
    if (workspace.currentDesktop) {
        w.desktops = [workspace.currentDesktop];
    }
}

function styleOverlay(w) {
    w.noBorder = true;
    w.keepAbove = true;
    w.skipTaskbar = true;
    w.skipPager = true;
    w.skipSwitcher = true;
    workspace.raiseWindow(w);
    // Give keyboard focus so Esc/Tab work immediately and clicking outside triggers FocusOut/unactivate.
    workspace.activeWindow = w;
}

workspace.windowAdded.connect(function (w) {
    if (!isDonut(w)) {
        return;
    }
    var retries = 4;
    moveToCurrentSpace(w);
    styleOverlay(w);
    centreOnCursor(w);
    w.frameGeometryChanged.connect(function () {
        if (retries > 0) {
            retries--;
            centreOnCursor(w);
            styleOverlay(w);
        }
    });
});
