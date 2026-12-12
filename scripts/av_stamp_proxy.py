"""Test-only framed TCP proxy: preserve H.264 bytes; perturb timestamp metadata."""
import json
import socket
import struct
import threading


def rewrite(message, mode, last_source, frozen):
    if message.get('type') == 'audio_packet':
        packet = message['packet']
        last_source = packet.get('sample_time_us', last_source)
        if mode == 'missing':
            packet.pop('sample_time_us', None)
        elif mode == 'frozen' and last_source is not None:
            if frozen is None:
                frozen = last_source
            packet['sample_time_us'] = frozen
    if mode != 'frozen':
        frozen = None
    messages = [message]
    if message.get('type') == 'video_frame' and last_source is not None:
        if mode == 'early':
            # Duplicate only independent IDRs; never damage a delta reference chain.
            offsets = (0, 10_000, 20_000) if message['key_frame'] else (0,)
            messages = [dict(message, pts_us=last_source + offset) for offset in offsets]
        elif mode == 'late':
            message['pts_us'] = max(0, last_source - 180_000)
        elif mode == 'extreme':
            message['pts_us'] = last_source + 5_000_000
    return messages, last_source, frozen


class StampProxy:
    def __init__(self, upstream):
        self.upstream = upstream
        self.mode = 'normal'
        self.errors = []
        self.counts = {}
        self.sockets = []
        self.threads = []
        self.closed = threading.Event()
        self.listener = socket.socket()
        self.listener.bind(('127.0.0.1', 0))
        self.listener.listen(2)
        self.listener.settimeout(.2)
        self.port = self.listener.getsockname()[1]
        self.spawn(self.accept)

    def spawn(self, target, *args):
        thread = threading.Thread(target=target, args=args, daemon=True)
        self.threads.append(thread)
        thread.start()

    @staticmethod
    def exact(stream, count):
        data = bytearray()
        while len(data) < count:
            block = stream.recv(count - len(data))
            if not block:
                raise EOFError()
            data.extend(block)
        return data

    def accept(self):
        while not self.closed.is_set():
            try:
                client, _ = self.listener.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            server = socket.create_connection(('127.0.0.1', self.upstream), timeout=10)
            client.settimeout(10)
            self.sockets.extend((client, server))
            self.spawn(self.copy, client, server, False)
            self.spawn(self.copy, server, client, True)

    def copy(self, source, target, perturb):
        last_source = frozen = None
        try:
            while not self.closed.is_set():
                size = struct.unpack('!I', self.exact(source, 4))[0]
                assert 0 < size <= 16 * 1024 * 1024
                raw = self.exact(source, size)
                if perturb:
                    message = json.loads(raw)
                    mode = self.mode
                    if message.get('type') == 'video_frame':
                        self.counts[mode] = self.counts.get(mode, 0) + 1
                    messages, last_source, frozen = rewrite(message, mode, last_source, frozen)
                    for message in messages:
                        payload = json.dumps(message, separators=(',', ':')).encode()
                        target.sendall(struct.pack('!I', len(payload)) + payload)
                else:
                    target.sendall(struct.pack('!I', size) + raw)
        except (OSError, EOFError):
            pass  # disconnect/reconnect is part of the acceptance profile
        except Exception as error:
            self.errors.append(repr(error))
        finally:
            try:
                target.shutdown(socket.SHUT_WR)
            except OSError:
                pass

    def close(self):
        self.closed.set()
        self.listener.close()
        for stream in self.sockets:
            stream.close()
        for thread in list(self.threads):
            thread.join(timeout=1)
