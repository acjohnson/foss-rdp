#ifndef FOSS_RDP_UPLOAD_POLICY_H
#define FOSS_RDP_UPLOAD_POLICY_H
#include <cstdint>
// No GL side effects: an upload becomes reusable only after the driver succeeds.
class UploadPolicy {
 public:
  enum Action { Allocate, Update, Reuse };
  Action next(uint32_t width, uint32_t height, bool changed) const {
    if (!valid_ || width != width_ || height != height_) return Allocate;
    return changed ? Update : Reuse;
  }
  void succeeded(uint32_t width, uint32_t height) {
    valid_ = true; width_ = width; height_ = height;
  }
  void failed() { valid_ = false; }
 private:
  bool valid_ = false;
  uint32_t width_ = 0, height_ = 0;
};
#endif
