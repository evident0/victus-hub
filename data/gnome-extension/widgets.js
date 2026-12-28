import Clutter from 'gi://Clutter';
import Meta from 'gi://Meta';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

export function column(params = {}) {
    const box = new St.BoxLayout({x_expand: true, ...params});
    // St.BoxLayout's own property for this has another name since GNOME 48.
    box.layout_manager.orientation = Clutter.Orientation.VERTICAL;
    return box;
}

export function label(text, styleClass, params = {}) {
    return new St.Label({text, style_class: styleClass, y_align: Clutter.ActorAlign.CENTER, ...params});
}

/** A row of buttons of the same width. Returns the row and a Map of buttons. */
export function segment(choices, chosen) {
    const row = new St.Widget({
        style_class: 'victus-hub-segment',
        layout_manager: new Clutter.BoxLayout({homogeneous: true}),
        x_expand: true,
    });
    const buttons = new Map();
    for (const [key, text, name] of choices) {
        const button = new St.Button({
            label: text,
            accessible_name: name ?? text,
            style_class: 'victus-hub-choice',
            can_focus: true,
            x_expand: true,
        });
        button.connect('clicked', () => chosen(key));
        row.add_child(button);
        buttons.set(key, button);
    }
    return [row, buttons];
}

export function mark(buttons, chosen) {
    for (const [key, button] of buttons) {
        if (key === chosen)
            button.add_style_pseudo_class('checked');
        else
            button.remove_style_pseudo_class('checked');
    }
}

/** A fullscreen window could otherwise go to the screen without what is above it. */
function keepComposited(on) {
    // GNOME 48 moved these.
    if (global.compositor.disable_unredirect)
        on ? global.compositor.disable_unredirect() : global.compositor.enable_unredirect();
    else
        on ? Meta.disable_unredirect_for_display(global.display) : Meta.enable_unredirect_for_display(global.display);
}

/** Show an actor above all windows. Clicks go to what is behind it. */
export function addAbove(actor) {
    // On X11 the area would take clicks by itself. GNOME 51 has no X11
    // session, and no such parameter.
    const x11 = Meta.is_wayland_compositor?.() === false;
    Main.layoutManager.addTopChrome(actor, x11 ? {affectsInputRegion: false} : {});
    keepComposited(true);
}

export function removeAbove(actor) {
    keepComposited(false);
    Main.layoutManager.removeChrome(actor);
}
