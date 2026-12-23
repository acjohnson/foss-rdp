// GNOME Shell's CI automation entry point. This fixture only activates a
// window by its process ID; it never looks at the compositor's clipboard.
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

export function init() {
    const request = `${GLib.get_user_runtime_dir()}/foss-rdp-focus-window`;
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
