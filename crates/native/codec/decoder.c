// SPDX-License-Identifier: LGPL-2.1-or-later
// Small replaceable FFmpeg adapter. One complete Annex B access unit per send.
// The caller owns the compressed bytes and BGRA output. No files or networking.
#include <stdint.h>
#include <string.h>
#include <libavcodec/avcodec.h>
#include <libavutil/hwcontext.h>
#include <libavutil/pixdesc.h>
#include <libswscale/swscale.h>

#ifdef _WIN32
#define COBJMACROS
#include "video_processor.h"
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

typedef struct Decoder {
    AVCodecContext *context;
    AVPacket *packet;
    AVFrame *frame;
    AVFrame *pending;
    AVFrame *download;
    SwsContext *scaler;
    int rendered;
#ifdef _WIN32
    int try_processor;
    VideoProcessor processor;
#endif
} Decoder;

EXPORT void ds_close(Decoder *d) {
    if (!d) return;
#ifdef _WIN32
    vp_clear(&d->processor);
#endif
    avcodec_free_context(&d->context);
    av_packet_free(&d->packet);
    av_frame_free(&d->frame);
    av_frame_free(&d->pending);
    av_frame_free(&d->download);
    sws_freeContext(d->scaler);
    av_free(d);
}

#ifdef _WIN32
static enum AVPixelFormat choose(AVCodecContext *ctx, const enum AVPixelFormat *options) {
    enum AVPixelFormat cpu = AV_PIX_FMT_NONE;
    for (int i=0; options[i]!=AV_PIX_FMT_NONE; i++) {
        if (ctx->hw_device_ctx && options[i]==AV_PIX_FMT_D3D11) return options[i];
        const AVPixFmtDescriptor *desc=av_pix_fmt_desc_get(options[i]);
        if (cpu==AV_PIX_FMT_NONE && desc && !(desc->flags&AV_PIX_FMT_FLAG_HWACCEL))
            cpu=options[i];
    }
    return cpu;
}
#endif

EXPORT Decoder *ds_open(int allow_gpu) {
    const AVCodec *codec = avcodec_find_decoder(AV_CODEC_ID_HEVC);
    if (!codec) return NULL;
    Decoder *d = av_mallocz(sizeof(*d));
    if (!d) return NULL;
    d->context=avcodec_alloc_context3(codec);
    d->frame=av_frame_alloc();
    d->pending=av_frame_alloc();
    d->download=av_frame_alloc();
    d->packet=av_packet_alloc();
    if (!d->context || !d->frame || !d->pending || !d->download || !d->packet) goto fail;
    d->context->max_pixels=8192*4096;
    d->context->flags |= AV_CODEC_FLAG_LOW_DELAY;
    d->context->thread_count=3;
    d->context->thread_type=FF_THREAD_SLICE;
#ifdef _WIN32
    if (allow_gpu && av_hwdevice_ctx_create(&d->context->hw_device_ctx, AV_HWDEVICE_TYPE_D3D11VA, NULL, NULL, 0)>=0) {
        d->context->get_format=choose;
        d->context->thread_count=1;
        d->try_processor=allow_gpu==2;
    }
#else
    (void)allow_gpu;
#endif
    if (avcodec_open2(d->context,codec,NULL)<0) goto fail;
    return d;
fail:
    ds_close(d);
    return NULL;
}

// Reset references after packet loss, retaining in-band codec parameters.
EXPORT void ds_flush(Decoder *d) {
    av_frame_unref(d->frame);
    avcodec_flush_buffers(d->context);
}

// 0 means input accepted with no output yet. Otherwise 1 = software, 2 = D3D11.
// An undisplayed picture stays valid until the next output. In particular an
// input with no output must not cancel the final picture waiting on a timer.
EXPORT int ds_send(Decoder *d,const uint8_t *input,int len) {
    if (!input || len<=0 || len>32*1024*1024) return AVERROR(EINVAL);
    // Release surfaces we already displayed before decoding their successors.
    if (d->rendered) av_frame_unref(d->frame);
    // Reuse the packet for small deltas only while it is exclusively ours.
    // Both resize paths keep FFmpeg's required zero padding after the input.
    AVPacket *pkt=d->packet;
    if (pkt->buf && !av_buffer_is_writable(pkt->buf)) av_packet_unref(pkt);
    if (len>pkt->size) {
        int error=av_grow_packet(pkt,len-pkt->size);
        if (error<0) return error;
    } else {
        av_shrink_packet(pkt,len);
    }
    memcpy(pkt->data,input,len);
    int result=avcodec_send_packet(d->context,pkt);
    // Do not pin a large keyframe for the lifetime of a static screen.
    if (pkt->buf->size>128*1024) av_packet_unref(pkt);
    if (result<0) return result;
    result=avcodec_receive_frame(d->context,d->pending);
    if (result==AVERROR(EAGAIN)) return 0;
    if (result<0) return result;
    av_frame_unref(d->frame);
    av_frame_move_ref(d->frame,d->pending);
    d->rendered=0;
    return d->frame->format==AV_PIX_FMT_D3D11 ? 2 : 1;
}

EXPORT void ds_dimensions(Decoder *d,int *w,int *h) {
    *w=d->frame->width;
    *h=d->frame->height;
}

static int scale(Decoder *d, const AVFrame *f, int visible_w,int visible_h, int w,int h,
                 uint8_t *out,int stride) {
    if (visible_w<=0 || visible_h<=0 || !f->data[0]) return AVERROR(EINVAL);
    int src_w=FFMIN(visible_w,f->width), src_h=FFMIN(visible_h,f->height);
    d->scaler=sws_getCachedContext(d->scaler,src_w,src_h,f->format,w,h,AV_PIX_FMT_BGRA,
                                    SWS_BILINEAR,NULL,NULL,NULL);
    if (!d->scaler) return AVERROR(ENOMEM);
    const int *matrix=sws_getCoefficients(d->frame->colorspace==AVCOL_SPC_BT709 ? SWS_CS_ITU709 : SWS_CS_DEFAULT);
    sws_setColorspaceDetails(d->scaler,matrix,d->frame->color_range==AVCOL_RANGE_JPEG,
                             matrix,1,0,65536,65536);
    uint8_t *planes[4]={out, NULL, NULL, NULL};
    int strides[4]={stride,0,0,0};
    int n=sws_scale(d->scaler,(const uint8_t * const *)f->data,f->linesize,0,src_h,planes,strides);
    return n==h ? 0 : (n<0?n:AVERROR(EIO));
}

#ifdef _WIN32
// Change conversion for the next ds_render, retaining the decoder's reference
// frames. The caller runs one trial on the decoder thread, never on Direct.
EXPORT void ds_set_processor(Decoder *d, int enabled) {
    if (!d || !d->context->hw_device_ctx) return;
    d->try_processor=enabled!=0;
    if (d->try_processor) {
        sws_freeContext(d->scaler);
        d->scaler=NULL;
    } else {
        vp_clear(&d->processor);
    }
}

// A successful call transfers one reference to the viewer. On failure the
// same AVFrame remains available for ds_render, even for a stationary phone.
EXPORT IDXGISwapChain1 *ds_present(Decoder *d, int visible_w,int visible_h,int w,int h) {
    if (!d || !d->try_processor || d->frame->format!=AV_PIX_FMT_D3D11 ||
        visible_w<=0 || visible_h<=0 || w<=0 || h<=0 || w>4096 || h>4096) return NULL;
    if (!vp_render(&d->processor,d->frame,visible_w,visible_h,w,h,NULL,0)) {
        vp_clear(&d->processor);
        return NULL;
    }
    d->rendered=1;
    IDXGISwapChain1_AddRef(d->processor.chain);
    return d->processor.chain;
}
#endif

// Resize the visible, unpadded rectangle. The caller supplies 64 bytes of tail
// padding for SIMD stores. Return 1 for a GPU blit or 0 for CPU conversion.
EXPORT int ds_render(Decoder *d, int visible_w,int visible_h, int w,int h,
                     uint8_t *out,int stride,size_t cap) {
    if (visible_w<=0 || visible_h<=0 || w<=0 || h<=0 || w>4096 || h>4096 || !out || stride<4*w ||
        cap < (size_t)stride*h+64) return AVERROR(EINVAL);
    d->rendered=1;
    if (d->frame->format!=AV_PIX_FMT_D3D11)
        return scale(d,d->frame,visible_w,visible_h,w,h,out,stride);
#ifdef _WIN32
    if (d->try_processor) {
        if (vp_render(&d->processor,d->frame,visible_w,visible_h,w,h,out,stride)) return 1;
        // Unsupported conversion or driver error: retry this very frame with
        // the original transfer path and avoid probing again every frame.
        vp_clear(&d->processor);
        d->try_processor=0;
    }
#endif
    int result=av_hwframe_transfer_data(d->download,d->frame,0);
    if (result>=0)
        result=scale(d,d->download,visible_w,visible_h,w,h,out,stride);
    // Scaling is synchronous. Only the small BGRA output is needed while idle.
    av_frame_unref(d->download);
    return result;
}
