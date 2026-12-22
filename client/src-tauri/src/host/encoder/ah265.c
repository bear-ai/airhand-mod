#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <x265.h>

typedef struct {
    x265_param *p;
    x265_encoder *enc;
    int64_t pts;
} Ah265;

void ah265_close(Ah265 *s) {
    if (!s) return;
    if (s->enc) x265_encoder_close(s->enc);
    if (s->p) x265_param_free(s->p);
    free(s);
}

Ah265 *ah265_open(int w,int h,int fps,int kbps) {
    if (w < 64 || h < 64 || (w|h)&1 || fps < 1 || kbps < 1) return NULL;
    Ah265 *s = calloc(1,sizeof(*s));
    if (!s) return NULL;
    x265_param *p = s->p = x265_param_alloc();
    if (!p || x265_param_default_preset(p,fps<=30 ? "superfast" : "ultrafast","zerolatency") < 0) goto fail;
    p->sourceWidth=w; p->sourceHeight=h; p->fpsNum=fps; p->fpsDenom=1;
    p->internalCsp=X265_CSP_I420; p->internalBitDepth=8;
    p->frameNumThreads=1; memcpy(p->numaPools,"4",2); p->bEnableWavefront=1;
    p->bframes=0; p->lookaheadDepth=0; p->bOpenGOP=0;
    p->bAnnexB=1; p->bRepeatHeaders=1; p->bEmitInfoSEI=0;
    p->keyframeMax=fps*10; p->logLevel=X265_LOG_ERROR;
    p->vui.bEnableVideoSignalTypePresentFlag=1;
    p->vui.bEnableColorDescriptionPresentFlag=1;
    p->vui.colorPrimaries=p->vui.transferCharacteristics=p->vui.matrixCoeffs=1;
    if(fps<=30) {
        p->bEnableStrongIntraSmoothing=0;
        p->deblockingFilterTCOffset=-2;
        p->deblockingFilterBetaOffset=-2;
    }
    p->rc.rateControlMode=X265_RC_ABR; p->rc.bitrate=kbps;
    if(x265_param_apply_profile(p,"main")<0) goto fail;
    s->enc=x265_encoder_open(p);
    if(!s->enc) goto fail;
    return s;
fail:
    ah265_close(s); return NULL;
}

int ah265_rate(Ah265 *s,int kbps) {
    if(kbps<1) return -1;
    int old=s->p->rc.bitrate;
    s->p->rc.bitrate=kbps;
    int r=x265_encoder_reconfig(s->enc,s->p);
    if(r) s->p->rc.bitrate=old;
    return r;
}

// x265 stores NAL units for one access unit in a contiguous buffer until the next call.
int ah265_frame(Ah265 *s, uint8_t *y,uint8_t *u,uint8_t *v,int key,const uint8_t **data,int *idr) {
    x265_picture in;
    x265_picture_init(s->p,&in);
    in.planes[0]=y; in.planes[1]=u; in.planes[2]=v;
    in.stride[0]=s->p->sourceWidth; in.stride[1]=in.stride[2]=in.stride[0]/2;
    in.pts=s->pts++; in.sliceType=key==1 ? X265_TYPE_IDR : X265_TYPE_AUTO;
    if(key==2) in.forceqp=s->p->rc.bitrate>=30000 && s->p->fpsNum<=30 ? 11 : (s->p->rc.bitrate>=20000 ? 15 : 20); /* one low-QP still refresh, no extra IDR */
    x265_nal *nal=NULL; uint32_t count=0;
    int r=x265_encoder_encode(s->enc,&nal,&count,&in,NULL);
    if(r<=0 || !count) return -1;
    *data=nal[0].payload; *idr=0;
    size_t n=0;
    for(uint32_t i=0;i<count;i++){
        if(nal[i].payload!=*data+n) return -1;
        n+=nal[i].sizeBytes;
        if(nal[i].type>=16 && nal[i].type<=21) *idr=1;
    }
    return n>INT32_MAX ? -1 : (int)n;
}
