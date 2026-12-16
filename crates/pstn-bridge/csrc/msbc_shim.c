/*
 * C FFI shim binding BlueZ libsbc (mSBC 16kHz wideband codec) and
 * spandsp (ITU-T G.711 Appendix I Packet Loss Concealment) for pstn-bridge.
 *
 * Keeps opaque C struct layouts (sbc_t, plc_state_t) entirely on the C side
 * to guarantee ABI safety across Ubuntu 24.04 CI and Debian 13 runtime.
 */

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include <sbc/sbc.h>
#include <spandsp.h>

#define MSBC_FRAME_SAMPLES 120
#define MSBC_FRAME_PCM_BYTES (MSBC_FRAME_SAMPLES * 2)
#define MSBC_FRAME_ENCODED_BYTES 57

typedef struct {
    sbc_t enc;
    sbc_t dec;
    plc_state_t *plc;
} pstn_msbc_ctx_t;

void *pstn_msbc_create(void) {
    pstn_msbc_ctx_t *ctx = (pstn_msbc_ctx_t *)calloc(1, sizeof(pstn_msbc_ctx_t));
    if (!ctx) {
        return NULL;
    }
    if (sbc_init_msbc(&ctx->enc, 0) != 0) {
        free(ctx);
        return NULL;
    }
    if (sbc_init_msbc(&ctx->dec, 0) != 0) {
        sbc_finish(&ctx->enc);
        free(ctx);
        return NULL;
    }
    ctx->plc = plc_init(NULL);
    if (!ctx->plc) {
        sbc_finish(&ctx->dec);
        sbc_finish(&ctx->enc);
        free(ctx);
        return NULL;
    }
    return ctx;
}

void pstn_msbc_destroy(void *handle) {
    if (!handle) {
        return;
    }
    pstn_msbc_ctx_t *ctx = (pstn_msbc_ctx_t *)handle;
    if (ctx->plc) {
        plc_free(ctx->plc);
        ctx->plc = NULL;
    }
    sbc_finish(&ctx->dec);
    sbc_finish(&ctx->enc);
    free(ctx);
}

int pstn_msbc_reset(void *handle) {
    if (!handle) {
        return -1;
    }
    pstn_msbc_ctx_t *ctx = (pstn_msbc_ctx_t *)handle;
    sbc_finish(&ctx->enc);
    sbc_finish(&ctx->dec);
    memset(&ctx->enc, 0, sizeof(sbc_t));
    memset(&ctx->dec, 0, sizeof(sbc_t));
    if (sbc_init_msbc(&ctx->enc, 0) != 0) {
        return -2;
    }
    if (sbc_init_msbc(&ctx->dec, 0) != 0) {
        return -3;
    }
    if (ctx->plc) {
        plc_free(ctx->plc);
    }
    ctx->plc = plc_init(NULL);
    return ctx->plc ? 0 : -4;
}

int pstn_msbc_encode(void *handle, const int16_t *pcm120, uint8_t *out57) {
    if (!handle || !pcm120 || !out57) {
        return -1;
    }
    pstn_msbc_ctx_t *ctx = (pstn_msbc_ctx_t *)handle;
    ssize_t written = 0;
    ssize_t consumed = sbc_encode(
        &ctx->enc,
        pcm120,
        MSBC_FRAME_PCM_BYTES,
        out57,
        MSBC_FRAME_ENCODED_BYTES,
        &written
    );
    if (consumed < 0 || written != MSBC_FRAME_ENCODED_BYTES) {
        return -2;
    }
    return (int)written;
}

int pstn_msbc_decode(void *handle, const uint8_t *in57, int in_len, int16_t *pcm120) {
    if (!handle || !in57 || !pcm120 || in_len < MSBC_FRAME_ENCODED_BYTES) {
        return -1;
    }
    pstn_msbc_ctx_t *ctx = (pstn_msbc_ctx_t *)handle;
    size_t written = 0;
    ssize_t consumed = sbc_decode(
        &ctx->dec,
        in57,
        (size_t)in_len,
        pcm120,
        MSBC_FRAME_PCM_BYTES,
        &written
    );
    if (consumed < 0 || written != MSBC_FRAME_PCM_BYTES) {
        return -2;
    }
    /* Feed clean decoded audio into spandsp PLC history buffer */
    plc_rx(ctx->plc, pcm120, MSBC_FRAME_SAMPLES);
    return MSBC_FRAME_SAMPLES;
}

int pstn_msbc_plc_fillin(void *handle, int16_t *pcm120) {
    if (!handle || !pcm120) {
        return -1;
    }
    pstn_msbc_ctx_t *ctx = (pstn_msbc_ctx_t *)handle;
    return plc_fillin(ctx->plc, pcm120, MSBC_FRAME_SAMPLES);
}
