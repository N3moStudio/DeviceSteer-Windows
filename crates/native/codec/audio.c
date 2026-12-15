// SPDX-License-Identifier: LGPL-2.1-or-later
// The display service sends one raw AAC-ELD access unit per RTP packet.
#include <math.h>
#include <stdint.h>
#include <string.h>
#include <libavcodec/avcodec.h>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mmsystem.h>
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

enum { RATE = 48000, SAMPLES = 480, CHANNELS = 2, BUFFERS = 6 };
typedef int16_t PCM[SAMPLES * CHANNELS];

typedef struct Audio {
    AVCodecContext *codec;
    AVPacket *packet;
    AVFrame *frame;
    unsigned overlap;
#ifdef _WIN32
    HWAVEOUT output;
    WAVEHDR headers[BUFFERS];
    PCM buffers[BUFFERS];
    unsigned next;
    unsigned lead;
    int signal;
#endif
} Audio;

EXPORT void ds_audio_close(Audio *a) {
    if (!a) return;
    avcodec_free_context(&a->codec);
    av_packet_free(&a->packet);
    av_frame_free(&a->frame);
#ifdef _WIN32
    if (a->output) {
        // The driver borrows both header and samples until reset returns them.
        waveOutReset(a->output);
        for (unsigned i = 0; i < BUFFERS; i++) {
            WAVEHDR *h = &a->headers[i];
            if (h->dwFlags & WHDR_PREPARED)
                waveOutUnprepareHeader(a->output, h, sizeof(*h));
        }
        // If a faulty driver still owns the storage, it cannot safely be freed.
        if (waveOutClose(a->output) == WAVERR_STILLPLAYING) return;
    }
#endif
    av_free(a);
}

EXPORT Audio *ds_audio_open(void) {
    const AVCodec *aac = avcodec_find_decoder(AV_CODEC_ID_AAC);
    if (!aac) return NULL;
    Audio *a = av_mallocz(sizeof(*a));
    if (!a) return NULL;
    AVCodecContext *c = a->codec = avcodec_alloc_context3(aac);
    a->packet = av_packet_alloc();
    a->frame = av_frame_alloc();
    if (!c || !a->packet || !a->frame) goto fail;

    // MPEG-4 AudioSpecificConfig: AOT 39, frequency index 3, stereo. Force
    // frameLengthFlag=1 for the stream's 10 ms cadence (480 samples).
    static const uint8_t asc[] = {0xf8, 0xe6, 0x50, 0x00};
    c->extradata = av_mallocz(sizeof(asc) + AV_INPUT_BUFFER_PADDING_SIZE);
    if (!c->extradata) goto fail;
    memcpy(c->extradata, asc, sizeof(asc));
    c->extradata_size = sizeof(asc);
    c->sample_rate = RATE;
    av_channel_layout_default(&c->ch_layout, CHANNELS);
    if (avcodec_open2(c, aac, NULL) < 0) goto fail;
    return a;
fail:
    ds_audio_close(a);
    return NULL;
}

static int16_t sample(float x) {
    return (int16_t)lrintf(fminf(32767.f, fmaxf(-32768.f, x * 32768.f)));
}

// Returns the number of bytes of interleaved signed PCM, or an FFmpeg error.
EXPORT int ds_audio_decode(Audio *a, const uint8_t *data, int len, int16_t *pcm, size_t capacity) {
    if (!a || !data || len <= 0 || len > 8192 || !pcm || capacity < sizeof(PCM))
        return AVERROR(EINVAL);
    // The device uses short keep-alive payloads during silence. Feed empty
    // spectral bands through the three-frame ELD overlap before taking the
    // silence shortcut, or the previous sound can return after a pause.
    if (len <= 4) {
        if (!a->overlap) {
            memset(pcm, 0, sizeof(PCM));
            return sizeof(PCM);
        }
        static const uint8_t empty[4] = {0};
        a->overlap--;
        data = empty;
        len = sizeof(empty);
    } else {
        a->overlap = 3;
    }

    int ret = av_new_packet(a->packet, len); // includes zero padding for FFmpeg
    if (ret < 0) return ret;
    memcpy(a->packet->data, data, len);
    ret = avcodec_send_packet(a->codec, a->packet);
    av_packet_unref(a->packet);
    if (ret < 0) return ret;
    AVFrame *f = a->frame;
    ret = avcodec_receive_frame(a->codec, f);
    if (ret < 0) return ret;
    if (f->format != AV_SAMPLE_FMT_FLTP || f->sample_rate != RATE ||
        f->ch_layout.nb_channels != CHANNELS || f->nb_samples != SAMPLES)
        return AVERROR_INVALIDDATA;

    const float *left = (const float *)f->data[0];
    const float *right = (const float *)f->data[1];
    for (int i = 0; i < SAMPLES; i++) {
        pcm[i * 2] = sample(left[i]);
        pcm[i * 2 + 1] = sample(right[i]);
    }
    return sizeof(PCM);
}

// Recording uses its own codec contexts and never opens an audio device.
// The MP4 audio track uses ASC 0x1190 (AAC-LC, 48 kHz, stereo, 1024 samples).
enum { AAC_SAMPLES = 1024 };
typedef struct Encoder {
    AVCodecContext *codec;
    AVPacket *packet;
    AVFrame *frame;
    int64_t submitted;
    int64_t emitted;
    int draining;
} Encoder;

EXPORT void ds_aac_close(Encoder *e) {
    if (!e) return;
    avcodec_free_context(&e->codec);
    av_packet_free(&e->packet);
    av_frame_free(&e->frame);
    av_free(e);
}

EXPORT Encoder *ds_aac_open(void) {
    const AVCodec *aac = avcodec_find_encoder(AV_CODEC_ID_AAC);
    if (!aac) return NULL;
    Encoder *e = av_mallocz(sizeof(*e));
    if (!e) return NULL;
    AVCodecContext *c = e->codec = avcodec_alloc_context3(aac);
    AVFrame *f = e->frame = av_frame_alloc();
    e->packet = av_packet_alloc();
    if (!c || !f || !e->packet) goto fail;

    c->profile = AV_PROFILE_AAC_LOW;
    c->bit_rate = 128000;
    c->sample_fmt = AV_SAMPLE_FMT_FLTP;
    c->sample_rate = RATE;
    c->time_base = (AVRational){1, RATE};
    av_channel_layout_default(&c->ch_layout, CHANNELS);
    c->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
    if (avcodec_open2(c, aac, NULL) < 0 || c->frame_size != AAC_SAMPLES ||
        c->initial_padding != AAC_SAMPLES || c->extradata_size < 2 ||
        c->extradata[0] != 0x11 || c->extradata[1] != 0x90)
        goto fail;
    f->format = c->sample_fmt;
    f->sample_rate = RATE;
    f->nb_samples = AAC_SAMPLES;
    if (av_channel_layout_copy(&f->ch_layout, &c->ch_layout) < 0 ||
        av_frame_get_buffer(f, 0) < 0)
        goto fail;
    return e;
fail:
    ds_aac_close(e);
    return NULL;
}

// Feed one interleaved stereo block, or pass NULL repeatedly to drain.
// All lengths are bytes. A positive result is one raw AAC access unit.
// Zero means more input is needed or, while draining, end of stream.
EXPORT int ds_aac_encode(Encoder *e, const int16_t *pcm, size_t len,
                         uint8_t *out, size_t capacity) {
    if (!e || !out || !capacity) return AVERROR(EINVAL);
    int ret;
    if (pcm) {
        if (e->draining || len != AAC_SAMPLES * CHANNELS * sizeof(*pcm))
            return AVERROR(EINVAL);
        AVFrame *f = e->frame;
        ret = av_frame_make_writable(f);
        if (ret < 0) return ret;
        float *left = (float *)f->data[0];
        float *right = (float *)f->data[1];
        for (int i = 0; i < AAC_SAMPLES; i++) {
            left[i] = pcm[i * 2] / 32768.f;
            right[i] = pcm[i * 2 + 1] / 32768.f;
        }
        f->pts = e->submitted;
        ret = avcodec_send_frame(e->codec, f);
        if (ret < 0) return ret;
        e->submitted += AAC_SAMPLES;
    } else if (len) {
        return AVERROR(EINVAL);
    } else if (!e->draining) {
        ret = avcodec_send_frame(e->codec, NULL);
        if (ret < 0) return ret;
        e->draining = 1;
    }

    AVPacket *p = e->packet;
    for (;;) {
        ret = avcodec_receive_packet(e->codec, p);
        if (ret == AVERROR(EAGAIN) && !e->draining) return 0;
        if (ret == AVERROR_EOF && e->draining && e->emitted == e->submitted)
            return 0;
        if (ret < 0) return ret;
        // Trim the one negative-PTS priming block. A one-block clip can
        // deliver both the priming and first real packet during drain.
        if (p->pts == -AAC_SAMPLES) {
            av_packet_unref(p);
            continue;
        }
        if (p->pts != e->emitted || e->emitted >= e->submitted || p->size <= 0)
            ret = AVERROR_INVALIDDATA;
        else if ((size_t)p->size > capacity)
            ret = AVERROR(ENOSPC);
        else {
            ret = p->size;
            memcpy(out, p->data, p->size);
            e->emitted += AAC_SAMPLES;
        }
        av_packet_unref(p);
        return ret;
    }
}

#ifdef _WIN32
static MMRESULT open_output(Audio *a) {
    const WAVEFORMATEX format = {
        WAVE_FORMAT_PCM, CHANNELS, RATE, RATE * CHANNELS * 2, CHANNELS * 2, 16, 0
    };
    HWAVEOUT output = NULL;
    MMRESULT err = waveOutOpen(&output, WAVE_MAPPER, &format, 0, 0, CALLBACK_NULL);
    if (err) return err;
    a->output = output;
    for (unsigned i = 0; i < BUFFERS; i++) {
        WAVEHDR *h = &a->headers[i];
        h->lpData = (LPSTR)a->buffers[i];
        h->dwBufferLength = sizeof(PCM);
        err = waveOutPrepareHeader(a->output, h, sizeof(*h));
        if (err) return err;
    }
    return MMSYSERR_NOERROR;
}

static MMRESULT enqueue(Audio *a, const int16_t *pcm) {
    WAVEHDR *h = &a->headers[a->next];
    if (h->dwFlags & WHDR_INQUEUE) return WAVERR_STILLPLAYING;
    if (pcm) memcpy(h->lpData, pcm, sizeof(PCM));
    else memset(h->lpData, 0, sizeof(PCM));
    MMRESULT err = waveOutWrite(a->output, h, sizeof(*h));
    if (!err) a->next = (a->next + 1) % BUFFERS;
    return err;
}

// Called on the playback thread. The queue target can change during
// reception without flushing audio that the driver already accepted.
EXPORT void ds_audio_delay(Audio *a, unsigned lead) {
    if (a) a->lead = lead < 1 ? 1 : lead > 3 ? 3 : lead;
}

// Negative values are recoverable AAC errors, positive values are WinMM failures.
EXPORT int ds_audio_play(Audio *a, const uint8_t *data, int len) {
    PCM pcm;
    int ret = ds_audio_decode(a, data, len, pcm, sizeof(pcm));
    if (ret < 0) return ret;
    if (!a->output) {
        MMRESULT err = open_output(a);
        if (err) return err;
    }
    const unsigned lead = a->lead ? a->lead : 2;
    unsigned queued = 0;
    while (queued < BUFFERS &&
           (a->headers[(a->next + BUFFERS - 1 - queued) % BUFFERS].dwFlags & WHDR_INQUEUE))
        ++queued;
    if (a->headers[a->next].dwFlags & WHDR_INQUEUE) {
        a->signal = -1;
        return 0;
    }
    a->signal = 0;
    for (int i = 0; i < SAMPLES * CHANNELS; i++) {
        if (pcm[i] > 32 || pcm[i] < -32) {
            a->signal = 1;
            break;
        }
    }
    // After underruns prime before the next sound. During true silence
    // approach the new target by one block at a time. Never trim or stretch
    // active speech to adjust the lead. Six 10 ms buffers cap driver latency.
    unsigned pad = !queued ? lead : 0;
    if (queued && !a->signal) {
        if (queued > lead + 1) {
            // No block was submitted. A driver stuck on a few queued blocks
            // must remain detectable even during a silent stretch.
            a->signal = -1;
            return 0;
        }
        if (queued < lead) pad = 1;
    }
    for (unsigned i = 0; i < pad; ++i) {
        MMRESULT err = enqueue(a, NULL);
        if (err) return err;
    }
    return enqueue(a, pcm);
}

// Called on the decoder thread immediately after a successful ds_audio_play.
EXPORT int ds_audio_signal(const Audio *a) {
    return a ? a->signal : -1;
}

// Exercise the same mapper, sample format, gain and queue as live playback.
// No phone, microphone, disk file or network needed. Run on a worker thread.
EXPORT int ds_audio_test(void) {
    Audio *a = av_mallocz(sizeof(*a));
    if (!a) return MMSYSERR_NOMEM;
    MMRESULT err = open_output(a);
    ULONGLONG start = GetTickCount64();
    const int frames = 32;
    for (int f = 0; !err && f < frames; f++) {
        PCM pcm;
        for (int i = 0; i < SAMPLES; i++) {
            int n = f * SAMPLES + i;
            double ramp = f == 0 ? (double)i / SAMPLES :
                          f == frames - 1 ? (double)(SAMPLES - i - 1) / SAMPLES : 1.;
            int16_t value = (int16_t)(2400. * ramp * sin(6.283185307179586 * 660. * n / RATE));
            pcm[2 * i] = pcm[2 * i + 1] = value;
        }
        while (a->headers[a->next].dwFlags & WHDR_INQUEUE) {
            if (GetTickCount64() - start > 2000) {
                err = MMSYSERR_ERROR;
                break;
            }
            Sleep(4);
        }
        if (!err) err = enqueue(a, pcm);
    }
    while (!err && (a->headers[(a->next + BUFFERS - 1) % BUFFERS].dwFlags & WHDR_INQUEUE)) {
        if (GetTickCount64() - start > 2000) err = MMSYSERR_ERROR;
        else Sleep(4);
    }
    ds_audio_close(a);
    return (int)err;
}
#endif
