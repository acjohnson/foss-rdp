#!/usr/bin/env python3
"""Production Rust viewer, finite prerecorded feed, no encoder in measured feed."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import resource
import subprocess as S
import sys
import time


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(path))
    mod = importlib.util.module_from_spec(spec); spec.loader.exec_module(mod); return mod

helpers = load('helpers','test-client-reconnect.py')
reporter = load('reporter','rust-window-report.py')
live = load('live','test-rust-viewer-timing.py')
ROOT = Path('rust-decode-window-results')
FEED = 'target/release/examples/decode_feed'


def record(path, prefix):
    matches = re.findall(re.escape(prefix)+r' (\{[^\n]+\})', path.read_text())
    return json.loads(matches[-1]) if matches else None


def run(root=None, pacings=None, rates=None, modes=None, max_fps=120, skip_live=False):
    global ROOT
    if root is not None: ROOT = Path(root)
    if pacings is not None: reporter.PACINGS = tuple(pacings)
    if rates is not None: reporter.RATES = tuple(rates)
    if modes is not None: reporter.MODES = tuple(modes)
    ROOT.mkdir(exist_ok=True)
    corpus = ROOT/'corpus.json'
    S.run([FEED,'make',str(corpus)],check=True,timeout=40)
    digest = hashlib.sha256(corpus.read_bytes()).hexdigest()
    refs = []
    for action in ('reference','reference-yuv'):
        before = resource.getrusage(resource.RUSAGE_CHILDREN)
        result = S.run([FEED,action,str(corpus)],check=True,capture_output=True,text=True,timeout=40)
        (ROOT/(action+'.log')).write_text(result.stdout+result.stderr)
        row = json.loads(re.search(r'DECODE_REFERENCE (\{[^\n]+\})',result.stdout)[1])
        after = resource.getrusage(resource.RUSAGE_CHILDREN)
        row['process_cpu_seconds_including_load_checks'] = after.ru_utime+after.ru_stime-before.ru_utime-before.ru_stime
        assert row['frames'] == reporter.COUNT
        refs.append(row)
    (ROOT/'direct-reference.json').write_text(json.dumps(refs,indent=2)+'\n')
    print('::notice::Rust direct decode reference '+json.dumps(refs))
    children, logs = [], []
    def launch(args, path, env=None, **kwargs):
        f=path.open('w');logs.append(f)
        child=S.Popen(args,env=env,stdout=f,stderr=S.STDOUT,**kwargs);children.append(child);return child
    def stop(child):
        if child.poll() is None:
            child.terminate()
            try:child.wait(timeout=5)
            except S.TimeoutExpired:child.kill();child.wait(timeout=5)
    def tool(env,*args):return S.run(['xdotool',*args],env=env,check=True,capture_output=True,text=True,timeout=5).stdout.strip()
    try:
        read,write=os.pipe()
        xvfb=launch(['Xvfb','-displayfd',str(write),'-screen','0','1280x720x24','-noreset','-nolisten','tcp'],ROOT/'xvfb.log',pass_fds=(write,));os.close(write)
        import queue, threading
        ready=queue.Queue()
        def display_ready():
            with os.fdopen(read) as f:ready.put(f.readline().strip())
        threading.Thread(target=display_ready,daemon=True).start()
        display=ready.get(timeout=10);assert display.isdigit() and xvfb.poll() is None
        env=dict(os.environ,DISPLAY=':'+display,WAYLAND_DISPLAY='',LIBGL_ALWAYS_SOFTWARE='1')
        # Headless framed/TCP decode controls at each offered rate (RGBA output).
        for rate in reporter.RATES:
            out=ROOT/('headless-'+rate);out.mkdir(exist_ok=True)
            server=launch([FEED,'serve',str(corpus),rate],out/'feed.log')
            port=helpers.wait(lambda:re.search(r'DECODE_FEED_READY (\d+)',(out/'feed.log').read_text()))[1]
            result=S.run(['target/release/foss-rdp-client','--host','127.0.0.1','--port',port,'--frames',str(reporter.COUNT)],check=True,capture_output=True,text=True,timeout=40)
            (out/'client.log').write_text(result.stdout+result.stderr)
            assert f'decoded {reporter.COUNT}/{reporter.COUNT}' in result.stdout
            server.wait(timeout=8);assert server.returncode==0
        rows=[]
        cases=[(rate,mode,pacing) for rate in reporter.RATES for mode in reporter.MODES for pacing in reporter.PACINGS]
        for round_ in range(2):
            order=cases if round_==0 else list(reversed(cases))
            for rate,mode,pacing in order:
                out=ROOT/f'round-{round_}'/f'{rate}-{mode}-{pacing}';out.mkdir(parents=True,exist_ok=True)
                server=launch([FEED,'serve',str(corpus),rate],out/'feed.log')
                port=helpers.wait(lambda:re.search(r'DECODE_FEED_READY (\d+)',(out/'feed.log').read_text()))[1]
                viewer_env=dict(env,FOSS_RDP_RUST_RENDERER=mode,FOSS_RDP_RUST_PACING=pacing,FOSS_RDP_RUST_PROBE_PROGRESS='1')
                viewer=launch(['target/release/foss-rdp-client','--host','127.0.0.1','--port',port,'--view-only','--max-fps',str(max_fps)],out/'viewer.log',viewer_env)
                before=live.cpu(viewer.pid);started=time.monotonic()
                window=helpers.wait(lambda:S.run(['xdotool','search','--name','foss-rdp.*127.0.0.1:'+port],env=env,capture_output=True,text=True,timeout=5).stdout.strip().splitlines())[-1]
                tool(env,'windowmove',window,'0','0');tool(env,'windowfocus',window)
                helpers.wait(lambda:(record(out/'viewer.log','RUST_VIEWER_PROGRESS') or {}).get('last_consumed_pts_us')==(reporter.COUNT-1)*8333,seconds=35)
                cpu_seconds=live.cpu(viewer.pid)-before;cpu_elapsed=time.monotonic()-started
                assert viewer.poll() is None
                sender=helpers.wait(lambda:record(out/'feed.log','DECODE_FEED_SENT'))
                pixels=S.run(['import','-window','root','-depth','8','rgba:-'],env=env,capture_output=True,check=True,timeout=5).stdout
                assert len(pixels)==1280*720*4
                for x,y,color in [(100,100,[34,102,170]),(1180,100,[170,68,34]),(100,620,[34,170,102]),(1180,620,[170,34,170]),(640,360,[161,40,80])]:
                    rgb=list(pixels[(y*1280+x)*4:][:3]);assert all(abs(a-b)<=12 for a,b in zip(rgb,color)),(mode,rate,pacing,x,y,rgb,color)
                S.run(['import','-window','root',str((out/'final.png').resolve())],env=env,check=True,timeout=5)
                if pacing == 'frame-aware' and mode != 'software':
                    # No new access units: retained texture must survive resize.
                    tool(env,'windowsize','--sync',window,'960','540')
                    time.sleep(.2)
                    resized=S.run(['import','-window','root','-depth','8','rgba:-'],env=env,capture_output=True,check=True,timeout=5).stdout
                    for x,y,color in [(100,100,[34,102,170]),(1180,100,[170,68,34]),(640,360,[161,40,80])]:
                        at=((y*3//4)*1280+x*3//4)*4
                        assert all(abs(a-b)<=12 for a,b in zip(resized[at:at+3],color)),('idle-resize',mode)
                    tool(env,'windowsize','--sync',window,'1280','720')
                quit_started=time.monotonic()
                tool(env,'keydown','--window',window,'ctrl+alt+shift+q')
                try:viewer.wait(timeout=8)
                finally:tool(env,'keyup','ctrl+alt+shift+q')
                assert viewer.returncode==0,(out/'viewer.log').read_text()[-4000:]
                server.wait(timeout=8);assert server.returncode==0,(out/'feed.log').read_text()[-4000:]
                row=record(out/'viewer.log','RUST_VIEWER_TIMING');assert row
                row.update(viewer_max_fps=max_fps,quit_seconds=time.monotonic()-quit_started,round=round_,offered_rate=rate,corpus_sha256=digest,sender=sender,viewer_cpu_seconds=cpu_seconds,cpu_sample_seconds=cpu_elapsed)
                rows.append(row);(out/'report.json').write_text(json.dumps(row,indent=2)+'\n')
                assert hashlib.sha256(corpus.read_bytes()).hexdigest()==digest
        result=reporter.summarize(rows)
        (ROOT/'replay.json').write_text(json.dumps(dict(rows=rows,summary=result),indent=2)+'\n')
        for config in result['configurations']:print('::notice::Rust decode-window replay '+json.dumps(config,separators=(',',':')))
        # Independent live check with the byte-budget-qualified profile, not a
        # server tuning experiment and not an identical-frame replay.
        live_rows=[]
        for pacing in (() if skip_live else reporter.PACINGS):
            group=live.run(120,'camera','2',ROOT/'live'/pacing,list(reporter.MODES),'2','disabled',notice=False,bitrate=7_000_000,pacing=pacing)
            live_rows.extend(group)
            print('::notice::Rust decode-window live '+json.dumps([dict(backend=r['backend'],pacing=r['pacing'],decoded_hz=r['decoded_during_loop_hz'],consumed_hz=r['unique_frame_consumption_hz'],viewer_cpu=r['viewer_cpu_core_equivalents'],server_cpu=r['server_cpu_core_equivalents'],window_us=r['stages']['window_update_including_pacing']['mean_us'],pack_us=r['stages']['rgba_pack']['mean_us']) for r in group]))
        (ROOT/'live.json').write_text(json.dumps(live_rows,indent=2)+'\n')
    finally:
        for child in reversed(children):stop(child)
        for f in logs:f.close()


if __name__=='__main__':
    try:run()
    except Exception as error:
        print('::error::Rust decode-window investigation: '+str(error).replace('\n','%0A'),flush=True)
        raise
