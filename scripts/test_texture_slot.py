"""Compile the plugin's exact frame-slot ownership implementation without GTK."""
from pathlib import Path
import shutil
import sys
import subprocess
import tempfile
import unittest


class TextureSlotTests(unittest.TestCase):
    @unittest.skipUnless(sys.platform == 'linux' and shutil.which('c++'),
                         'Linux C++ sanitizer fixture')
    def test_latest_wins_retained_current_layout_and_cleanup(self):
        header = Path('flutter/packages/foss_rdp_texture/linux').resolve()
        source = r'''
#include "frame_slot.h"
#include "upload_policy.h"
#include <cassert>
#include <atomic>
#include <thread>
static std::atomic<int> freed{0};
static void release(NativeFrame* f) { ++freed; delete[] f->data; delete f; }
static NativeFrame* frame(int value) { return new NativeFrame{2,2,8,16,new uint8_t[16]{static_cast<uint8_t>(value)}}; }
int main() {
  UploadPolicy upload;
  assert(upload.next(2,2,true) == UploadPolicy::Allocate);
  upload.succeeded(2,2);
  assert(upload.next(2,2,true) == UploadPolicy::Update);
  assert(upload.next(2,2,false) == UploadPolicy::Reuse);
  assert(upload.next(4,2,false) == UploadPolicy::Allocate);
  upload.failed();
  assert(upload.next(2,2,false) == UploadPolicy::Allocate);
  {
    FrameSlot slot(release);
    assert(slot.raster() == nullptr);
    auto* a = frame(1); assert(slot.submit(a));
    assert(slot.raster() == a); assert(freed == 0);
    auto* b = frame(2); assert(slot.submit(b));
    auto* c = frame(3); assert(slot.submit(c));
    assert(freed == 1); // pending b only; raster's a must remain alive
    assert(a->data[0] == 1);
    assert(slot.raster() == c); assert(freed == 2);
    assert(slot.raster() == c); assert(freed == 2);
    uint64_t submitted, superseded, rasterized;
    slot.counts(&submitted,&superseded,&rasterized);
    assert(submitted == 3 && superseded == 1 && rasterized == 2);
    auto* bad = frame(4); bad->stride = 9;
    assert(!slot.submit(bad)); release(bad); // rejection retains caller ownership
    assert(!slot.submit(nullptr));
    assert(slot.submit(frame(5)));
  }
  assert(freed == 5); // current and pending both released at final texture drop
  {
    FrameSlot slot(release);
    std::atomic<bool> done{false};
    std::thread producer([&] {
      for (int index = 0; index < 1000; ++index) assert(slot.submit(frame(7)));
      done.store(true);
    });
    while (!done.load()) {
      auto* visible = slot.raster();
      if (visible) assert(visible->data[0] == 7);
    }
    producer.join();
    assert(slot.raster()->data[0] == 7);
  }
  assert(freed == 1005);
}
'''
        with tempfile.TemporaryDirectory() as temp:
            cpp, binary = Path(temp) / 'test.cc', Path(temp) / 'test'
            cpp.write_text(source)
            subprocess.run(['c++', '-std=c++17', '-Wall', '-Wextra', '-Werror',
                            '-fsanitize=address,undefined', '-pthread', '-I', str(header),
                            str(cpp), '-o', str(binary)], check=True, timeout=30)
            subprocess.run([str(binary)], check=True, timeout=10)
