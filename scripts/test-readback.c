// SPDX-License-Identifier: LGPL-2.1-or-later
// Exercise the two CPU conversion paths in separate processes. The staging
// bytes are synthetic and page-resident, without a D3D11 device or driver.
#define DS_TEST_READBACK 1
#include "decoder.c"
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <libavutil/adler32.h>
#include <libavutil/imgutils.h>

enum { WIDTH=1408, HEIGHT=2944, CODED_W=1328, CODED_H=2880, W=1320, H=2868 };

int main(int argc, char **argv) {
    assert(argc==4);
    const int mapped=atoi(argv[1]), bpc=atoi(argv[2]), count=atoi(argv[3]);
    assert((mapped==0 || mapped==1) && (bpc==1 || bpc==2) && count>0);
    const enum AVPixelFormat format=bpc==1 ? AV_PIX_FMT_NV12 : AV_PIX_FMT_P010;
    const int pitch=WIDTH*bpc+128;
    const size_t plane=(size_t)pitch*HEIGHT, size=(size_t)W*H*4;
    uint8_t *texture=av_malloc(plane*3/2);
    uint8_t *out=av_mallocz(size+128);
    Decoder *d=ds_open(0);
    assert(texture && out && d);
    d->frame->width=CODED_W;
    d->frame->height=CODED_H;
    d->frame->colorspace=AVCOL_SPC_BT709;
    for (size_t i=0; i<plane*3/2; ++i) {
        texture[i]=(i*73+(i/pitch)*41+(i>>9)) & 255;
        if (bpc==2 && !(i&1)) texture[i]&=0xc0;
    }

    // Incomplete rows and an aligned final row without SIMD padding must
    // fall through to the FFmpeg download without touching the output.
    assert(scale_readback(d,format,texture,WIDTH*bpc-1,WIDTH,HEIGHT,W,H,W,H,out,W*4)<0);
    assert(scale_readback(d,format,texture,W*bpc,W,H,W,H,W,H,out,W*4)<0);
    assert(scale_readback(d,format,texture,pitch,WIDTH,H-2,W,H,W,H,out,W*4)<0);
    assert(scale_readback(d,format,texture,pitch,WIDTH-1,HEIGHT,W,H,W,H,out,W*4)<0);
    assert(!out[0] && !out[3]);

    AVAdler checksum=1;
    for (int i=0;i<count;i++) {
        // Check both preview scaling and a return to full resolution.
        const int w=i==1 ? 448 : W, h=i==1 ? 960 : H;
        d->frame->color_range=i%2 ? AVCOL_RANGE_JPEG : AVCOL_RANGE_MPEG;
        if (mapped) {
            assert(scale_readback(d,format,texture,pitch,WIDTH,HEIGHT,W,H,w,h,out,w*4)==0);
        } else {
            // Mirror transfer_data_alloc + d3d11va_transfer_data: allocate
            // aligned storage for each download, then copy the coded rectangle.
            AVFrame *f=d->download;
            f->format=format;
            f->width=WIDTH;
            f->height=HEIGHT;
            assert(av_frame_get_buffer(f,0)==0);
            uint8_t *src[4]={texture,texture+plane,NULL,NULL};
            int strides[4]={pitch,pitch,0,0};
            f->width=CODED_W;
            f->height=CODED_H;
            av_image_copy2(f->data,f->linesize,src,strides,format,CODED_W,CODED_H);
            assert(scale(d,f,W,H,w,h,out,w*4)==0);
            av_frame_unref(f);
        }
        if (i<3) checksum=av_adler32_update(checksum,out,(size_t)w*h*4);
        for (size_t j=size+64;j<size+128;j++) assert(!out[j]);
    }
    struct rusage usage;
    assert(getrusage(RUSAGE_SELF,&usage)==0);
    printf("%08x %ld\n",(unsigned)checksum,usage.ru_maxrss);
    ds_close(d);
    av_free(out);
    av_free(texture);
}
