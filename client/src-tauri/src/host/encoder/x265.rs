use super::*;
use std::ffi::c_void;
unsafe extern "C" {
    fn ah265_open(w: i32, h: i32, fps: i32, kbps: i32) -> *mut c_void;
    fn ah265_close(s: *mut c_void);
    fn ah265_rate(s: *mut c_void, kbps: i32) -> i32;
    fn ah265_frame(
        s: *mut c_void,
        y: *mut u8,
        u: *mut u8,
        v: *mut u8,
        key: i32,
        data: *mut *const u8,
        idr: *mut i32,
    ) -> i32;
}
pub(crate) struct X265 {
    ptr: *mut c_void,
    info: EncoderInfo,
    yuv: I420,
    rate: u32,
    row: Vec<u8>,
    refine: bool,
}
impl X265 {
    pub(crate) fn new((w, h): (u32, u32), fps: u8, kbps: u32) -> Result<Self> {
        let n = (w as usize) * (h as usize);
        let yuv = I420 {
            width: w,
            height: h,
            y: vec![0; n],
            u: vec![128; n / 4],
            v: vec![128; n / 4],
        };
        let rate = kbps.max(1);
        let ptr = unsafe { ah265_open(w as i32, h as i32, fps.max(1).into(), rate as i32) };
        anyhow::ensure!(!ptr.is_null(), "x265 init failed");
        Ok(Self {
            ptr,
            info: EncoderInfo {
                codec: Codec::H265,
                name: "x265 Retina Office 2.3".into(),
                hardware: false,
                width: w,
                height: h,
                stream: 0,
            },
            yuv,
            rate,
            row: Vec::new(),
            refine: false,
        })
    }
}
impl Drop for X265 {
    fn drop(&mut self) {
        unsafe { ah265_close(self.ptr) }
    }
}
impl VideoEncoder for X265 {
    fn info(&self) -> &EncoderInfo {
        &self.info
    }
    fn set_refine(&mut self, active: bool) {
        self.refine = active;
    }
    fn set_bitrate(&mut self, kbps: u32) {
        if kbps > 0 && kbps != self.rate && unsafe { ah265_rate(self.ptr, kbps as i32) } == 0 {
            self.rate = kbps;
        }
    }
    fn encode(&mut self, bgra: &[u8], force_key: bool) -> Result<Option<EncodedFrame>> {
        let (w, h) = (self.yuv.width, self.yuv.height);
        let cw = w.div_ceil(2);
        let mut planar = YuvPlanarImageMut {
            y_plane: yuvutils_rs::BufferStoreMut::Borrowed(&mut self.yuv.y),
            y_stride: w,
            u_plane: yuvutils_rs::BufferStoreMut::Borrowed(&mut self.yuv.u),
            u_stride: cw,
            v_plane: yuvutils_rs::BufferStoreMut::Borrowed(&mut self.yuv.v),
            v_stride: cw,
            width: w,
            height: h,
        };
        yuvutils_rs::bgra_to_yuv420(
            &mut planar,
            bgra,
            w * 4,
            YuvRange::Limited,
            YuvStandardMatrix::Bt709,
            YuvConversionMode::Balanced,
        )
        .map_err(|e| anyhow!("color conversion failed: {e:?}"))?;

        super::super::office::detail(&mut self.yuv.y, &mut self.row, w as usize);
        let mut data = std::ptr::null();
        let mut idr = 0;
        // Input planes live through the synchronous call. Copy the returned AU before encoding again.
        let n = unsafe {
            ah265_frame(
                self.ptr,
                self.yuv.y.as_mut_ptr(),
                self.yuv.u.as_mut_ptr(),
                self.yuv.v.as_mut_ptr(),
                if force_key {
                    1
                } else if self.refine && self.rate >= 8000 {
                    2
                } else {
                    0
                },
                &mut data,
                &mut idr,
            )
        };
        anyhow::ensure!(n > 0 && !data.is_null(), "x265 failed to produce a frame");
        Ok(Some(EncodedFrame {
            data: unsafe { std::slice::from_raw_parts(data, n as usize) }.to_vec(),
            key: idr != 0,
            ltr: None,
        }))
    }
}
