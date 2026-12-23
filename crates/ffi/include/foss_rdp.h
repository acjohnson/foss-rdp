#ifndef FOSS_RDP_H
#define FOSS_RDP_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct FrdpSession FrdpSession;

typedef struct FrdpStreamInfo {
    uint32_t width;
    uint32_t height;
    uint32_t fps;
} FrdpStreamInfo;

typedef struct FrdpFrame {
    uint32_t width;
    uint32_t height;
    size_t stride;
    size_t len;
    uint8_t *data; /* decoded RGBA8 pixels */
} FrdpFrame;

const char *frdp_version(void);
int32_t frdp_ping(const char *host, uint16_t port, char **err_out);
void frdp_string_free(char *value);

/* Blocking connect + stream setup; returns NULL on failure. */
FrdpSession *frdp_session_connect(const char *host,
                                  uint16_t port,
                                  uint32_t display,
                                  FrdpStreamInfo *info_out,
                                  char **err_out);
int32_t frdp_session_get_info(const FrdpSession *session,
                              FrdpStreamInfo *info_out);

/* poll_frame: 0=frame, 1=timeout, -1=error. */
int32_t frdp_session_poll_frame(FrdpSession *session,
                                uint32_t timeout_ms,
                                FrdpFrame **frame_out,
                                char **err_out);
void frdp_frame_free(FrdpFrame *frame);
/* Owned schema-versioned client-local metrics JSON, or NULL. Free with frdp_string_free.
 * Session use must be synchronized, including against disconnect. */
char *frdp_session_metrics_json(const FrdpSession *session);
/* Enable/mute negotiated playback (default enabled on supported Linux peers). 0 success, -1 unavailable.
 * Check audio status/error in metrics JSON. Session use synchronized with disconnect. */
int32_t frdp_session_set_audio(FrdpSession *session, uint8_t enabled);
/* Clipboard flags: bit 0 supported, bit 1 mutually enabled. */
uint8_t frdp_session_clipboard_flags(const FrdpSession *session);
/* Returns 1 when the desktop backend handles clipboard updates, otherwise 0. */
uint8_t frdp_session_desktop_clipboard_tick(FrdpSession *session, uint8_t wanted);
int32_t frdp_session_set_clipboard(const FrdpSession *session, uint8_t enabled);
/* Returns 1 queued, 0 unchanged/inactive, or -1 invalid arguments. */
int32_t frdp_session_observe_clipboard(const FrdpSession *session,
                                       const uint8_t *data, size_t len);
/* Free a non-null result with frdp_string_free and acknowledge the write. */
char *frdp_session_take_clipboard(const FrdpSession *session,
                                  uint64_t *generation, uint64_t *delivery_id);
void frdp_session_finish_clipboard(const FrdpSession *session,
                                   uint64_t generation, uint64_t delivery_id,
                                   uint8_t written);

/* Native rich clipboard: 1 + big-endian UTF-8 text length + text + optional HTML,
 * or 2 + PNG. A zero-length observation means no supported local selection. */
int32_t frdp_session_set_rich_clipboard(const FrdpSession *session, uint8_t enabled);
int32_t frdp_session_observe_rich_clipboard(const FrdpSession *session, const uint8_t *data,
                                             size_t len, uint8_t explicit_send);
uint8_t *frdp_session_take_rich_clipboard(const FrdpSession *session, size_t *length,
                                         uint64_t *generation, uint64_t *delivery_id);
void frdp_clipboard_bytes_free(uint8_t *data, size_t length);
void frdp_session_finish_rich_clipboard(const FrdpSession *session, uint64_t generation,
                                        uint64_t delivery_id, uint8_t kind, uint8_t written);

/* Input APIs return 0 when queued and -1 for invalid/closed sessions. */
int32_t frdp_session_pointer_move(FrdpSession *session, float x, float y);
/* Button numbers: 1 = left, 2 = middle, 3 = right. */
int32_t frdp_session_pointer_button(FrdpSession *session,
                                    uint8_t button,
                                    uint8_t pressed);
int32_t frdp_session_key(FrdpSession *session,
                         uint32_t keysym,
                         uint8_t pressed,
                         uint8_t modifiers);
int32_t frdp_session_wheel(FrdpSession *session, float dx, float dy);
void frdp_session_disconnect(FrdpSession *session);

#ifdef __cplusplus
}
#endif
#endif
