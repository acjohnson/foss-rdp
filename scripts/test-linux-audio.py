#!/usr/bin/env python3
"""Private Pulse daemon: generated source -> actual TCP/FFI playback -> recorded sink."""
import array
import ctypes as C
import faulthandler
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess as S
import tempfile
import threading
import time
from av_stamp_proxy import StampProxy


class Info(C.Structure):
    _fields_ = [('width', C.c_uint32), ('height', C.c_uint32), ('fps', C.c_uint32)]


class Frame(C.Structure):
    _fields_ = [('width', C.c_uint32), ('height', C.c_uint32), ('stride', C.c_size_t),
                ('len', C.c_size_t), ('data', C.c_void_p)]


def wait_for(check, seconds=10):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(.02)
    raise AssertionError('audio acceptance condition timed out')


def scheduling_ready(mode, counter, current, before, *, frames_advanced, wire_advanced):
    """Counters are cumulative; the latest release may be a later fallback.

    Missing skew is valid production telemetry, but never evidence that the
    early-mode alignment assertion passed. Wait for a measured in-range sample
    within the existing deadline instead of dereferencing/coercing null.
    """
    ready = (current[counter] > before[counter] and frames_advanced and wire_advanced)
    if mode == 'early':
        skew = current['last_release_video_minus_audio_estimate_us']
        ready = (ready and current['held_releases'] > before['held_releases']
                 and current['superseded_frames'] >= before['superseded_frames'] + 2
                 and type(skew) is int and abs(skew) <= 20_000)
    return ready


def verify_tone(raw):
    interleaved = array.array('h', raw[:len(raw) // 4 * 4])
    results = []
    for channel, frequency in enumerate((440, 660)):
        samples = interleaved[channel::2]
        best = (0, 0)
        for start in range(0, len(samples) - 4800, 2400):
            block = samples[start:start + 4800]
            rms = math.sqrt(sum(x * x for x in block) / len(block))
            if rms < 500:
                continue
            power = sum(x * x for x in block)
            real = sum(x * math.cos(2 * math.pi * frequency * i / 48000) for i, x in enumerate(block))
            imag = sum(x * math.sin(2 * math.pi * frequency * i / 48000) for i, x in enumerate(block))
            ratio = 2 * (real * real + imag * imag) / (len(block) * power)
            best = max(best, (ratio, rms))
        if best[0] < .75:
            raise AssertionError(f'remote channel {channel} missing expected {frequency} Hz tone: {best}')
        results.append({'frequency_hz': frequency, 'tone_power_ratio': round(best[0], 4), 'rms': round(best[1], 1)})
    return {'channels': results, 'recorded_frames': len(interleaved) // 2}


def run():
    faulthandler.dump_traceback_later(60)
    def progress(label):
        print('Audio probe ' + label, flush=True)
    backend = os.environ.get('FRDP_AUDIO_BACKEND', 'pulse')
    assert backend in ('pulse', 'pipewire')
    output = Path('linux-audio-results') / backend
    output.mkdir(parents=True, exist_ok=True)
    children = []
    logs = []
    session = None
    proxy = None
    with tempfile.TemporaryDirectory(prefix='frdp-audio-') as temp:
        os.chmod(temp, 0o700)
        # Fixtures may use CLI tools; application processes must not. Poison
        # helper names on PATH while invoking fixture tools by absolute path.
        fixture_tools = {name: shutil.which(name) for name in ('paplay', 'parec')}
        assert all(fixture_tools.values())
        denied = Path(temp) / 'denied-helpers'
        denied.mkdir()
        marker = Path(temp) / 'helper-was-executed'
        for name in fixture_tools:
            helper = denied / name
            helper.write_text('#!/bin/sh\necho forbidden >> "' + str(marker) + '"\nexit 127\n')
            helper.chmod(0o755)
        os.environ['PATH'] = str(denied) + os.pathsep + os.environ['PATH']
        env = dict(os.environ, PULSE_SERVER='unix:' + temp + ('/pulse/native' if backend == 'pipewire' else '/pulse.sock'), XDG_RUNTIME_DIR=temp)
        os.environ.update(PULSE_SERVER=env['PULSE_SERVER'], XDG_RUNTIME_DIR=temp)
        def launch(args, name, **kwargs):
            log = (output / (name + '.log')).open('wb')
            logs.append(log)
            child = S.Popen(args, stderr=log, **kwargs)
            children.append(child)
            return child
        def pactl(*args):
            return S.run(['pactl', *args], env=env, capture_output=True, text=True, timeout=5)
        try:
            if backend == 'pipewire':
                bus = launch(['dbus-daemon', '--session', '--nofork', '--print-address=1'],
                             'dbus', stdout=S.PIPE, text=True)
                env['DBUS_SESSION_BUS_ADDRESS'] = bus.stdout.readline().strip()
                assert env['DBUS_SESSION_BUS_ADDRESS']
                launch(['pipewire'], 'pipewire', env=env, stdout=S.DEVNULL)
                launch(['wireplumber'], 'wireplumber', env=env, stdout=S.DEVNULL)
                pulse = launch(['pipewire-pulse'], 'pipewire-pulse', env=env, stdout=S.DEVNULL)
                wait_for(lambda: pactl('info').returncode == 0)
                for sink in ('frdp_source', 'frdp_playback'):
                    result = pactl('load-module', 'module-null-sink', 'sink_name=' + sink,
                                   'rate=48000', 'channels=2')
                    assert result.returncode == 0, result.stderr
            else:
                pulse = launch(['pulseaudio', '-n', '--daemonize=no', '--use-pid-file=no', '--exit-idle-time=-1',
                                '--load=module-native-protocol-unix socket=' + temp + '/pulse.sock auth-anonymous=1',
                                '--load=module-null-sink sink_name=frdp_source rate=48000 channels=2',
                                '--load=module-null-sink sink_name=frdp_playback rate=48000 channels=2'],
                               'pulse', env=env, stdout=S.DEVNULL)
                wait_for(lambda: pactl('info').returncode == 0)
            progress('private ' + backend + ' daemon ready')
            default_sink = pactl('set-default-sink', 'frdp_source')
            if default_sink.returncode != 0:
                sinks = pactl('list', 'short', 'sinks')
                raise AssertionError(f'set-default-sink failed: {default_sink.returncode}; '
                                     f'{default_sink.stdout} {default_sink.stderr}; '
                                     f'available sinks: {sinks.stdout} {sinks.stderr}')
            os.environ['PULSE_SINK'] = 'frdp_playback'
            env.pop('PULSE_SINK', None)
            # Precompiled test-only entrypoint, no production rate-forcing hook.
            rate_env = dict(os.environ, FRDP_AUDIO_RATE_TEST='1')
            rate_test = S.run(['cargo', 'test', '-p', 'foss-rdp-core', '--lib',
                               'audio::rate::tests::native_resampled_tones', '--',
                               '--ignored', '--nocapture'], env=rate_env,
                              capture_output=True, text=True, timeout=30)
            print(rate_test.stdout, flush=True)
            assert rate_test.returncode == 0, rate_test.stderr
            assert 'Native corrected PCM accepted ppm=-1000' in rate_test.stdout
            assert 'Native corrected PCM accepted ppm=1000' in rate_test.stdout
            xvfb = launch(['Xvfb', '-displayfd', '1', '-screen', '0', '640x480x24', '-noreset', '-nolisten', 'tcp'],
                          'xvfb', stdout=S.PIPE, text=True)
            display = xvfb.stdout.readline().strip()
            assert display.isdigit()
            progress('Xvfb ready')
            env['DISPLAY'] = ':' + display
            server = launch(['target/release/foss-rdp-server', '--host', '127.0.0.1', '--port', '0',
                             '--capture-backend', 'x11', '--no-input'],
                            'server', env=env, stdout=S.PIPE, text=True)
            ready = []
            def read_server():
                for line in server.stdout:
                    with (output / 'server-output.log').open('a') as stream:
                        stream.write(line)
                    match = re.search(r'listening on 127\.0\.0\.1:(\d+)', line)
                    if match:
                        ready.append(int(match[1]))
            threading.Thread(target=read_server, daemon=True).start()
            port = wait_for(lambda: ready and ready[0])
            progress('server ready')
            proxy = StampProxy(port)
            port = proxy.port
            api = C.CDLL(str(Path('target/release/libfoss_rdp_ffi.so').resolve()))
            api.frdp_session_connect.argtypes = [C.c_char_p, C.c_uint16, C.c_uint32, C.POINTER(Info), C.POINTER(C.c_void_p)]
            api.frdp_session_connect.restype = C.c_void_p
            api.frdp_session_disconnect.argtypes = [C.c_void_p]
            api.frdp_session_disconnect.restype = None
            api.frdp_session_metrics_json.argtypes = [C.c_void_p]
            api.frdp_session_metrics_json.restype = C.c_void_p
            api.frdp_string_free.argtypes = [C.c_void_p]
            api.frdp_string_free.restype = None
            api.frdp_session_set_audio.argtypes = [C.c_void_p, C.c_uint8]
            api.frdp_session_poll_frame.argtypes = [C.c_void_p, C.c_uint32, C.POINTER(C.POINTER(Frame)), C.POINTER(C.c_void_p)]
            api.frdp_frame_free.argtypes = [C.POINTER(Frame)]
            api.frdp_frame_free.restype = None
            frames = 0
            def snapshot():
                nonlocal frames
                error = C.c_void_p()
                frame = C.POINTER(Frame)()
                result = api.frdp_session_poll_frame(session, 0, C.byref(frame), C.byref(error))
                if error.value:
                    message = C.string_at(error).decode()
                    api.frdp_string_free(error)
                    raise AssertionError('video failed during audio test: ' + message)
                if result == 0:
                    assert frame.contents.width == 640
                    api.frdp_frame_free(frame)
                    frames += 1
                pointer = api.frdp_session_metrics_json(session)
                assert pointer
                try:
                    report = json.loads(C.string_at(pointer))
                    assert report['video_playout']['pending_frames'] <= 1
                    return report
                finally:
                    api.frdp_string_free(pointer)
            tone = array.array('h')
            for i in range(48000 * 6):
                tone.extend(int(10000 * math.sin(2 * math.pi * hz * i / 48000)) for hz in (440, 660))
            tone_file = Path(temp) / 'tone.raw'
            tone_file.write_bytes(tone.tobytes())
            reports = []
            for cycle in range(2):
                proxy.mode = 'normal'
                frames = 0
                info, error = Info(), C.c_void_p()
                session = api.frdp_session_connect(b'127.0.0.1', port, 0, C.byref(info), C.byref(error))
                assert session, C.string_at(error).decode() if error.value else 'connect failed'
                progress(f'cycle {cycle} connected')
                initial = snapshot()['audio']
                assert initial['available'] and initial['requested']
                record_path = output / f'playback-{cycle}.raw'
                record_file = record_path.open('wb')
                logs.append(record_file)
                recorder = launch([fixture_tools['parec'], '--raw', '--format=s16le', '--rate=48000', '--channels=2',
                                   '--device=frdp_playback.monitor', '--latency-msec=40'],
                                  f'recorder-{cycle}', env=env, stdout=record_file)
                # Default playback must work without an explicit client enable.
                tone_player = launch([fixture_tools['paplay'], '--raw', '--format=s16le', '--rate=48000', '--channels=2',
                                      '--device=frdp_source', str(tone_file)], f'tone-{cycle}', env=env, stdout=S.DEVNULL)
                def enough():
                    report = snapshot()
                    if report['audio']['error']:
                        raise AssertionError(report['audio']['error'])
                    media = report['media_timing']
                    ready = (report['audio']['received_packets'] >= 150 and frames >= 3
                             and media['audio']['observations'] >= 150
                             and media['video']['observations'] >= 3
                             and media['latest_server_stamp_gap_video_minus_audio_us'] is not None
                             and report['audio']['playback_clock'] is not None
                             and report['audio']['playback_clock']['stream_time_us'] is not None
                             and report['audio']['playback_clock']['backend_latency_us'] is not None
                             and report['audio']['playback_clock']['estimated_server_sample_time_us'] is not None)
                    return report if ready else None
                progress(f'cycle {cycle} playback requested')
                try:
                    report = wait_for(enough, 15)
                except Exception:
                    last = snapshot()
                    summary = {key: last.get(key) for key in ('audio', 'media_timing', 'connection')}
                    summary['video_frames_polled'] = frames
                    print('::notice::Audio timeout snapshot ' + json.dumps(summary, separators=(',', ':')), flush=True)
                    for kind in ('sink-inputs', 'source-outputs'):
                        detail = pactl('list', 'short', kind).stdout.strip().replace('\n', '; ')
                        print('::notice::Audio native ' + kind + ' ' + detail, flush=True)
                    raise
                progress(f'cycle {cycle} received packets')
                media = report['media_timing']
                assert media['generation'] == report['connection']['generation']
                assert media['measurement'] == 'receiver_observation_not_playout_sync'
                assert media['audio']['observations'] >= 150
                assert media['audio']['observation_delta_minus_stamp_delta']['samples'] >= 149
                assert media['video']['observations'] >= 3
                assert media['latest_server_stamp_gap_video_minus_audio_us'] is not None

                def qualified_rate():
                    current = snapshot()
                    current_clock = current['audio']['playback_clock']
                    rate = current_clock and current_clock['rate_correction']
                    return current if rate and rate['warmup_packets'] == 100 and rate['updates'] > 0 else None
                # Exercise actual enqueue-time native occupancy observations too,
                # not only the test-only forced-rate PCM transport above.
                try:
                    report = wait_for(qualified_rate, 8)
                except Exception:
                    print('::notice::Rate qualification failure ' + json.dumps(snapshot()['audio']), flush=True)
                    raise
                clock = report['audio']['playback_clock']
                assert clock['measurement'] == 'native_server_estimate_not_physical_presentation'
                assert clock['sample_rate_hz'] == 48000
                assert clock['submitted_frames'] > 0
                assert 0 <= clock['application_queue_frames'] <= 4805
                rate = clock['rate_correction']
                assert rate['measurement'] == 'bounded_queue_servo_not_hardware_drift'
                assert abs(rate['ppm']) <= rate['limit_ppm'] == 1000
                assert rate['input_frames'] > 0 and rate['output_frames'] > 0
                assert abs(rate['output_frames'] - rate['input_frames']) <= rate['input_frames'] // 1000 + 1
                first_time = clock['stream_time_us']
                first_source = clock['estimated_server_sample_time_us']
                assert first_source >= 0
                def advancing_clock():
                    current = snapshot()['audio']['playback_clock']
                    return (current and current['stream_time_us'] is not None and current['stream_time_us'] > first_time
                            and current['estimated_server_sample_time_us'] is not None
                            and current['estimated_server_sample_time_us'] > first_source)
                wait_for(advancing_clock, 3)

                if cycle == 0:
                    scheduling = {}
                    for mode, counter in [('early', 'aligned_releases'), ('late', 'late_releases'),
                                          ('extreme', 'fallback_releases'), ('missing', 'fallback_releases'),
                                          ('frozen', 'fallback_releases')]:
                        proxy.mode = mode
                        if mode in ('missing', 'frozen'):
                            # Drain old source mappings / establish a truly stalled clock.
                            time.sleep(.25)
                        before = snapshot()['video_playout']
                        before_frames = frames
                        before_wire = proxy.counts.get(mode, 0)
                        def scheduled():
                            current = snapshot()['video_playout']
                            ready = scheduling_ready(
                                mode, counter, current, before,
                                frames_advanced=frames > before_frames,
                                wire_advanced=proxy.counts.get(mode, 0) > before_wire)
                            return current if ready else None
                        try:
                            result = wait_for(scheduled, 6)
                        except Exception:
                            print('::notice::Video scheduling failure ' + mode + ' ' + json.dumps(snapshot()['video_playout']), flush=True)
                            raise
                        assert result['maximum_observed_hold_us'] < 1_000_000
                        scheduling[mode] = result
                    assert not proxy.errors, proxy.errors
                    report['video_scheduling'] = scheduling
                    print('::notice::Native video scheduling ' + backend + ' accepted ' + json.dumps(
                        {mode: {key: data[key] for key in ('held_releases', 'aligned_releases', 'late_releases',
                         'fallback_releases', 'superseded_frames', 'maximum_observed_hold_us')}
                         for mode, data in scheduling.items()}, separators=(',', ':')))
                    proxy.mode = 'normal'

                assert api.frdp_session_set_audio(session, 0) == 0
                wait_for(lambda: not snapshot()['audio']['playing'])
                assert snapshot()['audio']['playback_clock'] is None
                progress(f'cycle {cycle} muted')
                wait_for(lambda: snapshot()['media_timing']['audio']['observations'] == 0)

                # Allow backend/OS buffers to drain; native streams must close.
                time.sleep(1)
                inputs = pactl('list', 'sink-inputs').stdout
                assert 'application.name = "foss-rdp"' not in inputs
                assert 'application.name = "foss-rdp"' not in pactl('list', 'source-outputs').stdout
                tone_player.terminate()
                tone_player.wait(timeout=5)
                recorder.terminate()
                recorder.wait(timeout=5)
                record_file.flush()
                raw = record_path.read_bytes()
                report['signal'] = verify_tone(raw)
                tail = array.array('h', raw[-19200:])
                assert tail and math.sqrt(sum(x*x for x in tail) / len(tail)) < 100, 'mute did not silence output'
                report['mute_tail_rms'] = round(math.sqrt(sum(x*x for x in tail) / len(tail)), 2)
                report['video_frames_polled'] = frames
                reports.append(report)
                progress(f'cycle {cycle} tone verified')
                if cycle == 1:
                    # Device/daemon loss must become audio-only; video continues.
                    assert api.frdp_session_set_audio(session, 1) == 0
                    wait_for(lambda: snapshot()['audio']['playing'])
                    pulse.terminate()
                    pulse.wait(timeout=5)
                    wait_for(lambda: snapshot()['audio']['error'])
                    assert snapshot()['audio']['playback_clock'] is None
                    before = frames
                    wait_for(lambda: snapshot() and frames > before, 5)
                progress(f'cycle {cycle} disconnecting')
                api.frdp_session_disconnect(session)
                session = None
            assert not proxy.errors, proxy.errors
            assert not marker.exists(), 'application invoked a forbidden audio helper'
            print('::notice::Native audio ' + backend + ' passed with paplay/parec forbidden on application PATH')
            (output / 'acceptance.json').write_text(json.dumps(reports, indent=2) + '\n')
            print('::notice::Linux audio ' + backend + ' accepted ' + json.dumps([{'signal': r['signal'], 'audio': r['audio'],
                  'media_timing': r['media_timing'], 'video_frames_polled': r['video_frames_polled'],
                  'mute_tail_rms': r['mute_tail_rms']} for r in reports], separators=(',', ':')))
        finally:
            progress('cleanup')
            faulthandler.cancel_dump_traceback_later()
            if session:
                api.frdp_session_disconnect(session)
            if proxy:
                proxy.close()
            for child in reversed(children):
                child.terminate()
                try:
                    child.wait(timeout=5)
                except S.TimeoutExpired:
                    child.kill()
                    child.wait(timeout=5)
            for log in logs:
                log.close()


if __name__ == '__main__':
    try:
        run()
    except Exception as error:
        message = str(error).replace('%', '%25').replace('\n', '%0A').replace('\r', '%0D')
        print('::error::Linux audio acceptance failed: ' + message, flush=True)
        raise
