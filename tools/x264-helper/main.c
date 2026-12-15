/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Separate executable; the MIT server does not link libx264. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <x264.h>

int main(int argc, char **argv) {
    if (argc != 6 || (strcmp(argv[1], "ultrafast") && strcmp(argv[1], "superfast"))) return 2;
    int w = atoi(argv[2]), h = atoi(argv[3]), fps = atoi(argv[4]), kbps = atoi(argv[5]);
    if (w < 2 || h < 2 || w > 4096 || h > 4096 || (w | h) & 1 || fps < 1 || fps > 240 || kbps < 1) return 2;
    x264_param_t p;
    if (x264_param_default_preset(&p, argv[1], "zerolatency") < 0) return 2;
    p.i_width = w; p.i_height = h; p.i_csp = X264_CSP_I420;
    p.i_fps_num = fps; p.i_fps_den = 1;
    p.i_timebase_num = 1; p.i_timebase_den = fps;
    p.b_annexb = 1; p.b_repeat_headers = 1; p.i_keyint_max = fps;
    p.i_log_level = X264_LOG_WARNING;
    p.rc.i_rc_method = X264_RC_ABR; p.rc.i_bitrate = kbps;
    if (x264_param_apply_profile(&p, "baseline") < 0) return 2;
    x264_t *encoder = x264_encoder_open(&p);
    if (!encoder) return 2;
    x264_encoder_parameters(encoder, &p);
    fprintf(stderr, "X264_SETTINGS_JSON {\"schema_version\":1,\"threads\":%d,\"sliced_threads\":%s,\"slice_count\":%d}\n",
            p.i_threads, p.b_sliced_threads ? "true" : "false", p.i_slice_count);
    x264_picture_t in, out;
    if (x264_picture_alloc(&in, X264_CSP_I420, w, h) < 0) { x264_encoder_close(encoder); return 2; }
    int status = 0;
    if (fputc(1, stdout) == EOF || fflush(stdout)) status = 2;
    while (!status) {
        int cmd = fgetc(stdin);
        if (cmd == EOF) break;
        if (cmd != 0 && cmd != 1) { status = 2; break; }
        for (int i = 0; i < 3; ++i) {
            size_t width = i ? w / 2 : w;
            for (int y = 0; y < (i ? h / 2 : h); ++y)
                if (fread(in.img.plane[i] + y * in.img.i_stride[i], 1, width, stdin) != width) goto done;
        }
        in.i_type = cmd ? X264_TYPE_IDR : X264_TYPE_AUTO;
        x264_nal_t *nals;
        int count;
        int size = x264_encoder_encode(encoder, &nals, &count, &in, &out);
        ++in.i_pts;
        if (size <= 0 || size > 2 * 1024 * 1024) { status = 2; break; }
        unsigned char header[] = {size & 255, (size >> 8) & 255, (size >> 16) & 255, (size >> 24) & 255, !!out.b_keyframe};
        if (fwrite(header, 1, sizeof(header), stdout) != sizeof(header) ||
            fwrite(nals[0].p_payload, 1, size, stdout) != (size_t)size || fflush(stdout)) break;
    }
done:
    x264_picture_clean(&in);
    x264_encoder_close(encoder);
    return status;
}
