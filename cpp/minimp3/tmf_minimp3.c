/* minimp3 (CC0) as TMVS src/audio.cpp builds it: whole MP3 in memory to interleaved 16-bit PCM. */
#define MINIMP3_IMPLEMENTATION
#define MINIMP3_ONLY_MP3
#define MINIMP3_NO_STDIO
#include "minimp3_ex.h"

/* 0 on success; the caller frees *pcm with tmf_mp3_free. `samples` counts all channels. */
int tmf_mp3_decode(const uint8_t *data, size_t size, int16_t **pcm, size_t *samples, int *channels, int *hz) {
    mp3dec_t dec;
    mp3dec_file_info_t info;
    memset(&info, 0, sizeof(info));
    if (mp3dec_load_buf(&dec, data, size, &info, 0, 0) || !info.buffer || !info.samples || info.channels < 1 || info.hz < 1) {
        free(info.buffer);
        return -1;
    }
    *pcm = info.buffer;
    *samples = info.samples;
    *channels = info.channels;
    *hz = info.hz;
    return 0;
}

void tmf_mp3_free(int16_t *pcm) { free(pcm); }
