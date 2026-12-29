import Clutter from 'gi://Clutter';
import Meta from 'gi://Meta';
import Pango from 'gi://Pango';
import St from 'gi://St';

import {CheckBox} from 'resource:///org/gnome/shell/ui/checkBox.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

/** How many of the monitor's pixels one of ours has. */
export const scale = () => St.ThemeContext.get_for_stage(global.stage).scale_factor;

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

/** `changed` gets whether the box is checked. */
export function checkBox(name, on, changed) {
    const check = new CheckBox(name);
    check.add_style_class_name('victus-hub-check');
    check.getLabelActor().ellipsize = Pango.EllipsizeMode.NONE;
    check.checked = on;
    check.connect('clicked', () => changed(check.checked));
    return check;
}

/** A box beside the panel, with a title and a button that closes it. */
export function sideBox(title, close) {
    const box = column({style_class: 'victus-hub-picker', reactive: true, x_expand: false});
    const head = new St.BoxLayout({style_class: 'victus-hub-graphs-title'});
    head.add_child(label(title, 'victus-hub-title', {x_expand: true}));
    const button = new St.Button({label: '✕', accessible_name: 'Close list', style_class: 'victus-hub-small', can_focus: true});
    button.connect('clicked', close);
    head.add_child(button);
    box.add_child(head);
    return box;
}

/** Call `move` with the distance while an actor is dragged, and then `done`. */
export function onDrag(actor, begin, move, done) {
    let from = null;
    let grab = null;
    const end = () => {
        grab?.dismiss();
        grab = null;
        from = null;
    };
    actor.connect('button-press-event', (_actor, event) => {
        if (event.get_button() !== Clutter.BUTTON_PRIMARY || grab)
            return Clutter.EVENT_PROPAGATE;
        from = event.get_coords();
        grab = global.stage.grab(actor);
        begin();
        return Clutter.EVENT_STOP;
    });
    actor.connect('motion-event', (_actor, event) => {
        if (!grab)
            return Clutter.EVENT_PROPAGATE;
        const [x, y] = event.get_coords();
        move((x - from[0]) / scale(), (y - from[1]) / scale());
        return Clutter.EVENT_STOP;
    });
    actor.connect('button-release-event', () => {
        if (!grab)
            return Clutter.EVENT_PROPAGATE;
        end();
        done();
        return Clutter.EVENT_STOP;
    });
    // The overlay can be closed with a key in the middle of a drag.
    actor.connect('notify::mapped', end);
    actor.connect('destroy', end);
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
