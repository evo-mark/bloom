//! HDR → SDR: tone mapping HDR10 (PQ) and HLG video for an SDR display.
//!
//! UHD Blu-ray video is BT.2020 with a PQ or HLG transfer: shown as if it
//! were BT.709 it looks washed out and dim. Two ways to map it:
//!
//! - **GPU**: FFmpeg's `libplacebo` filter (the renderer mpv and VLC use),
//!   on a Vulkan device: dynamic peak detection, the full choice of curves
//!   and gamut mapping, dithering, at almost no CPU cost.
//! - **CPU**: a lookup-table BT.2390 curve on the mastering peak, used when
//!   Vulkan isn't available (or chosen in settings), and for thumbnails.

use ffmpeg::color::TransferCharacteristic;
use ffmpeg::format::Pixel;
use ffmpeg::software::scaling;
use ffmpeg::util::mathematics::Rescale;
use ffmpeg_next as ffmpeg;

use crate::hw::HwDevice;

/// Tone-mapping curve: how HDR brightness is fitted to the display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToneMapper {
    /// libplacebo's choice (BT.2390, or the disc's dynamic metadata curve).
    #[default]
    Auto,
    Bt2390,
    Bt2446a,
    Spline,
    Hable,
    Mobius,
    Reinhard,
    /// No tone mapping: brightness past the display's is clipped.
    Clip,
}

impl ToneMapper {
    fn placebo_name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Bt2390 => "bt.2390",
            Self::Bt2446a => "bt.2446a",
            Self::Spline => "spline",
            Self::Hable => "hable",
            Self::Mobius => "mobius",
            Self::Reinhard => "reinhard",
            Self::Clip => "clip",
        }
    }
}

/// How BT.2020 colours outside BT.709 are brought inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GamutMapping {
    /// Soft-clip, keeping the look of saturated colours.
    #[default]
    Perceptual,
    /// Clip, keeping hue and lightness.
    Relative,
    /// Map saturation onto saturation (vivid).
    Saturation,
    /// Desaturate towards white.
    Desaturate,
    /// Clip each channel.
    Clip,
}

impl GamutMapping {
    fn placebo_name(self) -> &'static str {
        match self {
            Self::Perceptual => "perceptual",
            Self::Relative => "relative",
            Self::Saturation => "saturation",
            Self::Desaturate => "desaturate",
            Self::Clip => "clip",
        }
    }
}

/// Where tone mapping runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HdrProcessing {
    /// libplacebo on Vulkan, else the CPU.
    #[default]
    Gpu,
    Cpu,
}

/// HDR → SDR settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToneMapping {
    pub mapper: ToneMapper,
    /// Measure each scene's brightness, rather than trusting the disc's
    /// mastering peak (GPU only).
    pub peak_detection: bool,
    /// Bring back local contrast lost in the highlights, 0 ..= 3 (GPU only).
    pub contrast_recovery: f32,
    pub gamut: GamutMapping,
    pub processing: HdrProcessing,
    /// Follow Dolby Vision metadata where the disc has it (GPU only).
    pub dolby_vision: bool,
}

impl Default for ToneMapping {
    fn default() -> Self {
        Self {
            mapper: ToneMapper::Auto,
            peak_detection: true,
            contrast_recovery: 0.3,
            gamut: GamutMapping::Perceptual,
            processing: HdrProcessing::Gpu,
            dolby_vision: true,
        }
    }
}

/// An HDR transfer function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transfer {
    /// SMPTE ST 2084 (HDR10, Dolby Vision base layer).
    Pq,
    /// ARIB STD-B67 hybrid log-gamma.
    Hlg,
    /// Dolby Vision without an HDR10 base layer (profile 5, as streaming
    /// services use): IPTPQc2, not YCbCr, readable only with its metadata.
    /// Shown as anything else it turns green and purple.
    DolbyVision,
}

/// The frame's HDR transfer, or `None` for SDR video.
pub(crate) fn hdr_transfer(frame: &ffmpeg::frame::Video) -> Option<Transfer> {
    match frame.color_transfer_characteristic() {
        TransferCharacteristic::SMPTE2084 => Some(Transfer::Pq),
        TransferCharacteristic::ARIB_STD_B67 => Some(Transfer::Hlg),
        // Profile 5 frames come untagged, with only their metadata.
        TransferCharacteristic::Unspecified | TransferCharacteristic::Reserved0
            if has_dovi_metadata(frame) =>
        {
            Some(Transfer::DolbyVision)
        }
        _ => None,
    }
}

/// Whether the decoder attached Dolby Vision metadata (libplacebo applies
/// it; the CPU path doesn't).
pub(crate) fn has_dovi_metadata(frame: &ffmpeg::frame::Video) -> bool {
    // SAFETY: valid frame; only looks the side data up.
    unsafe {
        !ffmpeg::ffi::av_frame_get_side_data(
            frame.as_ptr(),
            ffmpeg::ffi::AVFrameSideDataType::AV_FRAME_DATA_DOVI_METADATA,
        )
        .is_null()
    }
}

/// SDR reference white, in nits (BT.2408): HDR at this brightness is shown
/// as SDR white.
const SDR_WHITE: f32 = 203.0;
/// Peak assumed when a PQ stream doesn't say (the usual mastering peak).
const DEFAULT_PEAK: f32 = 1000.0;

/// `AVContentLightMetadata` (libavutil/mastering_display_metadata.h; not
/// in the generated bindings).
#[repr(C)]
#[allow(non_snake_case)]
struct ContentLight {
    MaxCLL: std::ffi::c_uint,
    MaxFALL: std::ffi::c_uint,
}

/// `AVMasteringDisplayMetadata`, as above.
#[repr(C)]
struct MasteringDisplay {
    display_primaries: [[ffmpeg::ffi::AVRational; 2]; 3],
    white_point: [ffmpeg::ffi::AVRational; 2],
    min_luminance: ffmpeg::ffi::AVRational,
    max_luminance: ffmpeg::ffi::AVRational,
    has_primaries: std::ffi::c_int,
    has_luminance: std::ffi::c_int,
}

/// The brightest the content gets, in nits: its MaxCLL, else the mastering
/// display's peak.
pub(crate) fn content_peak(frame: &ffmpeg::frame::Video) -> Option<f32> {
    use ffmpeg::frame::side_data::Type;
    let cll = frame.side_data(Type::ContentLightLevel).and_then(|d| {
        let bytes = d.data();
        (bytes.len() >= std::mem::size_of::<ContentLight>()).then(|| {
            // SAFETY: FFmpeg stores an AVContentLightMetadata here (size checked).
            let m = unsafe { &*bytes.as_ptr().cast::<ContentLight>() };
            m.MaxCLL as f32
        })
    });
    let mastering = frame
        .side_data(Type::MasteringDisplayMetadata)
        .and_then(|d| {
            let bytes = d.data();
            (bytes.len() >= std::mem::size_of::<MasteringDisplay>()).then(|| {
                // SAFETY: as above, for the mastering display metadata.
                let m = unsafe { &*bytes.as_ptr().cast::<MasteringDisplay>() };
                let l = m.max_luminance;
                if m.has_luminance != 0 && l.den > 0 {
                    l.num as f32 / l.den as f32
                } else {
                    0.0
                }
            })
        });
    [cll, mastering].into_iter().flatten().find(|&p| p > 0.0)
}

// --- CPU tone mapping --------------------------------------------------------

/// Entries in each lookup table: 12-bit precision.
const LUT: usize = 4096;

/// BT.2020 → BT.709 primaries, on linear light.
const BT2020_TO_709: [[f32; 3]; 3] = [
    [1.660_491, -0.587_641_1, -0.072_849_9],
    [-0.124_550_5, 1.132_899_9, -0.008_349_4],
    [-0.018_150_8, -0.100_578_9, 1.118_729_7],
];

/// SMPTE ST 2084 EOTF: code value (0..=1) → nits.
fn pq_to_nits(e: f32) -> f32 {
    const M1: f32 = 0.159_301_76;
    const M2: f32 = 78.843_75;
    const C1: f32 = 0.835_937_5;
    const C2: f32 = 18.851_563;
    const C3: f32 = 18.6875;
    let p = e.max(0.0).powf(1.0 / M2);
    10_000.0 * ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
}

/// Inverse of [`pq_to_nits`].
fn nits_to_pq(nits: f32) -> f32 {
    const M1: f32 = 0.159_301_76;
    const M2: f32 = 78.843_75;
    const C1: f32 = 0.835_937_5;
    const C2: f32 = 18.851_563;
    const C3: f32 = 18.6875;
    let y = (nits / 10_000.0).clamp(0.0, 1.0).powf(M1);
    ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2)
}

/// HLG code value → display nits, for a 1000-nit display (system gamma 1.2,
/// applied per channel).
fn hlg_to_nits(e: f32) -> f32 {
    const A: f32 = 0.178_832_77;
    const B: f32 = 0.284_668_92;
    const C: f32 = 0.559_910_7;
    let e = e.clamp(0.0, 1.0);
    let scene = if e <= 0.5 {
        e * e / 3.0
    } else {
        (((e - C) / A).exp() + B) / 12.0
    };
    1000.0 * scene.powf(1.2)
}

/// ITU-R BT.2390 EETF: compress PQ code `e` from a `src_peak` (PQ) source
/// into a `dst_peak` (PQ) display, leaving the darker range untouched.
fn bt2390(e: f32, src_peak: f32, dst_peak: f32) -> f32 {
    if src_peak <= dst_peak {
        return e;
    }
    let max_lum = dst_peak / src_peak;
    let ks = 1.5 * max_lum - 0.5;
    let x = (e / src_peak).min(1.0);
    let y = if x < ks {
        x
    } else {
        let t = (x - ks) / (1.0 - ks);
        let (t2, t3) = (t * t, t * t * t);
        (2.0 * t3 - 3.0 * t2 + 1.0) * ks
            + (t3 - 2.0 * t2 + t) * (1.0 - ks)
            + (-2.0 * t3 + 3.0 * t2) * max_lum
    };
    y * src_peak
}

/// Tone maps BT.2020 R'G'B' (16-bit, from swscale) to BT.709 BGRA on the
/// CPU, with lookup tables built for the stream's transfer and peak.
pub(crate) struct CpuToneMap {
    key: (Transfer, u32, bool),
    /// Code value → linear light (1.0 = SDR white).
    linear: Vec<f32>,
    /// Code value of the brightest channel → scale for all three.
    scale: Vec<f32>,
    /// Linear light (0..=1, in LUT steps) → BT.1886 8-bit.
    encode: Vec<u8>,
}

impl CpuToneMap {
    fn new(transfer: Transfer, peak: f32, clip: bool) -> Self {
        let code = |i: usize| i as f32 / (LUT - 1) as f32;
        let nits: Vec<f32> = (0..LUT)
            .map(|i| match transfer {
                // Dolby Vision's intensity is PQ; its colour can't be
                // read here, so it stays wrong (libplacebo reads it).
                Transfer::Pq | Transfer::DolbyVision => pq_to_nits(code(i)),
                Transfer::Hlg => hlg_to_nits(code(i)),
            })
            .collect();
        let linear = nits.iter().map(|n| n / SDR_WHITE).collect();
        let (src_peak, dst_peak) = (nits_to_pq(peak), nits_to_pq(SDR_WHITE));
        let scale = (0..LUT)
            .map(|i| {
                if clip || nits[i] <= 0.0 {
                    return 1.0;
                }
                // The curve works on PQ code values, whatever the transfer.
                let e = nits_to_pq(nits[i]);
                pq_to_nits(bt2390(e, src_peak, dst_peak)) / nits[i]
            })
            .collect();
        let encode = (0..LUT)
            .map(|i| (code(i).powf(1.0 / 2.4) * 255.0).round() as u8)
            .collect();
        Self {
            key: (transfer, peak as u32, clip),
            linear,
            scale,
            encode,
        }
    }

    /// Tables for this stream, reusing `cached` when they still fit.
    pub(crate) fn for_stream(
        cached: Option<Self>,
        transfer: Transfer,
        peak: Option<f32>,
        mapper: ToneMapper,
    ) -> Self {
        let peak = match transfer {
            Transfer::Pq | Transfer::DolbyVision => {
                peak.unwrap_or(DEFAULT_PEAK).clamp(SDR_WHITE, 10_000.0)
            }
            Transfer::Hlg => 1000.0,
        };
        let clip = mapper == ToneMapper::Clip;
        match cached {
            Some(t) if t.key == (transfer, peak as u32, clip) => t,
            _ => Self::new(transfer, peak, clip),
        }
    }

    /// One pixel: R'G'B' code values (12-bit) to BGRA.
    #[inline(always)]
    fn pixel(&self, r: usize, g: usize, b: usize, out: &mut [u8]) {
        let [m0, m1, m2] = BT2020_TO_709;
        let s = self.scale[r.max(g).max(b)];
        let (r, g, b) = (self.linear[r] * s, self.linear[g] * s, self.linear[b] * s);
        // `to_int_unchecked` skips the saturating cast; the clamp after it
        // keeps the index in range (inputs are finite: products of table values).
        let enc = |v: f32| {
            // SAFETY: `v` is finite and far inside i32 once scaled.
            let i = unsafe { (v * (LUT - 1) as f32).to_int_unchecked::<i32>() };
            self.encode[i.clamp(0, LUT as i32 - 1) as usize]
        };
        out[0] = enc(m2[0] * r + m2[1] * g + m2[2] * b);
        out[1] = enc(m1[0] * r + m1[1] * g + m1[2] * b);
        out[2] = enc(m0[0] * r + m0[1] * g + m0[2] * b);
        out[3] = 255;
    }

    /// Convert one RGB48 row (little-endian 16-bit R, G, B) to BGRA.
    fn row(&self, src: &[u8], dst: &mut [u8]) {
        for (px, out) in src.chunks_exact(6).zip(dst.chunks_exact_mut(4)) {
            let r = usize::from(u16::from_le_bytes([px[0], px[1]]) >> 4);
            let g = usize::from(u16::from_le_bytes([px[2], px[3]]) >> 4);
            let b = usize::from(u16::from_le_bytes([px[4], px[5]]) >> 4);
            self.pixel(r, g, b, out);
        }
    }

    /// Convert a whole RGB48 frame (from [`rgb48_scaler`]).
    pub(crate) fn frame(&self, rgb: &ffmpeg::frame::Video) -> Vec<u8> {
        let w = rgb.width() as usize;
        let (stride, data) = (rgb.stride(0), rgb.data(0));
        self.rows(w, rgb.height() as usize, |y, dst| {
            self.row(&data[y * stride..y * stride + w * 6], dst);
        })
    }

    /// Whether [`Self::yuv420_10bit`] can convert frames of `format`.
    pub(crate) fn converts_directly(format: Pixel, width: u32) -> bool {
        matches!(format, Pixel::YUV420P10LE | Pixel::P010LE) && width % 2 == 0
    }

    /// Convert a 10-bit 4:2:0 BT.2020 frame (UHD Blu-ray's format: planar
    /// from the CPU decoder, P010 from the GPU's) straight to BGRA, without
    /// swscale: one pass over the pixels.
    pub(crate) fn yuv420_10bit(&self, src: &ffmpeg::frame::Video) -> Vec<u8> {
        let (w, h) = (src.width() as usize, src.height() as usize);
        // P010 keeps the 10 bits at the top of each sample, and Cb/Cr
        // interleaved in one plane.
        let p010 = src.format() == Pixel::P010LE;
        let shift = if p010 { 6 } else { 0 };
        let plane = |i: usize, y: usize, len: usize| -> &[u16] {
            let (stride, data) = (src.stride(i), src.data(i));
            let bytes = &data[y * stride..y * stride + len * 2];
            // SAFETY: FFmpeg planes are 16-bit aligned (to 32 or 64 bytes,
            // and strides are multiples of that); any bytes are valid u16s.
            let (head, samples, _) = unsafe { bytes.align_to::<u16>() };
            debug_assert!(head.is_empty());
            samples
        };
        let yuv = YuvTables::get();
        let sample = |v: u16| usize::from((v >> shift) & 0x3ff);
        self.rows(w, h, |y, dst| {
            let luma = plane(0, y, w);
            let pixel_pair = |out: &mut [u8], l: &[u16], u: u16, v: u16| {
                let (u, v) = (sample(u), sample(v));
                let (dr, dg, db) = (yuv.cr_r[v], yuv.cb_g[u] + yuv.cr_g[v], yuv.cb_b[u]);
                for (out, &l) in out.chunks_exact_mut(4).zip(l) {
                    let l = yuv.luma[sample(l)];
                    let code = |c: i32| (l + c).clamp(0, LUT as i32 - 1) as usize;
                    self.pixel(code(dr), code(dg), code(db), out);
                }
            };
            let pairs = dst.chunks_exact_mut(8).zip(luma.chunks_exact(2));
            if p010 {
                let uv = plane(1, y / 2, w);
                for ((out, l), c) in pairs.zip(uv.chunks_exact(2)) {
                    pixel_pair(out, l, c[0], c[1]);
                }
            } else {
                let (cb, cr) = (plane(1, y / 2, w / 2), plane(2, y / 2, w / 2));
                for (((out, l), &u), &v) in pairs.zip(cb).zip(cr) {
                    pixel_pair(out, l, u, v);
                }
            }
        })
    }

    /// A `w` × `h` BGRA image, each row filled by `row(y, pixels)`, rows
    /// split across a few threads.
    fn rows(&self, w: usize, h: usize, row: impl Fn(usize, &mut [u8]) + Sync) -> Vec<u8> {
        let mut bgra = vec![0u8; w * h * 4];
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
        let rows_per = h.div_ceil(threads).max(1);
        let row = &row;
        std::thread::scope(|scope| {
            for (chunk, out) in bgra.chunks_mut(rows_per * w * 4).enumerate() {
                scope.spawn(move || {
                    for (i, dst) in out.chunks_exact_mut(w * 4).enumerate() {
                        row(chunk * rows_per + i, dst);
                    }
                });
            }
        });
        bgra
    }
}

/// Limited-range 10-bit BT.2020 Y'CbCr → R'G'B' contributions, in
/// lookup-table steps: R' = luma[Y] + cr_r[Cr], and so on.
struct YuvTables {
    luma: [i32; 1024],
    cr_r: [i32; 1024],
    cb_g: [i32; 1024],
    cr_g: [i32; 1024],
    cb_b: [i32; 1024],
}

impl YuvTables {
    fn get() -> &'static Self {
        static TABLES: std::sync::OnceLock<YuvTables> = std::sync::OnceLock::new();
        TABLES.get_or_init(|| {
            let steps = (LUT - 1) as f32;
            // Y' 64..=940, Cb/Cr 64..=960 around 512.
            let luma = |v: usize| ((v as f32 - 64.0) / 876.0 * steps).round() as i32;
            let chroma =
                |k: f32| move |v: usize| (k * (v as f32 - 512.0) / 896.0 * steps).round() as i32;
            Self {
                luma: std::array::from_fn(luma),
                cr_r: std::array::from_fn(chroma(1.4746)),
                cb_g: std::array::from_fn(chroma(-0.164_55)),
                cr_g: std::array::from_fn(chroma(-0.571_35)),
                cb_b: std::array::from_fn(chroma(1.8814)),
            }
        })
    }
}

/// swscale to RGB48 with the BT.2020 matrix, for [`CpuToneMap`].
pub(crate) fn rgb48_scaler(
    format: Pixel,
    (w, h): (u32, u32),
    (out_w, out_h): (u32, u32),
    flags: scaling::Flags,
) -> Result<scaling::Context, ffmpeg::Error> {
    let mut ctx = scaling::Context::get(format, w, h, Pixel::RGB48LE, out_w, out_h, flags)?;
    use ffmpeg::ffi;
    // SAFETY: valid SwsContext owned by `ctx`; coefficient tables are static.
    unsafe {
        let coeffs = ffi::sws_getCoefficients(ffi::SWS_CS_BT2020);
        ffi::sws_setColorspaceDetails(ctx.as_mut_ptr(), coeffs, 0, coeffs, 1, 0, 1 << 16, 1 << 16);
    }
    Ok(ctx)
}

// --- GPU tone mapping (libplacebo) -------------------------------------------

/// `buffer → libplacebo → buffersink`, producing BGRA BT.709 frames: HDR
/// tone mapped, or SD video enlarged (see [`crate::Upscaling`]).
/// What libplacebo does besides scaling to BT.709 BGRA.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Placebo<'a> {
    /// HDR video, tone mapped.
    ToneMap(&'a ToneMapping),
    /// SD video, enlarged.
    Upscale,
    /// SDR BT.2020 video, its colours mapped into BT.709's.
    MapGamut,
}

pub(crate) struct PlaceboGraph {
    graph: ffmpeg::filter::Graph,
}

impl PlaceboGraph {
    /// `hw_frames`: for GPU frames (VA-API), their frames context, so
    /// libplacebo reads them in place (its device must be derived from
    /// theirs).
    pub(crate) fn new(
        format: Pixel,
        hw_frames: Option<*mut ffmpeg::ffi::AVBufferRef>,
        (w, h): (u32, u32),
        (out_w, out_h): (u32, u32),
        rate: Option<ffmpeg::Rational>,
        processing: Placebo,
        device: &HwDevice,
    ) -> Result<Self, ffmpeg::Error> {
        use ffmpeg::ffi;
        // libplacebo times its output by the frame rate; film if unknown.
        let rate = rate.unwrap_or(ffmpeg::Rational::new(24_000, 1001));
        let mut graph = ffmpeg::filter::Graph::new();
        let buffer = ffmpeg::filter::find("buffer").ok_or(ffmpeg::Error::FilterNotFound)?;
        let sink = ffmpeg::filter::find("buffersink").ok_or(ffmpeg::Error::FilterNotFound)?;
        // SAFETY (both): the contexts stay owned by `graph`; only their
        // pointers are kept, to link them below.
        let src = unsafe {
            graph
                .add(
                    &buffer,
                    "in",
                    &format!(
                        "video_size={w}x{h}:pix_fmt={}:time_base=1/90000:pixel_aspect=1/1:\
                     frame_rate={}/{}",
                        ffi::AVPixelFormat::from(format) as i32,
                        rate.numerator(),
                        rate.denominator(),
                    ),
                )?
                .as_mut_ptr()
        };
        if let Some(frames) = hw_frames {
            // SAFETY: `src` is the buffer source just made; the parameters
            // take their own reference to the frames context.
            unsafe {
                let params = ffi::av_buffersrc_parameters_alloc();
                if params.is_null() {
                    return Err(ffmpeg::Error::Bug);
                }
                (*params).format = ffi::AVPixelFormat::from(format) as i32;
                (*params).hw_frames_ctx = frames;
                let err = ffi::av_buffersrc_parameters_set(src, params);
                ffi::av_free(params.cast());
                check(err)?;
            }
        }
        let out = unsafe { graph.add(&sink, "out", "")?.as_mut_ptr() };

        let processing = match processing {
            Placebo::ToneMap(settings) => format!(
                "tonemapping={}:gamut_mode={}:peak_detect={}:contrast_recovery={}:\
                 apply_dolbyvision={}",
                settings.mapper.placebo_name(),
                settings.gamut.placebo_name(),
                u8::from(settings.peak_detection),
                settings.contrast_recovery,
                u8::from(settings.dolby_vision),
            ),
            // The sharpest of libplacebo's standard filters (mpv's "high
            // quality" choice), and debanding, as SD's 8-bit gradients show
            // once enlarged.
            Placebo::Upscale => "upscaler=ewa_lanczossharp:deband=1".to_owned(),
            Placebo::MapGamut => "gamut_mode=perceptual".to_owned(),
        };
        let args = std::ffi::CString::new(format!(
            "w={out_w}:h={out_h}:format=bgra:colorspace=bt709:color_primaries=bt709:\
             color_trc=bt709:range=pc:{processing}"
        ))
        .map_err(|_| ffmpeg::Error::Bug)?;
        // SAFETY: the graph owns every filter context; the device reference
        // handed to libplacebo is a new one, released with the filter.
        unsafe {
            let placebo = ffi::avfilter_get_by_name(c"libplacebo".as_ptr());
            if placebo.is_null() {
                return Err(ffmpeg::Error::FilterNotFound);
            }
            let ctx =
                ffi::avfilter_graph_alloc_filter(graph.as_mut_ptr(), placebo, c"tonemap".as_ptr());
            if ctx.is_null() {
                return Err(ffmpeg::Error::Bug);
            }
            (*ctx).hw_device_ctx = device.new_ref();
            check(ffi::avfilter_init_str(ctx, args.as_ptr()))?;
            check(ffi::avfilter_link(src, 0, ctx, 0))?;
            check(ffi::avfilter_link(ctx, 0, out, 0))?;
        }
        graph.validate()?;
        Ok(Self { graph })
    }

    /// Feed one frame (`pts` in 90 kHz) and collect what comes out: usually
    /// that frame, but libplacebo may hold one back.
    pub(crate) fn run(
        &mut self,
        src: &mut ffmpeg::frame::Video,
        pts: i64,
        out: &mut Vec<(i64, ffmpeg::frame::Video)>,
    ) -> Result<(), ffmpeg::Error> {
        src.set_pts(Some(pts));
        self.graph
            .get("in")
            .ok_or(ffmpeg::Error::Bug)?
            .source()
            .add(src)?;
        self.drain(pts, out)
    }

    /// No more frames are coming: give up the one held back. The graph
    /// takes no more after this.
    pub(crate) fn flush(
        &mut self,
        out: &mut Vec<(i64, ffmpeg::frame::Video)>,
    ) -> Result<(), ffmpeg::Error> {
        self.graph
            .get("in")
            .ok_or(ffmpeg::Error::Bug)?
            .source()
            .flush()?;
        self.drain(0, out)
    }

    /// Collect what's come out (timed `pts` if libplacebo doesn't say).
    fn drain(
        &mut self,
        pts: i64,
        out: &mut Vec<(i64, ffmpeg::frame::Video)>,
    ) -> Result<(), ffmpeg::Error> {
        let mut sink = self.graph.get("out").ok_or(ffmpeg::Error::Bug)?;
        // libplacebo picks its own output time base: back to 90 kHz, so
        // frames can be matched with their source (e.g. for screenshots).
        // SAFETY: a configured buffersink in a validated graph.
        let time_base: ffmpeg::Rational =
            unsafe { ffmpeg::ffi::av_buffersink_get_time_base(sink.as_ptr()) }.into();
        loop {
            let mut frame = ffmpeg::frame::Video::empty();
            match sink.sink().frame(&mut frame) {
                Ok(()) => {
                    // From GPU input, libplacebo's output stays on the GPU.
                    let frame = if crate::hw::is_hw_frame(&frame) {
                        let mut copy = ffmpeg::frame::Video::empty();
                        crate::hw::download(&frame, &mut copy)?;
                        copy
                    } else {
                        frame
                    };
                    let at = frame
                        .pts()
                        .map_or(pts, |p| p.rescale(time_base, ffmpeg::Rational(1, 90_000)));
                    out.push((at, frame));
                }
                Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::util::error::EAGAIN => {
                    return Ok(());
                }
                Err(ffmpeg::Error::Eof) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
}

fn check(err: i32) -> Result<(), ffmpeg::Error> {
    if err < 0 {
        Err(ffmpeg::Error::from(err))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pq_round_trips() {
        for nits in [0.1, 100.0, 203.0, 1000.0, 4000.0] {
            let back = pq_to_nits(nits_to_pq(nits));
            assert!((back - nits).abs() / nits < 1e-3, "{nits} → {back}");
        }
    }

    #[test]
    fn bt2390_keeps_shadows_and_fits_peak() {
        let (src, dst) = (nits_to_pq(1000.0), nits_to_pq(SDR_WHITE));
        // Dark tones pass through untouched.
        let dark = nits_to_pq(20.0);
        assert_eq!(bt2390(dark, src, dst), dark);
        // The source peak lands on the display peak.
        assert!((pq_to_nits(bt2390(src, src, dst)) - SDR_WHITE).abs() < 1.0);
        // Monotonic.
        let mut last = 0.0;
        for i in 0..=100 {
            let y = bt2390(src * i as f32 / 100.0, src, dst);
            assert!(y >= last);
            last = y;
        }
    }

    /// `cargo test --release -p bloom-media cpu_speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn cpu_speed() {
        let mut frame = ffmpeg::frame::Video::new(Pixel::YUV420P10LE, 3840, 2160);
        for i in 0..3 {
            for (n, b) in frame.data_mut(i).iter_mut().enumerate() {
                *b = if n % 2 == 1 { 1 } else { (n / 7) as u8 };
            }
        }
        let map = CpuToneMap::for_stream(None, Transfer::Pq, Some(1000.0), ToneMapper::Auto);
        let t = std::time::Instant::now();
        for _ in 0..10 {
            std::hint::black_box(map.yuv420_10bit(&frame));
        }
        println!("4K frame: {:?}", t.elapsed() / 10);
    }

    #[test]
    fn cpu_map_white_and_black() {
        let map = CpuToneMap::for_stream(None, Transfer::Pq, Some(1000.0), ToneMapper::Auto);
        let px = |nits: f32| {
            let v = ((nits_to_pq(nits) * 65535.0) as u16).to_le_bytes();
            [v[0], v[1], v[0], v[1], v[0], v[1]]
        };
        let mut out = [0u8; 4];
        map.row(&px(0.0), &mut out);
        assert_eq!(out, [0, 0, 0, 255]);
        // The mastering peak (neutral) is full white.
        map.row(&px(1000.0), &mut out);
        assert!(out[..3].iter().all(|&c| c >= 253), "{out:?}");
        // Mid-grey stays mid-grey-ish.
        map.row(&px(50.0), &mut out);
        assert!((140..200).contains(&out[1]), "{out:?}");
    }
}
