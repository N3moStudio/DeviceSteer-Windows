// SPDX-License-Identifier: LGPL-2.1-or-later
// The decoder thread owns FFmpeg's device and video processor. Only an owned
// swap chain reference crosses to the UI, for binding to Windows Composition.
#ifndef DEVICESTEER_VIDEO_PROCESSOR_H
#define DEVICESTEER_VIDEO_PROCESSOR_H

#include <libavutil/hwcontext_d3d11va.h>
#include <dxgi1_2.h>

typedef struct VideoProcessor {
    ID3D11VideoProcessorEnumerator *enumerator;
    ID3D11VideoProcessor *processor;
    ID3D11VideoProcessorOutputView *output;
    ID3D11Texture2D *target, *staging;
    IDXGISwapChain1 *chain;
    // FFmpeg's D3D11VA pool uses one array texture. Each view holds a reference
    // to that texture, so it cannot be replaced behind this cache.
    ID3D11Texture2D *source;
    ID3D11VideoProcessorInputView **inputs;
    UINT slices, width, height;
    UINT caps;
} VideoProcessor;

static void vp_clear(VideoProcessor *v) {
    if (v->inputs) {
        for (UINT i=0; i<v->slices; ++i)
            if (v->inputs[i]) ID3D11VideoProcessorInputView_Release(v->inputs[i]);
        av_free(v->inputs);
    }
    if (v->output) ID3D11VideoProcessorOutputView_Release(v->output);
    if (v->target) ID3D11Texture2D_Release(v->target);
    if (v->chain) IDXGISwapChain1_Release(v->chain);
    if (v->staging) ID3D11Texture2D_Release(v->staging);
    if (v->processor) ID3D11VideoProcessor_Release(v->processor);
    if (v->enumerator) ID3D11VideoProcessorEnumerator_Release(v->enumerator);
    *v=(VideoProcessor){0};
}

// Flip directly from the processor's cropped output. D3D11 keeps buffer
// zero as the render target across presents. The compositor scales and rotates.
static int vp_swap_chain(VideoProcessor *v, ID3D11Device *device, UINT w, UINT h) {
    IDXGIDevice *dxgi=NULL;
    IDXGIAdapter *adapter=NULL;
    IDXGIFactory2 *factory=NULL;
    DXGI_SWAP_CHAIN_DESC1 desc={
        .Width=w, .Height=h, .Format=DXGI_FORMAT_B8G8R8A8_UNORM, .SampleDesc={1,0},
        .BufferUsage=DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount=2,
        .Scaling=DXGI_SCALING_STRETCH, .SwapEffect=DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        .AlphaMode=DXGI_ALPHA_MODE_IGNORE
    };
    int ok=SUCCEEDED(ID3D11Device_QueryInterface(device,&IID_IDXGIDevice,(void **)&dxgi)) &&
           SUCCEEDED(IDXGIDevice_GetAdapter(dxgi,&adapter)) &&
           SUCCEEDED(IDXGIAdapter_GetParent(adapter,&IID_IDXGIFactory2,(void **)&factory)) &&
           SUCCEEDED(IDXGIFactory2_CreateSwapChainForComposition(factory,(IUnknown *)device,
                                                                &desc,NULL,&v->chain)) &&
           SUCCEEDED(IDXGISwapChain1_GetBuffer(v->chain,0,&IID_ID3D11Texture2D,(void **)&v->target));
    if (factory) IDXGIFactory2_Release(factory);
    if (adapter) IDXGIAdapter_Release(adapter);
    if (dxgi) IDXGIDevice_Release(dxgi);
    return ok;
}

static int vp_init(VideoProcessor *v, AVD3D11VADeviceContext *dev,
                   ID3D11Texture2D *src, UINT w, UINT h, int direct) {
    vp_clear(v);
    D3D11_TEXTURE2D_DESC desc;
    ID3D11Texture2D_GetDesc(src,&desc);
    if (desc.Format!=DXGI_FORMAT_NV12 && desc.Format!=DXGI_FORMAT_P010) return 0;
    v->source=src;
    v->slices=desc.ArraySize;
    v->inputs=av_calloc(v->slices,sizeof(*v->inputs));
    if (!v->inputs) return 0;
    v->width=w;
    v->height=h;

    // Progressive 1:1 input and output. Never request interpolation or history.
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC content={
        .InputFrameFormat=D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        .InputFrameRate={60,1}, .InputWidth=desc.Width, .InputHeight=desc.Height,
        .OutputFrameRate={60,1}, .OutputWidth=w, .OutputHeight=h,
        .Usage=D3D11_VIDEO_USAGE_OPTIMAL_SPEED
    };
    ID3D11VideoDevice *video=dev->video_device;
    if (FAILED(ID3D11VideoDevice_CreateVideoProcessorEnumerator(video,&content,&v->enumerator)))
        return 0;
    const DXGI_FORMAT bgra=DXGI_FORMAT_B8G8R8A8_UNORM;
    UINT flags=0;
    D3D11_VIDEO_PROCESSOR_CAPS caps;
    if (FAILED(ID3D11VideoProcessorEnumerator_CheckVideoProcessorFormat(v->enumerator,desc.Format,&flags)) ||
        !(flags & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT) ||
        FAILED(ID3D11VideoProcessorEnumerator_CheckVideoProcessorFormat(v->enumerator,bgra,&flags)) ||
        !(flags & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT) ||
        FAILED(ID3D11VideoProcessorEnumerator_GetVideoProcessorCaps(v->enumerator,&caps)) ||
        FAILED(ID3D11VideoDevice_CreateVideoProcessor(video,v->enumerator,0,&v->processor)))
        return 0;
    v->caps=caps.DeviceCaps;
    D3D11_TEXTURE2D_DESC dst={
        .Width=w, .Height=h, .MipLevels=1, .ArraySize=1, .Format=bgra,
        .SampleDesc={1,0}, .Usage=D3D11_USAGE_DEFAULT, .BindFlags=D3D11_BIND_RENDER_TARGET
    };
    if (direct) {
        if (!vp_swap_chain(v,dev->device,w,h)) return 0;
    } else if (FAILED(ID3D11Device_CreateTexture2D(dev->device,&dst,NULL,&v->target))) return 0;
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC view={.ViewDimension=D3D11_VPOV_DIMENSION_TEXTURE2D};
    if (FAILED(ID3D11VideoDevice_CreateVideoProcessorOutputView(video,(ID3D11Resource *)v->target,
                                                              v->enumerator,&view,&v->output)))
        return 0;
    dst.Usage=D3D11_USAGE_STAGING;
    dst.BindFlags=0;
    dst.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    if (!direct && FAILED(ID3D11Device_CreateTexture2D(dev->device,&dst,NULL,&v->staging))) return 0;
    ID3D11VideoContext *ctx=dev->video_context;
    RECT target={0,0,(LONG)w,(LONG)h};
    ID3D11VideoContext_VideoProcessorSetOutputTargetRect(ctx,v->processor,TRUE,&target);
    ID3D11VideoContext_VideoProcessorSetStreamDestRect(ctx,v->processor,0,TRUE,&target);
    ID3D11VideoContext_VideoProcessorSetStreamFrameFormat(ctx,v->processor,0,content.InputFrameFormat);
    ID3D11VideoContext_VideoProcessorSetStreamAutoProcessingMode(ctx,v->processor,0,FALSE);
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE rgb={.Nominal_Range=D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_0_255};
    ID3D11VideoContext_VideoProcessorSetOutputColorSpace(ctx,v->processor,&rgb);
    return 1;
}

static int vp_render(VideoProcessor *v, const AVFrame *frame, int visible_w, int visible_h,
                     UINT w, UINT h, uint8_t *out, int stride) {
    if (!frame->hw_frames_ctx || !frame->data[0] ||
        (frame->flags & AV_FRAME_FLAG_INTERLACED)) return 0;
    AVHWFramesContext *frames=(AVHWFramesContext *)frame->hw_frames_ctx->data;
    AVD3D11VADeviceContext *dev=frames->device_ctx->hwctx;
    if (!dev->video_device || !dev->video_context) return 0;
    // data[1] is an array index, not another image plane.
    ID3D11Texture2D *src=(ID3D11Texture2D *)frame->data[0];
    uintptr_t slice=(uintptr_t)frame->data[1];
    int ok=0;
    dev->lock(dev->lock_ctx);
    const int direct=out==NULL;
    if ((src!=v->source || w!=v->width || h!=v->height || direct!=(v->chain!=NULL)) &&
        !vp_init(v,dev,src,w,h,direct))
        goto done;
    if (slice>=v->slices) goto done;
    if (!v->inputs[slice]) {
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC view={
            .ViewDimension=D3D11_VPIV_DIMENSION_TEXTURE2D,
            .Texture2D={.ArraySlice=(UINT)slice}
        };
        if (FAILED(ID3D11VideoDevice_CreateVideoProcessorInputView(dev->video_device,
                   (ID3D11Resource *)src,v->enumerator,&view,&v->inputs[slice]))) goto done;
    }
    ID3D11VideoContext *ctx=dev->video_context;
    RECT source={0,0,FFMIN(visible_w,frame->width),FFMIN(visible_h,frame->height)};
    const int full=frame->color_range==AVCOL_RANGE_JPEG;
    if (full && !(v->caps & D3D11_VIDEO_PROCESSOR_DEVICE_CAPS_NOMINAL_RANGE)) goto done;
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE yuv={
        .YCbCr_Matrix=frame->colorspace==AVCOL_SPC_BT709,
        .Nominal_Range=full ? D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_0_255
                            : D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_16_235
    };
    ID3D11VideoContext_VideoProcessorSetStreamColorSpace(ctx,v->processor,0,&yuv);
    ID3D11VideoContext_VideoProcessorSetStreamSourceRect(ctx,v->processor,0,TRUE,&source);
    D3D11_VIDEO_PROCESSOR_STREAM stream={.Enable=TRUE, .pInputSurface=v->inputs[slice]};
    if (FAILED(ID3D11VideoContext_VideoProcessorBlt(ctx,v->processor,v->output,0,1,&stream))) goto done;

    if (direct) {
        ok=SUCCEEDED(IDXGISwapChain1_Present(v->chain,0,0));
        goto done;
    }
    // The mapped pitch belongs to the driver, while the viewer uses packed rows.
    ID3D11DeviceContext *dc=dev->device_context;
    ID3D11Resource *staging=(ID3D11Resource *)v->staging;
    ID3D11DeviceContext_CopyResource(dc,staging,(ID3D11Resource *)v->target);
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11DeviceContext_Map(dc,staging,0,D3D11_MAP_READ,0,&map))) goto done;
    if (map.pData && map.RowPitch>=w*4) {
        for (size_t y=0; y<h; ++y)
            memcpy(out+y*stride,(const uint8_t *)map.pData+y*map.RowPitch,w*4);
        ok=1;
    }
    ID3D11DeviceContext_Unmap(dc,staging,0);
done:
    dev->unlock(dev->lock_ctx);
    return ok;
}

#endif
