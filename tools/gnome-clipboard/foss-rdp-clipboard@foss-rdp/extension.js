import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const LIMIT = 64 * 1024;
const PNG_LIMIT = 4 * 1024 * 1024;
const PNG = 'image/png';
const HTML = 'text/html';
const TIMEOUT_MS = 1000;
const MAX_CONNECTIONS = 8;
const MIME = 'text/plain;charset=utf-8';
const TYPES = [MIME, 'UTF8_STRING', 'text/plain'];
const CLIPBOARD = Meta.SelectionType.CLIPBOARD;
const OK = 0;
const NO_TEXT = 1;
const ERROR = 2;

function asyncCall(object, start, finish, args) {
    return new Promise((resolve, reject) => {
        object[start](...args, (source, result) => {
            try {
                resolve(source[finish](result));
            } catch (error) {
                reject(error);
            }
        });
    });
}

async function readExact(stream, length, cancel) {
    const data = new Uint8Array(length);
    let offset = 0;
    while (offset < length) {
        const bytes = await asyncCall(stream, 'read_bytes_async', 'read_bytes_finish',
            [length - offset, GLib.PRIORITY_DEFAULT, cancel]);
        const chunk = bytes.get_data();
        if (chunk.length === 0)
            throw new Error('Incomplete clipboard request');
        data.set(chunk, offset);
        offset += chunk.length;
    }
    return data;
}

function reply(stream, status, cancel, data = new Uint8Array()) {
    const frame = new Uint8Array(5 + data.length);
    frame[0] = status;
    new DataView(frame.buffer).setUint32(1, data.length);
    frame.set(data, 5);
    return asyncCall(stream, 'write_all_async', 'write_all_finish',
        [frame, GLib.PRIORITY_DEFAULT, cancel]);
}

// GJS cannot implement a Mutter vfunc that takes an async callback. Load
// the optional, ABI-matched native selection source if installed.
let richSource = null;
const nativeRoot = Gio.File.new_for_uri(import.meta.url).get_parent().get_child('native').get_path();
if (GLib.file_test(nativeRoot, GLib.FileTest.IS_DIR)) {
    try {
        // Newer GJS uses GLib's GIRepository 3.0 default instance. Older
        // GNOME Shell releases use the static GIRepository 2.0 path API.
        let repository;
        let pathApi;
        try {
            const {default: GIRepository} = await import('gi://GIRepository?version=3.0');
            repository = GIRepository.Repository.dup_default();
            pathApi = repository;
        } catch (_) {
            const {default: GIRepository} = await import('gi://GIRepository?version=2.0');
            repository = GIRepository.Repository.get_default();
            pathApi = GIRepository.Repository;
        }
        const abi = repository.get_version('Meta');
        if (!/^\d+$/.test(abi))
            throw new Error('unknown Mutter ABI');
        const nativePath = `${nativeRoot}/${abi}`;
        if (!GLib.file_test(`${nativePath}/FossClipboard-1.0.typelib`, GLib.FileTest.IS_REGULAR))
            throw new Error(`no bundled module for Mutter ABI ${abi}`);
        pathApi.prepend_search_path(nativePath);
        pathApi.prepend_library_path(nativePath);
        const {default: FossClipboard} = await import('gi://FossClipboard?version=1.0');
        if (typeof FossClipboard.rich_source_new !== 'function')
            throw new Error('native selection constructor unavailable');
        richSource = FossClipboard.rich_source_new;
        console.info('Foss RDP clipboard: native HTML selection source loaded');
    } catch (error) {
        // Module load errors do not contain any clipboard data.
        console.warn(`Foss RDP clipboard: native HTML selection source unavailable: ${error.message}`);
    }
}

async function readSelection(selection, mime, limit, cancel) {
    const stream = Gio.MemoryOutputStream.new_resizable();
    await asyncCall(selection, 'transfer_async', 'transfer_finish',
        [CLIPBOARD, mime, limit + 1, stream, cancel]);
    stream.close(null);
    const bytes = stream.steal_as_bytes().get_data();
    return bytes.length > limit ? null : bytes;
}

function packText(text, html) {
    const bytes = new Uint8Array(4 + text.length + html.length);
    new DataView(bytes.buffer).setUint32(0, text.length);
    bytes.set(text, 4);
    bytes.set(html, 4 + text.length);
    return bytes;
}

export default class ClipboardExtension extends Extension {
    enable() {
        // GNOME Shell owns this clipboard. No input simulation or focus changes.
        const display = GLib.path_get_basename(GLib.getenv('WAYLAND_DISPLAY') ?? '');
        if (!/^wayland-[A-Za-z0-9_-]+$/.test(display))
            throw new Error('Foss RDP Clipboard requires a GNOME Wayland session');
        this._path = GLib.build_filenamev([
            GLib.get_user_runtime_dir(), `foss-rdp-clipboard-${display}.sock`,
        ]);
        this._selection = global.display.get_selection();
        this._serial = 0;
        this._ownerSignal = this._selection.connect('owner-changed', (_selection, type) => {
            if (type === CLIPBOARD)
                this._serial++;
        });
        this._clients = new Set();
        this._owner = null;
        this._socket = new Gio.SocketService();
        this._socket.add_address(Gio.UnixSocketAddress.new(this._path),
            Gio.SocketType.STREAM, Gio.SocketProtocol.DEFAULT, null);
        this._socket.connect('incoming', (_service, connection) => {
            if (this._clients.size >= MAX_CONNECTIONS) {
                connection.close(null);
                return true;
            }
            void this._serve(connection);
            return true;
        });
        this._socket.start();
    }

    disable() {
        this._socket?.stop();
        this._socket?.close();
        this._socket = null;
        for (const cancel of this._clients ?? [])
            cancel.cancel();
        if (this._owner !== null)
            this._selection?.unset_owner(CLIPBOARD, this._owner);
        this._owner = null;
        if (this._ownerSignal)
            this._selection?.disconnect(this._ownerSignal);
        this._ownerSignal = 0;
        this._selection = null;
        if (this._path) {
            try {
                Gio.File.new_for_path(this._path).delete(null);
            } catch (_) {
                // The listener may already have been removed at session exit.
            }
        }
        this._path = null;
    }

    async _serve(connection) {
        const cancel = new Gio.Cancellable();
        const clients = this._clients;
        clients.add(cancel);
        const timeout = GLib.timeout_add(GLib.PRIORITY_DEFAULT, TIMEOUT_MS, () => {
            cancel.cancel();
            return GLib.SOURCE_REMOVE;
        });
        const input = connection.get_input_stream();
        const output = connection.get_output_stream();
        let op;
        try {
            const header = await readExact(input, 5, cancel);
            const length = new DataView(header.buffer).getUint32(1);
            op = header[0];
            const limit = op === 4 || op === 5 ? PNG_LIMIT : op === 7 ? 2 * LIMIT + 4 : LIMIT;
            if (length > limit || (op !== 2 && op !== 5 && op !== 7 && length !== 0)) {
                await reply(output, ERROR, cancel);
                return;
            }
            switch (op) {
            case 0:
                await reply(output, OK, cancel); // Capability probe never reads clipboard data.
                break;
            case 3:
                await reply(output, OK, cancel); // PNG support probe.
                break;
            case 1:
            case 4: {
                const types = this._selection.get_mimetypes(CLIPBOARD) ?? [];
                const mime = (op === 4 ? [PNG] : TYPES).find(type => types.includes(type));
                if (mime === undefined) {
                    await reply(output, NO_TEXT, cancel);
                    break;
                }
                const stream = Gio.MemoryOutputStream.new_resizable();
                await asyncCall(this._selection, 'transfer_async', 'transfer_finish',
                    [CLIPBOARD, mime, limit + 1, stream, cancel]);
                stream.close(null);
                const bytes = stream.steal_as_bytes().get_data();
                if (bytes.length > limit) {
                    await reply(output, NO_TEXT, cancel);
                } else {
                    await reply(output, OK, cancel, bytes);
                }
                break;
            }
            case 6: {
                const selection = this._selection;
                const serial = this._serial;
                const types = selection.get_mimetypes(CLIPBOARD) ?? [];
                const mime = TYPES.find(type => types.includes(type));
                if (mime === undefined || !types.includes(HTML)) {
                    await reply(output, NO_TEXT, cancel);
                    break;
                }
                const text = await readSelection(selection, mime, LIMIT, cancel);
                const html = await readSelection(selection, HTML, LIMIT, cancel);
                if (serial !== this._serial || text === null || html === null) {
                    await reply(output, NO_TEXT, cancel);
                    break;
                }
                await reply(output, OK, cancel, packText(text, html));
                break;
            }
            case 7: {
                const bytes = await readExact(input, length, cancel);
                if (richSource === null || length < 4) {
                    await reply(output, ERROR, cancel);
                    break;
                }
                const boundary = 4 + new DataView(bytes.buffer).getUint32(0);
                if (boundary > length || boundary - 4 > LIMIT || length - boundary > LIMIT) {
                    await reply(output, ERROR, cancel);
                    break;
                }
                const text = bytes.subarray(4, boundary);
                const html = bytes.subarray(boundary);
                const decoder = new TextDecoder('utf-8', {fatal: true});
                decoder.decode(text);
                decoder.decode(html);
                if (text.includes(0) || html.includes(0) || cancel.is_cancelled()) {
                    await reply(output, ERROR, cancel);
                    break;
                }
                const owner = richSource(new GLib.Bytes(text), new GLib.Bytes(html));
                this._selection.set_owner(CLIPBOARD, owner);
                this._owner = owner;
                await reply(output, OK, cancel);
                break;
            }
            case 2:
            case 5: {
                const bytes = await readExact(input, length, cancel);
                let valid;
                if (op === 5) {
                    // Shell never decodes images. The Rust endpoint validates
                    // the complete PNG before it asks us to publish it.
                    valid = bytes.length >= 8 && [137, 80, 78, 71, 13, 10, 26, 10]
                        .every((byte, index) => bytes[index] === byte);
                } else {
                    new TextDecoder('utf-8', {fatal: true}).decode(bytes);
                    valid = !bytes.includes(0);
                }
                if (!valid || cancel.is_cancelled()) {
                    await reply(output, ERROR, cancel);
                    break;
                }
                const owner = Meta.SelectionSourceMemory.new(op === 5 ? PNG : MIME, new GLib.Bytes(bytes));
                this._selection.set_owner(CLIPBOARD, owner);
                this._owner = owner;
                await reply(output, OK, cancel);
                break;
            }
            default:
                await reply(output, ERROR, cancel);
                break;
            }
        } catch (_) {
            // Clipboard values and exception text are never logged here.
            if ((op === 6 || op === 7) && !cancel.is_cancelled())
                console.warn(`Foss RDP clipboard: HTML operation ${op} failed`);
            if (!cancel.is_cancelled()) {
                try {
                    await reply(output, ERROR, cancel);
                } catch (_) {
                    // Peer already disconnected.
                }
            }
        } finally {
            if (GLib.MainContext.default().find_source_by_id(timeout) !== null)
                GLib.Source.remove(timeout);
            clients.delete(cancel);
            connection.close(null);
        }
    }
}
