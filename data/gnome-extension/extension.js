// Victus Hub's overlay for GNOME, which does not offer wlr-layer-shell. Other
// desktops show the same panel with victus-hub-overlay.

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import {BarLevel} from 'resource:///org/gnome/shell/ui/barLevel.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import * as Daemon from './daemon.js';
import {Graphs, sensorPicker} from './graphs.js';
import {Choices, Readout} from './readout.js';
import {OVERVIEW, Sampler} from './sensors.js';
import * as Settings from './settings.js';
import {column, label, mark, segment} from './widgets.js';

const SHORTCUT = '<Shift>F2';
const PROFILES = [['eco', 'Eco'], ['balanced', 'Balanced'], ['performance', 'Performance']];
const FAN_MODES = [['auto', 'Auto'], ['smart', 'Smart'], ['max', 'Max'], ['custom', 'Custom']];

function percent(value) {
    return Math.max(0, Math.min(1, (value ?? 0) / 100));
}

class Vital {
    constructor(name) {
        this.actor = column({style_class: 'victus-hub-tile'});
        const head = new St.BoxLayout();
        head.add_child(label(name, 'victus-hub-sub', {x_expand: true}));
        this._usage = label('—', 'victus-hub-value');
        head.add_child(this._usage);
        this.actor.add_child(head);
        this._temp = label('—', 'victus-hub-temp');
        this.actor.add_child(this._temp);
        this._bar = new BarLevel({style_class: 'barlevel victus-hub-bar', x_expand: true});
        this.actor.add_child(this._bar);
        this._detail = label('', 'victus-hub-value victus-hub-detail');
        this.actor.add_child(this._detail);
    }

    show(temp, usage, power, fan) {
        this._temp.text = temp === null ? '—' : `${Math.round(temp)} °C`;
        if (temp > 95)
            this._temp.add_style_class_name('victus-hub-hot');
        else
            this._temp.remove_style_class_name('victus-hub-hot');
        this._usage.text = usage === null ? '—' : `${Math.round(usage)}%`;
        this._bar.value = percent(usage);
        this._detail.text = Daemon.vitalDetail(power[0], fan[0]);
    }
}

/** One opening of the overlay. It is built anew each time. */
class Overlay {
    constructor(sampler, graphs, readout, readoutChanged, sideChanged, closed) {
        this._sampler = sampler;
        this._graphs = graphs;
        // The box beside the panel, and which one it is.
        this._side = null;
        this._sideName = '';
        this._choices = null;
        this._readout = readout;
        this._readoutChanged = readoutChanged;
        this._sideChanged = sideChanged;
        this._closed = closed;
        this._cancellable = new Gio.Cancellable();
        this._fan = null;
        this._retryId = 0;

        const monitor = Main.layoutManager.focusMonitor ?? Main.layoutManager.primaryMonitor;
        this._monitor = monitor;
        // Dims the monitor, and a click on it closes the panel.
        this._space = new St.Widget({
            style_class: 'victus-hub-space',
            opacity: 0,
            reactive: true,
            can_focus: true,
            layout_manager: new Clutter.BinLayout(),
            x: monitor.x,
            y: monitor.y,
            width: monitor.width,
            height: monitor.height,
        });
        this._buildPanel();
        this._space.connect('button-press-event', (_actor, event) => {
            const target = global.stage.get_event_actor(event);
            if (this._panel.contains(target) || this._layer.contains(target))
                return Clutter.EVENT_PROPAGATE;
            this.close();
            return Clutter.EVENT_STOP;
        });
        this._space.connect('key-press-event', (_actor, event) => {
            if (event.get_key_symbol() !== Clutter.KEY_Escape)
                return Clutter.EVENT_PROPAGATE;
            this.close();
            return Clutter.EVENT_STOP;
        });

        Main.layoutManager.addTopChrome(this._space);
        this._space.ease({opacity: 255, duration: 150, mode: Clutter.AnimationMode.EASE_OUT_QUAD});
        global.focus_manager.add_group(this._space);
        // Also frees a mouse pointer held by a game.
        this._grab = Main.pushModal(this._space, {actionMode: Shell.ActionMode.POPUP});

        this._graphs.enter(this._layer, monitor, text => this._showStatus(text));
        this._sampler.set(this, OVERVIEW, 1, sensors => this._showSensors(sensors));
        this._follow();
    }

    close() {
        if (!this._space)
            return;
        this._cancellable.cancel();
        this._sampler.delete(this);
        this._graphs.leave();
        if (this._retryId)
            GLib.source_remove(this._retryId);
        this._retryId = 0;
        Main.popModal(this._grab);
        global.focus_manager.remove_group(this._space);
        const space = this._space;
        this._space = null;
        Main.layoutManager.removeChrome(space);
        // Takes a few milliseconds, which the next picture need not wait for.
        GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
            space.destroy();
            return GLib.SOURCE_REMOVE;
        });
        this._closed();
    }

    /** Take a readout into the overlay, where the mouse can move it. */
    hold(readout) {
        const boxes = () => [this._panel, this._side].filter(box => box).map(box => {
            const {x1, y1, x2, y2} = box.get_allocation_box();
            return [x1, y1, x2 - x1, y2 - y1];
        });
        readout.enter(this._layer, this._monitor, boxes, place => this._setReadout(place));
    }

    _buildPanel() {
        this._panel = column({
            style_class: 'victus-hub-panel victus-hub-balanced',
            reactive: true,
            x_align: Clutter.ActorAlign.END,
            y_align: Clutter.ActorAlign.START,
            y_expand: true,
        });
        this._space.add_child(this._panel);
        // Holds what has a place of its own, and lets other clicks through.
        this._layer = new St.Widget({x_expand: true, y_expand: true});
        this._space.add_child(this._layer);

        const head = new St.BoxLayout();
        head.add_child(label('Victus Hub', 'victus-hub-title', {x_expand: true}));
        head.add_child(label('Esc to close', 'victus-hub-sub'));
        this._panel.add_child(head);

        const vitals = new St.Widget({
            style_class: 'victus-hub-vitals',
            layout_manager: new Clutter.BoxLayout({homogeneous: true, spacing: 12}),
        });
        this._cpu = new Vital('CPU');
        this._gpu = new Vital('GPU');
        vitals.add_child(this._cpu.actor);
        vitals.add_child(this._gpu.actor);
        this._panel.add_child(vitals);

        const memory = new St.BoxLayout();
        memory.add_child(label('Memory', 'victus-hub-sub', {x_expand: true}));
        this._ram = label('—', 'victus-hub-value');
        memory.add_child(this._ram);
        this._panel.add_child(memory);
        this._ramBar = new BarLevel({style_class: 'barlevel victus-hub-bar', x_expand: true});
        this._panel.add_child(this._ramBar);

        this._panel.add_child(label('Power mode', 'victus-hub-sub victus-hub-section'));
        const [profiles, profileButtons] = segment(PROFILES, key =>
            this._send(this._profiles, Daemon.setProfile(PROFILES.findIndex(([name]) => name === key), this._cancellable)));
        this._profiles = profileButtons;
        this._panel.add_child(profiles);

        this._panel.add_child(label('Fans', 'victus-hub-sub victus-hub-section'));
        const [fans, fanButtons] = segment(FAN_MODES, key => {
            if (this._fan)
                this._send(this._fans, Daemon.setFanMode(this._fan, key, this._cancellable));
        });
        this._fans = fanButtons;
        this._panel.add_child(fans);

        this._buildReadout();

        this._status = label('', 'victus-hub-status', {visible: false});
        this._status.clutter_text.line_wrap = true;
        this._panel.add_child(this._status);

        const buttons = new St.Widget({
            style_class: 'victus-hub-buttons',
            layout_manager: new Clutter.BoxLayout({homogeneous: true, spacing: 8}),
            x_expand: true,
        });
        const graph = new St.Button({label: 'Graph sensors', style_class: 'victus-hub-open', can_focus: true, x_expand: true});
        graph.connect('clicked', () => this._togglePicker());
        buttons.add_child(graph);
        const app = Shell.AppSystem.get_default().lookup_app('victus-hub.desktop');
        const open = new St.Button({label: 'Open Victus Hub', style_class: 'victus-hub-open', can_focus: true, x_expand: true, visible: app !== null});
        open.connect('clicked', () => {
            this.close();
            app.activate();
        });
        buttons.add_child(open);
        this._panel.add_child(buttons);
    }

    /** Also opens the graphs chosen before. */
    _togglePicker() {
        if (this._closeSide() === 'sensors')
            return;
        this._graphs.open();
        this._openSide('sensors', sensorPicker(this._graphs, () => this._closeSide()));
    }

    _toggleChoices() {
        if (this._closeSide() === 'readout')
            return;
        this._choices = new Choices(this._readout, change => this._setReadout(change), () => this._closeSide());
        this._openSide('readout', this._choices.actor);
    }

    _openSide(name, actor) {
        this._side = actor;
        this._sideName = name;
        this._layer.add_child(actor);
        actor.set_position(Math.max(0, this._panel.x - actor.width - 12), this._panel.y);
        this._sideChanged();
    }

    /** Returns what was open. */
    _closeSide() {
        const name = this._sideName;
        this._side?.destroy();
        this._side = null;
        this._sideName = '';
        this._choices = null;
        if (name)
            this._sideChanged();
        return name;
    }

    _buildReadout() {
        const head = new St.BoxLayout({style_class: 'victus-hub-section'});
        this._readoutTitle = label('', 'victus-hub-sub', {x_expand: true});
        head.add_child(this._readoutTitle);
        this._customize = new St.Button({label: 'Customize', style_class: 'victus-hub-small', can_focus: true});
        this._customize.connect('clicked', () => this._toggleChoices());
        head.add_child(this._customize);
        this._panel.add_child(head);
        const [corners, cornerButtons] = segment([['off', 'Off'], ...Settings.CORNERS], key =>
            this._setReadout(key === 'off' ? {pinned: false} : {pinned: true, corner: key}));
        this._corners = cornerButtons;
        this._panel.add_child(corners);
        this._markReadout();
    }

    _setReadout(change) {
        this._readout = {...this._readout, ...change};
        this._markReadout();
        this._readoutChanged(this._readout).catch(error => {
            if (this._space)
                this._showStatus(error.message);
        });
    }

    _markReadout() {
        const {pinned, corner} = this._readout;
        mark(this._corners, pinned ? corner : 'off');
        this._readoutTitle.text = pinned ? 'Pinned readout · drag to move' : 'Pinned readout';
        this._choices?.mark(this._readout);
        this._customize.opacity = pinned ? 255 : 0;
        this._customize.reactive = pinned;
        this._customize.can_focus = pinned;
        if (!pinned && this._sideName === 'readout')
            this._closeSide();
    }

    _showStatus(text) {
        this._status.text = text;
        this._status.visible = text !== '';
    }

    _showState(state) {
        // Only the first answer has the capabilities.
        const offered = state.capabilities?.fan_modes ?? [];
        if (offered.length > 0) {
            for (const [key, button] of this._fans)
                button.visible = offered.includes(key);
        }
        this._fan = state.fan;
        mark(this._fans, Daemon.fanMode(state.fan));
        const profile = PROFILES[state.profile]?.[0];
        mark(this._profiles, profile);
        for (const [key] of PROFILES)
            this._panel.remove_style_class_name(`victus-hub-${key}`);
        this._panel.add_style_class_name(`victus-hub-${profile ?? 'balanced'}`);
    }

    /** The daemon reports the new state itself, which moves the marks. */
    async _send(buttons, answer) {
        const enable = on => {
            for (const button of buttons.values())
                button.set({reactive: on, opacity: on ? 255 : 128});
        };
        enable(false);
        let text;
        try {
            text = await answer;
        } catch (error) {
            text = error.message;
        }
        if (!this._space)
            return;
        enable(true);
        this._showStatus(text);
    }

    _showSensors(sensors) {
        // `_follow` reports a lost daemon.
        if (!sensors)
            return;
        this._cpu.show(sensors.cpu_temp_c, sensors.cpu_usage_pct, sensors.cpu_power, sensors.cpu_fan);
        this._gpu.show(sensors.gpu_temp_c, sensors.gpu_usage_pct, sensors.gpu_power, sensors.gpu_fan);
        this._ram.text = sensors.ram_used_gb === null ? '—'
            : `${sensors.ram_used_gb.toFixed(1)} / ${Math.round(sensors.ram_total_gb)} GB`;
        this._ramBar.value = percent(sensors.ram_usage_pct);
    }

    /** Show changes made elsewhere, such as by a keyboard shortcut. */
    async _follow() {
        try {
            const state = await Daemon.readState(this._cancellable);
            if (!this._space)
                return;
            this._showState(state);
            this._showStatus('');
            await Daemon.followState(next => {
                if (this._space)
                    this._showState(next);
            }, this._cancellable);
        } catch (error) {
            if (this._space)
                this._showStatus(error.message);
        }
        if (!this._space)
            return;
        this._retryId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 2, () => {
            this._retryId = 0;
            this._follow();
            return GLib.SOURCE_REMOVE;
        });
    }
}

export default class VictusHubExtension extends Extension {
    enable() {
        this._overlay = null;
        this._readout = null;
        this._graphs = null;
        this._action = global.display.grab_accelerator(SHORTCUT, Meta.KeyBindingFlags.IGNORE_AUTOREPEAT);
        if (this._action === Meta.KeyBindingAction.NONE) {
            console.error('Victus Hub: Shift+F2 is already in use');
            return;
        }
        Main.wm.allowKeybinding(Meta.external_binding_name_for_action(this._action),
            Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW | Shell.ActionMode.POPUP);
        this._activatedId = global.display.connect('accelerator-activated', (_display, action) => {
            if (action === this._action)
                this._toggle();
        });
        this._sampler = new Sampler();
        Settings.forget();
        this._graphs = new Graphs(this._sampler);
        this._showReadout(Settings.load());
    }

    disable() {
        this._overlay?.close();
        this._overlay = null;
        this._showReadout({pinned: false});
        this._graphs?.destroy();
        this._graphs = null;
        this._sampler = null;
        if (this._activatedId) {
            global.display.disconnect(this._activatedId);
            this._activatedId = 0;
        }
        if (this._action !== Meta.KeyBindingAction.NONE) {
            Main.wm.allowKeybinding(Meta.external_binding_name_for_action(this._action), Shell.ActionMode.NONE);
            global.display.ungrab_accelerator(this._action);
            this._action = Meta.KeyBindingAction.NONE;
        }
    }

    _toggle() {
        if (this._overlay) {
            this._overlay.close();
            return;
        }
        // The key also arrives while another menu or dialog is open.
        if (Main.actionMode === Shell.ActionMode.POPUP)
            return;
        this._overlay = new Overlay(this._sampler, this._graphs, Settings.load(), readout => {
            this._showReadout(readout);
            return Settings.save(readout);
        }, () => this._readout?.arrange(), () => {
            this._readout?.leave();
            this._overlay = null;
        });
        if (this._readout)
            this._overlay.hold(this._readout);
    }

    _showReadout(settings) {
        if (settings.pinned && this._readout) {
            this._readout.apply(settings);
        } else if (settings.pinned) {
            this._readout = new Readout(settings, this._sampler);
            this._overlay?.hold(this._readout);
        } else if (this._readout) {
            this._readout.destroy();
            this._readout = null;
        }
    }
}
