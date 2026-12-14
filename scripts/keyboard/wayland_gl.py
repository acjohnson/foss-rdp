"""Actual Budgie compositor native EGL pixel/resize/reconnect acceptance.

Only called from the isolated Forky keyboard session after keyboard completion.
The production server captures a separate Xvfb; screenshots come from Budgie,
not decoded memory or the source X server. No X11 display is given to viewer.
"""
import importlib.util
import json
import os
from pathlib import Path
import re
import select
import socket
import subprocess as S
import sys
import time


def run(h):
    assert os.environ['WLR_BACKENDS'] == 'headless'
    spec = importlib.util.spec_from_file_location('reconnect', Path('scripts/test-client-reconnect.py'))
    helpers = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(helpers)
    env = dict(os.environ, LIBGL_ALWAYS_SOFTWARE='1')
    env.pop('DISPLAY', None)
    source_env = dict(os.environ, DISPLAY=':92')
    out = h.OUT / 'budgie-native-gl'
    out.mkdir(exist_ok=True)
    driver = h.native_driver('budgie-pixel-keyboard', env)
    def edge(code, down):
        driver.stdin.write(f'{code} {down}\n')
        driver.stdin.flush()
        assert select.select([driver.stdout], [], [], 3)[0]
        assert driver.stdout.readline().strip() == 'OK'
    def stop(child):
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=5)
            except S.TimeoutExpired:
                child.kill()
                child.wait(timeout=5)
    def launch(name, argv, process_env):
        return h.launch('budgie-native-gl/' + name, argv, process_env)
    def log(name):
        return (out / (name + '.log')).read_text(errors='replace')
    def control(action, app):
        command = (['/opt/keyboard/toplevel', action, app] if action in ('fullscreen', 'unfullscreen') else ['wlrctl', 'toplevel', action, 'app_id:' + app])
        result=S.run(command,env=env,capture_output=True,text=True,timeout=5)
        assert result.returncode==0, (command,result.stdout,result.stderr)
    def screenshot(name, center):
        raw = S.run(['grim', '-t', 'ppm', '-'], env=env, check=True, capture_output=True, timeout=5).stdout
        magic, geometry, maximum, pixels = raw.split(b'\n', 3)
        assert magic == b'P6' and maximum == b'255'
        w, height = map(int, geometry.split())
        assert len(pixels) == w*height*3
        expected = [(100/1280, 100/720, [34,102,170]), (1180/1280,100/720,[170,68,34]), (100/1280,620/720,[34,170,102]), (1180/1280,620/720,[170,34,170]), (.5,.5,center)]
        observed = []
        for nx, ny, color in expected:
            offset = (int(ny*height)*w+int(nx*w))*3
            rgb = list(pixels[offset:offset+3])
            if not all(abs(a-b)<=12 for a,b in zip(rgb,color)):
                return False
            observed.append(rgb)
        S.run(['grim', str(out / (name + '.png'))], env=env, check=True, timeout=5)
        return observed
    launch('capture-xvfb',['Xvfb',':92','-screen','0','640x480x24','-noreset','-nolisten','tcp'],source_env)
    h.wait(lambda:S.run(['xdpyinfo'],env=source_env,capture_output=True).returncode==0,'isolated pixel source X server')
    reports=[]
    for retain in (False, True):
        prefix='retain' if retain else 'restart'
        with socket.socket() as sock:
            sock.bind(('127.0.0.1',0))
            port=sock.getsockname()[1]
        def workload(color, suffix):
            child=launch(prefix+'-source-'+suffix,[sys.executable,'scripts/high-refresh-workload.py','--fps','60','--width','640','--height','480','--orientation-markers','--marker-color',color,'--report',str(out/(prefix+'-source-'+suffix+'.json'))],source_env)
            h.wait(lambda:'workload ready' in log(prefix+'-source-'+suffix),'pattern ready')
            return child
        def server(suffix):
            child=launch(prefix+'-server-'+suffix,['target/release/foss-rdp-server','--host','127.0.0.1','--port',str(port),'--capture-backend','x11','--input-backend','x11','--no-audio','--fps','60'],source_env)
            h.wait(lambda:'listening on' in log(prefix+'-server-'+suffix),'source server ready')
            return child
        source=workload('#2266aa','1')
        current=server('1')
        proxy=helpers.BlipProxy(port) if retain else None
        try:
            connect_port=proxy.port if proxy else port
            app=f'foss-rdp — 127.0.0.1:{connect_port}'
            viewer=launch(prefix+'-viewer',['target/release/foss-rdp-client','--host','127.0.0.1','--port',str(connect_port)],env)
            h.wait(lambda:'session connected generation 1' in log(prefix+'-viewer'),'Wayland viewer ready')
            assert 'RUST_WINDOW_BACKEND wayland' in log(prefix+'-viewer')
            control('fullscreen',app)
            time.sleep(.5)
            first=h.wait(lambda:screenshot(prefix+'-initial',[34,102,170]),'Budgie native EGL composition')
            # Unfullscreen/fullscreen delivers actual xdg-shell configure sizes.
            before_resize=len(re.findall(r'RUST_SURFACE_SIZE (\d+ \d+)',log(prefix+'-viewer')))
            control('unfullscreen',app)
            h.wait(lambda:len(re.findall(r'RUST_SURFACE_SIZE (\d+ \d+)',log(prefix+'-viewer')))>before_resize,'unfullscreen configure consumed')
            control('fullscreen',app)
            h.wait(lambda:len(re.findall(r'RUST_SURFACE_SIZE (\d+ \d+)',log(prefix+'-viewer')))>=before_resize+2,'Wayland configure resize transitions')
            h.wait(lambda:screenshot(prefix+'-resized',[34,102,170]),'post-configure composition')
            control('focus',app)
            edge(38,1); edge(38,0)
            h.wait(lambda:'input backend ready' in log(prefix+'-server-1'),'initial production input approval')
            if proxy:
                proxy.blip()
            else:
                stop(current)
                current=server('2')
            h.wait(lambda:'session connected generation 2' in log(prefix+'-viewer'),'Wayland fresh connection')
            stop(source)
            source=workload('#aa4422','2')
            fresh=h.wait(lambda:screenshot(prefix+'-reconnected',[170,68,34]),'fresh composited pixels after reconnect')
            control('focus',app)
            # Explicit local quit; Escape (XKB keycode 9) is remote input.
            for code in (37,64,50,24):  # left Ctrl, Alt, Shift, Q
                edge(code,1)
            try:
                viewer.wait(timeout=8)
            finally:
                for code in (24,50,64,37):
                    edge(code,0)
            assert viewer.returncode==0, log(prefix+'-viewer')[-2500:]
            match=re.search(r'RUST_VIEWER_TIMING (\{[^\n]+\})',log(prefix+'-viewer'))
            assert match
            timing=json.loads(match[1])
            assert timing['window_backend']=='wayland' and timing['backend']==h.RENDERER
            assert timing['gl_cleanup']=='closed_on_owner_before_window'
            assert timing['unique_frames'] >= 3 and timing['native']['decode_errors'] == 0
            if retain:
                h.wait(lambda:'stream worker released' in log(prefix+'-server-1'),'retained resources explicit close')
                transcript=log(prefix+'-server-1')
                assert transcript.count('stream started: display')==1
                assert transcript.count('input backend ready')==1
                assert transcript.count('resumed retained capture/control session')==1
            reports.append(dict(renderer=h.RENDERER,window_backend='wayland',mode=prefix,initial_rgb=first,fresh_rgb=fresh,resize='pass',cleanup='pass',retained_resources='pass' if retain else 'not_applicable',timing=timing))
        finally:
            if proxy:
                proxy.close()
            stop(current); stop(source)
    (out/'acceptance.json').write_text(json.dumps(reports,indent=2)+'\n')
    print('::notice::Budgie native Wayland EGL '+json.dumps([dict(renderer=r['renderer'],mode=r['mode'],resize=r['resize'],cleanup=r['cleanup'],retained_resources=r['retained_resources']) for r in reports]),flush=True)
