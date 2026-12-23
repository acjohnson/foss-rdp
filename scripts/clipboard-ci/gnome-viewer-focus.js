// GNOME Shell CI automation: activate fixture windows and record focus and
// PNG offer metadata. Clipboard bytes are read only by independent GTK apps.
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

export function init() {
    const runtime = GLib.get_user_runtime_dir();
    const request = `${runtime}/foss-rdp-focus-window`;
    let focusEpoch = 0;
    let pngSequence = 0;
    const focus = () => `${focusEpoch} ${global.display.focus_window?.get_pid() ?? 0}`;
    global.display.connect('notify::focus-window', () => {
        focusEpoch++;
        GLib.file_set_contents(`${runtime}/foss-rdp-focus-state`, focus());
    });
    global.display.get_selection().connect('owner-changed', (_selection, type, source) => {
        if (type === Meta.SelectionType.CLIPBOARD && source?.get_mimetypes().includes('image/png')) {
            pngSequence++;
            GLib.file_set_contents(`${runtime}/foss-rdp-png-publication`, `${pngSequence} ${focus()}`);
        }
    });
    GLib.timeout_add(GLib.PRIORITY_DEFAULT, 50, () => {
        if (!GLib.file_test(request, GLib.FileTest.EXISTS))
            return GLib.SOURCE_CONTINUE;
        const [, data] = GLib.file_get_contents(request);
        const pid = Number(new TextDecoder().decode(data));
        const window = global.display.get_tab_list(Meta.TabList.NORMAL_ALL, null)
            .find(w => w.get_pid() === pid);
        if (window) {
            Main.activateWindow(window);
            GLib.unlink(request);
        }
        return GLib.SOURCE_CONTINUE;
    });
}

// The harness stops Shell when the tests finish.
export async function run() {
    await new Promise(() => {});
}
