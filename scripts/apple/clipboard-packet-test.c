#include "clipboard-packet.h"
#include <assert.h>
#include <stdlib.h>
#include <string.h>

int main(void) {
    FrdpClipboardPacket packet;
    uint8_t text[2 * FRDP_TEXT_LIMIT + FRDP_TEXT_HEADER + 1] = {0};
    frdp_clipboard_text_header(text, 0x01020304);
    assert(memcmp(text, (uint8_t[]){1, 1, 2, 3, 4}, FRDP_TEXT_HEADER) == 0);
    frdp_clipboard_text_header(text, FRDP_TEXT_LIMIT);
    assert(frdp_clipboard_packet(text, sizeof(text) - 1, &packet));
    assert(packet.kind == FRDP_TEXT && packet.first_offset == FRDP_TEXT_HEADER);
    assert(packet.first_size == FRDP_TEXT_LIMIT && packet.html_size == FRDP_TEXT_LIMIT);
    assert(!frdp_clipboard_packet(text, sizeof(text), &packet));
    assert(!frdp_clipboard_packet(text, FRDP_TEXT_HEADER, &packet));
    assert(!frdp_clipboard_packet(text, FRDP_TEXT_HEADER - 1, &packet));
    frdp_clipboard_text_header(text, FRDP_TEXT_LIMIT + 1);
    assert(!frdp_clipboard_packet(text, sizeof(text) - 1, &packet));
    frdp_clipboard_text_header(text, 0);
    assert(frdp_clipboard_packet(text, FRDP_TEXT_HEADER, &packet));
    assert(packet.first_size == 0 && packet.html_size == 0);

    uint8_t *png = calloc(FRDP_PNG_LIMIT + 2, 1);
    assert(png);
    png[0] = FRDP_PNG;
    assert(!frdp_clipboard_packet(png, 1, &packet));
    assert(!frdp_clipboard_packet(png, FRDP_PNG_LIMIT + 2, &packet));
    assert(frdp_clipboard_packet(png, FRDP_PNG_LIMIT + 1, &packet));
    assert(packet.kind == FRDP_PNG && packet.first_offset == 1 && packet.first_size == FRDP_PNG_LIMIT);
    png[0] = 42;
    assert(!frdp_clipboard_packet(png, 2, &packet));
    assert(!frdp_clipboard_packet(NULL, 0, &packet));
    free(png);
    return 0;
}
