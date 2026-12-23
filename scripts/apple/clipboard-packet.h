#ifndef FOSS_APPLE_CLIPBOARD_PACKET_H
#define FOSS_APPLE_CLIPBOARD_PACKET_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// The existing Flutter / Rust FFI clipboard packet: a PNG kind byte plus
// payload, or a text kind byte, BE32 fallback size, then UTF-8 text and HTML.
enum { FRDP_TEXT = 1, FRDP_PNG = 2, FRDP_TEXT_HEADER = 5,
       FRDP_TEXT_LIMIT = 64 * 1024, FRDP_PNG_LIMIT = 4 * 1024 * 1024 };

typedef struct {
    uint8_t kind;
    size_t first_offset;
    size_t first_size;
    size_t html_size;
} FrdpClipboardPacket;

static inline void frdp_clipboard_text_header(uint8_t header[FRDP_TEXT_HEADER], uint32_t size) {
    header[0] = FRDP_TEXT;
    header[1] = (uint8_t)(size >> 24);
    header[2] = (uint8_t)(size >> 16);
    header[3] = (uint8_t)(size >> 8);
    header[4] = (uint8_t)size;
}

static inline bool frdp_clipboard_packet(const uint8_t *data, size_t size, FrdpClipboardPacket *out) {
    if (!data || size < 2) return false;
    if (data[0] == FRDP_PNG && size - 1 <= FRDP_PNG_LIMIT) {
        *out = (FrdpClipboardPacket){FRDP_PNG, 1, size - 1, 0};
        return true;
    }
    if (data[0] != FRDP_TEXT || size < FRDP_TEXT_HEADER) return false;
    size_t text = ((uint32_t)data[1] << 24) | ((uint32_t)data[2] << 16) |
                  ((uint32_t)data[3] << 8) | data[4];
    size_t body = size - FRDP_TEXT_HEADER;
    if (text > FRDP_TEXT_LIMIT || text > body || body - text > FRDP_TEXT_LIMIT) return false;
    *out = (FrdpClipboardPacket){FRDP_TEXT, FRDP_TEXT_HEADER, text, body - text};
    return true;
}
#endif
