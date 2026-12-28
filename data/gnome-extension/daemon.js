// Requests to victus-hubd. Each connection carries one request.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

Gio._promisify(Gio.SocketClient.prototype, 'connect_async', 'connect_finish');
Gio._promisify(Gio.OutputStream.prototype, 'write_all_async', 'write_all_finish');
Gio._promisify(Gio.DataInputStream.prototype, 'read_line_async', 'read_line_finish');

const SENSORS = 'sensors\tcpu-temp,cpu-usage,cpu-power,gpu-temp,gpu-usage,gpu-power,cpu-fan,gpu-fan,ram-usage';
const WARNING = 'Warning: ';

function socketPath() {
    return GLib.getenv('VICTUS_HUB_SOCKET') || '/run/victus-hubd/victus-hub.sock';
}

async function open(request, timeout, cancellable) {
    const client = new Gio.SocketClient({timeout});
    const connection = await client.connect_async(Gio.UnixSocketAddress.new(socketPath()), cancellable);
    const text = new TextEncoder().encode(`${request}\n`);
    await connection.get_output_stream().write_all_async(text, GLib.PRIORITY_DEFAULT, cancellable);
    const lines = new Gio.DataInputStream({base_stream: connection.get_input_stream()});
    return {connection, lines};
}

/** The next line, or null at the end. */
async function readLine(lines, cancellable) {
    const [line] = await lines.read_line_async(GLib.PRIORITY_DEFAULT, cancellable);
    // Another extension may have set up this method to return text.
    return line === null || typeof line === 'string' ? line : new TextDecoder().decode(line);
}

/** The body of an "OK" line. Throws the message of an "ERR" line. */
export function parseAnswer(line) {
    const [, tag, body] = /^([^\t]*)\t?([^]*)$/.exec((line ?? '').trim());
    if (tag !== 'OK')
        throw new Error(body || 'No answer from the Victus Hub daemon');
    return body;
}

export async function ask(request, timeout, cancellable) {
    const {connection, lines} = await open(request, timeout, cancellable);
    try {
        return parseAnswer(await readLine(lines, cancellable));
    } finally {
        connection.close(null);
    }
}

export async function readState(cancellable) {
    return JSON.parse(await ask('get-state', 2, cancellable));
}

export async function readSensors(cancellable) {
    return JSON.parse(await ask(SENSORS, 2, cancellable));
}

/** Without a reader the daemon lets the GPU sleep again. */
export async function releaseSensors() {
    await ask('sensors', 2, null);
}

/** Call `changed` with each new state until the connection ends. */
export async function followState(changed, cancellable) {
    const {connection, lines} = await open('shortcut-events', 0, cancellable);
    try {
        parseAnswer(await readLine(lines, cancellable));
        let line;
        while ((line = await readLine(lines, cancellable)) !== null) {
            if (line.startsWith('STATE\t'))
                changed(JSON.parse(line.slice(6)));
        }
    } finally {
        connection.close(null);
    }
}

/** Resolves to a warning, or to an empty text. */
export async function setProfile(index, cancellable) {
    // Changing the mode can take several seconds.
    const message = await ask(`set-profile\t${index}`, 60, cancellable);
    return message.startsWith(WARNING) ? message : '';
}

export async function setFanMode(fan, mode, cancellable) {
    await ask(`fan-config\t${JSON.stringify(withFanMode(fan, mode))}`, 10, cancellable);
    return '';
}

/** Same rules as `FanMode::from_config` in victus-core. */
export function fanMode(fan) {
    if (fan.manual_preset === 'max')
        return 'max';
    if (fan.manual_preset === 'auto' || !fan.custom_curve_enabled)
        return 'auto';
    return fan.smart_curve_enabled ? 'smart' : 'custom';
}

/** Same result as `fan_mode_steps` in victus-core. */
export function withFanMode(fan, mode) {
    const curve = mode === 'smart' || mode === 'custom';
    return {
        ...fan,
        manual_preset: curve ? null : mode,
        custom_curve_enabled: curve,
        smart_curve_enabled: mode === 'smart',
    };
}

/** Power draw and fan speed, without what the laptop does not report. */
export function vitalDetail(power, fan) {
    const watts = parseFloat(power);
    const rpm = parseFloat(fan);
    const parts = [];
    if (watts > 0)
        parts.push(`${Math.round(watts)} W`);
    if (!Number.isNaN(rpm))
        parts.push(`${Math.round(rpm)} RPM`);
    return parts.join(' · ');
}
