#ifndef FOSS_RDP_FRAME_SLOT_H
#define FOSS_RDP_FRAME_SLOT_H
#include <cstdint>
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
  explicit FrameSlot(void (*release)(NativeFrame*)) : release_(release) {}
  ~FrameSlot() { if (pending_) release_(pending_); if (current_) release_(current_); }
  bool submit(NativeFrame* frame) {
    if (!frame || !frame->data || !frame->width || !frame->height ||
        frame->width > 16384 || frame->height > 16384 ||
        frame->stride != size_t(frame->width) * 4 ||
        frame->len != frame->stride * frame->height) return false;
    std::lock_guard<std::mutex> guard(lock_);
    if (pending_) { release_(pending_); superseded_++; }
    pending_ = frame; submitted_++;
    return true;
  }
  NativeFrame* raster(bool* changed = nullptr) {
    std::lock_guard<std::mutex> guard(lock_);
    if (changed) *changed = pending_ != nullptr;
    if (pending_) {
      if (current_) release_(current_);
      current_ = pending_; pending_ = nullptr; rasterized_++;
    }
    return current_;
  }
  void counts(uint64_t* submitted, uint64_t* superseded, uint64_t* rasterized) {
    std::lock_guard<std::mutex> guard(lock_);
    *submitted = submitted_; *superseded = superseded_; *rasterized = rasterized_;
  }
 private:
  std::mutex lock_;
  NativeFrame *pending_ = nullptr, *current_ = nullptr;
  void (*release_)(NativeFrame*);
  uint64_t submitted_ = 0, superseded_ = 0, rasterized_ = 0;
};
#endif
