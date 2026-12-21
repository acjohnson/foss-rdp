#ifndef FOSS_RDP_FRAME_SLOT_H
#define FOSS_RDP_FRAME_SLOT_H
#include <cstdint>
#include <chrono>
#include <cstddef>
#include <mutex>
// The public Rust ABI. This header stays independent of Flutter for ownership tests.
struct NativeFrame {
  uint32_t width, height;
  size_t stride, len;
  uint8_t* data;
};
// Pending is latest-wins; current is exclusively replaced by the raster callback.
// Its pointer stays valid until the NEXT raster callback or final texture release.
class FrameSlot {
 public:
  using Clock = std::chrono::steady_clock;
  struct Stats {
    uint64_t submitted = 0, superseded = 0, rasterized = 0;
    uint64_t raster_repeats = 0, raster_empty = 0, pending = 0;
    uint64_t wait_sum_us = 0, wait_max_us = 0;
  };
  explicit FrameSlot(void (*release)(NativeFrame*)) : release_(release) {}
  ~FrameSlot() { if (pending_) release_(pending_); if (current_) release_(current_); }
  bool submit(NativeFrame* frame, Clock::time_point now = Clock::now()) {
    if (!frame || !frame->data || !frame->width || !frame->height ||
        frame->width > 16384 || frame->height > 16384 ||
        frame->stride != size_t(frame->width) * 4 ||
        frame->len != frame->stride * frame->height) return false;
    std::lock_guard<std::mutex> guard(lock_);
    if (pending_) { release_(pending_); stats_.superseded++; }
    pending_ = frame; submitted_at_ = now; stats_.submitted++;
    return true;
  }
  NativeFrame* raster(Clock::time_point now = Clock::now()) {
    std::lock_guard<std::mutex> guard(lock_);
    if (pending_) {
      if (current_) release_(current_);
      current_ = pending_; pending_ = nullptr; stats_.rasterized++;
      const auto wait = std::chrono::duration_cast<std::chrono::microseconds>(now - submitted_at_).count();
      // The callback can begin before a concurrent submission takes the lock.
      const uint64_t elapsed = wait > 0 ? static_cast<uint64_t>(wait) : 0;
      stats_.wait_sum_us += elapsed;
      if (elapsed > stats_.wait_max_us) stats_.wait_max_us = elapsed;
    } else if (current_) {
      stats_.raster_repeats++;
    } else {
      stats_.raster_empty++;
    }
    return current_;
  }
  Stats counts() {
    std::lock_guard<std::mutex> guard(lock_);
    auto snapshot = stats_;
    snapshot.pending = pending_ ? 1 : 0;
    return snapshot;
  }
 private:
  std::mutex lock_;
  NativeFrame *pending_ = nullptr, *current_ = nullptr;
  void (*release_)(NativeFrame*);
  Clock::time_point submitted_at_;
  Stats stats_;
};
#endif
