// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/transcoder/src/plan.rs (https://github.com/pley-media-server/pley, commit
// 58a033afd; Rockchip from commit f1abe05b7, #361; the automatic preset's rework from commit
// b1699ddf1, #301; Rockchip's Dolby Vision, turning and 8-bit HDR from commit 20334b9a7, #498;
// CUDA, Metal and the CPU's tone mappers from commit 280997b26, #468; seeks in MPEG-TS from commit e9f60de69, #567), Copyright (c) 2026 the Pley authors.
//! Turns a [`JobRequest`] plus [`MediaInfo`] into a concrete plan (segment
//! layout, encoder, filters, tone mapping) and renders ffmpeg command lines for
//! any window of segments.
//!
//! Segment alignment: every process is started with `-ss <boundary>` and
//! `-output_ts_offset <boundary>` (a remux a little past its boundary
//! keyframe, see [`remux_seek_points`]), so segment timestamps stay on the absolute
//! timeline no matter where ffmpeg was (re)started. Split points are passed via
//! the segment muxer's `-segment_times`; when transcoding, keyframes are forced
//! on the same grid, when remuxing the grid *is* the source keyframes.

use crate::adaptive::AUTO;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use transcoder_api::{
    AudioCodec, AudioMode, AudioPlan, CPU_DECODING_WARNING, Capabilities, DolbyVisionLayer, DolbyVisionMode,
    DynamicRange, EncoderInfo, FileContainer, HwAccel, JobRequest, MediaInfo, MediaStream, SegmentFormat, StreamKind,
    TonemapMode, TonemapQuality, TonemapSpeed, Tonemapper, VideoCodec, VideoMode, VideoPlan, VideoRequest,
    default_video_kbps, is_text_subtitle_codec,
};

use crate::devices::{qsv_device, vaapi_device};
use crate::ffmpeg::Ffmpeg;
use crate::fmp4::DoviConfig;
use crate::share::Share;
use crate::tsedit::Edits;
use crate::util::{MEDIA_INPUT_OPTIONS, input_arg, input_options, secs};

pub const DEFAULT_SEGMENT_SECONDS: f64 = 4.0;
/// Most segments a job may have. Its layout, segment states and playlist grow
/// with the count, so a file claiming an absurd length (damaged or crafted)
/// must not turn into gigabytes of memory.
pub const MAX_SEGMENTS: i64 = 200_000;
/// Longest media the transcoder believes: 200 000 segments of 4 s, about 9
/// days. Anything longer comes from a damaged or crafted file.
pub const MAX_DURATION_MS: i64 = MAX_SEGMENTS * 4_000;
/// Maximum segments per ffmpeg process (keeps command lines short on Windows).
pub const PROCESS_WINDOW: u32 = 1200;
/// Throttling: read at real time after a 120 s burst, so a process stays
/// as far ahead of the player as the burst took it.
pub const READRATE: f64 = 1.0;
pub const READRATE_BURST_MS: i64 = 120_000;
/// How fast a throttled read that fell behind (a slow disk or share)
/// catches up, where FFmpeg can.
pub const READRATE_CATCHUP: f64 = 2.0;
/// How a process making fMP4 segments writes its output: one fragmented
/// MP4, a fragment at each video keyframe, which the transcoder cuts into
/// segments (see [`crate::fmp4`]). Every fragment's decode time is absolute
/// (`default_base_moof`, `frag_discont`), so processes started anywhere
/// write the same `ftyp` and `moov`; `delay_moov` waits for the first
/// packets (AC-3 needs them), and `skip_trailer` leaves out the index at
/// the end.
pub const FMP4_MOVFLAGS: &str = "+frag_keyframe+empty_moov+default_base_moof+delay_moov+frag_discont+skip_trailer";

/// The unit (a fraction of a second) an fMP4 process counts the film's
/// length in: FFmpeg's own before version 9, which takes one fine enough
/// for every track instead (1,536,000 for 24 fps and 48 kHz). Past 2³¹ of
/// those, 23 minutes in, a process writes longer boxes in its `moov` than
/// one that starts before.
pub const FMP4_MOVIE_TIMESCALE: &str = "1000";

/// CPU tone mapping chain (zimg). Expects HDR input, outputs 8-bit BT.709.
pub const ZSCALE_TONEMAP: &str = "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p";

/// [`ZSCALE_TONEMAP`] at `w×h`: the first zscale scales as it makes the
/// picture linear, so the tone mapping, in 32-bit floats for each of three
/// colors, works on the output's pixels rather than the source's (4K to
/// 1080p: a quarter of them).
pub fn zscale_tonemap(w: i64, h: i64) -> String {
    ZSCALE_TONEMAP.replacen("zscale=t=linear", &format!("zscale=w={w}:h={h}:t=linear"), 1)
}

/// The CPU's tone mapping where FFmpeg has `tonemapx`
/// ([`Capabilities::tonemapx`]): BT.2390's curve on the brightest of the
/// three colors, which is what OpenCL's and NVIDIA's are told
/// ([`OPENCL_BT2390`], [`own_gpu_curve`]), so the picture is the GPU's. It
/// works on 10-bit 4:2:0 frames in loops for the CPU's own instructions, on
/// every filter thread, where zimg's chain makes each pixel 32-bit floats.
const TONEMAPX: &str = "tonemapx=tonemap=bt2390:desat=0:t=bt709:m=bt709:p=bt709:r=tv";

/// The least peak [`TONEMAPX`] is told, in cd/m²: what libplacebo takes for
/// HDR10 that says none ([`PLACEBO_FALLBACK_PEAK`]).
const TONEMAPX_LEAST_PEAK: u32 = 1000;

/// [`TONEMAPX`] for frames whose HDR10 metadata gives `peak` (cd/m²,
/// [`MediaStream::hdr10_peak`]), from P010 frames into NV12 (`p010`) or from
/// planar ones into planar ones, Dolby Vision reshaped by its metadata
/// (`reshape`).
///
/// - It takes the peak in tens of cd/m². Told one under some 800 cd/m², it
///   makes whatever is brighter darker the brighter it is, down to black,
///   and titles have pixels brighter than their metadata says: it is told
///   [`TONEMAPX_LEAST_PEAK`] at least, and always one, so that nothing else
///   picks it.
/// - Dolby Vision's metadata is read to reshape profile 5 alone, whose peak
///   is in it too. Read, it gives other profiles a peak of their own, so a
///   process whose frames come another way (a decoder fallen back) would
///   tone map them otherwise.
/// - Reshaping stops the process on P010 frames: they are converted for it.
pub fn tonemapx(peak: Option<u32>, reshape: bool, p010: bool) -> String {
    let told = if reshape {
        String::new()
    } else {
        let nits = peak.unwrap_or(TONEMAPX_LEAST_PEAK).clamp(TONEMAPX_LEAST_PEAK, 10_000);
        format!(":peak={}:apply_dovi=0", f64::from(nits) / 10.0)
    };
    let format = if p010 && !reshape { "nv12" } else { "yuv420p" };
    format!("{TONEMAPX}{told}:format={format}")
}

/// The CPU's tone mapping where Pley's FFmpeg has `tonemap_lut`
/// ([`Capabilities::tonemap_lut`]): libplacebo's picture (BT.2390 in IPT,
/// its gamut mapping) from the table the Mac's GPU reads ([`VT_LUT`]), at
/// `size` where given, scaled in the same pass, from P010 into NV12
/// (`p010`) or from planar frames into planar ones. It reads the peak from
/// the frames as libplacebo does; Dolby Vision's metadata is left unread, as
/// on the GPU.
pub fn tonemap_lut(size: Option<(i64, i64)>, p010: bool) -> String {
    let size = size.map(|(w, h)| format!("w={w}:h={h}:")).unwrap_or_default();
    let format = if p010 { "nv12" } else { "yuv420p" };
    format!("tonemap_lut={size}apply_dovi=0:format={format}")
}

/// The filter that tone maps a video on the CPU ([`Tonemapper::Zscale`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuTonemap {
    /// zimg's chain ([`ZSCALE_TONEMAP`]).
    Zimg,
    /// [`tonemapx`], told the peak HDR10's metadata gives, or reshaping
    /// Dolby Vision by its own.
    Tonemapx { peak: Option<u32>, reshape: bool },
    /// [`tonemap_lut`].
    Lut,
}

impl CpuTonemap {
    /// What tone maps `video` with an FFmpeg of `caps`:
    /// - tonemapx where it reshapes a picture that has no other (profile 5);
    /// - the table where the Mac's GPU tone maps, by the same one, so that
    ///   the CPU taking over makes the same picture. Not elsewhere: it takes
    ///   about zimg's time, twice tonemapx's;
    /// - tonemapx for the rest of PQ;
    /// - zimg's chain for HLG, which tonemapx makes far too dark, and for
    ///   frames tagged neither (profile 8.2, over an SDR base layer), which
    ///   the table refuses and tonemapx brightens, or unknown (no `video`,
    ///   its probe failed).
    pub fn of(video: Option<&MediaStream>, caps: &Capabilities) -> Self {
        let reshape = video.is_some_and(|v| v.is_dolby_vision_only() && !has_full_enhancement_layer(v));
        if reshape && crate::ffmpeg::reshapes_on_the_cpu(caps) {
            return Self::Tonemapx { peak: None, reshape: true };
        }
        let Some(video) = video.filter(|v| hdr_transfer(v)) else { return Self::Zimg };
        // By the frames' own tag too, whatever Dolby Vision's record says.
        let hlg = hlg_source(video) || video.color_transfer.as_deref() == Some("arib-std-b67");
        if caps.tonemap_lut {
            Self::Lut
        } else if caps.tonemapx && !hlg {
            Self::Tonemapx { peak: video.hdr10_peak, reshape: false }
        } else {
            Self::Zimg
        }
    }

    /// Whether Dolby Vision is reshaped by its metadata, which the frames
    /// must then bring.
    pub fn reshapes(self) -> bool {
        matches!(self, Self::Tonemapx { reshape: true, .. })
    }

    /// Whether P010 frames come out as NV12, never converted.
    fn keeps_nv12(self) -> bool {
        self != Self::Zimg && !self.reshapes()
    }

    /// The filters, scaled to `size` where given, from P010 frames (`p010`)
    /// or planar ones.
    pub fn filters(self, size: Option<(i64, i64)>, p010: bool) -> String {
        match (self, size) {
            (Self::Zimg, None) => ZSCALE_TONEMAP.to_owned(),
            (Self::Zimg, Some((w, h))) => zscale_tonemap(w, h),
            (Self::Lut, size) => tonemap_lut(size, p010),
            (Self::Tonemapx { peak, reshape }, None) => tonemapx(peak, reshape, p010),
            (Self::Tonemapx { peak, reshape }, Some((w, h))) => {
                format!("scale={w}:{h}:flags=bicubic,{}", tonemapx(peak, reshape, p010))
            }
        }
    }

    /// As a job's [`VideoPlan::tonemap`] names it.
    fn tonemapper(self) -> Tonemapper {
        match self {
            Self::Zimg => Tonemapper::Zscale,
            Self::Tonemapx { .. } => Tonemapper::Tonemapx,
            Self::Lut => Tonemapper::TonemapLut,
        }
    }
}

/// Whether libplacebo may make a still of `video` where the CPU's tone
/// mappers could: on a GPU, or on a CPU's Vulkan (several times slower than
/// they are) only where they can't, by [`crate::ffmpeg::Ffmpeg::pick_tonemapper`]'s
/// order.
pub fn placebo_makes_stills(video: Option<&MediaStream>, caps: &Capabilities) -> bool {
    let on_cpu = caps.tonemappers.contains(&Tonemapper::Zscale)
        && (!video.is_some_and(MediaStream::is_dolby_vision_only) || CpuTonemap::of(video, caps).reshapes());
    caps.tonemappers.contains(&Tonemapper::Libplacebo) && !(caps.placebo_software && on_cpu)
}

/// libplacebo tone maps by the stream's own metadata (HDR10's mastering
/// display and content light levels, Dolby Vision's and HDR10+'s per scene)
/// rather than by the peak it measures in the frames it has seen. Each
/// FFmpeg process starts measuring afresh, so with detection on, the first
/// frames after a seek or a process window's start came out brighter or
/// darker than the same frames made by a process already running, a jump at
/// the seam between their segments (measured: 5 % in a face's brightness on
/// a test clip whose highlight changes). Without it every process makes the
/// same frames, bit for bit, whatever it started with.
pub const PLACEBO_STATIC_PEAK: &str = "peak_detect=0";

/// libplacebo's tone curve: ITU-R BT.2390's EETF, with libplacebo's knee
/// (offset 1.0). Below the knee it keeps the master's luminance, against
/// BT.2408's 203 cd/m² reference white for SDR, and above it rolls the
/// highlights off to the target's peak; black stays black. On a PQ gray
/// ramp mastered at 1000 cd/m² made SDR it came within 9 code values on average of the master's
/// own luminance up to 203 cd/m², where libplacebo's default spline was 21
/// off (most of all in the mid-tones it darkens) and the spline with a
/// brightness lift 12 off, that with black raised to luma 19. The
/// recommendation's own knee (offset 0.5) came within 6, but left the
/// highlights so little room that a bright film frame's clouds lost their
/// detail (12 % of its pixels at 250 or more, against 0.3 %).
pub const PLACEBO_CURVE: &str = "tonemapping=bt.2390";

/// Dolby Vision profile 7 with a full enhancement layer
/// ([`DolbyVisionLayer::Fel`]).
fn has_full_enhancement_layer(video: &MediaStream) -> bool {
    video.dynamic_range() == DynamicRange::DolbyVision
        && video.dv_profile == Some(7)
        && video.dv_el == Some(DolbyVisionLayer::Fel)
}

/// What libplacebo is told besides its usual options for a still of
/// `video` (seek previews, frame grabs): profile 7 with a full enhancement
/// layer from its base layer alone, its Dolby Vision metadata unread, as
/// transcodes make it.
pub fn placebo_still_options(video: Option<&MediaStream>) -> &'static str {
    if video.is_some_and(has_full_enhancement_layer) { ":apply_dolbyvision=0" } else { "" }
}

/// The peak libplacebo assumes for HDR10 that carries no metadata of its
/// brightness, where FFmpeg takes it ([`Capabilities::placebo_fallback_peak`]):
/// the 1000 cd/m² most HDR10 films are mastered to, rather than PQ's own
/// 10000, which made a clip peaking at 344 a fifth darker than OpenCL's
/// picture of it. Frames that say their brightness are left as they are.
pub const PLACEBO_FALLBACK_PEAK: &str = "fallback_peak=1000";

/// libplacebo's options at each [`TonemapQuality`], besides its defaults,
/// for a picture made `out` (width, height) from `src`, SDR or not (`sdr`).
/// On a Ryzen 5 5600G's Radeon (Vega 7), 4K HDR10 to 4K SDR into AMF ran
/// at 23 frames a second at `High`, 34 at `Balanced` and 43 at `Fast`:
/// contrast recovery and the polar chroma upscaler take a third of the
/// time between them, dithering, perceptual gamut mapping and the
/// downscaler a few percent each. Side by side, `Balanced` shows a little
/// less local contrast in skin and nothing else.
///
/// What the rest costs is memory: an integrated GPU's is the computer's,
/// which libplacebo's pictures between its passes (16 bits a channel)
/// fill. At `Fast`, where the picture shrinks to no less than half each
/// way, its bilinear downscaler samples the source as it is (`skip_aa`;
/// at exactly half, an average of 2×2, chroma's included), which leaves
/// one picture between passes: the output's, before it is split into its
/// planes. Already SDR, that one is kept in 8 bits as the output is. Two
/// 4K to 4K transcodes at once went from 21.7 to 25.0 frames a second
/// each, 4K to 1080p from 24.7 to 38.4.
pub fn placebo_quality_options(quality: TonemapQuality, src: (i64, i64), out: (i64, i64), sdr: bool) -> String {
    let mut options = match quality {
        TonemapQuality::High => "",
        TonemapQuality::Balanced => ":upscaler=bilinear:contrast_recovery=0",
        TonemapQuality::Fast => {
            ":upscaler=bilinear:downscaler=bilinear:dithering=none:gamut_mode=clip:contrast_recovery=0"
        }
    }
    .to_owned();
    if quality == TonemapQuality::Fast && out.0 * 2 >= src.0 && out.1 * 2 >= src.1 {
        options.push_str(":skip_aa=1");
        if sdr {
            options.push_str(":extra_opts=force_low_bit_depth_fbos=yes");
        }
    }
    options
}

/// How much faster than a stream's frames come the tone mapping alone must
/// measure ([`TonemapSpeed`]) for a quality to be taken: decoding, copies
/// between memory and the GPU, and encoding left 0.6 of the measured speed
/// end to end at every quality (an integrated Radeon), and 2× keeps 1.2×
/// real time.
const TONEMAP_HEADROOM: f64 = 2.0;

/// What a quality must measure ([`TonemapSpeed`]) to keep a transcode of
/// `pixels_in` to `pixels_out` at `fps` ahead, alone on the GPU. With
/// others, it must measure what they all need together.
pub fn tonemap_need(pixels_in: u64, pixels_out: u64, fps: f64) -> f64 {
    // libplacebo reads and upsamples the source and renders the output:
    // 4K to 1080p takes 0.7 of the measured 4K to 4K's time.
    let work = (0.6 * pixels_in as f64 + 0.4 * pixels_out as f64) / (3840.0 * 2160.0);
    fps * TONEMAP_HEADROOM * work
}

/// Where no quality is fast enough, those measured within this share of the
/// fastest count as fast as it, and the best of them is taken. On an RTX
/// 5070 `fast` measures no faster than `balanced` (the start-up test then
/// gives it `balanced`'s speed): four 4K transcodes at once went at the same
/// frames a second at either, and `fast` gives up dithering and the better
/// downscaler for nothing.
const SAME_SPEED: f64 = 0.95;

/// The best quality fast enough for libplacebo transcodes that `need` this
/// together ([`tonemap_need`]); when none is, the best of the fastest
/// ([`SAME_SPEED`]).
pub fn tonemap_quality(speed: &TonemapSpeed, need: f64) -> TonemapQuality {
    let working: Vec<TonemapQuality> = [TonemapQuality::High, TonemapQuality::Balanced, TonemapQuality::Fast]
        .into_iter()
        .filter(|q| speed.at(*q) > 0.0)
        .collect();
    let fastest = working.iter().map(|q| speed.at(*q)).fold(0.0, f64::max);
    working
        .iter()
        .copied()
        .find(|q| speed.at(*q) >= need)
        .or_else(|| working.iter().copied().find(|q| speed.at(*q) >= fastest * SAME_SPEED))
        .unwrap_or_default()
}

/// Whether no quality is fast enough for [`tonemap_quality`]: the GPU, not
/// the quality, holds the transcodes back then. Not known where nothing
/// was measured.
pub fn tonemap_falls_behind(speed: &TonemapSpeed, need: f64) -> bool {
    let fastest = [TonemapQuality::High, TonemapQuality::Balanced, TonemapQuality::Fast]
        .into_iter()
        .map(|q| speed.at(q))
        .fold(0.0, f64::max);
    fastest > 0.0 && fastest < need
}

/// [`tonemap_need`] of `src` made `w×h`. The source's pixels count where
/// Quick Sync's scaler brings libplacebo the frames at the output's size
/// too: Intel's decoder and scaler work on the GPU libplacebo does, and
/// with them a 4K60 HDR10 film made 1080p went at 0.45 of what libplacebo
/// alone measured at its size on an Iris Xe (99 frames a second at `high`).
///
/// `whole`: the frames come to libplacebo whole from FFmpeg's own decoder
/// ([`WHOLE_FRAME_SECS_4K`]), which leaves the tone mapping less of each
/// second.
fn need_of(src: &MediaStream, w: i64, h: i64, whole: bool) -> f64 {
    let output = w.max(1) as u64 * h.max(1) as u64;
    let source = src.width.unwrap_or(1920).max(1) as u64 * src.height.unwrap_or(1080).max(1) as u64;
    let fps = src.frame_rate.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(24.0).min(120.0);
    let need = tonemap_need(source, output, fps);
    if !whole {
        return need;
    }
    // What is left of a second of work at 1.2× real time once its frames
    // are brought: a tenth at least, which no quality measures up to.
    let bringing = 1.2 * fps * WHOLE_FRAME_SECS_4K * (source as f64 / (3840.0 * 2160.0));
    need / (1.0 - bringing).max(0.1)
}

/// What a 4K frame takes at libplacebo's fastest besides the tone mapping
/// itself, in seconds, where the frames come whole: decoded by FFmpeg's own
/// decoder on Direct3D 11, copied to memory and from there to Vulkan, as
/// Dolby Vision's are on Intel's GPU (Quick Sync's decoder, which scales
/// them first, passes none of the metadata on). It bounds the frames made
/// whatever the quality, which [`tonemap_need`]'s share of the measured
/// speed doesn't tell. Counted where OpenCL could tone map Dolby Vision
/// instead ([`VideoOut::opencl_dovi`]), so that one libplacebo can't keep
/// ahead of starts there. Not for HDR10+, whose frames come whole too: a
/// 4K60 clip of it went at 138 frames a second through libplacebo alone
/// (2.3 times real time), so most of this is Dolby Vision's reshaping,
/// and HDR10+ moves to OpenCL, which reads none of its scene metadata,
/// only where libplacebo falls behind.
///
/// On an Iris Xe that measured 54, 79 and 118 frames a second (`high`,
/// `balanced`, `fast`), a 4K60 profile 8.1 clip made 1080p went at 52, 69
/// and 76: 19.1, 14.5 and 13.2 ms a frame, where the tone mapping of 0.7
/// of a 4K frame takes 13.0, 8.9 and 5.9. At `fast` that is 1.26 times
/// real time with nothing else on the computer (1.16 to 1.26 as a job),
/// and 0.75 to 1.2 beside another program's work on the GPU: every segment
/// takes nearly its own length to make, and a seek or a second video has
/// nothing to draw on. OpenCL made the same clip at 330 to 350. With this,
/// 4K at 60 frames a second needs more than `fast` measures there, and 4K
/// at 24 keeps `high`.
const WHOLE_FRAME_SECS_4K: f64 = 0.007;

/// [`tonemap_quality`] for transcodes that `need` this together
/// ([`need_of`]); where nothing was measured, `Fast` on a CPU's Vulkan and
/// `High` elsewhere.
///
/// On a CPU's Vulkan (Mesa's llvmpipe, where no GPU is) only Dolby Vision
/// profile 5 goes to libplacebo, and `High` made a 4K clip of it 1080p at 5
/// frames a second (x264 included, 16 cores), so its first segment wasn't
/// ready in time. `Fast` made it at 27, 4K at 8.8 and 720p at 35, with the
/// picture within 3 of 255 of `High`'s on average.
fn quality_for(caps: &Capabilities, need: f64) -> TonemapQuality {
    match caps.tonemap_speed.as_ref() {
        Some(speed) => tonemap_quality(speed, need),
        None if caps.placebo_software => TonemapQuality::Fast,
        None => TonemapQuality::High,
    }
}

/// The Direct3D 11 device AMF encodes on: the AMD GPU, whichever adapter
/// it is.
pub const AMF_D3D11_DEVICE: &str = "d3d11va=dx:,vendor_id=0x1002";
/// Quick Sync's tone mapping of HDR10 at `w×h` ([`Tonemapper::QuickSync`]).
/// Each step at the output's size, its scaler's first: a pass that tone
/// maps, or lifts the brightness, does it at the size it is given (a 4K60
/// film made 1080p went at 131 frames a second tone mapped at 4K, 218 at
/// 1080p on an Iris Xe; 166 lifted at 4K, 223 at 1080p). Brightness 16 up
/// before the curve: Intel's alone made two HDR10 films a third darker
/// than libplacebo's (mean SDR luma 53 and 78 against 80 and 109); lifted,
/// as bright, with shadows no lighter.
///
/// On Linux the curve is VAAPI's (`tonemap_vaapi`, Intel's driver's), the
/// frames mapped to VAAPI's device and back rather than copied, as Jellyfin
/// does there: VAAPI's tone maps on older Intel graphics than Quick Sync's.
pub fn qsv_tonemap(w: i64, h: i64) -> String {
    if QSV_ON_VAAPI {
        format!(
            "vpp_qsv=w={w}:h={h}:format=p010le,vpp_qsv=procamp=1:brightness=16,hwmap=derive_device=vaapi,\
             format=vaapi,tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709,hwmap=derive_device=qsv,format=qsv"
        )
    } else {
        format!(
            "vpp_qsv=w={w}:h={h}:format=p010le,vpp_qsv=procamp=1:brightness=16,vpp_qsv=tonemap=1:format=nv12,\
             setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709"
        )
    }
}

/// OpenCL's tone mapping from memory and back, with `curve`.
fn opencl_tonemap(curve: &str) -> String {
    format!("format=p010,hwupload,tonemap_opencl={curve}:t=bt709:m=bt709:p=bt709:format=nv12,hwdownload,format=nv12")
}

/// The curve of FFmpeg's own `tonemap_opencl`, which measures each frame's
/// peak.
const OPENCL_HABLE: &str = "tonemap=hable:desat=0";

/// The curve where `tonemap_opencl` has BT.2390 ([`Capabilities::opencl_bt2390`]),
/// which tone maps by the stream's metadata: Hable comes out a fifth too
/// dark there. By the brightest of the three colors, wherever OpenCL tone
/// maps but for HDR10 that starts on Intel's GPU on Windows
/// ([`OPENCL_BT2390_HDR10`]): the nearest to libplacebo's picture, so
/// segments made after a job moves between them meet with a small jump
/// (Dolby Vision 32 to 33 dB from libplacebo's, luma PSNR, against 29 to 30
/// on ICtCp's intensity; HDR10 about a fortieth darker on average), and
/// the fewest highlights clipped.
pub const OPENCL_BT2390: &str = "tonemap=bt2390:tonemap_mode=max:desat=0";

/// BT.2390 for HDR10 that OpenCL tone maps from a job's start
/// ([`VideoOut::opencl_first`]), by its static metadata, on ICtCp's
/// intensity with the knee at 2, the filter's highest (it takes 0.5 to 2).
/// On the one HDR10 title with its own SDR grade at hand (Sol Levante, its
/// 60 seconds, every sixth frame), the brightest color came out darker than
/// the grade (mean luma 104 against 112, 21.6 dB) and ICtCp at the filter's
/// knee of 1.0 (jellyfin-ffmpeg's default) brighter, with three times the
/// grade's near-white pixels (6.4 % at 220 or more against 2.3 %). Each step
/// of the knee up came nearer: at 2 within 26.2 dB of the grade (SSIM
/// 0.950), with 5.2 % near-white, where libplacebo came within 24.3 (0.944);
/// made H.264, its first 45 seconds 25.2 dB against libplacebo's 25.0, SSIM
/// 0.897 against 0.901. libplacebo stays the nearer in color and in
/// highlights. On brighter masters the knee falls below the signal's floor,
/// so the whole range is compressed: from 4000 cd/m², 1 % darker in PQ than
/// at 1.5, which none measured shows.
pub const OPENCL_BT2390_HDR10: &str = "tonemap=bt2390:tonemap_mode=itp:param=2.0:desat=0";

/// The peak `tonemap_opencl` takes for HDR10 that says nothing of
/// its brightness (no mastering display), in 100 cd/m²: the 1000 cd/m² that
/// libplacebo takes there ([`PLACEBO_FALLBACK_PEAK`]), rather than PQ's
/// own peak, which made a 1000 cd/m² ramp's white 218 rather than 253.
const OPENCL_FALLBACK_PEAK: &str = "peak=10";

/// OpenCL's curve for `v`: BT.2390 where the filter has it, by the stream's
/// metadata (Dolby Vision's left unread for profile 7 made from its base
/// layer), else Hable; HDR10 that says nothing of its brightness from
/// 1000 cd/m² either way.
fn opencl_curve(v: &VideoOut) -> String {
    match (v.opencl_bt2390, v.base_layer_only) {
        (true, true) => format!("{OPENCL_BT2390}:apply_dovi=0"),
        (true, false) if v.unknown_peak => format!("{OPENCL_BT2390}:{OPENCL_FALLBACK_PEAK}"),
        (true, false) => OPENCL_BT2390.to_owned(),
        (false, _) if v.unknown_peak => format!("{OPENCL_HABLE}:{OPENCL_FALLBACK_PEAK}"),
        (false, _) => OPENCL_HABLE.to_owned(),
    }
}

/// The options OpenCL's tone mapper gets on Intel's GPU on Windows
/// ([`qsv_opencl_tonemap`]): HDR10 that starts there ([`VideoOut::opencl_first`])
/// [`OPENCL_BT2390_HDR10`], any Dolby Vision metadata left unread (a file
/// that carries an RPU but says nothing of it is HDR10 to the plan, and to
/// libplacebo after a move), from 1000 cd/m² where it says nothing of its
/// brightness; the rest, HDR10+ that moves there from libplacebo among
/// them, as everywhere ([`opencl_curve`]).
fn qsv_opencl_curve(v: &VideoOut) -> String {
    match (v.opencl_first, v.unknown_peak) {
        (true, true) => format!("{OPENCL_BT2390_HDR10}:apply_dovi=0:{OPENCL_FALLBACK_PEAK}"),
        (true, false) => format!("{OPENCL_BT2390_HDR10}:apply_dovi=0"),
        (false, _) => opencl_curve(v),
    }
}

/// The curve NVIDIA's and the Mac's own tone mappers get (`tonemap_cuda`,
/// `tonemap_videotoolbox`, jellyfin-ffmpeg's, which share OpenCL's
/// BT.2390): Dolby Vision's metadata read only to reshape profile 5, other
/// Dolby Vision tone mapped by its HDR10 base layer, and HDR10 without its
/// brightness, that layer included, from 1000 cd/m², as libplacebo does
/// it. Their peak is in tens of cd/m². By the brightest channel: their
/// default (ICtCp's intensity, `itp`) came out several code values brighter
/// than [`tonemapx`] in Pley's measurements, saturated colors shifted.
fn own_gpu_curve(v: &VideoOut) -> String {
    // Profile 7 made from its base layer alone is that layer's HDR10.
    match (v.dolby_vision_only && !v.base_layer_only, v.unknown_peak) {
        (true, _) => "tonemap=bt2390:tonemap_mode=max:desat=0".to_owned(),
        (false, true) => "tonemap=bt2390:tonemap_mode=max:desat=0:apply_dovi=0:peak=100".to_owned(),
        (false, false) => "tonemap=bt2390:tonemap_mode=max:desat=0:apply_dovi=0".to_owned(),
    }
}

/// The curve the Mac's GPU gets: the table Pley's patch 1006 reads,
/// libplacebo's picture (BT.2390 in IPT, its gamut mapping), the peak read
/// from the frames as libplacebo reads it, and what the CPU taking over
/// makes ([`tonemap_lut`]). Profile 5, which has no picture without its
/// reshaping, gets the curve NVIDIA's GPU gets ([`own_gpu_curve`]), as the
/// CPU makes it with [`tonemapx`].
fn vt_curve(v: &VideoOut) -> String {
    if v.dolby_vision_only && !v.base_layer_only { own_gpu_curve(v) } else { VT_LUT.to_owned() }
}

/// [`vt_curve`]'s table: the peak read from the frames as libplacebo reads
/// it, Dolby Vision's metadata unread. Pley's FFmpeg from 9.1 reads
/// HDR10+'s scene by scene in it.
pub const VT_LUT: &str = "lut=1:apply_dovi=0";

/// HDR made SDR at `w×h` on NVIDIA's GPU ([`Tonemapper::Cuda`]): scaled in
/// 10 bits, then tone mapped at the output's size into NV12, which NVENC
/// takes as it is.
pub fn cuda_tonemap(w: i64, h: i64, curve: &str) -> String {
    format!("scale_cuda=w={w}:h={h}:format=p010le,tonemap_cuda={curve}:t=bt709:m=bt709:p=bt709:format=nv12")
}

/// The same on the Mac's GPU, with Metal ([`Tonemapper::Videotoolbox`]),
/// scaled in the same pass (Pley's patch 1006): `scale_vt` and a second
/// pass cost a fifth of the frame rate, waiting on the GPU twice a frame.
pub fn vt_tonemap(w: i64, h: i64, curve: &str) -> String {
    // Limited range, as the CPU's tone mapping makes it, whatever the
    // source's: the GPU's keeps the source's otherwise.
    format!("tonemap_videotoolbox=w={w}:h={h}:{curve}:t=bt709:m=bt709:p=bt709:r=tv:format=nv12")
}

/// Picture subtitles' canvas fitted to a `w×h` frame as the CPU's overlay
/// fits it (see `Plan::filter_graph`): at the frame's width, keeping its
/// shape, a canvas taller than the frame (a film cropped to 2.40:1 with a
/// 16:9 canvas) cut to its height, its bottom kept, for overlays that take
/// no position above the frame. `height` is how the scaler sizes its
/// height: `-1`, or `-2` where the GPU takes only even sizes.
fn fitted_canvas(w: i64, h: i64, height: i64) -> String {
    format!("scale={w}:{height},crop=iw:'min(ih,{h})':0:'ih-oh'")
}

/// Whether frames are tagged PQ or HLG, or not at all (then tagged PQ), or
/// are Dolby Vision profile 5, which carries no tags of its own: the GPUs'
/// tone mappers refuse others, such as profile 8.2 over an SDR base layer.
fn hdr_transfer(src: &MediaStream) -> bool {
    src.is_dolby_vision_only()
        || src
            .color_transfer
            .as_deref()
            .is_none_or(|t| matches!(t, "" | "unknown" | "unspecified" | "reserved" | "smpte2084" | "arib-std-b67"))
}

/// OpenCL's tone mapping at `w×h` with `curve` ([`opencl_curve`]) between
/// FFmpeg's decoder on Direct3D 11 and Quick Sync's encoder
/// ([`Capabilities::qsv_opencl_dovi`]): the frames are mapped to Quick
/// Sync, scaled there in 10 bits, mapped to OpenCL, tone mapped to NV12 and
/// mapped back, never copied. `on_gpu` into Quick Sync's encoder; else
/// copied to memory once tone mapped, for subtitles to burn in or a
/// software encoder standing in. Dolby Vision is tone mapped by its own
/// metadata (`apply_dovi`, the filter's default), HDR10 and HDR10+ by
/// HDR10's static metadata ([`VideoOut::opencl_hdr10`]).
///
/// FFmpeg's own decoder brings the frames: Quick Sync's passes none of
/// Dolby Vision's metadata on, and profile 5 has no picture without it. Its
/// scaler makes every frame anew (`passthrough=0`), one kept at its size
/// too: OpenCL takes the frames of the scaler's own pool.
///
/// The filter tone maps Dolby Vision by the brightness the metadata gives
/// each scene, from a process's second frame on: its first goes by the
/// title's peak, and can come out darker than the same frame made
/// mid-process (12 % on a test clip). Every other frame is the same
/// whichever process makes it.
pub fn qsv_opencl_tonemap(w: i64, h: i64, curve: &str, on_gpu: bool) -> String {
    let end = if on_gpu { "hwmap=derive_device=qsv:mode=write:reverse=1,format=qsv" } else { "hwdownload,format=nv12" };
    format!(
        "hwmap=derive_device=qsv,vpp_qsv=w={w}:h={h}:format=p010le:passthrough=0,hwmap=derive_device=opencl:mode=read,\
         tonemap_opencl={curve}:t=bt709:m=bt709:p=bt709:r=tv:format=nv12,{end}"
    )
}

/// The last filter before a VAAPI encoder, which takes frames in VAAPI's
/// memory only. A plain `hwupload` uploads to the filters' device, which a
/// tone mapper makes Vulkan's or OpenCL's: it uploads to VAAPI's device
/// instead, the one the filters' device was made from
/// ([`vaapi_filter_devices`]), or the filters' own when it is VAAPI's.
pub const VAAPI_UPLOAD: &str = "hwupload=derive_device=vaapi";

/// The devices for filters on `device` (`vulkan=vk`, `opencl=ocl`) whose
/// frames go on to a VAAPI encoder: VAAPI's on `node` first, then the
/// filters' made from it (`vulkan=vk@va`), so that [`VAAPI_UPLOAD`] finds
/// VAAPI's again. Vulkan's is then the same GPU where VAAPI says which
/// it is. OpenCL's can only be made from VAAPI's by Intel's OpenCL.
pub fn vaapi_filter_devices(device: &str, node: &str) -> [String; 4] {
    ["-init_hw_device".into(), format!("vaapi=va:{node}"), "-init_hw_device".into(), format!("{device}@va")]
}

/// A `setparams` filter giving HDR frames the color properties they lack
/// (PQ, BT.2020), for the zimg and OpenCL tone mappers, which refuse to
/// convert from unknown ones ("no path between colorspaces"). Dolby Vision
/// profile 5 frames come out of the decoder untagged (their IPTPQc2 colors
/// are only defined by the RPU, which libplacebo applies), and so do HDR
/// streams that tag only some properties. For profile 5 the colors are then
/// off, but there is a picture. Profile 5 tagged with its own matrix
/// (`ipt-c2`, as FFmpeg's and x265's encoders tag it) is tagged BT.2020
/// too: FFmpeg's scaler refuses that matrix, and libplacebo reshapes by
/// the RPU whatever the tag (its picture stays the same bit for bit).
pub fn untagged_hdr_fix(stream: &MediaStream) -> Option<String> {
    let unknown =
        |v: &Option<String>| v.as_deref().is_none_or(|v| matches!(v, "" | "unknown" | "unspecified" | "reserved"));
    let params: Vec<&str> = [
        (unknown(&stream.color_transfer), "color_trc=smpte2084"),
        (unknown(&stream.color_primaries), "color_primaries=bt2020"),
        (unknown(&stream.color_space) || stream.color_space.as_deref() == Some("ipt-c2"), "colorspace=bt2020nc"),
    ]
    .into_iter()
    .filter(|(fill, _)| *fill)
    .map(|(_, param)| param)
    .collect();
    (!params.is_empty()).then(|| format!("setparams={}", params.join(":")))
}

/// Where frames live between decode and encode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pipeline {
    /// CPU filters. Decoding may use `-hwaccel` with frames copied to system
    /// memory, scaled by its GPU first where it can ([`VideoOut::scales_on_gpu`]).
    Software,
    /// Vulkan decode → libplacebo tone mapping → `h264_vulkan` (`encode_on_gpu`)
    /// or a single download into the selected encoder.
    Vulkan { encode_on_gpu: bool },
    /// Decode, scale and encode on one GPU API without any copies.
    Gpu(HwAccel),
    /// Decode into Direct3D 11 → `scale_d3d11` → AMF (`encode_on_gpu`), or
    /// a single download into the software encoder standing in for it
    /// (Windows, AMD).
    D3d11 { encode_on_gpu: bool },
}

impl Pipeline {
    /// The pipeline to use when the planned (hardware) encoder is replaced by a
    /// software one because hardware sessions ran out.
    fn for_software_encoder(self) -> Pipeline {
        match self {
            Pipeline::Vulkan { .. } => Pipeline::Vulkan { encode_on_gpu: false },
            // Tone mapped as the hardware encoder's frames are.
            Pipeline::D3d11 { .. } => Pipeline::D3d11 { encode_on_gpu: false },
            _ => Pipeline::Software,
        }
    }
}

/// RGA's turning of a picture shown turned ([`VideoOut::rga_turn`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgaTurn {
    /// `vpp_rkrga`'s `transpose`: `clock`, `cclock` or `reversal`.
    pub transpose: &'static str,
    /// The source's pixel shape, turned, at the output's size; `None` for
    /// square pixels, or a shape the probe didn't say. The frames are told
    /// it after RGA turns them, as FFmpeg's own turning swaps it and RGA's
    /// isn't known to: an encoder that writes it (x264 standing in) would
    /// stretch the picture otherwise.
    pub sample_aspect: Option<(i64, i64)>,
}

#[derive(Debug, Clone)]
pub struct VideoOut {
    pub stream_index: i64,
    pub copy: bool,
    pub encoder: Option<EncoderInfo>,
    pub codec: VideoCodec,
    pub src_width: i64,
    pub src_height: i64,
    pub width: i64,
    pub height: i64,
    /// The source's frames a second (24 where it doesn't say), which the
    /// encoder's reorder delay is counted in ([`reorder_ms`]).
    pub frame_rate: f64,
    pub bitrate_kbps: u32,
    pub tonemap: Option<Tonemapper>,
    /// What libplacebo does of its work (see [`tonemap_quality`]).
    pub tonemap_quality: TonemapQuality,
    /// Tags the tone mapper's input when the source leaves colors unknown
    /// ([`untagged_hdr_fix`]): for zscale, OpenCL and Quick Sync, which a
    /// libplacebo plan can move to ([`Plan::with_share`]). libplacebo itself
    /// takes the frames untagged.
    pub tonemap_input: Option<String>,
    /// libplacebo was asked for (`tonemap=libplacebo`): it tone maps however
    /// busy the GPU is, Quick Sync's scaler never in its place.
    pub libplacebo_asked: bool,
    /// Quick Sync could decode and scale this video for its HDR10 base layer
    /// alone, its Dolby Vision or HDR10+ metadata unread, where FFmpeg's own
    /// decoder brings libplacebo the frames with it: what
    /// [`Plan::with_share`] does where that decoder's GPU decoding failed
    /// (the CPU would decode in its place), or the computer falls behind.
    pub qsv_base_layer: bool,
    /// OpenCL could tone map this Dolby Vision by its metadata without the
    /// frames leaving the GPU ([`qsv_opencl_tonemap`]), where libplacebo,
    /// which gets them whole through memory, can't keep up: what
    /// [`Plan::with_share`] does then, `tonemap` becoming OpenCL's
    /// ([`VideoOut::maps_to_opencl`]).
    pub opencl_dovi: bool,
    /// The same for HDR10 and HDR10+, by HDR10's static metadata: OpenCL
    /// tone maps HDR10 on that route from the start ([`VideoOut::opencl_first`]),
    /// HDR10+ where libplacebo can't keep up, before Quick Sync's own tone
    /// mapping. Quick Sync decodes and scales HDR10 for libplacebo; once
    /// moved, FFmpeg's decoder on Direct3D 11 brings the frames, as Dolby
    /// Vision's.
    pub opencl_hdr10: bool,
    /// Dolby Vision profile 7 with a full enhancement layer, made from its
    /// HDR10 base layer alone: HDR10 to every choice of decoder and tone
    /// mapper, and libplacebo leaves its Dolby Vision metadata unread.
    pub base_layer_only: bool,
    /// Dolby Vision without a base layer anything else decodes (profile 5),
    /// which has no picture without its reshaping: the only Dolby Vision
    /// whose metadata NVIDIA's and the Mac's own tone mappers read
    /// ([`own_gpu_curve`]).
    pub dolby_vision_only: bool,
    /// OpenCL's tone mapper has BT.2390 ([`Capabilities::opencl_bt2390`]).
    pub opencl_bt2390: bool,
    /// The CPU's tone mapping of this video: what runs where `tonemap` is
    /// [`Tonemapper::Zscale`], and takes over from a GPU's own
    /// ([`Plan::without_gpu_tonemapping`]).
    pub cpu_tonemap: CpuTonemap,
    /// HDR10 alone (not HDR10+, whose scene metadata libplacebo reads), with
    /// the tone mapper left to Bosh: OpenCL tone maps it on the GPU from a
    /// job's start ([`VideoOut::opencl_hdr10`], [`Plan::opencl_first`]), by
    /// its own curve ([`OPENCL_BT2390_HDR10`]), not only where libplacebo
    /// can't keep up.
    pub opencl_first: bool,
    /// HDR10 (HDR10+ included, whose dynamic metadata OpenCL doesn't read)
    /// whose frames carry no mastering display metadata
    /// ([`MediaStream::hdr10_metadata`]), which OpenCL's tone mapper is
    /// given a peak for ([`OPENCL_FALLBACK_PEAK`]), as NVIDIA's is
    /// ([`own_gpu_curve`]), for Dolby Vision's HDR10 base layer too where
    /// its frames say no brightness at all.
    pub unknown_peak: bool,
    /// libplacebo takes a peak for HDR10 without metadata
    /// ([`Capabilities::placebo_fallback_peak`]).
    pub placebo_fallback_peak: bool,
    /// FFmpeg uploads the frames to the AMD GPU for AMF ([`AMF_D3D11_DEVICE`]),
    /// which copies them from memory itself several times slower.
    pub amf_upload: bool,
    /// The color primaries `h264_amf`'s stream is made to say (its code in
    /// H.264's VUI), which it leaves unsaid: players then guess, and some
    /// take BT.2020 for 4K.
    pub vui_primaries: Option<u8>,
    /// The shape of the source's pixels where they aren't square
    /// ([`MediaStream::sample_aspect_ratio`]), which Rockchip's encoder
    /// leaves out of its stream (`h264_rkmpp`, `hevc_rkmpp`): it is
    /// written in, at the output's size, after the encoder
    /// ([`VideoOut::rkmpp_sample_aspect`]).
    pub sample_aspect: Option<(i64, i64)>,
    pub hw_decode: Option<String>,
    /// The decoder that takes over where Quick Sync's own (`hw_decode` "qsv")
    /// fails: FFmpeg's paired with the encoder, or the CPU's (`None`). See
    /// [`Plan::without_quick_sync_decoding`].
    pub qsv_fallback_decode: Option<String>,
    /// The GPU that decodes the frames scales them too, before they come to
    /// memory for the CPU's filters or encoder ([`VideoOut::scales_on_gpu`]):
    /// NVIDIA's (`scale_cuda`), VAAPI's (`scale_vaapi`) or Quick Sync's
    /// (`vpp_qsv`), where its decode and scale pipeline passed the start-up
    /// test for the codec.
    pub gpu_scale: Option<HwAccel>,
    /// How RGA turns the frames of a picture shown turned, as it scales
    /// them ([`rga_turn`]), where Rockchip's decoder brings them
    /// ([`Capabilities::rga_turns`]); the stream's display matrix is set
    /// aside then ([`unturned`]). `None` where FFmpeg turns them in memory.
    pub rga_turn: Option<RgaTurn>,
    pub deinterlace: bool,
    pub preset: String,
    pub pipeline: Pipeline,
    /// What a remux of a Dolby Vision HEVC stream does with it (`None`:
    /// transcoded, or no Dolby Vision).
    pub dolby_vision: Option<DolbyVisionMode>,
    /// A remux of HEVC leaves out its HDR10+ metadata.
    pub strip_hdr10plus: bool,
    /// The video comes out as HEVC, copied or encoded: tagged `hvc1` in MP4,
    /// the only way Apple's players take it (FFmpeg writes `hev1`).
    pub hevc: bool,
    /// A copy of Dolby Vision profile 5 that is named so: tagged `dvh1` in
    /// MP4 instead, as its `dvh1.05` codec says (it has no base layer
    /// anything else decodes).
    pub dvh1: bool,
    /// A transcode that keeps HDR: HEVC Main 10 in HDR10 or HLG (see
    /// [`hdr_output`]); `None` when it comes out SDR.
    pub hdr: Option<HdrOut>,
}

/// What a transcode that keeps HDR comes out as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HdrOut {
    /// [`DynamicRange::Hdr10`] or [`DynamicRange::Hlg`].
    pub range: DynamicRange,
    /// libplacebo converts the video to it (HLG or Dolby Vision profile 5
    /// to HDR10, say); otherwise the decoded frames are in it already,
    /// their HDR10 metadata going to the encoder with them.
    pub convert: bool,
}

impl VideoOut {
    /// What tone maps, the CPU's by the filter that does ([`CpuTonemap`]).
    pub fn tonemapper(&self) -> Option<Tonemapper> {
        self.tonemap.map(|t| if t == Tonemapper::Zscale { self.cpu_tonemap.tonemapper() } else { t })
    }

    /// The GPU that scales the frames it decoded, when `pipeline` brings them
    /// to memory (the CPU's filters, a software encoder) and their size
    /// changes: only the output's pixels are copied and scaled no more on the
    /// CPU (4K to 1080p, a quarter of them). Quick Sync's and Rockchip's
    /// frames whatever their size: their decoders keep them on the GPU, so
    /// they come to memory through its scaler (Rockchip's 10-bit frames
    /// would come in its own packed format otherwise).
    pub fn scales_on_gpu(&self, pipeline: Pipeline) -> Option<HwAccel> {
        let resized = self.width != self.src_width || self.height != self.src_height;
        self.gpu_scale.filter(|accel| {
            pipeline == Pipeline::Software && (resized || matches!(accel, HwAccel::Qsv | HwAccel::Rkmpp))
        })
    }

    /// The sample aspect ratio Rockchip's encoder's stream is made to say:
    /// the source's pixel shape at the output's size, as FFmpeg's scalers
    /// (RGA's too) carry it on the frames; `None` for square pixels.
    pub fn rkmpp_sample_aspect(&self) -> Option<(i64, i64)> {
        let (num, den) = self.sample_aspect?;
        sample_aspect_at(num * self.src_width * self.height, den * self.src_height * self.width)
    }

    /// RGA's filter making `w`×`h` frames in `format` from Rockchip's
    /// decoder, turning them too where the picture is shown turned, and
    /// telling the turned frames their pixels' shape ([`RgaTurn`]).
    fn rga(&self, w: i64, h: i64, format: &str) -> String {
        match self.rga_turn {
            Some(turn) => {
                let (num, den) = turn.sample_aspect.unwrap_or((1, 1));
                format!("{},setsar={num}/{den}", rga_turn(w, h, format, turn.transpose))
            }
            None => rkmpp_scale(w, h, format),
        }
    }

    /// Whether OpenCL tone maps the frames mapped to it from Direct3D 11's
    /// decoder ([`qsv_opencl_tonemap`]): a plan moved there
    /// ([`Plan::with_share`]). One planned for OpenCL takes frames from
    /// memory.
    fn maps_to_opencl(&self) -> bool {
        (self.opencl_dovi || self.opencl_hdr10) && self.tonemap == Some(Tonemapper::Opencl)
    }
}

impl HdrOut {
    /// FFmpeg's name for the output's transfer function.
    fn transfer(self) -> &'static str {
        if self.range == DynamicRange::Hlg { "arib-std-b67" } else { "smpte2084" }
    }
}

/// The 10-bit pixel format an encoder takes: P010 for hardware encoders,
/// planar for x265.
pub fn ten_bit_format(accel: HwAccel) -> &'static str {
    match accel {
        HwAccel::None | HwAccel::Auto => "yuv420p10le",
        _ => "p010le",
    }
}

/// Whether a stream's base picture is HLG rather than PQ: HLG itself, and
/// Dolby Vision profile 8.4.
fn hlg_source(src: &MediaStream) -> bool {
    match src.dynamic_range() {
        DynamicRange::Hlg => true,
        DynamicRange::DolbyVision => src.dv_bl_compat == Some(4),
        _ => false,
    }
}

/// What a transcode of `src` keeps of its HDR, as `vreq` asks (see
/// [`transcoder_api::VideoRequest::dynamic_range`]), with the encoder
/// for it; `None` with a warning when it can't be kept, and quietly for SDR
/// video and SDR requests.
///
/// The HDR10 metadata (mastering display, content light levels) goes along
/// with the decoded frames, through scaling and libplacebo, to the encoders
/// (NVENC and x265 write it). Dolby Vision metadata doesn't: NVENC never
/// writes it and x265 is told not to, so Dolby Vision comes out as its
/// HDR10 base layer, or converted by libplacebo when it has none (profile 5).
fn hdr_output<'a>(
    vreq: &VideoRequest,
    src: &MediaStream,
    burn: bool,
    ff: &'a Ffmpeg,
    accel: HwAccel,
    warnings: &mut Vec<String>,
) -> Option<(HdrOut, &'a EncoderInfo)> {
    let range = src.dynamic_range();
    let wanted = vreq.dynamic_range.dynamic_range();
    // Dolby Vision on an SDR base layer (profile 8.2) is SDR underneath.
    let sdr_base = range == DynamicRange::DolbyVision && src.dv_bl_compat == Some(2);
    if !range.is_hdr() || !wanted.is_hdr() || sdr_base {
        return None;
    }
    let mut no = |why: &str| -> Option<(HdrOut, &'a EncoderInfo)> {
        warnings.push(format!("{why}: {} {}", src.dynamic_range_label(), transcoder_api::TONE_MAPPED));
        None
    };
    if vreq.codec != VideoCodec::Hevc {
        return no("HDR is kept in HEVC only");
    }
    if burn {
        return no("subtitles drawn onto the video are SDR");
    }
    let convert = src.is_dolby_vision_only() || hlg_source(src) != (wanted == DynamicRange::Hlg);
    if convert && !ff.caps.tonemappers.contains(&Tonemapper::Libplacebo) {
        return no("converting to another HDR format needs libplacebo");
    }
    let Some(encoder) = ff.pick_main10_encoder(accel).0 else {
        return no("no 10-bit HEVC encoder works");
    };
    if convert && encoder.accel == HwAccel::Vaapi && !ff.caps.vaapi_tonemappers.contains(&Tonemapper::Libplacebo) {
        return no("libplacebo's frames don't reach the VAAPI encoder");
    }
    Some((HdrOut { range: wanted, convert }, encoder))
}

/// The encoder used by fully-GPU Vulkan pipelines.
pub fn vulkan_encoder() -> EncoderInfo {
    EncoderInfo {
        name: "h264_vulkan".into(),
        codec: VideoCodec::H264,
        hardware: true,
        accel: HwAccel::Vulkan,
        main10: false,
        low_power: false,
        max_sizes: Vec::new(),
        // Jobs give it no B-frames ([`encoder_options`]).
        reorder_frames: Some(0),
    }
}

#[derive(Debug, Clone)]
pub struct AudioOut {
    pub stream_index: i64,
    pub copy: bool,
    /// Copied AAC, which an MP4 holds without the ADTS headers MPEG-TS and
    /// AVI files give each frame (see [`Plan::mp4_audio`]).
    pub copied_aac: bool,
    /// The codec when converting.
    pub codec: AudioCodec,
    pub channels: u32,
    pub bitrate_kbps: u32,
    /// The sample rate it's resampled to, when it is.
    pub resample: Option<u32>,
    /// A decoder option that decodes only what the conversion keeps (see
    /// [`partial_decode`]), as its name and value.
    pub partial_decode: Option<(&'static str, &'static str)>,
    /// The filter that makes surround stereo ([`stereo_downmix`]).
    pub downmix: Option<&'static str>,
    /// FFmpeg's source of silence like the track's sound, which a process
    /// past its end converts in its place ([`Plan::with_silence`]).
    pub silence: Option<Silence>,
}

/// See [`Plan::with_silence`].
#[derive(Debug, Clone, PartialEq)]
pub struct Silence {
    /// The filter that makes it.
    source: String,
    /// Whether it ends with the video rather than at the process's end. (The
    /// video's last frame goes if it ends after the sound: not for a
    /// process whose segments others go on from.)
    shortest: bool,
}

/// 5.1 (and 5.0) to stereo: FFmpeg's own matrix (`-ac 2`: each front
/// whole, the surrounds at -3 dB, no LFE, not normalized for AAC's and
/// AC-3's float samples) with the center, where dialogue is, at 0 dB
/// rather than -3 dB, and a limiter at -2 dBFS (-1 dB true peak once encoded) for the peaks the sum would
/// push past full scale, which `-ac 2` lets clip. The layout is made 5.1
/// first (a 5.0 one gains a silent LFE, a broadcast switching to stereo a
/// silent center and surrounds), so the matrix always finds its channels.
/// The limiter's look-ahead is taken back out (`latency`), keeping the
/// sound in time with the picture.
pub const DOWNMIX_51: &str = "aformat=channel_layouts=5.1(side)|5.1,\
     pan=stereo|c0=c0+c2+0.707*c4|c1=c1+c2+0.707*c5,alimiter=limit=0.794:level=false:latency=1";
/// [`DOWNMIX_51`] for 7.1: side and back surrounds at -3 dB each, as `-ac 2` has them.
pub const DOWNMIX_71: &str = "aformat=channel_layouts=7.1,\
     pan=stereo|c0=c0+c2+0.707*c4+0.707*c6|c1=c1+c2+0.707*c5+0.707*c7,alimiter=limit=0.794:level=false:latency=1";

/// The filter that makes `src` stereo, when it is 5.0 to 7.1 and converted
/// to 2 channels; `None` leaves it to `-ac 2`: fewer channels, layouts
/// other than 5.0, 5.1 and 7.1, and TrueHD whose decoder makes stereo
/// itself ([`partial_decode`]). A DTS-HD MA 7.1 decoded from its core
/// (`core_only`), 5.1, is made 7.1 first like any other.
fn stereo_downmix(src: &MediaStream, channels: u32, partial: Option<(&str, &str)>) -> Option<&'static str> {
    if channels != 2 || partial.is_some_and(|(option, _)| option == "downmix") {
        return None;
    }
    let layout = src.channel_layout.as_deref().unwrap_or("");
    match (src.channels.unwrap_or(0), layout.split('(').next().unwrap_or("")) {
        (5 | 6, "5.0" | "5.1") => Some(DOWNMIX_51),
        (8, "7.1") if layout != "7.1(wide)" => Some(DOWNMIX_71),
        _ => None,
    }
}

/// What of a lossless track a conversion to `channels` needs decoded: a
/// DTS-HD Master Audio track's lossy 5.1 core, which the lossy result can't
/// tell from the whole; of TrueHD, the substream mastered with that many
/// channels (Blu-rays carry a 2.0 and a 5.1 one inside the 7.1), which the
/// decoder falls back from to the whole where it's missing.
fn partial_decode(src: &MediaStream, channels: u32) -> Option<(&'static str, &'static str)> {
    let src_channels = src.channels.unwrap_or(2);
    match src.codec.as_str() {
        "dts" if channels <= 6 && src.profile.as_deref().is_some_and(|p| p.contains("MA")) => Some(("core_only", "1")),
        "truehd" if channels <= 2 && src_channels > 2 => Some(("downmix", "stereo")),
        "truehd" if channels <= 6 && src_channels > 6 => Some(("downmix", "5.1")),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub enum Burn {
    /// Bitmap subtitle stream of the input (PGS, VobSub, DVB).
    Image { stream_index: i64, label: String },
    /// Bitmap subtitle file (`.sup`), added as a second input.
    ImageFile { path: PathBuf, label: String },
    /// Text subtitles rendered by libass from `file_name` inside the job dir,
    /// with the fonts attached to the file in `fonts_dir` (set once they
    /// are read, see [`Plan::use_fonts`]).
    Text { source: TextSource, file_name: String, fonts_dir: Option<PathBuf>, label: String },
}

#[derive(Debug, Clone)]
pub enum TextSource {
    Embedded(i64),
    File(PathBuf),
}

impl Burn {
    pub fn label(&self) -> &str {
        match self {
            Burn::Image { label, .. } | Burn::ImageFile { label, .. } | Burn::Text { label, .. } => label,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub duration_ms: i64,
    /// Segment start times in ms; `boundaries[segment_count]` is the duration.
    pub boundaries: Vec<i64>,
    /// Absolute split times passed to the segment muxer (slightly before each
    /// boundary to absorb timestamp jitter). `split_at[k]` belongs to boundary k.
    pub split_at: Vec<i64>,
    /// Where a process starting at boundary k seeks (`-ss`): the boundary
    /// itself when transcoding, a little past the boundary keyframe when
    /// remuxing (see [`remux_seek_points`]).
    pub seek_at: Vec<i64>,
    pub segment_seconds: f64,
    pub video: Option<VideoOut>,
    pub audio: Option<AudioOut>,
    pub burn: Option<Burn>,
    pub throttle: bool,
    /// A throttled read catches up faster when it falls behind ([`READRATE_CATCHUP`]).
    pub catchup: bool,
    pub warnings: Vec<String>,
    /// How its segments are packaged (see [`Plan::build`]).
    pub segment_format: SegmentFormat,
    /// Whether a process that starts past the beginning may read its sound
    /// from an input of its own (see [`Plan::ffmpeg_args`]). Not from an
    /// address ([`crate::source`]): it would be asked twice at once, where
    /// whoever relays the media keeps one connection to it. Nor from a file
    /// whose timestamps may jump ([`timestamps_jump`]): FFmpeg sets a jump
    /// right an input at a time, by the stream that meets it, and the
    /// sound read apart would come loose from the picture. Nor copied sound
    /// where FFmpeg's `noise` filter has no `drop` to cut it with
    /// ([`Capabilities::noise_drop`]).
    pub sound_read_apart: bool,
    /// The first segment past the picture's end, in a film whose sound goes
    /// on ([`TrackEnds`]): from there on the last picture stays.
    pub held_from: Option<u32>,
    /// Where converted sound ends before the film does ([`TrackEnds`]):
    /// from there on there is silence.
    pub sound_ends: Option<i64>,
    /// The last keyframe of copied video that ends before the sound does,
    /// copied into a file of its own, as a list that shows it for as long as
    /// it stays ([`Plan::stills_list`]): made with the job.
    pub still: Option<PathBuf>,
    /// How long before it is shown a keyframe of copied video comes in the
    /// file, and with it the cut between two segments of a process: the
    /// sound of a segment ends that much before its picture. Read where one
    /// of the two ends before the film does (0: not known).
    pub decode_delay_ms: i64,
    /// Whether FFmpeg can cut a copied track at a time
    /// ([`Capabilities::noise_drop`]).
    pub cuts_copies: bool,
    /// Whether a seek in the file goes by its picture's times alone, as it
    /// has no index: past the picture's end it lands anywhere.
    pub seeks_by_picture: bool,
}

/// Where a film ends. The container says how long the longest of its tracks
/// is, a subtitle's included, and a player asks for all of that. But a film
/// ends where the last of its picture and sound does, and until there every
/// segment holds both: a player given one without a track it had before
/// stops there, or asks for it again and again. A track that ends before is
/// carried on, sound with silence and the picture with its last, as players
/// of whole files do.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TrackEnds {
    film_ms: i64,
    /// Where the last of them ends, which the container may put a little
    /// later.
    last_ms: i64,
    /// Where the picture ends, or the sound, where it is known to be before
    /// the other does.
    picture_ms: Option<i64>,
    sound_ms: Option<i64>,
}

impl TrackEnds {
    /// Those of the tracks a job takes, of `media`: none of them after what
    /// the container says. A track that agrees with that, but for a part of
    /// a segment too short for one of its own ([`uniform_layout`]), leaves
    /// the film as long as that. Nothing is taken for ended where one of the
    /// tracks doesn't say ([`MediaStream::ends_ms`]).
    fn of(media: &MediaInfo, tracks: [Option<&MediaStream>; 2], duration_ms: i64, target_ms: i64) -> Self {
        let whole = Self { film_ms: duration_ms, last_ms: duration_ms, picture_ms: None, sound_ms: None };
        let end_of = |s: &MediaStream| media.stream(s.index)?.ends_ms.filter(|end| *end > 0);
        let ends = tracks.map(|track| track.map(|s| end_of(s).map(|end| end.min(duration_ms))));
        if ends.contains(&Some(None)) {
            return whole;
        }
        let [picture, sound] = ends.map(Option::flatten);
        let Some(last) = picture.max(sound) else { return whole };
        let film_ms = if duration_ms - last < target_ms / 4 { duration_ms } else { last };
        let before = |end: Option<i64>| end.filter(|end| *end < last);
        Self { film_ms, last_ms: last, picture_ms: before(picture), sound_ms: before(sound) }
    }
}

/// A track that ends no more than this before the film isn't carried on (ms):
/// its last segment goes on to the film's end instead, as what a player has
/// of the track nearly does.
const JOINED_END_MS: i64 = transcoder_api::PICTURE_HELD_MS;
/// The same for copied sound, which can't be carried on: past it, all of it
/// is converted (by the server's choice, which knows what the device takes,
/// where its media info says so).
const JOINED_COPY_MS: i64 = transcoder_api::SOUND_COPIED_MS;
/// Least of a track a segment has to hold where it ends (ms): a few of the
/// sound's packets, or of the picture's frames.
const LEAST_TRACK_MS: i64 = 250;
/// Converted sound that ends within this of the film's end is left as it is.
const SOUND_AGREES_MS: i64 = 500;
/// More than a file's times go forward by at once (s), for FFmpeg's
/// `-dts_delta_threshold`, which takes 10 for a jump.
const NO_JUMP_SECS: &str = "10000000";
/// How long after copied video silence starts (ms): an encoder's first packet
/// is that much before its first sound, a frame of AAC, and would come before
/// the last of the process before. Players take packets that go back for a
/// broken stream.
const SILENCE_LATE_MS: i64 = 24;
/// How much longer a process that cuts its sound itself may go on, for the
/// sound to get there (ms).
const SOUND_LATE_MS: i64 = 2_000;
/// How far before its end the picture is decoded for its last frame (ms).
const LAST_FRAME_MS: i64 = 2_000;
/// The same in a file without an index, where a seek doesn't go to a keyframe
/// but anywhere: at least, and as many frames as there are from one to the
/// next at most, with some to spare (x264 puts one every 250).
const LAST_FRAME_UNINDEXED_MS: i64 = 12_000;
const KEYFRAME_FRAMES: f64 = 300.0;

/// How long before a remux's first keyframe its sound may start, as it came
/// before that in the file (ms).
const EARLY_SOUND_MS: i64 = 500;

/// The bitstream filter that ends copied sound at `ms`.
fn sound_until(ms: i64) -> String {
    format!("noise=drop=gte(pts*tb\\,{})", secs(ms))
}

/// The bitstream filter that starts copied sound at `ms`.
fn sound_from(ms: i64) -> String {
    format!("noise=drop=lt(pts*tb\\,{})", signed_secs(ms))
}

/// The bitstream filter that ends copied video before the keyframe at `ms`.
/// (`-t` would let that one through, which comes before it is shown.)
fn picture_until(ms: i64) -> String {
    format!("noise=drop=if(ld(0)\\,1\\,st(0\\,key*gte(pts*tb\\,{})))", signed_secs(ms - STILL_JITTER_MS))
}

/// How a copied keyframe that stays is shown again in a segment (ms): once a
/// second or a little more often, and in MPEG-TS twice right before its end.
/// MPEG-TS doesn't say how long a frame is shown: a player has a segment's
/// last two only once it has the next segment, and one that waits at a seek
/// into what they fill (Chrome's own) never asks for that. fMP4 says, and has
/// none so close to the film's end: Chrome's own player stops at an error
/// when it seeks back from there (docs/TRANSCODER.md, "Where a film ends").
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stills {
    segment_ms: f64,
    /// Of those that come evenly.
    even: i64,
    /// Of those right before its end.
    at_end: i64,
}

/// How far before a segment's end those at its end are, and apart (ms).
const STILL_LAST_MS: i64 = 60;
/// How far before its time a keyframe may come and still be a segment's
/// first (ms).
const STILL_JITTER_MS: i64 = 20;

impl Stills {
    fn of(segment_ms: f64, format: SegmentFormat) -> Self {
        let at_end = if format == SegmentFormat::Ts { 2 } else { 0 };
        Self { segment_ms, even: (segment_ms / 1000.0).ceil().max(1.0) as i64, at_end }
    }

    fn a_segment(self) -> i64 {
        self.even + self.at_end
    }

    /// The bitstream filter that gives each its times, decoded `delay_ms`
    /// before it is shown.
    fn times(self, delay_ms: i64) -> String {
        let Self { segment_ms, even, at_end } = self;
        let (all, whole) = (self.a_segment(), segment_ms / 1000.0);
        let (every, last) = (whole / even as f64, secs(STILL_LAST_MS));
        // Which it is in its segment, and when that one starts.
        let set = format!("st(0\\,mod(N\\,{all}))*0+floor(N/{all})*{whole}");
        let at = format!("if(lt(ld(0)\\,{even})\\,ld(0)*{every}\\,{whole}-({all}-ld(0))*{last})");
        let lasts = format!(
            "if(lt(ld(0)\\,{})\\,{every}\\,if(lt(ld(0)\\,{even})\\,{every}-{at_end}*{last}\\,{last}))",
            even - 1
        );
        format!(
            "setts=pts=({set}+{at})/TB:dts=({set}+{at}-{})/TB:duration=(st(0\\,mod(N\\,{all}))*0+{lasts})/TB",
            secs(delay_ms)
        )
    }
}

/// The kind of file a copied keyframe is kept in, where copying it from there
/// gives what copying it from the film does: the film's own.
pub fn still_format(media: &MediaInfo) -> Option<&'static str> {
    let name = media.format_name.as_deref()?;
    let is = |kind: &str| name.split(',').any(|n| n == kind);
    match () {
        () if is("matroska") => Some("matroska"),
        () if is("mov") => Some("mp4"),
        () if is("mpegts") => Some("mpegts"),
        () => None,
    }
}

impl Plan {
    pub fn segment_count(&self) -> u32 {
        (self.boundaries.len() - 1) as u32
    }

    /// Burned-in text subtitles are drawn with the fonts in `dir` (those
    /// attached to the file) besides the system's.
    pub fn use_fonts(&mut self, dir: Option<PathBuf>) {
        if let Some(Burn::Text { fonts_dir, .. }) = &mut self.burn {
            *fonts_dir = dir;
        }
    }

    pub fn segment_for(&self, position_ms: i64) -> u32 {
        let idx = self.boundaries.partition_point(|&b| b <= position_ms);
        (idx.saturating_sub(1) as u32).min(self.segment_count().saturating_sub(1))
    }

    pub fn build(req: &JobRequest, media: &MediaInfo, ff: &Ffmpeg, keyframes: Option<&[i64]>) -> Result<Plan, String> {
        let duration_ms = media.duration_ms.filter(|d| *d > 0).ok_or("media duration is unknown")?;
        if duration_ms > MAX_DURATION_MS {
            return Err(format!("a media duration of {} days is not plausible", duration_ms / 86_400_000));
        }
        let requested =
            req.segment_seconds.filter(|s| s.is_finite()).unwrap_or(DEFAULT_SEGMENT_SECONDS).clamp(1.0, 10.0);
        let source_video = media_video(media, req).filter(|_| req.video.is_some());
        let source_audio = media_audio(media, req).filter(|_| req.audio.is_some());
        // Very long files get longer segments rather than more of them.
        let target_ms = ((requested * 1000.0).round() as i64).max((duration_ms + MAX_SEGMENTS - 1) / MAX_SEGMENTS);
        let segment_seconds = target_ms as f64 / 1000.0;
        let ends = TrackEnds::of(media, [source_video, source_audio], duration_ms, target_ms);
        let duration_ms = ends.film_ms;
        let mut warnings = Vec::new();

        // ---- subtitle burn-in ----
        let burn = match &req.subtitle {
            None => None,
            Some(sub) => Some(resolve_burn(sub, media, ff)?),
        };

        // ---- video ----
        let video = match (&req.video, source_video) {
            (Some(vreq), Some(src)) => {
                // A picture shown turned (a phone's portrait video, stored
                // as landscape frames) is planned at the size it is shown:
                // FFmpeg turns the frames that come to memory before the
                // filters (`-autorotate`, its default), and only those.
                let turned = src.rotation_degrees() != 0;
                let (coded_width, coded_height) = (src.width.unwrap_or(1920), src.height.unwrap_or(1080));
                let (src_width, src_height) =
                    if src.shown_sideways() { (coded_height, coded_width) } else { (coded_width, coded_height) };
                let want_copy = vreq.mode == VideoMode::Copy && burn.is_none();
                let copy = want_copy && !turned && keyframes.is_some_and(|k| !k.is_empty());
                if want_copy && turned {
                    // MPEG-TS has no display matrix: copied, it plays on its side.
                    warnings.push(
                        "the picture is turned, which HLS segments can't say: transcoding instead of remuxing".into(),
                    );
                } else if want_copy && !copy {
                    warnings.push("keyframe index not ready yet: transcoding instead of remuxing".into());
                }
                if copy {
                    let dv_hevc = src.dynamic_range() == DynamicRange::DolbyVision && src.codec == "hevc";
                    let dolby_vision = dv_hevc.then_some(match vreq.dolby_vision {
                        DolbyVisionMode::To81 if src.dv_profile != Some(7) => DolbyVisionMode::Signal,
                        mode => mode,
                    });
                    Some(VideoOut {
                        stream_index: src.index,
                        copy: true,
                        encoder: None,
                        codec: vreq.codec,
                        src_width,
                        src_height,
                        width: src_width,
                        height: src_height,
                        frame_rate: frame_rate(src),
                        bitrate_kbps: 0,
                        tonemap: None,
                        tonemap_quality: TonemapQuality::High,
                        tonemap_input: None,
                        libplacebo_asked: false,
                        qsv_base_layer: false,
                        opencl_dovi: false,
                        opencl_hdr10: false,
                        base_layer_only: false,
                        dolby_vision_only: false,
                        opencl_bt2390: false,
                        cpu_tonemap: CpuTonemap::Zimg,
                        opencl_first: false,
                        unknown_peak: false,
                        placebo_fallback_peak: false,
                        amf_upload: false,
                        vui_primaries: None,
                        sample_aspect: None,
                        hw_decode: None,
                        qsv_fallback_decode: None,
                        gpu_scale: None,
                        rga_turn: None,
                        deinterlace: false,
                        preset: String::new(),
                        pipeline: Pipeline::Software,
                        dolby_vision,
                        strip_hdr10plus: vreq.strip_hdr10plus && src.codec == "hevc",
                        hevc: src.codec == "hevc",
                        dvh1: dolby_vision == Some(DolbyVisionMode::Signal) && src.dv_profile == Some(5),
                        hdr: None,
                    })
                } else {
                    let (width, height) = fit(src_width, src_height, vreq.max_width, vreq.max_height);
                    // The bitrate asked for, else the one its size gets.
                    let bitrate =
                        vreq.max_bitrate_kbps.map_or_else(|| default_video_kbps(width, height), |max| max.max(300));
                    let accel = req.options.hwaccel;
                    let kept = hdr_output(vreq, src, burn.is_some(), ff, accel, &mut warnings);
                    let hdr = kept.map(|(hdr, _)| hdr);
                    let mut encoder = match kept {
                        Some((_, encoder)) => encoder.clone(),
                        None => {
                            let (encoder, warning) = ff.pick_encoder(vreq.codec, accel);
                            warnings.extend(warning);
                            encoder.cloned().ok_or("no working video encoder found (is ffmpeg installed?)")?
                        }
                    };
                    // Larger than the hardware encoder makes (Rockchip's on
                    // RK3568, past 1080p): the software encoder, rather than
                    // fail on the GPU twice first (#306). Rockchip's decoder
                    // still brings it frames, as it does a software encoder
                    // standing in.
                    let mut too_large = None;
                    if !encoder.fits(width, height)
                        && let Some(software) = ff.software_encoder_for(vreq.codec, encoder.main10 && hdr.is_some())
                    {
                        warnings.push(format!(
                            "{} encodes up to {}: encoding {width}×{height} with {}",
                            encoder.name,
                            encoder.sizes().unwrap_or_default(),
                            software.name
                        ));
                        too_large = Some(std::mem::replace(&mut encoder, software.clone()));
                    }
                    let range = src.dynamic_range();
                    // Profile 7's full enhancement layer, which FFmpeg as
                    // released doesn't read: the video is its HDR10 base
                    // layer to every choice below, its Dolby Vision
                    // metadata left unread. That metadata's brightness is
                    // of the picture with the layer.
                    let fel_base = has_full_enhancement_layer(src);
                    let hardware_decoding = req.options.hardware_decoding;
                    let tonemap = match hdr {
                        // libplacebo converts between HDR formats; nothing
                        // is needed for frames in the output's already.
                        Some(hdr) => hdr.convert.then_some(Tonemapper::Libplacebo),
                        None if range.is_hdr() => {
                            let (mode, dv5) = (req.options.tonemap, src.is_dolby_vision_only());
                            let vaapi = encoder.accel == HwAccel::Vaapi;
                            let (mut choice, mut w) = ff.pick_tonemapper(mode, dv5, vaapi);
                            // A VAAPI encoder takes the frames of some tone
                            // mappers only. Where that would lose the picture
                            // (no tone mapping, or Dolby Vision 5's colors),
                            // the software encoder takes them instead.
                            let (any, any_w) = ff.pick_tonemapper(mode, dv5, false);
                            let reshapes = |t: Option<Tonemapper>| t.is_some_and(|t| ff.reshapes_dolby_vision(t));
                            let lost =
                                (choice.is_none() && any.is_some()) || (dv5 && reshapes(any) && !reshapes(choice));
                            if let Some(software) = ff.software_encoder_for(vreq.codec, false).filter(|_| vaapi && lost)
                            {
                                let mapper = any.map_or("", |m| m.as_str());
                                warnings.push(format!(
                                    "{mapper}'s frames don't reach the VAAPI encoder: encoding with {}",
                                    software.name
                                ));
                                encoder = software.clone();
                                (choice, w) = (any, any_w);
                            }
                            warnings.extend(w);
                            choice
                        }
                        None => None,
                    };
                    let cpu_tonemap = CpuTonemap::of(Some(src), &ff.caps);
                    let vaapi = encoder.accel == HwAccel::Vaapi;
                    let deinterlace = src.interlaced == Some(true);
                    let key = src.decode_key();
                    let tonemap_input = match tonemap {
                        Some(Tonemapper::Zscale | Tonemapper::Opencl | Tonemapper::Libplacebo) => untagged_hdr_fix(src),
                        _ => None,
                    };
                    // Before a VAAPI encoder, Vulkan's device is made from VAAPI's.
                    let vulkan_decode = if vaapi { &ff.caps.vaapi_vulkan_decode } else { &ff.caps.vulkan_decode };
                    // Quick Sync lays picture subtitles over 8-bit SDR
                    // without the frames leaving the GPU, where its start-up
                    // test passed (`qsv_overlay`): at the source's size,
                    // scaled after (laid over frames its scaler had made
                    // smaller, FFmpeg 9.0 ran out of memory on Windows).
                    let qsv_burns = ff.caps.qsv_overlay
                        && encoder.accel == HwAccel::Qsv
                        && hdr.is_none()
                        && src.video_bit_depth().unwrap_or(8) <= 8
                        && burn.as_ref().is_some_and(|b| !matches!(b, Burn::Text { .. }));
                    // NVIDIA's GPU and the Mac's lay subtitles on without the
                    // frames leaving them too, where their start-up tests
                    // passed: pictures with `overlay_cuda` or
                    // `overlay_videotoolbox`, text drawn by `subtitles_cuda`
                    // or `subtitles_videotoolbox`. Over SDR only: HDR kept
                    // gets them on the CPU.
                    let own_burns = |accel: HwAccel| {
                        let (pictures, text) = match accel {
                            HwAccel::Nvenc => (ff.caps.cuda_overlay, ff.caps.cuda_subtitles),
                            HwAccel::Videotoolbox => (ff.caps.vt_overlay, ff.caps.vt_subtitles),
                            _ => (false, false),
                        };
                        hdr.is_none()
                            && match burn {
                                None => true,
                                Some(Burn::Text { .. }) => text,
                                Some(_) => pictures,
                            }
                    };
                    // RGA scales Rockchip's frames within its limits only,
                    // as they are decoded, before it turns them.
                    let rga = if src.shown_sideways() {
                        rga_fits((coded_width, coded_height), (height, width))
                    } else {
                        rga_fits((coded_width, coded_height), (width, height))
                    };
                    let on_rkmpp = |e: &EncoderInfo| e.accel == HwAccel::Rkmpp && e.hardware;
                    let rockchip_job = on_rkmpp(&encoder) || too_large.as_ref().is_some_and(on_rkmpp);
                    // A picture shown turned stays on the chip where RGA
                    // turns it as it scales, by a quarter or a half turn,
                    // where its display matrix is known not to mirror it as
                    // well, which only FFmpeg's turning follows. Other
                    // turned frames stay in memory, where FFmpeg turns them.
                    let rga_turn = (turned && rockchip_job && ff.caps.rga_turns && src.mirrored == Some(false))
                        .then(|| rga_transpose(src.rotation_degrees()))
                        .flatten();
                    let turned_in_memory = turned && rga_turn.is_none();
                    let pipeline = if !hardware_decoding || deinterlace || turned_in_memory {
                        Pipeline::Software
                    } else if tonemap == Some(Tonemapper::Libplacebo) && vulkan_decode.contains(&key) && !turned {
                        // Encoding on Vulkan too only when asked for: browsers
                        // don't play what h264_vulkan makes of 4K (and of
                        // anything, with B-frames). The frames go to the
                        // usual encoder after one download instead.
                        let encode_on_gpu = ff.caps.vulkan_encode
                            && burn.is_none()
                            && vreq.codec == VideoCodec::H264
                            && req.options.hwaccel == HwAccel::Vulkan;
                        Pipeline::Vulkan { encode_on_gpu }
                    } else if tonemap.is_none() && (burn.is_none() || qsv_burns || own_burns(encoder.accel)) {
                        // HDR in 10 bits stays on the GPU with CUDA, and with
                        // Quick Sync where its start-up test passed in 10
                        // bits; the others scale on the CPU. Quick Sync lays
                        // picture subtitles on SDR itself, NVIDIA's GPU and
                        // the Mac's those it can (`own_burns`).
                        ff.caps
                            .gpu_pipelines
                            .iter()
                            .filter(|p| hdr.is_none() || p.accel == HwAccel::Nvenc || p.main10.contains(&key))
                            // Rockchip's frames come to memory too, for a
                            // software encoder standing in for MPP's.
                            .filter(|p| p.accel != HwAccel::Rkmpp || (rga && p.to_memory.contains(&key)))
                            .find(|p| p.accel == encoder.accel && p.codecs.contains(&key))
                            .map_or(Pipeline::Software, |p| match p.accel {
                                HwAccel::Amf => Pipeline::D3d11 { encode_on_gpu: true },
                                accel => Pipeline::Gpu(accel),
                            })
                    } else {
                        Pipeline::Software
                    };
                    let amf_upload = ff.caps.amf_upload
                        && encoder.accel == HwAccel::Amf
                        && pipeline == Pipeline::Software
                        && tonemap != Some(Tonemapper::Opencl);
                    let ten_bits = tonemap.is_some() || hdr.is_some();
                    let qsv_decodes = |accel: HwAccel| {
                        accel == HwAccel::Qsv
                            && ff.caps.gpu_pipelines.iter().any(|p| p.accel == accel && p.codecs.contains(&key))
                    };
                    // Quick Sync decodes the frames that come to memory
                    // itself, its scaler bringing them down at the output's
                    // size, where Direct3D 11's decoder copies them whole (25
                    // MB a frame of 4K HDR) and some drivers give it no HEVC
                    // at all, and VAAPI's scales none in 10 bits. Not 8-bit
                    // video kept at its size: Quick Sync's copy to memory
                    // costs the CPU more than Direct3D's.
                    // Nor Dolby Vision that libplacebo or OpenCL tone maps,
                    // nor profile 5 that `tonemapx` reshapes, nor HDR10+
                    // that libplacebo does: Quick Sync's decoder reads none
                    // of that metadata. OpenCL reads no HDR10+,
                    // only the static HDR10 metadata that Quick Sync's and
                    // Rockchip's decoders bring too: HDR10+ is HDR10 to it.
                    let resized = (width, height) != (src_width, src_height);
                    let dolby_vision_metadata = range == DynamicRange::DolbyVision && !fel_base;
                    let has_scene_metadata =
                        dolby_vision_metadata || range == DynamicRange::Hdr10plus || src.hdr10plus == Some(true);
                    let scene_metadata = has_scene_metadata && tonemap == Some(Tonemapper::Libplacebo);
                    let metadata_read = scene_metadata
                        || (dolby_vision_metadata && tonemap == Some(Tonemapper::Opencl))
                        || (tonemap == Some(Tonemapper::Zscale) && cpu_tonemap.reshapes());
                    let qsv_first = qsv_decodes(encoder.accel)
                        && !deinterlace
                        && !turned
                        && !metadata_read
                        && (resized || ten_bits || src.video_bit_depth().unwrap_or(8) > 8);
                    // What Quick Sync could take over where the computer
                    // falls behind: the HDR10 picture under that metadata.
                    // Not from Vulkan, which decodes it straight into
                    // libplacebo's memory with its metadata.
                    let qsv_base_layer = scene_metadata
                        && pipeline == Pipeline::Software
                        && hdr.is_none()
                        && src.has_hdr10_base()
                        && hardware_decoding
                        && qsv_decodes(encoder.accel)
                        && !deinterlace
                        && !turned;
                    // Rockchip's decoder brings frames that come to memory
                    // through RGA, in 8 bits, or in 10 for the tone mapper
                    // where RGA makes P010 (RGA3), never in its own packed
                    // 10-bit format: where its tests didn't pass for the
                    // video, or RGA can't take its size, the CPU decodes.
                    // Dolby Vision tone mapped by its metadata, as above,
                    // only where its start-up test saw RGA bring the
                    // metadata it reads from 10-bit HEVC to memory with
                    // every frame (`rkmpp_dovi`), from files whose packets
                    // have presentation times, by which it matches the
                    // metadata to the frames. Never what libplacebo reads
                    // metadata of, which it doesn't tone map; HDR10+'s only
                    // FFmpeg's own decoder brings.
                    // What Rockchip's start-up tests brought to memory.
                    let rkmpp = ff.caps.gpu_pipelines.iter().find(|p| p.accel == HwAccel::Rkmpp);
                    let rkmpp_to_memory = rkmpp.is_some_and(|p| p.to_memory.contains(&key));
                    let timed = matches!(media.container.as_deref(), Some("mkv" | "mp4" | "mov" | "m4v" | "ts"));
                    let rkmpp_reads_dovi = ff.caps.rkmpp_dovi && key == "hevc10" && timed && !scene_metadata;
                    let rkmpp_decodes = rockchip_job
                        && !deinterlace
                        && !turned_in_memory
                        && rga
                        && (!metadata_read || rkmpp_reads_dovi)
                        && rkmpp_to_memory
                        && (!ten_bits || rkmpp.is_some_and(|p| p.p010.contains(&key)));
                    // HDR made SDR by NVIDIA's GPU or the Mac's own tone
                    // mapper, where its start-up test passed (`cuda_tonemap`,
                    // `vt_tonemap`): from its decoder into its encoder without
                    // the frames leaving it, with BT.2390 and profile 5's
                    // reshaping, in Automatic in place of OpenCL, which gets
                    // them through memory, and of the CPU. libplacebo, where
                    // it tone maps, goes on doing so: it reads HDR10+ too. Not
                    // where the GPU can't lay the subtitles on, nor without
                    // the CPU's tone mapping, which takes over where the GPU's
                    // decoder or encoder fails. Nor where the frames are
                    // tagged neither PQ nor HLG (Dolby Vision's profile 8.2,
                    // over an SDR base layer), which these tone mappers
                    // refuse; untagged ones are tagged PQ.
                    let own_tonemapper = ff.own_tonemapper(encoder.accel).filter(|_| {
                        req.options.tonemap == TonemapMode::Auto
                            && range.is_hdr()
                            && hdr_transfer(src)
                            && hdr.is_none()
                            && tonemap != Some(Tonemapper::Libplacebo)
                            && encoder.hardware
                            && hardware_decoding
                            && !deinterlace
                            && !turned
                            && own_burns(encoder.accel)
                            && ff.caps.tonemappers.contains(&Tonemapper::Zscale)
                            && ff.caps.gpu_pipelines.iter().any(|p| p.accel == encoder.accel && p.codecs.contains(&key))
                    });
                    let (tonemap, pipeline, tonemap_input) = match own_tonemapper {
                        Some(own) => {
                            // It reshapes profile 5 itself.
                            warnings.retain(|w| w != crate::ffmpeg::DOLBY_VISION_P5_OFF_COLORS);
                            (Some(own), Pipeline::Gpu(encoder.accel), untagged_hdr_fix(src))
                        }
                        None => (tonemap, pipeline, tonemap_input),
                    };
                    let hw_decode = match pipeline {
                        Pipeline::Vulkan { .. } => Some("vulkan".to_owned()),
                        Pipeline::D3d11 { .. } => Some("d3d11va".to_owned()),
                        Pipeline::Gpu(accel) => Some(gpu_decoder_name(accel).to_owned()),
                        Pipeline::Software if hardware_decoding && qsv_first => Some("qsv".to_owned()),
                        Pipeline::Software if hardware_decoding && rkmpp_decodes => Some("rkmpp".to_owned()),
                        Pipeline::Software if hardware_decoding => pick_hw_decoder(ff, &encoder),
                        Pipeline::Software => None,
                    };
                    // Why Rockchip's encoder gets frames the CPU decoded, which
                    // takes most of a board's cores at 4K: the job says so,
                    // as the conditions above go.
                    if rockchip_job && hw_decode.is_none() {
                        let why = if !hardware_decoding {
                            "hardware decoding is off".to_owned()
                        } else if deinterlace {
                            "the video is interlaced".to_owned()
                        } else if turned_in_memory && !ff.caps.rga_turns {
                            "the picture is turned, and no start-up test showed RGA turning it".to_owned()
                        } else if turned_in_memory && rga_transpose(src.rotation_degrees()).is_none() {
                            format!(
                                "the picture is turned by {} degrees, which RGA doesn't turn",
                                src.rotation_degrees()
                            )
                        } else if turned_in_memory && src.mirrored == Some(true) {
                            "the picture is mirrored as well as turned, which RGA's turning doesn't follow".to_owned()
                        } else if turned_in_memory {
                            "the picture is turned, and its probe didn't say whether it is mirrored too".to_owned()
                        } else if !rga && coded_width < RGA_MIN_WIDTH {
                            format!(
                                "RGA takes no video under {RGA_MIN_WIDTH} pixels wide ({coded_width}x{coded_height})"
                            )
                        } else if !rga {
                            format!(
                                "RGA scales {RGA_MAX_SCALE} times at most, not {src_width}x{src_height} to \
                                 {width}x{height}"
                            )
                        } else if metadata_read && dolby_vision_metadata && !rkmpp_reads_dovi {
                            if scene_metadata {
                                "libplacebo reads its Dolby Vision metadata, from FFmpeg's decoder alone".to_owned()
                            } else if key != "hevc10" {
                                format!(
                                    "the tone mapper reads its Dolby Vision metadata, which Rockchip's decoder reads \
                                     from 10-bit HEVC alone, not {key}"
                                )
                            } else if !timed && ff.caps.rkmpp_dovi {
                                "the tone mapper reads its Dolby Vision metadata, which Rockchip's decoder matches to \
                                 frames by presentation times this file's packets may not have"
                                    .to_owned()
                            } else {
                                "the tone mapper reads its Dolby Vision metadata, and no start-up test showed \
                                 Rockchip's decoder bringing it"
                                    .to_owned()
                            }
                        } else if metadata_read && !dolby_vision_metadata {
                            "the tone mapper reads its HDR10+ metadata, which only FFmpeg's decoder brings".to_owned()
                        } else if !rkmpp_to_memory && rkmpp.is_some_and(|p| p.codecs.contains(&key)) {
                            format!("no start-up test showed RGA bringing {key} to memory")
                        } else if !rkmpp_to_memory
                            && ff.caps.rockchip_chip_unknown
                            && matches!(key.as_str(), "hevc" | "hevc10" | "vp9" | "vp9-10" | "av1")
                        {
                            // MPP takes the chip for an older one, which has
                            // these codecs' decoders; the start-up log says
                            // which Docker option is missing.
                            "Rockchip's MPP can't read the device tree, so it decodes no HEVC, VP9 or AV1".to_owned()
                        } else if !rkmpp_to_memory {
                            format!("no start-up test showed Rockchip's decoder taking {key}")
                        } else {
                            format!("no start-up test showed RGA bringing {key} to memory in 10 bits (P010)")
                        };
                        warnings.push(format!("{CPU_DECODING_WARNING}{why}"));
                    }
                    // Frames that come to memory are scaled by the GPU that
                    // decoded them first, where its pipeline handles the codec;
                    // not those deinterlaced (by fields, at their own size)
                    // nor those libplacebo scales as it tone maps, except
                    // Quick Sync's, which come to memory through its scaler
                    // anyway (a software encoder standing in for its own too).
                    // VAAPI's scaler in 8 bits only: its start-up test makes
                    // NV12, and 10 bits on the GPU were tried with CUDA and
                    // Quick Sync alone. Rockchip's decodes only what RGA
                    // brings to memory (above), as Quick Sync's.
                    let gpu_scale = match hw_decode.as_deref() {
                        Some("cuda") => Some(HwAccel::Nvenc),
                        Some("vaapi") if !ten_bits => Some(HwAccel::Vaapi),
                        Some("qsv") => Some(HwAccel::Qsv),
                        Some("rkmpp") => Some(HwAccel::Rkmpp),
                        _ => None,
                    }
                    .filter(|accel| {
                        !deinterlace
                            && !turned_in_memory
                            && (tonemap != Some(Tonemapper::Libplacebo)
                                || matches!(accel, HwAccel::Qsv | HwAccel::Rkmpp))
                            // Rockchip's by its own test of frames to memory.
                            && match accel {
                                HwAccel::Rkmpp => rkmpp_to_memory,
                                _ => ff.caps.gpu_pipelines.iter().any(|p| p.accel == *accel && p.codecs.contains(&key)),
                            }
                    });
                    // Dolby Vision that OpenCL could tone map by its metadata
                    // where libplacebo can't keep up, unless libplacebo is
                    // asked for: profile 5, and profiles 7 and 8 over an
                    // HDR10 base layer, in 10-bit HEVC as the start-up test
                    // tried it, from FFmpeg's decoder on Direct3D 11 into
                    // Quick Sync's encoder.
                    let opencl_dovi = ff.caps.qsv_opencl_dovi
                        && scene_metadata
                        && range == DynamicRange::DolbyVision
                        && !fel_base
                        && (src.dv_profile == Some(5)
                            || (matches!(src.dv_profile, Some(7 | 8)) && src.has_hdr10_base()))
                        && key == "hevc10"
                        && req.options.tonemap != TonemapMode::Libplacebo
                        && pipeline == Pipeline::Software
                        && hdr.is_none()
                        && hw_decode.as_deref() == Some("d3d11va")
                        && encoder.accel == HwAccel::Qsv
                        && encoder.hardware
                        && !deinterlace
                        && !turned;
                    // HDR10 and HDR10+ the same way, by HDR10's static
                    // metadata (OpenCL reads no HDR10+), where their own
                    // start-up test passed: HDR10 from the start
                    // ([`VideoOut::opencl_first`]), HDR10+ where libplacebo
                    // can't keep up, before Quick Sync's own tone mapping,
                    // whose picture was 19 dB off libplacebo's on a film
                    // and a sixth darker, where OpenCL's comes within 30
                    // ([`OPENCL_BT2390`]); and OpenCL takes HDR10 that says
                    // nothing of its brightness, which Quick Sync's passes
                    // through untouched. From Quick Sync's decoder as planned
                    // (FFmpeg's for HDR10+, which libplacebo reads), from
                    // FFmpeg's on Direct3D 11 on OpenCL. Not HLG, which
                    // OpenCL makes darker than libplacebo does.
                    let opencl_hdr10 = cfg!(windows)
                        && ff.caps.qsv_opencl_hdr10
                        && matches!(range, DynamicRange::Hdr10 | DynamicRange::Hdr10plus)
                        && tonemap == Some(Tonemapper::Libplacebo)
                        && key == "hevc10"
                        && req.options.tonemap != TonemapMode::Libplacebo
                        && pipeline == Pipeline::Software
                        && hdr.is_none()
                        && matches!(hw_decode.as_deref(), Some("qsv" | "d3d11va"))
                        && encoder.accel == HwAccel::Qsv
                        && encoder.hardware
                        && !deinterlace
                        && !turned;
                    // Also where a share hands Quick Sync the base layer.
                    let qsv_fallback_decode = (hw_decode.as_deref() == Some("qsv") || qsv_base_layer)
                        .then(|| pick_hw_decoder(ff, &encoder))
                        .flatten();
                    let encoder = match pipeline {
                        Pipeline::Vulkan { encode_on_gpu: true } => vulkan_encoder(),
                        _ => encoder,
                    };
                    Some(VideoOut {
                        stream_index: src.index,
                        copy: false,
                        codec: vreq.codec,
                        src_width,
                        src_height,
                        width,
                        height,
                        frame_rate: frame_rate(src),
                        bitrate_kbps: bitrate,
                        tonemap,
                        // Alone on the GPU: a job counts the others (see
                        // `Plan::share_tonemapping`).
                        tonemap_quality: quality_for(&ff.caps, need_of(src, width, height, opencl_dovi)),
                        tonemap_input,
                        libplacebo_asked: req.options.tonemap == TonemapMode::Libplacebo,
                        qsv_base_layer,
                        opencl_dovi,
                        opencl_hdr10,
                        base_layer_only: fel_base,
                        dolby_vision_only: src.is_dolby_vision_only(),
                        opencl_bt2390: ff.caps.opencl_bt2390,
                        cpu_tonemap,
                        // HDR10+ keeps libplacebo, which reads its scene
                        // metadata, until libplacebo can't keep up.
                        opencl_first: opencl_hdr10
                            && range == DynamicRange::Hdr10
                            && src.hdr10plus != Some(true)
                            && req.options.tonemap == TonemapMode::Auto,
                        // Dolby Vision's HDR10 base layer too where NVIDIA's
                        // own tone mapper takes it alone (`own_gpu_curve`).
                        unknown_peak: (matches!(range, DynamicRange::Hdr10 | DynamicRange::Hdr10plus)
                            || (tonemap == Some(Tonemapper::Cuda) && src.has_hdr10_base()))
                            && src.hdr10_metadata == Some(false),
                        placebo_fallback_peak: ff.caps.placebo_fallback_peak,
                        amf_upload,
                        // BT.709 out of every tone mapper; the source's otherwise.
                        vui_primaries: (ff.caps.h264_metadata
                            && encoder.accel == HwAccel::Amf
                            && vreq.codec == VideoCodec::H264
                            && hdr.is_none())
                        .then(|| if tonemap.is_some() { Some(1) } else { h264_primaries(src) })
                        .flatten(),
                        // Where FFmpeg has the filter that writes it into the
                        // stream; turned frames' pixels turn with them.
                        sample_aspect: src
                            .sample_aspect()
                            .filter(|_| match vreq.codec {
                                VideoCodec::H264 => ff.caps.h264_metadata,
                                VideoCodec::Hevc => ff.caps.hevc_metadata,
                            })
                            .map(|(n, d)| if src.shown_sideways() { (d, n) } else { (n, d) }),
                        // Only where the frames come through RGA.
                        rga_turn: rga_turn.filter(|_| hw_decode.as_deref() == Some("rkmpp")).map(|transpose| {
                            let shown =
                                src.sample_aspect().map(|(n, d)| if src.shown_sideways() { (d, n) } else { (n, d) });
                            RgaTurn {
                                transpose,
                                sample_aspect: shown.and_then(|(n, d)| {
                                    sample_aspect_at(n * src_width * height, d * src_height * width)
                                }),
                            }
                        }),
                        hw_decode,
                        qsv_fallback_decode,
                        gpu_scale,
                        deinterlace,
                        pipeline,
                        preset: req
                            .options
                            .preset
                            .clone()
                            .filter(|p| is_x264_preset(p) || p == AUTO)
                            .unwrap_or_else(|| "veryfast".into()),
                        encoder: Some(encoder),
                        dolby_vision: None,
                        strip_hdr10plus: false,
                        hevc: vreq.codec == VideoCodec::Hevc,
                        dvh1: false,
                        hdr,
                    })
                }
            }
            (Some(_), None) => {
                warnings.push("file has no video stream".into());
                None
            }
            _ => None,
        };
        if burn.is_some() && video.is_none() {
            return Err("subtitle burn-in requires a video stream".into());
        }

        // fMP4 segments when asked for, but not without video: fragments are
        // cut at video keyframes, and Apple's players take AAC, AC-3 and
        // E-AC-3 in MPEG-TS. No warning (what the job makes is in
        // `JobCreated`).
        let segment_format = match (req.segment_format, &video) {
            (SegmentFormat::Fmp4, None) => {
                tracing::debug!("no video: MPEG-TS segments rather than fMP4");
                SegmentFormat::Ts
            }
            (format, _) => format,
        };

        // ---- audio ----
        let audio = match (&req.audio, source_audio) {
            (Some(areq), Some(src)) => {
                let carried = segment_format.carries_audio(&src.codec);
                // Silence can't be copied, and would be another stream than
                // the sound was.
                let ends_early = ends.sound_ms.is_some_and(|end| ends.last_ms - end > JOINED_COPY_MS);
                let copy = areq.mode == AudioMode::Copy && carried && !ends_early;
                let codec = areq.codec;
                if areq.mode == AudioMode::Copy && !copy {
                    let why = if carried { "the sound ends before the picture: " } else { "" };
                    warnings.push(format!("{why}{} audio transcoded to {}", src.codec, codec.display_name()));
                }
                let (channels, bitrate) = areq.made(src.channels.unwrap_or(2).max(1) as u32);
                // FFmpeg's AC-3 encoders take 32, 44.1 and 48 kHz only.
                // A rate it can't make is as none asked: AC-3's encoders take
                // 32, 44.1 and 48 kHz; AAC's, 8 to 96 kHz.
                let asked = areq.sample_rate.filter(|r| match codec {
                    AudioCodec::Aac => (8_000..=96_000).contains(r),
                    AudioCodec::Ac3 | AudioCodec::Eac3 => matches!(r, 32_000 | 44_100 | 48_000),
                });
                let rate = asked.unwrap_or(48_000);
                let resample = match asked {
                    Some(_) => src.sample_rate != Some(i64::from(rate)),
                    None => !matches!(src.sample_rate, Some(44_100) | Some(48_000)),
                };
                let partial_decode = (!copy).then(|| partial_decode(src, channels)).flatten();
                let downmix = (!copy).then(|| stereo_downmix(src, channels, partial_decode)).flatten();
                Some(AudioOut {
                    stream_index: src.index,
                    copy,
                    copied_aac: copy && src.codec == "aac",
                    codec,
                    channels,
                    bitrate_kbps: bitrate,
                    resample: resample.then_some(rate),
                    partial_decode,
                    downmix,
                    silence: None,
                })
            }
            (Some(_), None) if video.is_none() => return Err("file has no audio or video stream".into()),
            _ => None,
        };
        if video.is_none() && audio.is_none() {
            return Err("nothing to transcode: no video or audio requested".into());
        }

        // ---- segment layout ----
        let copies_video = video.as_ref().is_some_and(|v| v.copy);
        // A process never crosses the picture's end: a segment ends there.
        let held = ends
            .picture_ms
            .filter(|end| ends.last_ms - end > JOINED_END_MS)
            .filter(|_| !copies_video || still_format(media).is_some());
        let pictured_ms = held.unwrap_or(duration_ms);
        let (boundaries, split_at, seek_at) = match (&video, keyframes) {
            (Some(v), Some(kf)) if v.copy => {
                let relative = from_start(kf, media);
                let (boundaries, split_at) = keyframe_layout(&relative, pictured_ms, target_ms);
                let seek_at = remux_seek_points(&boundaries, &relative, seeks_back(media));
                (boundaries, split_at, seek_at)
            }
            _ => {
                let (boundaries, split_at) = uniform_layout(pictured_ms, target_ms);
                (boundaries.clone(), split_at, boundaries)
            }
        };
        let converts_sound = audio.as_ref().is_some_and(|au| !au.copy);

        let mut plan = Plan {
            duration_ms,
            boundaries,
            split_at,
            seek_at,
            segment_seconds,
            video,
            burn,
            throttle: req.options.throttle && ff.caps.readrate,
            catchup: req.options.throttle && ff.caps.readrate && ff.caps.readrate_catchup,
            warnings,
            segment_format,
            // Copied sound read apart is cut with the `noise` filter's
            // `drop`, which an older FFmpeg lacks.
            sound_read_apart: !crate::source::is_remote(Path::new(&req.input))
                && !timestamps_jump(media)
                && (audio.as_ref().is_none_or(|au| !au.copy) || ff.caps.noise_drop),
            held_from: None,
            sound_ends: ends.sound_ms.filter(|end| converts_sound && duration_ms - end > SOUND_AGREES_MS),
            still: None,
            decode_delay_ms: 0,
            cuts_copies: ff.caps.noise_drop,
            seeks_by_picture: timestamps_jump(media),
            audio,
        };
        if let Some(end) = held {
            plan.hold_from(end, target_ms);
        } else if let Some(end) = ends.picture_ms {
            plan.join_end(end);
        }
        if let Some(end) = ends.sound_ms.filter(|end| !converts_sound || duration_ms - end <= JOINED_END_MS) {
            plan.join_end(end);
        }
        Ok(plan)
    }

    /// Lays out the segments past the picture's `end`, where the last one
    /// laid out ends, of about `target_ms`.
    fn hold_from(&mut self, end: i64, target_ms: i64) {
        let left = self.duration_ms - end;
        let (boundaries, split_at) = if self.video.as_ref().is_some_and(|v| v.copy) {
            // All alike, as the frames in them are ([`Stills`]).
            let count = (left + target_ms - 1) / target_ms;
            let boundaries: Vec<i64> = (0..=count).map(|k| k * left / count).collect();
            let split_at = boundaries.iter().map(|at| at - STILL_JITTER_MS).collect();
            (boundaries, split_at)
        } else {
            uniform_layout(left, target_ms)
        };
        self.held_from = Some(self.segment_count());
        // No keyframe of the picture's is left out as past its end.
        if let Some(last) = self.split_at.last_mut() {
            *last = end - 1;
        }
        self.boundaries.extend(boundaries[1..].iter().map(|at| at + end));
        self.split_at.extend(split_at[1..].iter().map(|at| at + end));
        self.seek_at.extend(boundaries[1..].iter().map(|at| at + end));
    }

    /// Makes one segment of those a track that ends at `end` has nothing in
    /// and the last it has something in.
    fn join_end(&mut self, end: i64) {
        while let last = self.boundaries.len() - 2
            && last > 0
            && self.boundaries[last] > end - LEAST_TRACK_MS
        {
            for times in [&mut self.boundaries, &mut self.split_at, &mut self.seek_at] {
                times.remove(last);
            }
        }
    }

    /// The plan without its last picture held, where that couldn't be made
    /// ([`Plan::still`]): one segment goes on from the last with a picture
    /// to the film's end.
    pub fn without_held_picture(mut self) -> Plan {
        if let Some(from) = self.held_from.take() {
            self.join_end(self.boundaries[from as usize]);
        }
        self
    }

    /// Where a process starting at `start`, which could make the segments
    /// up to `limit`, stops: at the picture's end, and past the sound's once
    /// its segment is whole (FFmpeg gives the silence that fills that only
    /// once it has read all there is).
    pub fn window_end(&self, start: u32, limit: u32) -> u32 {
        let picture = self.held_from.filter(|from| start < *from);
        let sound = self.sound_ends.map(|end| self.segment_for(end) + 1).filter(|end| start < *end);
        [picture, sound].into_iter().flatten().fold(limit, u32::min)
    }

    /// How a copied keyframe that stays fills each of the segments it stays
    /// in, and how many those are.
    fn stills(&self) -> Option<(Stills, u32)> {
        let from = self.held_from?;
        let segments = self.segment_count() - from;
        let held_ms = self.duration_ms - self.boundaries[from as usize];
        Some((Stills::of(held_ms as f64 / f64::from(segments), self.segment_format), segments))
    }

    /// The list that shows the keyframe in the file `still` beside it for as
    /// long as it stays (FFmpeg's concat demuxer). Repeated by FFmpeg
    /// (`-stream_loop`), each would last a frame of the film's: it would read
    /// hours of them at once, into memory, or stop before the segment's end
    /// where a frame lasts long.
    pub fn stills_list(&self) -> Option<String> {
        let (stills, segments) = self.stills()?;
        let each = stills.segment_ms / 1000.0 / stills.a_segment() as f64;
        let entry = format!("file still\nduration {each:.6}\n");
        Some(format!("ffconcat version 1.0\n{}", entry.repeat(stills.a_segment() as usize * segments as usize)))
    }

    /// How much earlier than a segment in which a copied keyframe stays its
    /// sound starts, and the sound before it ends (ms): fMP4's segments are
    /// cut where the keyframe is decoded, by a process that makes both, and
    /// so they are where one process follows another.
    fn held_lead_ms(&self) -> i64 {
        let cut_early = self.still.is_some() && self.segment_format == SegmentFormat::Fmp4;
        if cut_early { self.decode_delay_ms } else { 0 }
    }

    /// Whether a process that starts at `start` does so past the picture's
    /// end: its last stays.
    pub fn holds(&self, start: u32) -> bool {
        self.held_from.is_some_and(|from| start >= from)
    }

    /// Whether a process that starts at segment `n` makes silence, as its
    /// sound has ended before, or so soon after that a remux's may be all
    /// before the keyframe it starts at ([`EARLY_SOUND_MS`]).
    fn silent_from(&self, n: u32) -> bool {
        let early_ms = if self.video.as_ref().is_some_and(|v| v.copy) { EARLY_SOUND_MS } else { 0 };
        self.sound_ends.is_some_and(|end| end < self.boundaries[n as usize] + early_ms)
    }

    /// The plan for a process that starts at `start`, past the end of the
    /// picture or the sound of `media`: the last picture stays, and silence
    /// is in the sound's place. `None` where neither ended.
    pub fn past_an_end(&self, media: &MediaInfo, start: u32) -> Option<Plan> {
        let silent = start > 0 && self.silent_from(start);
        let plan = silent.then(|| self.with_silence(media, false));
        if !self.holds(start) {
            return plan;
        }
        Some(plan.unwrap_or_else(|| self.clone()))
    }

    pub fn video_plan(&self, media: &MediaInfo, encoder_override: Option<&EncoderInfo>) -> Option<VideoPlan> {
        // A software encoder standing in tone maps on the CPU.
        if encoder_override.is_some() && self.tonemaps_on_own_gpu() {
            return self.without_gpu_tonemapping().video_plan(media, encoder_override);
        }
        let v = self.video.as_ref()?;
        let src = media.stream(v.stream_index);
        Some(VideoPlan {
            mode: if v.copy { VideoMode::Copy } else { VideoMode::Transcode },
            codec_in: src.map(|s| s.codec.clone()).unwrap_or_default(),
            codec_out: if v.copy {
                src.map(|s| s.codec.clone()).unwrap_or_default()
            } else {
                match v.codec {
                    VideoCodec::H264 => "h264".into(),
                    VideoCodec::Hevc => "hevc".into(),
                }
            },
            width_in: Some(v.src_width),
            height_in: Some(v.src_height),
            width_out: Some(v.width),
            height_out: Some(v.height),
            dynamic_range_in: src.map(|s| s.dynamic_range()).unwrap_or_default(),
            dynamic_range_out: (!v.copy).then(|| v.hdr.map_or(DynamicRange::Sdr, |h| h.range)),
            dv_profile: src.and_then(|s| s.dv_profile),
            dv_bl_compat: src.and_then(|s| s.dv_bl_compat),
            tonemap: v.tonemapper(),
            tonemap_quality: (v.tonemap == Some(Tonemapper::Libplacebo)).then_some(v.tonemap_quality),
            encoder: if v.copy { None } else { encoder_override.or(v.encoder.as_ref()).map(|e| e.name.clone()) },
            decoder: Some(if v.copy { "copy".into() } else { v.hw_decode.clone().unwrap_or_else(|| "cpu".into()) }),
            pipeline: Some(
                if v.copy {
                    "copy"
                } else {
                    let pipeline =
                        if encoder_override.is_some() { v.pipeline.for_software_encoder() } else { v.pipeline };
                    match pipeline {
                        Pipeline::Gpu(_)
                        | Pipeline::Vulkan { encode_on_gpu: true }
                        | Pipeline::D3d11 { encode_on_gpu: true } => "gpu",
                        Pipeline::Vulkan { encode_on_gpu: false } | Pipeline::D3d11 { encode_on_gpu: false } => {
                            "hybrid"
                        }
                        Pipeline::Software if v.hw_decode.is_some() => "hybrid",
                        Pipeline::Software => "cpu",
                    }
                }
                .to_owned(),
            ),
            bitrate_kbps: (!v.copy).then_some(v.bitrate_kbps),
            subtitle_burn: self.burn.as_ref().map(|b| b.label().to_owned()),
            dolby_vision: v.dolby_vision,
            hdr10plus_stripped: v.strip_hdr10plus,
            dv_el: src.and_then(|s| s.dv_el),
            hdr10plus: src.is_some_and(|s| s.hdr10plus == Some(true)),
        })
    }

    /// Whether libplacebo tone maps its video, on the GPU.
    pub fn tone_maps_with_libplacebo(&self) -> bool {
        self.video.as_ref().is_some_and(|v| !v.copy && v.tonemap == Some(Tonemapper::Libplacebo))
    }

    /// Tone maps at the best quality the GPU keeps ahead of real time
    /// beside libplacebo transcodes needing `others` (see
    /// [`tonemap_quality`]): what its first process does. Later ones follow
    /// the GPU's load (see [`crate::share`]).
    pub fn share_tonemapping(&mut self, caps: &Capabilities, media: &MediaInfo, others: f64) {
        if let Some(quality) = self.shared_quality(caps, media, others)
            && let Some(v) = self.video.as_mut()
        {
            v.tonemap_quality = quality;
        }
    }

    /// The quality [`Plan::share_tonemapping`] takes; `None` when
    /// libplacebo doesn't tone map the video.
    pub fn shared_quality(&self, caps: &Capabilities, media: &MediaInfo, others: f64) -> Option<TonemapQuality> {
        let (v, src) = self.placebo_source(media)?;
        Some(quality_for(caps, need_of(src, v.width, v.height, v.opencl_dovi) + others))
    }

    /// What libplacebo's tone mapping of this video asks of the GPU (see
    /// [`tonemap_need`]); `None` when libplacebo doesn't tone map it.
    pub fn tonemap_need(&self, media: &MediaInfo) -> Option<f64> {
        let (v, src) = self.placebo_source(media)?;
        Some(need_of(src, v.width, v.height, v.opencl_dovi))
    }

    /// Whether the GPU falls behind with this and libplacebo transcodes
    /// needing `others` on it, even at the fastest quality (see
    /// [`tonemap_falls_behind`]): where decoding on the CPU relieves it
    /// (see [`crate::share`]). Not without a measurement.
    pub fn tonemapping_falls_behind(&self, speed: Option<&TonemapSpeed>, media: &MediaInfo, others: f64) -> bool {
        let (Some(speed), Some(need)) = (speed, self.tonemap_need(media)) else { return false };
        tonemap_falls_behind(speed, need + others)
    }

    /// The video libplacebo tone maps, and its stream in `media`.
    fn placebo_source<'a>(&'a self, media: &'a MediaInfo) -> Option<(&'a VideoOut, &'a MediaStream)> {
        let v = self.video.as_ref().filter(|v| !v.copy && v.tonemap == Some(Tonemapper::Libplacebo))?;
        Some((v, media.stream(v.stream_index)?))
    }

    /// Whether the video is decoded by a GPU that encodes on the same video
    /// engine (AMD's, Intel's) into memory, where the CPU could decode it
    /// instead (see [`crate::share`]): libplacebo's frames, which come to
    /// memory whichever decodes them, before a hardware encoder.
    pub fn decodes_on_shared_engine(&self) -> bool {
        self.video.as_ref().is_some_and(|v| {
            !v.copy
                && v.pipeline == Pipeline::Software
                && v.tonemap == Some(Tonemapper::Libplacebo)
                && v.gpu_scale.is_none()
                && matches!(v.hw_decode.as_deref(), Some("d3d11va" | "vaapi" | "qsv"))
                && v.encoder.as_ref().is_some_and(|e| matches!(e.accel, HwAccel::Amf | HwAccel::Vaapi | HwAccel::Qsv))
        })
    }

    /// Whether Quick Sync's scaler could tone map this video in libplacebo's
    /// place ([`Tonemapper::QuickSync`]), where its start-up test passed
    /// (`qsv_tonemap`): HDR10 made SDR, decoded and scaled by Quick Sync,
    /// or the HDR10 base layer of Dolby Vision or HDR10+ that it could
    /// decode ([`VideoOut::qsv_base_layer`]), where libplacebo wasn't asked
    /// for. Only video that carries HDR10's static metadata: Quick Sync's
    /// scaler tone maps by it, and leaves the picture as it is without
    /// (VAAPI's refuses it).
    pub fn quick_sync_could_tonemap(&self, media: &MediaInfo, qsv_tonemap: bool) -> bool {
        qsv_tonemap
            && self.placebo_source(media).is_some_and(|(v, src)| {
                !v.libplacebo_asked
                    && v.hdr.is_none()
                    && src.hdr10_metadata == Some(true)
                    && (v.qsv_base_layer
                        || (v.gpu_scale == Some(HwAccel::Qsv)
                            && (src.dynamic_range() == DynamicRange::Hdr10 || v.base_layer_only)))
            })
    }

    /// Whether Quick Sync could decode this video's HDR10 base layer in
    /// place of FFmpeg's own decoder ([`VideoOut::qsv_base_layer`]): what
    /// relieves a CPU that decodes it, the GPU's decoder having failed.
    pub fn quick_sync_would_decode(&self) -> bool {
        self.video.as_ref().is_some_and(|v| !v.copy && v.qsv_base_layer)
    }

    /// Whether OpenCL could tone map this video in libplacebo's place, on
    /// the GPU: Dolby Vision by its metadata ([`VideoOut::opencl_dovi`]),
    /// HDR10 and HDR10+ by HDR10's ([`VideoOut::opencl_hdr10`]). What
    /// relieves a GPU that falls behind, or a CPU with no time to spare.
    pub fn opencl_could_tonemap(&self) -> bool {
        self.video.as_ref().is_some_and(|v| !v.copy && (v.opencl_dovi || v.opencl_hdr10))
    }

    /// Whether OpenCL tone maps this video from a job's start, however much
    /// time libplacebo would have ([`VideoOut::opencl_first`]): HDR10 on
    /// Intel's GPU on Windows, two to three times as fast as libplacebo
    /// there, which gets the frames through memory, and about as near the
    /// one film's own SDR grade measured ([`OPENCL_BT2390_HDR10`]). A job
    /// already on libplacebo stays there (`JobManager::gpu_share`).
    pub fn opencl_first(&self) -> bool {
        self.video.as_ref().is_some_and(|v| !v.copy && v.opencl_hdr10 && v.opencl_first)
    }

    /// The key of the video's decoder ([`MediaStream::decode_key`]), where it is
    /// transcoded.
    pub fn decode_key(&self, media: &MediaInfo) -> Option<String> {
        let v = self.video.as_ref().filter(|v| !v.copy)?;
        let src = media.stream(v.stream_index)?;
        Some(src.decode_key())
    }

    /// Whether this plan's frames come to memory from Quick Sync's own
    /// decoder (`-hwaccel qsv`), which has no software fallback: a video it
    /// can't decode fails the process.
    pub fn decodes_on_quick_sync(&self) -> bool {
        self.video
            .as_ref()
            .is_some_and(|v| !v.copy && v.pipeline == Pipeline::Software && v.hw_decode.as_deref() == Some("qsv"))
    }

    /// Whether this plan's frames come from Rockchip's decoder (`-hwaccel
    /// rkmpp`), in its zero-copy pipeline or into memory, which has no
    /// software fallback: a video it can't decode fails the process.
    pub fn decodes_on_rkmpp(&self) -> bool {
        self.video.as_ref().is_some_and(|v| !v.copy && v.hw_decode.as_deref() == Some("rkmpp"))
    }

    /// This plan with the CPU decoding in place of Rockchip's decoder,
    /// where that one failed on the video ([`Plan::decodes_on_rkmpp`]): the
    /// frames come to memory whole, scaled by the CPU, into the same
    /// encoder.
    pub fn without_rkmpp_decoding(&self) -> Plan {
        let mut plan = self.clone();
        if plan.decodes_on_rkmpp()
            && let Some(v) = plan.video.as_mut()
        {
            v.hw_decode = None;
            v.gpu_scale = None;
            v.rga_turn = None;
            v.pipeline = Pipeline::Software;
        }
        plan
    }

    /// Whether NVIDIA's GPU or the Mac's tone maps with its own filter
    /// ([`Tonemapper::Cuda`], [`Tonemapper::Videotoolbox`]), between its
    /// decoder and its encoder.
    pub fn tonemaps_on_own_gpu(&self) -> bool {
        self.video
            .as_ref()
            .is_some_and(|v| !v.copy && matches!(v.tonemap, Some(Tonemapper::Cuda | Tonemapper::Videotoolbox)))
    }

    /// This plan with the CPU's tone mapping in place of a GPU's own
    /// ([`Plan::tonemaps_on_own_gpu`]), which runs only between that GPU's
    /// decoder and encoder: where a software encoder stands in for the
    /// encoder, or the CPU decodes in the decoder's place. The frames come
    /// to memory as for a plan made with the CPU's tone mapping, scaled by
    /// NVIDIA's GPU first where its decoder brings them.
    pub fn without_gpu_tonemapping(&self) -> Plan {
        let mut plan = self.clone();
        if plan.tonemaps_on_own_gpu()
            && let Some(v) = plan.video.as_mut()
        {
            // NVIDIA's took these for 1000 cd/m² whatever their light levels
            // say ([`own_gpu_curve`]): the CPU goes on from there. The Mac's
            // reads them.
            if v.tonemap == Some(Tonemapper::Cuda)
                && v.unknown_peak
                && let CpuTonemap::Tonemapx { peak, .. } = &mut v.cpu_tonemap
            {
                *peak = None;
            }
            v.pipeline = Pipeline::Software;
            v.tonemap = Some(Tonemapper::Zscale);
        }
        let mut warnings = std::mem::take(&mut plan.warnings);
        self.warn_without_gpu_tonemapping(&mut warnings);
        plan.warnings = warnings;
        plan
    }

    /// Adds to `warnings` what [`Plan::without_gpu_tonemapping`] warns of:
    /// profile 5's colors are off again where the CPU doesn't reshape it.
    pub fn warn_without_gpu_tonemapping(&self, warnings: &mut Vec<String>) {
        let p5 =
            self.video.as_ref().is_some_and(|v| v.dolby_vision_only && !v.base_layer_only && !v.cpu_tonemap.reshapes());
        let off = crate::ffmpeg::DOLBY_VISION_P5_OFF_COLORS;
        if self.tonemaps_on_own_gpu() && p5 && !warnings.iter().any(|w| w == off) {
            warnings.push(off.into());
        }
    }

    /// Whether HDR10's static metadata is read from the first frames of
    /// `media`'s video for this plan's tone mapper, where the media info doesn't
    /// say all of it: whether there is any, for the GPUs' tone
    /// mappers told a peak where there is none ([`VideoOut::unknown_peak`]),
    /// and the peak it gives for [`tonemapx`], which reads none itself.
    pub fn wants_hdr10_metadata(&self, media: &MediaInfo) -> bool {
        let Some(v) = self.video.as_ref().filter(|v| !v.copy) else { return false };
        // The first frames read are the file's first video's.
        let Some(src) = media.video().filter(|s| s.index == v.stream_index && s.has_hdr10_base()) else {
            return false;
        };
        let range = src.dynamic_range();
        let unknown = src.hdr10_metadata.is_none()
            && match v.tonemap {
                Some(Tonemapper::Opencl) => matches!(range, DynamicRange::Hdr10 | DynamicRange::Hdr10plus),
                Some(Tonemapper::Cuda) => true,
                _ => false,
            };
        // On the CPU from the start, or where it takes over.
        let told = matches!(v.cpu_tonemap, CpuTonemap::Tonemapx { reshape: false, .. })
            && matches!(v.tonemap, Some(Tonemapper::Zscale | Tonemapper::Cuda | Tonemapper::Videotoolbox));
        unknown || (told && crate::probe::hdr10_peak_unread(src))
    }

    /// Whether NVIDIA's GPU or the Mac's lays this plan's subtitles on with
    /// its own filter (`overlay_cuda`, `subtitles_cuda`,
    /// `overlay_videotoolbox`, `subtitles_videotoolbox`), the frames never
    /// leaving it.
    pub fn burns_on_own_gpu(&self) -> bool {
        self.burn.is_some()
            && self
                .video
                .as_ref()
                .is_some_and(|v| !v.copy && matches!(v.pipeline, Pipeline::Gpu(HwAccel::Nvenc | HwAccel::Videotoolbox)))
    }

    /// This plan with the CPU doing what NVIDIA's GPU or the Mac's did with
    /// their own filters, where one failed on the video: tone mapping
    /// ([`Plan::without_gpu_tonemapping`]) and laying the subtitles on
    /// ([`Plan::burns_on_own_gpu`]). The frames come to memory for them and
    /// go to the same encoder, as where the start-up tests had failed.
    pub fn without_own_gpu_filters(&self) -> Plan {
        let mut plan = self.without_gpu_tonemapping();
        if plan.burns_on_own_gpu()
            && let Some(v) = plan.video.as_mut()
        {
            v.pipeline = Pipeline::Software;
        }
        plan
    }

    /// This plan with FFmpeg's decoder paired with the encoder in place of
    /// Quick Sync's own, where that one failed on the video
    /// ([`Plan::decodes_on_quick_sync`]): FFmpeg decodes on the CPU what
    /// that decoder can't, and the frames come to memory whole.
    pub fn without_quick_sync_decoding(&self) -> Plan {
        let mut plan = self.clone();
        if plan.decodes_on_quick_sync()
            && let Some(v) = plan.video.as_mut()
        {
            v.hw_decode = v.qsv_fallback_decode.clone();
            v.gpu_scale = None;
        }
        plan
    }

    /// This plan as FFmpeg runs it where it couldn't set the GPU's decoder
    /// up for the video (`-hwaccel`, which falls back): the CPU decodes it,
    /// and the frames come to memory whole, as for a job planned to decode
    /// there. What its encode is then ([`Plan::encode_kind`]).
    pub fn without_gpu_decoding(&self) -> Plan {
        if self.video.as_ref().is_some_and(|v| !v.copy && v.hw_decode.is_some()) {
            self.decoding_in_memory()
        } else {
            self.without_gpu_tonemapping()
        }
    }

    /// This plan with its frames in memory whatever decodes them.
    fn decoding_in_memory(&self) -> Plan {
        let mut plan = self.without_gpu_tonemapping();
        if let Some(v) = plan.video.as_mut() {
            v.hw_decode = None;
            v.gpu_scale = None;
            v.rga_turn = None;
            v.pipeline = Pipeline::Software;
        }
        plan
    }

    /// The pixels a frame of the source has and its frame rate: what
    /// decoding it takes (see [`crate::share::decode_cores`]).
    pub fn source_rate(&self, media: &MediaInfo) -> Option<(u64, f64)> {
        let v = self.video.as_ref().filter(|v| !v.copy)?;
        let fps = media.stream(v.stream_index).map_or(24.0, frame_rate);
        Some((v.src_width.max(1) as u64 * v.src_height.max(1) as u64, fps))
    }

    /// What a software encode of this video takes of its computer, besides
    /// the preset: the codecs, the sizes, the frame rate, and what is done to
    /// the frames on the way. Jobs alike share what each preset was measured
    /// to make ([`crate::adaptive::Speeds`]). `None` for a copy.
    pub fn encode_kind(&self, media: &MediaInfo) -> Option<String> {
        let v = self.video.as_ref().filter(|v| !v.copy)?;
        let (_, fps) = self.source_rate(media)?;
        let codec_in = media.stream(v.stream_index).map_or("", |s| s.codec.as_str());
        Some(format!(
            "{codec_in} {}x{} to {:?} {}x{} at {fps:.0}, decoder {:?}, scaler {:?}, tone mapper {:?}, {}{}{}",
            v.src_width,
            v.src_height,
            v.codec,
            v.width,
            v.height,
            v.hw_decode,
            v.gpu_scale,
            v.tonemapper(),
            if v.hdr.is_some() { "HDR " } else { "" },
            if v.deinterlace { "deinterlaced " } else { "" },
            if self.burn.is_some() { "subtitles" } else { "" },
        ))
    }

    /// This plan for one process with `share` of the GPU: its tone mapping
    /// quality, and its video decoded by the CPU where the share says so.
    pub fn with_share(&self, share: Share) -> Plan {
        let mut plan = self.clone();
        let burn = plan.burn.is_some();
        let fmp4 = plan.segment_format == SegmentFormat::Fmp4;
        if let Some(v) = plan.video.as_mut() {
            v.tonemap_quality = share.quality;
            // The frames stay on the GPU into Quick Sync's encoder unless
            // subtitles are burned in, or the encoder would code them at
            // another size than from memory: an fMP4 job's processes must
            // all write the init segment its first one wrote, whichever
            // share each has.
            let codec = v.encoder.as_ref().map_or(VideoCodec::H264, |e| e.codec);
            let on_gpu = !burn && (!fmp4 || qsv_codes_alike(codec, v.width, v.height));
            // Dolby Vision by its metadata on OpenCL, HDR10 by HDR10's,
            // from FFmpeg's decoder on Direct3D 11 (Dolby Vision's as
            // planned, HDR10's in place of Quick Sync's): into Quick Sync's
            // encoder without leaving the GPU.
            if share.opencl && (v.opencl_dovi || v.opencl_hdr10) {
                v.tonemap = Some(Tonemapper::Opencl);
                v.hw_decode = Some("d3d11va".to_owned());
                v.gpu_scale = None;
                if on_gpu {
                    v.pipeline = Pipeline::Gpu(HwAccel::Qsv);
                }
                return plan;
            }
            if share.cpu_decode {
                v.hw_decode = None;
            }
            // The base layer alone: Quick Sync decodes and scales it, for
            // libplacebo or for its own tone mapping.
            if (share.base_layer || share.quick_sync) && v.qsv_base_layer {
                v.hw_decode = Some("qsv".to_owned());
                v.gpu_scale = Some(HwAccel::Qsv);
            }
            if share.quick_sync {
                v.tonemap = Some(Tonemapper::QuickSync);
                // Into Quick Sync's encoder without leaving the GPU.
                if on_gpu && v.encoder.as_ref().is_some_and(|e| e.accel == HwAccel::Qsv && e.hardware) {
                    v.pipeline = Pipeline::Gpu(HwAccel::Qsv);
                }
            }
        }
        plan
    }

    /// Tone maps as `other` does: a job's renditions look the same, so a
    /// player moving between them sees no change.
    pub fn tone_map_like(&mut self, other: &Plan) {
        if let (Some(v), Some(o)) = (self.video.as_mut(), other.video.as_ref()) {
            v.tonemap_quality = o.tonemap_quality;
        }
    }

    /// The encoder the video is made with: none for a copy, or no video.
    pub fn encoder(&self) -> Option<&EncoderInfo> {
        self.video.as_ref().filter(|v| !v.copy).and_then(|v| v.encoder.as_ref())
    }

    /// The software encoder that stands in for the planned hardware one
    /// when hardware sessions run out or the hardware encoder fails: for HDR
    /// kept, one that makes Main 10 too.
    pub fn software_stand_in<'a>(&self, ff: &'a Ffmpeg) -> Option<&'a EncoderInfo> {
        let planned = self.encoder().filter(|e| e.hardware)?;
        let main10 = self.video.as_ref().is_some_and(|v| v.hdr.is_some());
        ff.software_encoder_for(planned.codec, main10)
    }

    /// What finished segments need done to their video by the transcoder
    /// itself (see [`crate::tsedit`]), when anything.
    pub fn segment_edits(&self) -> Option<Edits> {
        let v = self.video.as_ref().filter(|v| v.copy)?;
        let edits = Edits { to_81: v.dolby_vision == Some(DolbyVisionMode::To81), strip_hdr10plus: v.strip_hdr10plus };
        edits.any().then_some(edits)
    }

    /// The Dolby Vision configuration record an fMP4 remux's init gets
    /// ([`crate::fmp4::set_dovi`]), the `dby1` brand with it: `None` to leave
    /// FFmpeg's init as it is (no Dolby Vision copied), `Some(None)` for no
    /// record at all (Dolby Vision copied but not named, as the codecs the
    /// master playlist names say). The level is the one the codecs name.
    pub fn init_dolby_vision(&self, media: &MediaInfo) -> Option<Option<DoviConfig>> {
        let v = self.video.as_ref().filter(|v| v.copy)?;
        let mode = v.dolby_vision?;
        let src = media.stream(v.stream_index)?;
        let level = src.dv_level_named().unwrap_or(0).clamp(0, 63) as u8;
        Some(match mode {
            DolbyVisionMode::Copy => None,
            // The enhancement layer left out and the RPUs made 8.1 over the
            // HDR10 base layer.
            DolbyVisionMode::To81 => Some(DoviConfig { profile: 8, level, rpu: true, el: false, bl: true, compat: 1 }),
            DolbyVisionMode::Signal => {
                let profile = src.dv_profile.unwrap_or(0).clamp(0, 127) as u8;
                let compat = src.dv_bl_compat.unwrap_or(if profile == 5 { 0 } else { 1 }).clamp(0, 15) as u8;
                let el = matches!(profile, 4 | 7);
                Some(DoviConfig { profile, level, rpu: true, el, bl: true, compat })
            }
        })
    }

    pub fn audio_plan(&self, media: &MediaInfo) -> Option<AudioPlan> {
        let a = self.audio.as_ref()?;
        let src = media.stream(a.stream_index);
        Some(AudioPlan {
            mode: if a.copy { AudioMode::Copy } else { AudioMode::Transcode },
            codec_in: src.map(|s| s.codec.clone()).unwrap_or_default(),
            codec_out: if a.copy { src.map(|s| s.codec.clone()).unwrap_or_default() } else { a.codec.as_str().into() },
            channels_in: src.and_then(|s| s.channels),
            channels_out: Some(if a.copy { src.and_then(|s| s.channels).unwrap_or(2) } else { a.channels as i64 }),
            bitrate_kbps: (!a.copy).then_some(a.bitrate_kbps),
        })
    }

    /// ffmpeg arguments producing segments `[start, end)`: MPEG-TS
    /// segments it writes itself and lists on stdout, or for fMP4 one
    /// fragmented MP4 on stdout that the transcoder cuts into segments at
    /// [`Plan::split_at`] (see `job.rs`).
    pub fn ffmpeg_args(&self, ctx: &ArgsContext<'_>, start: u32, end: u32) -> Vec<OsString> {
        // A software encoder standing in tone maps on the CPU.
        if ctx.encoder.is_some() && self.tonemaps_on_own_gpu() {
            return self.without_gpu_tonemapping().ffmpeg_args(ctx, start, end);
        }
        let start_ms = self.boundaries[start as usize];
        let mut a = self.stream_args(ctx, start, end);
        if self.segment_format == SegmentFormat::Fmp4 {
            match &self.video {
                Some(v) if v.dvh1 => a.push_all(["-tag:v", "dvh1"]),
                Some(v) if v.hevc => a.push_all(["-tag:v", "hvc1"]),
                _ => {}
            }
            // Frames at a constant rate, as the segment muxer gives MPEG-TS:
            // the mp4 muxer's variable rate drops a frame that hardware
            // decoding hands back late after a seek, which moves the forced
            // keyframes and every segment of the process one frame later.
            if self.video.as_ref().is_some_and(|v| !v.copy) {
                a.push_all(["-fps_mode:v", "cfr"]);
            }
            let from_ms = Some(-self.held_lead_ms()).filter(|from| self.holds(start) && *from < 0);
            self.mp4_audio(&mut a, from_ms, self.sound_cut(start, end));
            // No timecode track from a MOV source; each fragment reaches the
            // pipe as soon as it is cut.
            a.push_all(["-f", "mp4", "-movflags", FMP4_MOVFLAGS, "-movie_timescale", FMP4_MOVIE_TIMESCALE]);
            a.push_all(["-write_tmcd", "0", "-flush_packets", "1", "pipe:1"]);
            return a.0;
        }

        // Segmenting. Relative split times count from the first video packet,
        // which is the boundary (a remux's seek point lies past it).
        let times: Vec<String> = ((start + 1)..end)
            .map(|k| {
                let at = self.split_at[k as usize];
                secs(if ctx.relative_split_times { at - start_ms } else { at })
            })
            .collect();
        a.push_all([
            "-f",
            "segment",
            "-segment_format",
            "mpegts",
            "-segment_format_options",
            "avoid_negative_ts=disabled",
        ]);
        if !times.is_empty() {
            a.push_all(["-segment_times", &times.join(",")]);
        } else {
            // Single segment window: never split.
            a.push_all(["-segment_time", "999999"]);
        }
        a.push_all([
            "-segment_start_number",
            &start.to_string(),
            "-segment_list",
            "pipe:1",
            "-segment_list_type",
            "csv",
            "%d.ts",
        ]);
        a.0
    }

    /// The whole media as one file at `output` (a converted download): the
    /// streams the segments would have, made in one go, and the subtitle
    /// tracks of `media` in their order, for the player to show itself. In
    /// Matroska every one as it is (MP4's text made SRT); in MP4 the text
    /// ones made MP4's own, the pictures left out.
    /// Players find a track by its place among the subtitle tracks, the
    /// original's as the file's.
    pub fn file_args(
        &self,
        ctx: &ArgsContext<'_>,
        media: &MediaInfo,
        output: &Path,
        container: FileContainer,
    ) -> Vec<OsString> {
        // A software encoder standing in tone maps on the CPU, as in ffmpeg_args.
        if ctx.encoder.is_some() && self.tonemaps_on_own_gpu() {
            return self.without_gpu_tonemapping().file_args(ctx, media, output, container);
        }
        let mut a = self.stream_args(ctx, 0, self.segment_count());
        // Their languages and names (stream_args leaves the input's metadata out).
        let name = |a: &mut Args, out: &str, s: &MediaStream| {
            let key = format!("-metadata:s:{out}");
            if let Some(language) = s.language.as_deref().filter(|l| !l.is_empty()) {
                a.push_all([key.as_str(), &format!("language={language}")]);
            }
            if let Some(title) = s.title.as_deref().filter(|t| !t.is_empty()) {
                a.push_all([key.as_str(), &format!("title={title}")]);
            }
        };
        if let Some(sound) = self.audio.as_ref().and_then(|au| media.stream(au.stream_index)) {
            name(&mut a, "a:0", sound);
        }
        let mut n = 0;
        for s in media.streams.iter().filter(|s| s.kind == StreamKind::Subtitle) {
            let codec = match (container, s.codec.as_str()) {
                (FileContainer::Matroska, c) if MATROSKA_SUBTITLES.contains(&c) => "copy",
                (FileContainer::Matroska, "mov_text") => "srt",
                (FileContainer::Mp4, c) if MP4_TEXT_SUBTITLES.contains(&c) => "mov_text",
                // Teletext and the like, and pictures in MP4: no place for them.
                _ => continue,
            };
            a.push_all(["-map", &format!("0:{}", s.index), &format!("-c:s:{n}"), codec]);
            name(&mut a, &format!("s:{n}"), s);
            n += 1;
        }
        match container {
            FileContainer::Matroska => a.push_all(["-f", "matroska"]),
            FileContainer::Mp4 => {
                let hevc = self.video.as_ref().is_some_and(|v| {
                    if v.copy {
                        media.stream(v.stream_index).is_some_and(|s| s.codec == "hevc")
                    } else {
                        v.codec == VideoCodec::Hevc
                    }
                });
                // QuickTime plays HEVC tagged hvc1 only (FFmpeg writes hev1).
                if hevc {
                    a.push_all(["-tag:v", "hvc1"]);
                }
                self.mp4_audio(&mut a, None, None);
                // The first fragment supplies the edit lists. The pipe makes a
                // rewrite of the header or an earlier fragment impossible.
                // Browsers read every fragment's header before a kept file
                // opens, and some take far longer the more there are: start
                // one at the first keyframe after 10 s, or at 20 s where
                // copied keyframes are far apart. Interleaving the streams in
                // a fragment (-frag_interleave) makes Firefox as slow again.
                a.push_all([
                    "-movflags",
                    "+frag_keyframe+delay_moov+default_base_moof",
                    "-min_frag_duration",
                    "10000000",
                    "-frag_duration",
                    "20000000",
                    "-flush_packets",
                    "1",
                    "-f",
                    "mp4",
                    "pipe:1",
                ]);
                return a.0;
            }
        }
        a.push_os(output.as_os_str().to_owned());
        a.0
    }

    /// The plan with silence in place of its converted sound, for a process
    /// that starts past the end of that: of the same rate and channels, it
    /// comes out of the same conversion as the sound would. `picture_ends`:
    /// whether the video may end before the process is to.
    pub fn with_silence(&self, media: &MediaInfo, picture_ends: bool) -> Plan {
        let mut plan = self.clone();
        if let Some(au) = plan.audio.as_mut().filter(|au| !au.copy)
            && let Some(src) = media.streams.iter().find(|s| s.index == au.stream_index)
        {
            let rate = src.sample_rate.filter(|rate| (8_000..=384_000).contains(rate)).unwrap_or(48_000);
            // Part of a filter graph: only what FFmpeg's own names have.
            let plain = |c: char| c.is_ascii_alphanumeric() || " .+()".contains(c);
            let layout = src.channel_layout.clone().filter(|layout| layout.chars().all(plain));
            let layout = layout.unwrap_or_else(|| format!("{}c", src.channels.unwrap_or(2)));
            let source = format!("anullsrc=sample_rate={rate}:channel_layout={layout}");
            au.silence = Some(Silence { source, shortest: picture_ends });
        }
        plan
    }

    /// Copied AAC loses its ADTS headers for MP4, which refuses them
    /// ("Malformed AAC bitstream"). FFmpeg's MP4 muxer would add this filter
    /// itself, but not with `delay_moov`, as fMP4 segments are written. AAC
    /// that has no headers (from MP4 or Matroska) passes through it as it is.
    /// Copied sound starts at `from_ms` ([`Plan::held_lead_ms`]) and ends at
    /// `cut_ms` ([`Plan::sound_cut`]).
    fn mp4_audio(&self, a: &mut Args, from_ms: Option<i64>, cut_ms: Option<i64>) {
        let Some(au) = self.audio.as_ref().filter(|au| au.copy) else { return };
        let headers = au.copied_aac.then(|| "aac_adtstoasc".to_owned());
        let filters: Vec<String> =
            [from_ms.map(sound_from), cut_ms.map(sound_until), headers].into_iter().flatten().collect();
        if !filters.is_empty() {
            a.push_all(["-bsf:a", &filters.join(",")]);
        }
    }

    /// Where the sound of a remux's process is cut that comes before one
    /// whose sound starts right at its segment, as past the picture's end,
    /// or silence does (ms, from its seek point). A process stops (`-t`) once
    /// its first sound is that long ago, which in the file came before the
    /// first keyframe: by up to half a second in MPEG-TS. The sound of most
    /// remux processes begins as early.
    fn sound_cut(&self, start: u32, end: u32) -> Option<i64> {
        let au = self.audio.as_ref()?;
        if !self.video.as_ref().is_some_and(|v| v.copy) {
            return None;
        }
        let end_ms = self.boundaries[end as usize];
        let cut_ms = end_ms - self.seek_at[start as usize];
        let held_cut_ms = cut_ms - self.held_lead_ms();
        if self.holds(start) {
            let cut_ms = if end < self.segment_count() { held_cut_ms } else { cut_ms };
            return (self.held_lead_ms() > 0).then_some(cut_ms);
        }
        let silent = match &au.silence {
            Some(silence) => !silence.shortest,
            None => end < self.segment_count() && self.silent_from(end),
        };
        match silent {
            true if end == self.segment_count() => Some(cut_ms),
            // There is more picture, which has to be cut too. (Of a frame a
            // second, one may be decoded a segment before it is shown: some
            // sound is left all the same.)
            true => self.cuts_copies.then(|| (cut_ms - self.decode_delay_ms).max(LEAST_TRACK_MS)),
            false => (self.held_from == Some(end) && (!au.copy || self.cuts_copies)).then_some(held_cut_ms),
        }
    }

    /// Everything but the output: devices, inputs, the video and audio
    /// streams, from segment `start` up to `end`.
    fn stream_args(&self, ctx: &ArgsContext<'_>, start: u32, end: u32) -> Args {
        let start_ms = self.boundaries[start as usize];
        let end_ms = self.boundaries[end as usize];
        let copy = self.video.as_ref().is_some_and(|v| v.copy);
        // Remux seeks land on the keyframe at or before the seek point, which
        // sits a little past the boundary keyframe. The output starts at that
        // keyframe (the boundary), so the split times count from there.
        let seek_ms = if copy { self.seek_at[start as usize] } else { start_ms };
        let encoder = ctx.encoder.or_else(|| self.video.as_ref().and_then(|v| v.encoder.as_ref()));
        let pipeline = self.video.as_ref().map_or(Pipeline::Software, |v| {
            if ctx.encoder.is_some() { v.pipeline.for_software_encoder() } else { v.pipeline }
        });

        let mut a = Args::default();
        a.push_all(["-loglevel", "error", "-nostats", "-progress", "pipe:2", "-y"]);
        let general = a.0.len();

        // Global hardware devices and decoding. A tone mapper's device is
        // made from VAAPI's when a VAAPI encoder takes its frames.
        let vaapi = encoder.is_some_and(|e| e.accel == HwAccel::Vaapi);
        let filter_device = |a: &mut Args, device: &str| {
            if vaapi {
                a.extend(vaapi_filter_devices(device, vaapi_device()).to_vec());
            } else {
                a.push_all(["-init_hw_device", device]);
            }
        };
        if let Some(v) = self.video.as_ref().filter(|v| !v.copy) {
            // Quick Sync on Linux decodes and encodes on Intel's GPU, its
            // device made from VAAPI's (VAAPI's decoder takes that one too).
            let qsv_on_vaapi = QSV_ON_VAAPI
                && (encoder.is_some_and(|e| e.accel == HwAccel::Qsv) || v.hw_decode.as_deref() == Some("qsv"));
            match pipeline {
                Pipeline::Gpu(HwAccel::Qsv) if qsv_on_vaapi => a.extend(qsv_gpu_devices(&[], qsv_device())),
                _ if qsv_on_vaapi => a.extend(qsv_vaapi_devices(qsv_device()).to_vec()),
                _ => {}
            }
            match pipeline {
                Pipeline::Gpu(HwAccel::Qsv) if qsv_on_vaapi => {}
                Pipeline::Vulkan { .. } => {
                    filter_device(&mut a, "vulkan=vk");
                    a.push_all([
                        "-filter_hw_device",
                        "vk",
                        "-hwaccel",
                        "vulkan",
                        "-hwaccel_device",
                        "vk",
                        "-hwaccel_output_format",
                        "vulkan",
                    ]);
                }
                Pipeline::Gpu(HwAccel::Vaapi) => a.push_all([
                    "-hwaccel",
                    "vaapi",
                    "-hwaccel_device",
                    vaapi_device(),
                    "-hwaccel_output_format",
                    "vaapi",
                ]),
                Pipeline::D3d11 { .. } => a.push_all([
                    "-init_hw_device",
                    AMF_D3D11_DEVICE,
                    "-filter_hw_device",
                    "dx",
                    "-hwaccel",
                    "d3d11va",
                    "-hwaccel_device",
                    "dx",
                    "-hwaccel_output_format",
                    "d3d11",
                    "-extra_hw_frames",
                    "8",
                ]),
                // Dolby Vision on OpenCL, into Quick Sync's encoder or to
                // memory once tone mapped.
                Pipeline::Gpu(HwAccel::Qsv) | Pipeline::Software if v.maps_to_opencl() => {
                    a.push_all(QSV_OPENCL_DEVICES)
                }
                // Subtitles uploaded to Quick Sync need its device made from
                // Direct3D 11's: on the one FFmpeg makes itself, the upload
                // fails to synchronize.
                Pipeline::Gpu(HwAccel::Qsv) if self.burn.is_some() => a.push_all(QSV_D3D11_DEVICES),
                Pipeline::Gpu(HwAccel::Qsv) => a.push_all(QSV_DECODE),
                // Pictures go up to VideoToolbox's device, and to CUDA's:
                // the filters' device is the decoder's then. Text is drawn
                // on the frames themselves.
                Pipeline::Gpu(HwAccel::Videotoolbox) => {
                    if self.burn.as_ref().is_some_and(|b| !matches!(b, Burn::Text { .. })) {
                        a.push_all(["-init_hw_device", "videotoolbox=vt", "-filter_hw_device", "vt"]);
                    }
                    a.push_all(["-hwaccel", "videotoolbox", "-hwaccel_output_format", "videotoolbox_vld"])
                }
                Pipeline::Gpu(HwAccel::Rkmpp) => a.push_all(RKMPP_DECODE),
                Pipeline::Gpu(_) if self.burn.as_ref().is_some_and(|b| !matches!(b, Burn::Text { .. })) => {
                    a.push_all(CUDA_UPLOAD_DECODE)
                }
                Pipeline::Gpu(_) => {
                    a.push_all(["-hwaccel", "cuda", "-hwaccel_output_format", "cuda", "-extra_hw_frames", "8"])
                }
                Pipeline::Software => {
                    // AMF's frames are uploaded to the AMD GPU by FFmpeg: its
                    // device is the filters' then, and libplacebo makes a
                    // Vulkan device of its own.
                    let upload = amf_upload(v, encoder);
                    if upload {
                        a.push_all(["-init_hw_device", AMF_D3D11_DEVICE, "-filter_hw_device", "dx"]);
                    }
                    match v.tonemap {
                        Some(Tonemapper::Libplacebo) if !upload => {
                            filter_device(&mut a, "vulkan=vk");
                            a.push_all(["-filter_hw_device", "vk"]);
                        }
                        Some(Tonemapper::Opencl) => {
                            filter_device(&mut a, "opencl=ocl");
                            a.push_all(["-filter_hw_device", "ocl"]);
                        }
                        _ if vaapi => a.push_all(["-vaapi_device", vaapi_device()]),
                        _ => {}
                    }
                    if v.hw_decode.as_deref() == Some("rkmpp") {
                        // Its frames on its device, for RGA (`scales_on_gpu`).
                        a.push_all(RKMPP_DECODE);
                    } else if let Some(dec) = &v.hw_decode {
                        a.push_all(["-hwaccel", dec.as_str()]);
                        // Decoded on the GPU that encodes.
                        if upload && dec == "d3d11va" {
                            a.push_all(["-hwaccel_device", "dx"]);
                        }
                        if qsv_on_vaapi && dec == "qsv" {
                            a.push_all(["-hwaccel_device", "qs"]);
                        }
                        // Frames kept on the GPU for its scaler.
                        match v.scales_on_gpu(pipeline) {
                            Some(HwAccel::Vaapi) => a.push_all(["-hwaccel_output_format", "vaapi"]),
                            Some(HwAccel::Qsv) => a.push_all(["-hwaccel_output_format", "qsv"]),
                            Some(_) => a.push_all(["-hwaccel_output_format", "cuda", "-extra_hw_frames", "8"]),
                            None => {}
                        }
                    }
                }
            }
        }

        // Main input.
        let throttle = |a: &mut Args| {
            if self.throttle {
                let (rate, burst) = (trim_float(READRATE), (READRATE_BURST_MS / 1000).to_string());
                a.push_all(["-readrate", &rate, "-readrate_initial_burst", &burst]);
                if self.catchup {
                    a.push_all(["-readrate_catchup", &trim_float(READRATE_CATCHUP)]);
                }
            }
        };
        // Past the picture's end only the sound is read here, and what
        // decodes goes with the picture's own input. Without an index
        // (MPEG-TS), a seek goes by the picture, and misses there by much:
        // it is read from before that on, at once, and nothing shown before
        // the process starts is taken. What it skips is no jump of the
        // file's times for FFmpeg to set right.
        let holds = self.holds(start);
        let decoding = if holds { a.0.split_off(general) } else { Vec::new() };
        let picture_ends_ms = self.held_from.filter(|_| holds).map(|from| self.boundaries[from as usize]);
        let read_on = picture_ends_ms.filter(|_| self.seeks_by_picture);
        let held_lead_ms = if holds { self.held_lead_ms().min(seek_ms) } else { 0 };
        if let Some(ends_ms) = read_on {
            let from_ms = (ends_ms - LAST_FRAME_MS).max(0);
            a.push_all(["-dts_delta_threshold", NO_JUMP_SECS, "-noaccurate_seek", "-ss", &secs(from_ms)]);
            a.push_all(["-itsoffset", &signed_secs(from_ms - seek_ms)]);
        } else {
            throttle(&mut a);
        }
        if seek_ms > 0 && read_on.is_none() {
            // Converted audio starts at the keyframe like the copied video,
            // instead of at the seek point: no hole where an older process's
            // segment plays into this one's first.
            // (Not past the picture's end, where only the sound is read.)
            if copy && (!holds || held_lead_ms > 0) {
                a.push("-noaccurate_seek");
            }
            a.push_all(["-ss", &secs(seek_ms - held_lead_ms)]);
            if held_lead_ms > 0 {
                a.push_all(["-itsoffset", &signed_secs(-held_lead_ms)]);
            }
        }
        let partial_decode = |a: &mut Args| {
            let sound = self.audio.as_ref().filter(|au| au.silence.is_none());
            if let Some((au, (option, value))) = sound.and_then(|au| au.partial_decode.map(|d| (au, d))) {
                a.push_all([&format!("-{option}:{}", au.stream_index), value]);
            }
        };
        partial_decode(&mut a);
        a.push_all(input_options(ctx.input).iter().copied());
        // Frames RGA turns, unturned by FFmpeg.
        let unturn = |a: &mut Args| {
            if let Some(v) = self.video.as_ref().filter(|v| v.rga_turn.is_some() && self.decodes_on_rkmpp()) {
                a.push_all(unturned(v.stream_index).iter().map(String::as_str));
            }
        };
        if !holds {
            unturn(&mut a);
        }
        a.push("-i");
        a.push_os(input_arg(ctx.input));
        let mut inputs = 1;

        // Optional bitmap subtitle file as a second input.
        if let Some(Burn::ImageFile { path, .. }) = &self.burn {
            if seek_ms > 0 {
                a.push_all(["-ss", &secs(seek_ms)]);
            }
            a.push_all(MEDIA_INPUT_OPTIONS);
            a.push("-i");
            a.push_os(input_arg(path));
            inputs += 1;
        }

        // A process that starts past the beginning (another preset, a seek)
        // starts its sound as one going on through its first keyframe would
        // have. The segment muxer cuts where that keyframe comes in decoding
        // order, which the encoder's reorder delay puts that much before it
        // is shown: the sound up to it went into this segment, and the one
        // before, made by the process before, ends that much short. Started
        // with the video, the sound would leave a hole there, which players
        // stop at. It comes from a reading of the input of its own, that
        // much earlier, and up to as much before the end, its timestamps
        // that much below the video's: copied, the packets from there on
        // (FFmpeg would drop all those under the video's first as before the
        // seek point); converted, the sound from there on, as the seek's
        // own trim would leave out the same. Not where the input can't be
        // read twice alike ([`Plan::sound_read_apart`]): there the sound
        // starts with the video, as it did.
        let lead_ms = match (&self.video, encoder, &self.audio) {
            (Some(v), Some(enc), Some(_))
                if seek_ms > 0 && !copy && self.segment_format == SegmentFormat::Ts && self.sound_read_apart =>
            {
                reorder_ms(enc, v, ctx.preset).min(seek_ms)
            }
            _ => 0,
        };
        // Where that sound ends, for a process that ends before the file
        // does (segments made before come after it): before the video's
        // first frame where the lead is longer than the process, at a frame
        // every second or fewer. Neither sound ends by a length given to
        // the reading (`-t`): FFmpeg takes none under zero, and without an
        // accurate seek counts it from the keyframe the seek landed on,
        // seconds before in a file with few of them.
        let sound_ends_ms = (lead_ms > 0 && end < self.segment_count()).then(|| end_ms - seek_ms - lead_ms);
        let silence = self.audio.as_ref().and_then(|au| au.silence.as_ref());
        let audio_input = if lead_ms > 0 && silence.is_none() {
            throttle(&mut a);
            let copied = self.audio.as_ref().is_some_and(|au| au.copy);
            if !copied {
                a.push("-noaccurate_seek");
            }
            a.push_all(["-ss", &secs(seek_ms - lead_ms), "-itsoffset", &format!("-{}", secs(lead_ms))]);
            partial_decode(&mut a);
            a.push_all(input_options(ctx.input).iter().copied());
            a.push("-i");
            a.push_os(input_arg(ctx.input));
            inputs += 1;
            inputs - 1
        } else if let Some(Silence { source, .. }) = silence {
            // Silence starts where the sound would, a remux's where a
            // process going on through its first keyframe cuts.
            let early_ms = if copy { self.decode_delay_ms - SILENCE_LATE_MS } else { lead_ms };
            let offset = start_ms - seek_ms - early_ms;
            a.push_all(["-itsoffset", &signed_secs(offset), "-f", "lavfi", "-i", source]);
            inputs += 1;
            inputs - 1
        } else {
            0
        };
        // Past its end the picture comes from its last: copied, from the
        // keyframe kept of it, a few times a segment; converted, from the
        // frames before its end, the last of them repeated, all of them
        // decoded and made as the film's are, for the same stream.
        let (mut stays, mut last_frame) = (None, None);
        if let Some(((stills, _), still)) = self.stills().zip(self.still.as_ref()).filter(|_| copy && holds) {
            throttle(&mut a);
            // As it is in its file, not made what a joined film would need.
            a.push_all(["-f", "concat", "-auto_convert", "0", "-i"]);
            a.push_os(input_arg(still));
            // Decoded before it is shown in fMP4, no longer than the film's
            // frames are out of order; in MPEG-TS right then. So none is
            // before the last of the film's frames.
            let times = stills.times(if self.segment_format == SegmentFormat::Ts { 0 } else { self.decode_delay_ms });
            // (`-t` would let some through that come after the process's end:
            // it goes by when FFmpeg takes them to be decoded.)
            let all = stills.a_segment() * i64::from(end - start);
            stays = Some(format!("{times},noise=drop=gte(n\\,{all})"));
        } else if let Some((ends_ms, v)) = picture_ends_ms.zip(self.video.as_ref()) {
            let before_ms = if self.seeks_by_picture {
                ((KEYFRAME_FRAMES * 1000.0 / v.frame_rate) as i64).max(LAST_FRAME_UNINDEXED_MS)
            } else {
                LAST_FRAME_MS
            };
            let from_ms = (ends_ms - before_ms).max(0);
            a.0.extend(decoding);
            if from_ms > 0 {
                // From the keyframe on: that frame may last longer.
                a.push_all(["-noaccurate_seek", "-ss", &secs(from_ms)]);
            }
            if self.seeks_by_picture {
                // Read from anywhere, not a keyframe: up to the next one a
                // GPU's decoder fails at each frame, which may be most of
                // those read, and FFmpeg would give up. Only the last has to
                // be there.
                a.push_all(["-max_error_rate", "1"]);
            }
            unturn(&mut a);
            a.push_all(input_options(ctx.input).iter().copied());
            a.push("-i");
            a.push_os(input_arg(ctx.input));
            last_frame = Some(format!(
                "[{inputs}:{}]tpad=stop=-1:stop_mode=clone,trim=start={},setpts=PTS-STARTPTS,",
                v.stream_index,
                secs(ends_ms - from_ms + 100)
            ));
        }

        if seek_ms > 0 {
            a.push_all(["-output_ts_offset", &secs(seek_ms)]);
        }

        let cut_ms = self.sound_cut(start, end);

        // Video.
        match &self.video {
            Some(v) if v.copy => match &stays {
                Some(times) => {
                    a.push_all(["-map", &format!("{inputs}:0"), "-c:v", "copy", "-bsf:v", times]);
                }
                None => {
                    a.push_all(["-map", &format!("0:{}", v.stream_index), "-c:v", "copy"]);
                    // As `-t` does elsewhere, which the sound needs more of.
                    if cut_ms.is_some() && end < self.segment_count() && self.held_from != Some(end) {
                        a.push_all(["-bsf:v", &picture_until(end_ms - seek_ms)]);
                    }
                }
            },
            Some(v) => {
                let input = last_frame.unwrap_or_else(|| format!("[0:{}]", v.stream_index));
                let graph = self.filter_graph(v, encoder, pipeline, start_ms, ctx.shader_cache, &input);
                a.push_all(["-filter_complex", &graph, "-map", "[vout]"]);
                if let Some(enc) = encoder {
                    a.extend(encoder_args(enc, v, ctx.preset));
                }
                if let Some(primaries) = v.vui_primaries.filter(|_| encoder.is_some_and(|e| e.accel == HwAccel::Amf)) {
                    a.push_all(["-bsf:v", &format!("h264_metadata=colour_primaries={primaries}")]);
                }
                if let Some((num, den)) =
                    v.rkmpp_sample_aspect().filter(|_| encoder.is_some_and(|e| e.accel == HwAccel::Rkmpp))
                {
                    let filter = if v.codec == VideoCodec::H264 { "h264_metadata" } else { "hevc_metadata" };
                    a.push_all(["-bsf:v", &format!("{filter}=sample_aspect_ratio={num}/{den}")]);
                }
                let keyint = format!("expr:gte(t,n_forced*{})", trim_float(self.segment_seconds));
                a.push_all(["-force_key_frames", &keyint]);
            }
            None => a.push("-vn"),
        }

        // Audio.
        let fills_sound = silence.is_none() && self.sound_ends.is_some_and(|sound_ends| sound_ends < end_ms);
        match &self.audio {
            Some(au) => {
                match silence {
                    Some(silence) => {
                        a.push_all(["-map", &format!("{audio_input}:0")]);
                        if silence.shortest {
                            a.push("-shortest");
                        }
                    }
                    None => a.push_all(["-map", &format!("{audio_input}:{}", au.stream_index)]),
                }
                if au.copy && lead_ms > 0 {
                    let ends =
                        sound_ends_ms.map(|ms| format!("+gte(pts*tb\\,{})", signed_secs(ms))).unwrap_or_default();
                    let drop = format!("noise=drop=lt(pts*tb\\,-{}){ends}", secs(lead_ms));
                    a.push_all(["-c:a", "copy", "-bsf:a", &drop]);
                } else if au.copy {
                    a.push_all(["-c:a", "copy"]);
                    if let Some(cut) = cut_ms.filter(|_| self.segment_format == SegmentFormat::Ts) {
                        a.push_all(["-bsf:a", &sound_until(cut)]);
                    }
                    // FFmpeg copies the packets the demuxer's seek landed
                    // on before the seek point too (`-copypriorss` -1): up
                    // to a keyframe interval of sound (1.5 s of E-AC-3 in
                    // Matroska) that the previous process's segment has
                    // already played. Beside transcoded video, which starts
                    // at the seek point, they are left out. (A remux's video
                    // starts at the keyframe before its seek point, and its
                    // sound with it.)
                    if seek_ms > 0 && (!copy || holds) && held_lead_ms == 0 {
                        a.push_all(["-copypriorss:a", "0"]);
                    }
                } else {
                    // (Beside copied video as late as silence, and for the
                    // same reason.)
                    let from_ms = if holds && copy { SILENCE_LATE_MS - held_lead_ms } else { -lead_ms };
                    let trim = (from_ms != 0 || read_on.is_some()).then(|| {
                        let ends = sound_ends_ms.or(cut_ms.filter(|_| holds));
                        let ends = ends.map(|ms| format!(":end={}", signed_secs(ms))).unwrap_or_default();
                        format!("atrim=start={}{ends}", signed_secs(from_ms))
                    });
                    let trim = trim.or(cut_ms.map(|ms| format!("atrim=end={}", secs(ms))));
                    let pad = fills_sound.then_some("apad");
                    let filters: Vec<&str> = pad.into_iter().chain(trim.as_deref()).chain(au.downmix).collect();
                    if !filters.is_empty() {
                        a.push_all(["-af", &filters.join(",")]);
                    }
                    a.push_all([
                        "-c:a",
                        au.codec.as_str(),
                        "-ac",
                        &au.channels.to_string(),
                        "-b:a",
                        &format!("{}k", au.bitrate_kbps),
                    ]);
                    if let Some(rate) = au.resample {
                        a.push_all(["-ar", &rate.to_string()]);
                    }
                }
            }
            None => a.push("-an"),
        }

        a.push_all(["-map_metadata", "-1", "-map_chapters", "-1", "-max_muxing_queue_size", "8192"]);
        // Never shift timestamps (B-frame delay would otherwise move only the
        // process that starts at 0), so every process shares one timeline.
        a.push_all(["-avoid_negative_ts", "disabled"]);
        if holds {
            // A picture that stays comes all at once: FFmpeg would write it
            // well before its sound, in other segments.
            a.push_all(["-max_interleave_delta", "0"]);
        }
        // Nothing else ends silence and a picture that stays.
        let endless = fills_sound || holds || silence.is_some_and(|silence| !silence.shortest);
        if end < self.segment_count() || endless {
            // (Counted from the seek point.)
            let late_ms = cut_ms.map_or(0, |_| SOUND_LATE_MS);
            a.push_all(["-t", &secs(end_ms - seek_ms + late_ms)]);
        }
        a
    }

    fn filter_graph(
        &self,
        v: &VideoOut,
        encoder: Option<&EncoderInfo>,
        pipeline: Pipeline,
        start_ms: i64,
        shader_cache: Option<&Path>,
        input: &str,
    ) -> String {
        let (w, h) = (v.width, v.height);
        // The pixel format the encoder gets (from the CPU, or downloaded).
        let ten_bit = v.hdr.map(|_| ten_bit_format(encoder.map_or(HwAccel::None, |e| e.accel)));
        // Zero-copy: one GPU scaler converts to NV12 (P010 for HDR) for the encoder.
        if let Pipeline::Gpu(accel) = pipeline {
            // Picture subtitles laid on by Quick Sync (see `qsv_burns`), over
            // the frame at its own size, then scaled. The subtitles' last
            // picture stays at their end (`repeat`): with `pass` Quick Sync
            // drops the video's last frame.
            let subs = match &self.burn {
                Some(Burn::Image { stream_index, .. }) => Some(format!("[0:{stream_index}]")),
                Some(Burn::ImageFile { .. }) => Some("[1:0]".to_owned()),
                _ => None,
            };
            if let Some(subs) = subs.filter(|_| accel == HwAccel::Qsv) {
                let scale = if (w, h) != (v.src_width, v.src_height) {
                    format!(",vpp_qsv=w={w}:h={h}:format=nv12")
                } else {
                    String::new()
                };
                // A canvas taller than the frame (a film cropped to 2.40:1
                // with a 16:9 canvas) is cut to the frame's height, its
                // bottom kept, as the CPU's overlay clips it: Quick Sync's
                // takes no position above the frame.
                return format!(
                    "{subs}{},format=bgra,hwupload=extra_hw_frames=16[subs];{input}[subs]overlay_qsv=\
                     x=(main_w-overlay_w)/2:y=main_h-overlay_h:eof_action=repeat:repeatlast=1{scale}[vout]",
                    fitted_canvas(v.src_width, v.src_height, -1),
                );
            }
            let format = if v.hdr.is_some() { "p010le" } else { "nv12" };
            let scaler = match accel {
                HwAccel::Vaapi => format!("scale_vaapi=w={w}:h={h}:format={format}"),
                // Tagged first where the source isn't: Quick Sync leaves
                // frames of unknown colors as they are.
                HwAccel::Qsv if v.tonemap == Some(Tonemapper::QuickSync) => {
                    v.tonemap_input.iter().map(|f| format!("{f},")).chain([qsv_tonemap(w, h)]).collect()
                }
                // Tagged first too: OpenCL goes by the tags where it can't
                // apply the metadata (profile 7's, which needs its
                // enhancement layer).
                HwAccel::Qsv if v.maps_to_opencl() => v
                    .tonemap_input
                    .iter()
                    .map(|f| format!("{f},"))
                    .chain([qsv_opencl_tonemap(w, h, &qsv_opencl_curve(v), true)])
                    .collect(),
                HwAccel::Qsv => format!("vpp_qsv=w={w}:h={h}:format={format}"),
                HwAccel::Videotoolbox if v.tonemap == Some(Tonemapper::Videotoolbox) => {
                    v.tonemap_input.iter().map(|f| format!("{f},")).chain([vt_tonemap(w, h, &vt_curve(v))]).collect()
                }
                // In 8 bits for Metal's overlay.
                HwAccel::Videotoolbox if self.burn.is_some() => format!("scale_vt=w={w}:h={h}:format=nv12"),
                HwAccel::Videotoolbox => format!("scale_vt=w={w}:h={h}"),
                HwAccel::Rkmpp => v.rga(w, h, format),
                // Tagged first, as for the CPU's tone mapping.
                _ if v.tonemap == Some(Tonemapper::Cuda) => v
                    .tonemap_input
                    .iter()
                    .map(|f| format!("{f},"))
                    .chain([cuda_tonemap(w, h, &own_gpu_curve(v))])
                    .collect(),
                _ => format!("scale_cuda=w={w}:h={h}:format={format}"),
            };
            if let Some(burn) = self.burn.as_ref().filter(|_| matches!(accel, HwAccel::Nvenc | HwAccel::Videotoolbox)) {
                return own_gpu_burn(burn, accel, v, &format!("{input}{scaler}"), start_ms);
            }
            return format!("{input}{scaler}[vout]");
        }
        let scale_needed = v.width != v.src_width || v.height != v.src_height;
        // Zero-copy on Direct3D 11: scaled into NV12 for AMF.
        if let Pipeline::D3d11 { encode_on_gpu } = pipeline {
            let mut steps = vec![format!("scale_d3d11=width={w}:height={h}:format=nv12")];
            if !encode_on_gpu {
                // x265 takes no NV12.
                steps.push("hwdownload,format=nv12,format=yuv420p".into());
            }
            return format!("{input}{}[vout]", steps.join(","));
        }

        // Everything is done at the output's size as early as it can be:
        // deinterlacing at the source's, then tone mapping and scaling in one
        // step where the tone mapper scales (libplacebo, zimg), picture
        // subtitles laid on the scaled frame.
        let mut pre = Vec::<String>::new(); // before the (optional) overlay
        let mut post = Vec::<String>::new(); // after it

        if v.deinterlace {
            pre.push("yadif=mode=send_frame:deint=interlaced".into());
        }
        // Scaled by the GPU that decoded the frames, then copied to memory:
        // in 10 bits for tone mapping and HDR kept.
        let scale_needed = match v.scales_on_gpu(pipeline) {
            // HDR scaled and tone mapped on the GPU, then copied to memory:
            // for subtitles to burn in, or a software encoder standing in
            // for Quick Sync's.
            _ if v.maps_to_opencl() => {
                pre.extend(v.tonemap_input.clone());
                pre.push(qsv_opencl_tonemap(w, h, &qsv_opencl_curve(v), false));
                false
            }
            // Tone mapped as it scales, for a software encoder standing in
            // for Quick Sync's.
            Some(HwAccel::Qsv) if v.tonemap == Some(Tonemapper::QuickSync) => {
                pre.extend(v.tonemap_input.clone());
                pre.push(format!("{},hwdownload,format=nv12", qsv_tonemap(w, h)));
                false
            }
            Some(accel) => {
                let format = if v.tonemap.is_some() || v.hdr.is_some() { "p010le" } else { "nv12" };
                let scaler = match accel {
                    HwAccel::Vaapi => format!("scale_vaapi=w={w}:h={h}:format={format}"),
                    HwAccel::Qsv => format!("vpp_qsv=w={w}:h={h}:format={format}"),
                    HwAccel::Rkmpp => v.rga(w, h, format),
                    _ => format!("scale_cuda=w={w}:h={h}:format={format}"),
                };
                pre.push(format!("{scaler},hwdownload,format={format}"));
                false
            }
            None => scale_needed,
        };
        let hardware = encoder.is_some_and(|e| e.hardware);
        // Whether hardware encoders get the tone mapper's NV12 as it is.
        let mut nv12 = v.tonemap == Some(Tonemapper::Libplacebo);
        match v.tonemap {
            Some(Tonemapper::Libplacebo) => {
                let vulkan = matches!(pipeline, Pipeline::Vulkan { .. });
                let format = match (vulkan, v.hdr.is_some()) {
                    (true, false) => "nv12",
                    (true, true) => "p010",
                    // What hardware encoders take as it is.
                    (false, false) if hardware => "nv12",
                    (false, false) => "yuv420p",
                    (false, true) => "p010le",
                };
                // To SDR (tone mapping), or to the HDR format kept.
                let target = match v.hdr {
                    Some(hdr) => format!("colorspace=bt2020nc:color_primaries=bt2020:color_trc={}", hdr.transfer()),
                    None => "colorspace=bt709:color_primaries=bt709:color_trc=bt709".to_owned(),
                };
                // Shaders compiled by earlier processes save ~0.2 s at the
                // start of each one.
                let cache = shader_cache.and_then(shader_cache_option).map(|o| format!(":{o}")).unwrap_or_default();
                // What libplacebo gets: the source, or frames the GPU scaled.
                let size_in = if v.scales_on_gpu(pipeline).is_some() { (w, h) } else { (v.src_width, v.src_height) };
                let quality = placebo_quality_options(v.tonemap_quality, size_in, (w, h), v.hdr.is_none());
                // The base layer alone: whichever decoder brings the frames,
                // with their Dolby Vision metadata or without.
                let unread = if v.base_layer_only { ":apply_dolbyvision=0" } else { "" };
                let fallback =
                    if v.placebo_fallback_peak { format!(":{PLACEBO_FALLBACK_PEAK}") } else { String::new() };
                pre.push(format!(
                    "libplacebo=w={w}:h={h}:format={format}:{target}:range=tv:{PLACEBO_CURVE}:{PLACEBO_STATIC_PEAK}{fallback}{unread}{quality}{cache}"
                ));
                match pipeline {
                    // Frames stay in Vulkan memory all the way into h264_vulkan.
                    Pipeline::Vulkan { encode_on_gpu: true } => return format!("{input}{}[vout]", pre.join(",")),
                    // One download of the (already scaled) frame.
                    Pipeline::Vulkan { encode_on_gpu: false } => pre.push(format!("hwdownload,format={format}")),
                    _ => {}
                }
            }
            // Done on the GPU, above.
            Some(Tonemapper::Opencl) if v.maps_to_opencl() => {}
            Some(Tonemapper::Opencl) => {
                pre.extend(v.tonemap_input.clone());
                pre.push(opencl_tonemap(&opencl_curve(v)));
                if scale_needed {
                    pre.push(format!("scale={}:{}:flags=bicubic", v.width, v.height));
                }
            }
            Some(Tonemapper::Zscale | Tonemapper::Tonemapx | Tonemapper::TonemapLut) => {
                pre.extend(v.tonemap_input.clone());
                // The GPU that scaled the frames brings them in P010.
                let p010 = v.scales_on_gpu(pipeline).is_some();
                nv12 |= p010 && v.cpu_tonemap.keeps_nv12();
                pre.push(v.cpu_tonemap.filters(scale_needed.then_some((v.width, v.height)), p010));
            }
            // Done as Quick Sync scaled (only it decodes for it), or on
            // NVIDIA's GPU or the Mac's, between its decoder and encoder
            // alone (`Plan::without_gpu_tonemapping` otherwise).
            Some(Tonemapper::QuickSync | Tonemapper::Cuda | Tonemapper::Videotoolbox) => {}
            None => {
                if scale_needed {
                    pre.push(format!("scale={}:{}:flags=bicubic", v.width, v.height));
                }
            }
        }
        if let Some(Burn::Text { file_name, fonts_dir, .. }) = &self.burn {
            // libass works on absolute subtitle times; frames are on the local
            // (offset) timeline, so shift around the filter.
            let offset = secs(start_ms);
            let fonts = fonts_dir.as_deref().map(|dir| format!(":fontsdir={}", filter_path(dir))).unwrap_or_default();
            post.push(format!(
                "setpts=PTS+{offset}/TB,subtitles=filename={file_name}{fonts}:original_size={}x{},setpts=PTS-{offset}/TB",
                v.src_width, v.src_height
            ));
        }
        let vulkan = matches!(pipeline, Pipeline::Vulkan { .. });
        match ten_bit {
            _ if encoder.is_some_and(|e| e.accel == HwAccel::Vaapi) => {
                post.push(format!("format={},{VAAPI_UPLOAD}", if ten_bit.is_some() { "p010" } else { "nv12" }));
            }
            // Uploaded to the GPU for AMF (to the filters' device).
            _ if pipeline == Pipeline::Software && amf_upload(v, encoder) => {
                post.push(format!("format={},hwupload", if ten_bit.is_some() { "p010le" } else { "nv12" }));
            }
            // The Vulkan path already delivers NV12, which every encoder
            // accepts; P010 for HDR, which x265 doesn't.
            None if vulkan => {}
            Some("p010le") if vulkan => {}
            Some(format) => post.push(format!("format={format}")),
            None if encoder.is_some_and(|e| e.accel == HwAccel::Rkmpp) => post.push("format=nv12".into()),
            None if hardware && nv12 => post.push("format=nv12".into()),
            None => post.push("format=yuv420p".into()),
        }

        let join = |parts: &[String]| if parts.is_empty() { "null".to_owned() } else { parts.join(",") };
        // Picture subtitles come on a canvas of their own (1080p on 4K discs):
        // it is fitted to the (scaled) frame's width, keeping its shape, and
        // laid on the bottom of the frame.
        let overlay = |subs: &str| {
            format!(
                "{input}{}[base];{subs}scale={}:-1[subs];[base][subs]overlay=x=(W-w)/2:y=H-h:eof_action=pass:repeatlast=0[ov];[ov]{}[vout]",
                join(&pre),
                v.width,
                join(&post)
            )
        };
        match &self.burn {
            Some(Burn::Image { stream_index, .. }) => overlay(&format!("[0:{stream_index}]")),
            Some(Burn::ImageFile { .. }) => overlay("[1:0]"),
            _ => {
                let mut all = pre;
                all.extend(post);
                format!("{input}{}[vout]", join(&all))
            }
        }
    }
}

pub struct ArgsContext<'a> {
    pub input: &'a Path,
    /// Overrides the planned encoder (software fallback when hardware sessions run out).
    pub encoder: Option<&'a EncoderInfo>,
    pub relative_split_times: bool,
    /// The software encoder's preset for this process (see [`crate::adaptive`]).
    pub preset: Option<&'a str>,
    /// Folder for libplacebo's compiled shaders (see [`shader_cache_option`]).
    pub shader_cache: Option<&'a Path>,
}

/// Subtitle codecs a Matroska file holds as they are.
const MATROSKA_SUBTITLES: [&str; 7] =
    ["subrip", "ass", "ssa", "webvtt", "hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle"];

/// The text subtitles an MP4 conversion makes its own (`mov_text`).
const MP4_TEXT_SUBTITLES: [&str; 6] = ["subrip", "ass", "ssa", "webvtt", "mov_text", "text"];

#[derive(Default)]
struct Args(Vec<OsString>);

impl Args {
    fn push(&mut self, s: &str) {
        self.0.push(s.into());
    }
    fn push_os(&mut self, s: OsString) {
        self.0.push(s);
    }
    fn push_all<'a>(&mut self, items: impl IntoIterator<Item = &'a str>) {
        self.0.extend(items.into_iter().map(OsString::from));
    }
    fn extend(&mut self, items: Vec<String>) {
        self.0.extend(items.into_iter().map(OsString::from));
    }
}

/// NVIDIA's decoder on a device of its own that the filters share, where
/// picture subtitles are uploaded to it for `overlay_cuda`.
pub const CUDA_UPLOAD_DECODE: [&str; 12] = [
    "-init_hw_device",
    "cuda=cu",
    "-filter_hw_device",
    "cu",
    "-hwaccel",
    "cuda",
    "-hwaccel_device",
    "cu",
    "-hwaccel_output_format",
    "cuda",
    "-extra_hw_frames",
    "8",
];

/// The filter graph laying `burn` on frames NVIDIA's GPU or the Mac's
/// decoded and scaled (`main`), without them leaving it (see `own_burns`),
/// as the CPU lays them on: picture subtitles fitted to the frame's width
/// at its bottom, text drawn by libass at the output's size, on the
/// source's layout, its times shifted around it as the CPU's (`start_ms`).
/// Metal's overlay takes no position: its pictures are the frame's size,
/// transparent around the subtitles.
fn own_gpu_burn(burn: &Burn, accel: HwAccel, v: &VideoOut, main: &str, start_ms: i64) -> String {
    let (w, h) = (v.width, v.height);
    const METAL_OVERLAY: &str = "overlay_videotoolbox=eof_action=pass:repeatlast=0[vout]";
    let pictures = |subs: &str| match accel {
        HwAccel::Nvenc => format!(
            "{subs}{},format=yuva420p,hwupload=extra_hw_frames=16[subs];{main}[base];[base][subs]overlay_cuda=\
             x=(main_w-overlay_w)/2:y=main_h-overlay_h:eof_action=pass:repeatlast=0[vout]",
            fitted_canvas(w, h, -2)
        ),
        _ => format!(
            "{subs}{},format=bgra,pad={w}:{h}:0:'oh-ih':color=black@0,hwupload[subs];{main}[base];[base][subs]{METAL_OVERLAY}",
            fitted_canvas(w, h, -2)
        ),
    };
    match burn {
        Burn::Image { stream_index, .. } => pictures(&format!("[0:{stream_index}]")),
        Burn::ImageFile { .. } => pictures("[1:0]"),
        Burn::Text { file_name, fonts_dir, .. } => {
            let offset = secs(start_ms);
            let fonts = fonts_dir.as_deref().map(|dir| format!(":fontsdir={}", filter_path(dir))).unwrap_or_default();
            let draw = |filter: &str, extra: &str| {
                format!(
                    "setpts=PTS+{offset}/TB,{filter}=filename={file_name}{fonts}:original_size={}x{}{extra},\
                     setpts=PTS-{offset}/TB",
                    v.src_width, v.src_height
                )
            };
            let filter = if accel == HwAccel::Nvenc { "subtitles_cuda" } else { "subtitles_videotoolbox" };
            format!("{main},{}[vout]", draw(filter, ""))
        }
    }
}

/// Quick Sync's devices where it lays subtitles on (see `Plan::filter_graph`):
/// its device made from Direct3D 11's, on Intel's GPU.
pub const QSV_D3D11_DEVICES: [&str; 12] = [
    "-init_hw_device",
    "d3d11va=dx:,vendor_id=0x8086",
    "-init_hw_device",
    "qsv=qs@dx",
    "-filter_hw_device",
    "qs",
    "-hwaccel",
    "qsv",
    "-hwaccel_device",
    "qs",
    "-hwaccel_output_format",
    "qsv",
];

/// The devices where OpenCL tone maps HDR ([`qsv_opencl_tonemap`]):
/// Quick Sync's and OpenCL's both made from the Direct3D 11 one on Intel's
/// GPU, so that frames map between the three, and FFmpeg's own decoder on
/// that one, its frames kept there.
pub const QSV_OPENCL_DEVICES: [&str; 14] = [
    "-init_hw_device",
    "d3d11va=dx:,vendor_id=0x8086",
    "-init_hw_device",
    "qsv=qs@dx",
    "-init_hw_device",
    "opencl=ocl@dx",
    "-filter_hw_device",
    "qs",
    "-hwaccel",
    "d3d11va",
    "-hwaccel_device",
    "dx",
    "-hwaccel_output_format",
    "d3d11",
];

/// Whether Quick Sync's device is made from VAAPI's (Linux) rather than
/// from Direct3D 11's or by FFmpeg itself (Windows).
pub const QSV_ON_VAAPI: bool = cfg!(not(windows));

/// Quick Sync's device on Linux: VAAPI's on Intel's render node, with
/// Intel's driver, and Quick Sync's made from it (`qs`), which its decoder,
/// filters and encoder then use. FFmpeg's own is on the first render node,
/// whichever GPU that is, and frames map between the two for
/// `tonemap_vaapi`.
pub fn qsv_vaapi_devices(node: &str) -> [String; 4] {
    ["-init_hw_device".into(), format!("vaapi=va:{node},driver=iHD"), "-init_hw_device".into(), "qsv=qs@va".into()]
}

/// Quick Sync's decoder into its own frames, for its scaler: on Windows on
/// the device FFmpeg makes.
pub const QSV_DECODE: [&str; 4] = ["-hwaccel", "qsv", "-hwaccel_output_format", "qsv"];

/// Quick Sync's devices for frames that stay on the GPU: on Linux its
/// device made from VAAPI's ([`qsv_vaapi_devices`]) on `node`, the
/// filters' too; `windows` (one of the lists above) on Windows.
pub fn qsv_gpu_devices(windows: &[&str], node: &str) -> Vec<String> {
    if !QSV_ON_VAAPI {
        return windows.iter().map(|s| s.to_string()).collect();
    }
    let mut args = qsv_vaapi_devices(node).to_vec();
    let decode =
        ["-filter_hw_device", "qs", "-hwaccel", "qsv", "-hwaccel_device", "qs", "-hwaccel_output_format", "qsv"];
    args.extend(decode.map(String::from));
    args
}

/// Quick Sync's rate control besides the bitrates: bitrate control per
/// macroblock, for the picture's sake. Not for H.264 in low power
/// ([`QSV_LOW_POWER`]): there, with it, it took 6 to 16 % more bits than
/// Quick Sync's other encoder (Jellyfin's settings) for the same picture on
/// an Iris Xe (BD-rate by PSNR, SSIM and XPSNR: 1080p made 720p at 2 to
/// 5.5 Mb/s, a 4K HDR10 film made 1080p at 5 to 10 Mb/s); without it, -3
/// to 11 %, every metric better, as fast (729 frames a second against 706
/// on the 720p). `-preset medium` came nearer still (-4 to 7 %), but 10 to
/// 17 % slower with three or four jobs at once.
pub const QSV_VBR: [&str; 2] = ["-mbbrc", "1"];
/// Quick Sync's low-power encoder (VDEnc), where its start-up test passed
/// ([`EncoderInfo::low_power`]). On an Iris Xe, 4K HDR10 made 1080p went
/// 13 to 25 % faster beside libplacebo, which it leaves the shader cores
/// to, and 4K SDR 17 % faster; a film scored as high on VMAF or higher.
pub const QSV_LOW_POWER: [&str; 2] = ["-low_power", "1"];

/// Whether Quick Sync's encoder codes `w×h` frames at the same size from
/// memory as from its scaler's surfaces, and so writes the same parameter
/// sets either way. From memory it rounds the width up to 16 and an H.264
/// picture's height to 16 (HEVC's to 32); its scaler's surfaces are rounded
/// up to 32 both ways, and the encoder codes at their size (FFmpeg's
/// qsvenc.c and qsvvpp.c). 1080 lines are 1088 either way, 720 are 720 or
/// 736.
pub fn qsv_codes_alike(codec: VideoCodec, w: i64, h: i64) -> bool {
    let up = |n: i64, to: i64| (n.max(1) + to - 1) / to * to;
    up(w, 16) == up(w, 32) && (codec == VideoCodec::Hevc || up(h, 16) == up(h, 32))
}
/// VAAPI's rate control: variable, capped by `-maxrate`.
pub const VAAPI_VBR: [&str; 2] = ["-rc_mode", "VBR"];

/// Rockchip's rate control: variable, between a sixteenth of the bitrate
/// and `-maxrate` (jellyfin-ffmpeg's `rkmppenc.c`).
pub const RKMPP_VBR: [&str; 2] = ["-rc_mode", "VBR"];

/// Rockchip's encoder one frame in, one out. Otherwise it keeps up to four
/// frames queued, and a keyframe forced on a frame (which it asks for as
/// the frame is queued) could start before it, off the segment's boundary.
pub const RKMPP_IN_ORDER: [&str; 2] = ["-flags:v", "+low_delay"];

/// Rockchip's decoder (MPP), its frames kept in DRM PRIME buffers on its
/// device for RGA's scaler. `-hwaccel rkmpp` picks MPP's decoder for the
/// codec, which has no software fallback: a stream it can't decode fails
/// the process, so it decodes only what its start-up test passed.
pub const RKMPP_DECODE: [&str; 8] = [
    "-init_hw_device",
    "rkmpp=rk",
    "-hwaccel",
    "rkmpp",
    "-hwaccel_device",
    "rk",
    "-hwaccel_output_format",
    "drm_prime",
];

/// RGA's scaler making `w`×`h` frames in `format` (`nv12`, or `p010le` on
/// RGA3). It keeps the source's shape unless told not to: the planned size
/// is kept as the other GPUs' scalers keep it.
pub fn rkmpp_scale(w: i64, h: i64, format: &str) -> String {
    format!("scale_rkrga=w={w}:h={h}:format={format}:force_original_aspect_ratio=disable")
}

/// RGA's scaler turning the frames by `transpose` too (`vpp_rkrga`, which
/// keeps the size it is given), into `w`×`h` frames as they are shown.
/// Its size is the frames' before they turn: swapped for a quarter turn.
pub fn rga_turn(w: i64, h: i64, format: &str, transpose: &str) -> String {
    let (w, h) = if matches!(transpose, "clock" | "cclock") { (h, w) } else { (w, h) };
    format!("vpp_rkrga=w={w}:h={h}:format={format}:transpose={transpose}")
}

/// How RGA turns a picture whose display matrix turns it by `degrees`
/// counterclockwise ([`MediaStream::rotation_degrees`]), as FFmpeg turns
/// it in memory: `None` for a turn that isn't a quarter or a half.
pub(crate) fn rga_transpose(degrees: i64) -> Option<&'static str> {
    match degrees {
        90 => Some("cclock"),
        180 => Some("reversal"),
        270 => Some("clock"),
        _ => None,
    }
}

/// An input option that sets video stream `index`'s display matrix aside,
/// for frames RGA turns ([`VideoOut::rga_turn`]): FFmpeg would turn them
/// again, and its output would tell players to turn them once more.
pub fn unturned(index: i64) -> [String; 2] {
    [format!("-display_rotation:{index}"), "0".into()]
}

/// Whether RGA scales `src` frames to `out`: within 8 times either way,
/// which RGA3 (RK3588) takes and RGA2 too, from sources 68 pixels wide or
/// more, which RGA3 needs.
pub fn rga_fits(src: (i64, i64), out: (i64, i64)) -> bool {
    let within = |a: i64, b: i64| a > 0 && b > 0 && a <= RGA_MAX_SCALE * b && b <= RGA_MAX_SCALE * a;
    src.0 >= RGA_MIN_WIDTH && within(src.0, out.0) && within(src.1, out.1)
}

/// RGA3's narrowest source, and how many times RGA scales either way
/// ([`rga_fits`]).
const RGA_MIN_WIDTH: i64 = 68;
const RGA_MAX_SCALE: i64 = 8;

/// `num`:`den` as H.264's and HEVC's VUI write a sample aspect ratio, in
/// lowest terms below 65536 (16 bits each); `None` for square pixels.
pub fn sample_aspect_at(num: i64, den: i64) -> Option<(i64, i64)> {
    if num <= 0 || den <= 0 {
        return None;
    }
    let gcd = |mut a: i64, mut b: i64| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    let g = gcd(num, den);
    let (mut n, mut d) = (num / g, den / g);
    if n.max(d) > 65_535 {
        // Approximated to 1/10000 of its value (rounding sizes to even
        // numbers makes such ratios).
        let ratio = num as f64 / den as f64;
        (n, d) = ((ratio * 10_000.0).round() as i64, 10_000);
        let g = gcd(n, d);
        (n, d) = (n / g, d / g);
    }
    (n != d).then_some((n, d))
}

/// [`secs`] of a time that may be before zero.
fn signed_secs(ms: i64) -> String {
    if ms < 0 { format!("-{}", secs(-ms)) } else { secs(ms) }
}

/// Whether FFmpeg sets jumps in this file's timestamps right as it reads
/// it: it does for the formats that say theirs may jump (MPEG-TS, MPEG-PS
/// and Ogg, of those Bosh reads), recordings and joined files above all.
fn timestamps_jump(media: &MediaInfo) -> bool {
    match media.format_name.as_deref() {
        Some(name) => name.split(',').any(|n| matches!(n, "mpegts" | "mpegtsraw" | "mpeg" | "ogg")),
        None => matches!(media.container.as_deref(), Some("ts" | "mpeg" | "ogg")),
    }
}

/// A video stream's frames a second: 24 where it doesn't say, 120 at most.
fn frame_rate(src: &MediaStream) -> f64 {
    src.frame_rate.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(24.0).min(120.0)
}

/// How long the encoder holds a frame back between coding and showing it
/// (ms): x264 and x265 put their B-frames in a pyramid, two frames deep,
/// but for x264's own `ultrafast`, which codes none (the automatic preset's
/// keeps them, see [`encoder_options`]). The GPU's encoders, whose drivers
/// decide, as measured at start-up ([`EncoderInfo::reorder_frames`]); none
/// where that failed.
fn reorder_ms(enc: &EncoderInfo, v: &VideoOut, preset: Option<&str>) -> i64 {
    let frames = if !matches!(enc.accel, HwAccel::None | HwAccel::Auto) {
        enc.reorder_frames.unwrap_or(0)
    } else {
        let preset = preset.unwrap_or(if v.preset == AUTO { "veryfast" } else { &v.preset });
        if v.codec == VideoCodec::H264 && preset == "ultrafast" && v.preset != AUTO { 0 } else { 2 }
    };
    (f64::from(frames) * 1000.0 / v.frame_rate).round() as i64
}

fn encoder_args(enc: &EncoderInfo, v: &VideoOut, preset: Option<&str>) -> Vec<String> {
    // `auto` is the transcoder's to choose; one it didn't is a plain default.
    let auto = v.preset == AUTO;
    let preset = preset.unwrap_or(if auto { "veryfast" } else { &v.preset });
    encoder_options(enc, v.codec, v.bitrate_kbps, v.hdr, preset, auto)
}

/// The options jobs give the encoder `enc` for `codec` at `kbps`, in `hdr`
/// where HDR is kept, at the software encoder's `preset` (`auto`: the
/// automatic preset's). The start-up measurement of a hardware encoder's
/// delay takes them too ([`crate::ffmpeg`]).
pub fn encoder_options(
    enc: &EncoderInfo,
    codec: VideoCodec,
    kbps: u32,
    hdr: Option<HdrOut>,
    preset: &str,
    auto: bool,
) -> Vec<String> {
    let br = kbps;
    let preset = preset.to_owned();
    let rate = |s: &mut Vec<String>| {
        s.extend([
            "-b:v".into(),
            format!("{br}k"),
            "-maxrate".into(),
            format!("{br}k"),
            "-bufsize".into(),
            format!("{}k", br * 2),
        ]);
    };
    let h264 = codec == VideoCodec::H264;
    // HDR is kept in HEVC Main 10 (see `hdr_output`).
    let profile = match (h264, hdr.is_some()) {
        (true, _) => "high",
        (false, false) => "main",
        (false, true) => "main10",
    };
    let mut s: Vec<String> = vec!["-c:v".into(), enc.name.clone()];
    match enc.accel {
        HwAccel::Nvenc => {
            s.extend(
                ["-preset", "p4", "-tune", "hq", "-rc", "vbr", "-cq", if h264 { "23" } else { "26" }].map(String::from),
            );
            rate(&mut s);
            s.extend(["-forced-idr", "1", "-no-scenecut", "1", "-spatial-aq", "1", "-g", "9999"].map(String::from));
            s.extend(["-profile:v", profile].map(String::from));
        }
        HwAccel::Qsv => {
            // H.264 in low power without bitrate control per macroblock
            // (see [`QSV_VBR`]).
            let low_power_h264 = enc.low_power && h264;
            s.extend(["-preset", "veryfast", "-look_ahead", "0", "-forced_idr", "1", "-g", "9999"].map(String::from));
            if enc.low_power {
                s.extend(QSV_LOW_POWER.map(String::from));
            }
            if !low_power_h264 {
                s.extend(QSV_VBR.iter().map(|o| o.to_string()));
            }
            // A maxrate equal to the bitrate is CBR to FFmpeg (qsvenc.c's
            // select_rc_mode), which spends the bitrate on still pictures
            // too: one bit more makes it VBR, capped at the same rate
            // (Quick Sync counts in kbit/s).
            s.extend([
                "-b:v".into(),
                format!("{br}k"),
                "-maxrate".into(),
                (u64::from(br) * 1000 + 1).to_string(),
                "-bufsize".into(),
                format!("{}k", br * 2),
            ]);
            s.extend(["-profile:v", profile].map(String::from));
        }
        HwAccel::Amf => {
            s.extend(
                ["-usage", "transcoding", "-quality", "balanced", "-rc", "vbr_peak", "-forced_idr", "1", "-g", "9999"]
                    .map(String::from),
            );
            rate(&mut s);
            s.extend(["-profile:v", profile].map(String::from));
        }
        HwAccel::Vaapi => {
            // VBR capped at the bitrate: with the two equal FFmpeg picks
            // CBR (vaapi_encode.c's rate control selection).
            s.extend(VAAPI_VBR.iter().map(|o| o.to_string()));
            rate(&mut s);
            s.extend(["-g", "9999"].map(String::from));
            if hdr.is_some() {
                s.extend(["-profile:v", profile].map(String::from));
            }
        }
        HwAccel::Rkmpp => {
            s.extend(RKMPP_VBR.map(String::from));
            rate(&mut s);
            s.extend(["-g", "9999", "-profile:v", profile].map(String::from));
            s.extend(RKMPP_IN_ORDER.map(String::from));
        }
        HwAccel::Videotoolbox => {
            rate(&mut s);
            s.extend(["-allow_sw", "1", "-realtime", "1", "-g", "9999"].map(String::from));
            if hdr.is_some() {
                s.extend(["-profile:v", profile].map(String::from));
            }
        }
        HwAccel::Vulkan => {
            s.extend(["-rc_mode", "vbr", "-tune", "hq", "-usage", "transcode"].map(String::from));
            rate(&mut s);
            // No B-frames: Chrome's decoder never starts on h264_vulkan's
            // (the first frame shows, then playback waits for good).
            s.extend(["-profile:v", "high", "-bf", "0", "-g", "9999"].map(String::from));
        }
        HwAccel::None | HwAccel::Auto => {
            if h264 {
                // The automatic preset's quickest rung keeps the B-frames and
                // 8×8 transforms ultrafast leaves out: the stream stays High
                // profile with the others' two frames of delay, so a move
                // between rungs (a start's hand-over above all) changes
                // neither, where players would see a jump in decoding times.
                // About a sixth slower than x264's own ultrafast, and better
                // at the same bitrate.
                let quick = auto && preset == "ultrafast";
                s.extend(["-preset".into(), preset, "-crf".into(), "21".into()]);
                if quick {
                    s.extend(["-x264-params", "bframes=3:8x8dct=1"].map(String::from));
                }
                s.extend(["-maxrate".into(), format!("{br}k"), "-bufsize".into(), format!("{}k", br * 2)]);
                s.extend(
                    ["-profile:v", "high", "-sc_threshold", "0", "-forced-idr", "1", "-g", "9999"].map(String::from),
                );
            } else {
                s.extend(["-preset".into(), preset, "-crf".into(), "24".into()]);
                s.extend(["-maxrate".into(), format!("{br}k"), "-bufsize".into(), format!("{}k", br * 2)]);
                // Parameter sets (and the HDR10 metadata) at every keyframe:
                // each segment starts on one.
                s.extend(
                    ["-x265-params", "log-level=error:scenecut=0:open-gop=0:keyint=9999:repeat-headers=1"]
                        .map(String::from),
                );
                if hdr.is_some() {
                    // A source's Dolby Vision metadata stays out.
                    s.extend(["-profile:v", profile, "-dolbyvision", "0"].map(String::from));
                }
            }
        }
    }
    if let Some(hdr) = hdr {
        // Said in the stream itself, whatever the frames were tagged with.
        s.extend(
            ["-color_primaries", "bt2020", "-color_trc", hdr.transfer(), "-colorspace", "bt2020nc"].map(String::from),
        );
    }
    s
}

/// `src`'s color primaries as H.264's VUI codes them (ITU-T H.264, table
/// E-3), where they are known.
fn h264_primaries(src: &MediaStream) -> Option<u8> {
    match src.color_primaries.as_deref()? {
        "bt709" => Some(1),
        "bt470m" => Some(4),
        "bt470bg" => Some(5),
        "smpte170m" => Some(6),
        "smpte240m" => Some(7),
        "film" => Some(8),
        "bt2020" => Some(9),
        _ => None,
    }
}

/// Whether FFmpeg uploads `v`'s frames for AMF: planned so, and AMF encodes
/// them (not a software encoder standing in for it).
fn amf_upload(v: &VideoOut, encoder: Option<&EncoderInfo>) -> bool {
    v.amf_upload && encoder.is_some_and(|e| e.accel == HwAccel::Amf)
}

fn gpu_decoder_name(accel: HwAccel) -> &'static str {
    match accel {
        HwAccel::Vaapi => "vaapi",
        HwAccel::Qsv => "qsv",
        HwAccel::Videotoolbox => "videotoolbox",
        HwAccel::Vulkan => "vulkan",
        HwAccel::Rkmpp => "rkmpp",
        _ => "cuda",
    }
}

/// Decoder hwaccel paired with an encoder, only when FFmpeg reports it.
fn pick_hw_decoder(ff: &Ffmpeg, encoder: &EncoderInfo) -> Option<String> {
    let has = |name: &str| ff.caps.hwaccels.iter().any(|h| h == name);
    let nvidia = ff.caps.encoders.iter().any(|e| e.accel == HwAccel::Nvenc);
    let choice = match encoder.accel {
        HwAccel::Nvenc => "cuda",
        HwAccel::Vaapi => "vaapi",
        HwAccel::Videotoolbox => "videotoolbox",
        HwAccel::Qsv | HwAccel::Amf if cfg!(windows) => "d3d11va",
        HwAccel::Qsv => "vaapi",
        // Rockchip's decoder only where its own tests passed (`rkmpp_decodes`).
        HwAccel::Rkmpp => return None,
        _ if nvidia => "cuda",
        _ if cfg!(target_os = "macos") => "videotoolbox",
        _ => return None,
    };
    has(choice).then(|| choice.to_owned())
}

fn resolve_burn(sub: &transcoder_api::SubtitleBurnRequest, media: &MediaInfo, ff: &Ffmpeg) -> Result<Burn, String> {
    if let Some(path) = sub.external_path.as_deref().filter(|p| !p.is_empty()) {
        let path = PathBuf::from(path);
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return match ext.as_str() {
            "sup" => {
                if !ff.caps.subtitle_burn_image {
                    return Err("ffmpeg lacks the overlay filter".into());
                }
                Ok(Burn::ImageFile { path, label: name })
            }
            "srt" | "ass" | "ssa" | "vtt" | "sub" | "smi" => {
                if !ff.caps.subtitle_burn_text {
                    return Err("ffmpeg was built without libass (subtitles filter)".into());
                }
                Ok(Burn::Text {
                    source: TextSource::File(path),
                    file_name: "burn.ass".into(),
                    fonts_dir: None,
                    label: name,
                })
            }
            other => Err(format!("unsupported subtitle file type '.{other}'")),
        };
    }
    let index = sub.stream_index.ok_or("subtitle burn-in needs a stream index or a file")?;
    let stream = media
        .stream(index)
        .filter(|s| s.kind == StreamKind::Subtitle)
        .ok_or_else(|| format!("stream {index} is not a subtitle stream"))?;
    let label = format!("{} #{index}", stream.codec);
    if stream.text_based.unwrap_or_else(|| is_text_subtitle_codec(&stream.codec)) {
        if !ff.caps.subtitle_burn_text {
            return Err("ffmpeg was built without libass (subtitles filter)".into());
        }
        Ok(Burn::Text { source: TextSource::Embedded(index), file_name: "burn.ass".into(), fonts_dir: None, label })
    } else {
        if !ff.caps.subtitle_burn_image {
            return Err("ffmpeg lacks the overlay filter".into());
        }
        Ok(Burn::Image { stream_index: index, label })
    }
}

fn media_video<'a>(media: &'a MediaInfo, req: &JobRequest) -> Option<&'a MediaStream> {
    let wanted = req.video.as_ref().and_then(|v| v.stream_index);
    match wanted {
        Some(i) => media.stream(i).filter(|s| s.kind == StreamKind::Video),
        None => media.video(),
    }
}

fn media_audio<'a>(media: &'a MediaInfo, req: &JobRequest) -> Option<&'a MediaStream> {
    let wanted = req.audio.as_ref().and_then(|a| a.stream_index);
    match wanted {
        Some(i) => media.stream(i).filter(|s| s.kind == StreamKind::Audio).or_else(|| media.default_audio()),
        None => media.default_audio(),
    }
}

/// Fit `w×h` inside the limits keeping aspect ratio, never upscaling, even sizes.
pub fn fit(w: i64, h: i64, max_w: Option<u32>, max_h: Option<u32>) -> (i64, i64) {
    let (w, h) = (w.max(2), h.max(2));
    let mut scale = 1.0f64;
    if let Some(mw) = max_w.filter(|m| *m > 0) {
        scale = scale.min(mw as f64 / w as f64);
    }
    if let Some(mh) = max_h.filter(|m| *m > 0) {
        scale = scale.min(mh as f64 / h as f64);
    }
    let scale = scale.min(1.0);
    let even = |v: f64| ((v / 2.0).round() as i64 * 2).max(2);
    (even(w as f64 * scale), even(h as f64 * scale))
}

fn is_x264_preset(p: &str) -> bool {
    matches!(p, "ultrafast" | "superfast" | "veryfast" | "faster" | "fast" | "medium" | "slow" | "slower" | "veryslow")
}

/// libplacebo's `shader_cache` option for a folder, written for a
/// filtergraph. The value is a prefix of file names, hence the trailing
/// separator. A drive's colon is escaped twice: once for the filter's
/// options, once for the graph. Folders whose names hold other characters
/// that either level reads (`, ; [ ] ' : \`) are left without a cache.
pub fn shader_cache_option(dir: &Path) -> Option<String> {
    let path = dir.to_str()?;
    let path = if cfg!(windows) { path.replace('\\', "/") } else { path.to_owned() };
    let (drive, rest) = match path.as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => (&path[..1], &path[2..]),
        _ => ("", path.as_str()),
    };
    if rest.is_empty() || rest.contains([',', ';', '[', ']', '\'', '"', ':', '\\']) {
        return None;
    }
    let drive = if drive.is_empty() { String::new() } else { format!("{drive}\\\\:") };
    let slash = if rest.ends_with('/') { "" } else { "/" };
    Some(format!("shader_cache={drive}{rest}{slash}"))
}

/// A path as a filter option's value in a filter graph: escaped once for
/// the option (`\`, `'`, `:`), then again for the graph (`\`, `'`, `[`, `]`,
/// `,`, `;`). With forward slashes on Windows, which takes them too.
pub fn filter_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = if cfg!(windows) { path.replace('\\', "/") } else { path.into_owned() };
    let escape = |text: &str, special: &[char]| {
        let mut out = String::with_capacity(text.len() + 8);
        for c in text.chars() {
            if special.contains(&c) {
                out.push('\\');
            }
            out.push(c);
        }
        out
    };
    let option = escape(&path, &['\\', '\'', ':']);
    escape(&option, &['\\', '\'', '[', ']', ',', ';'])
}

fn trim_float(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Fixed-length segments. A trailing sliver shorter than a quarter segment is
/// merged into the previous one.
pub fn uniform_layout(duration_ms: i64, target_ms: i64) -> (Vec<i64>, Vec<i64>) {
    let mut boundaries: Vec<i64> = (0..).map(|k| k * target_ms).take_while(|&t| t < duration_ms).collect();
    if boundaries.len() > 1 && duration_ms - boundaries[boundaries.len() - 1] < target_ms / 4 {
        boundaries.pop();
    }
    boundaries.push(duration_ms);
    let jitter = (target_ms / 4).min(500);
    let split_at = boundaries.iter().map(|&b| (b - jitter).max(0)).collect();
    (boundaries, split_at)
}

/// Segments that start on source keyframes, each at least `target_ms` long.
/// Split points sit halfway between a boundary keyframe and its predecessor.
pub fn keyframe_layout(keyframes: &[i64], duration_ms: i64, target_ms: i64) -> (Vec<i64>, Vec<i64>) {
    let mut boundaries = vec![0i64];
    let mut split_at = vec![0i64];
    let mut previous_kf = 0i64;
    for &kf in keyframes {
        if kf <= 0 || kf >= duration_ms {
            previous_kf = previous_kf.max(kf.min(duration_ms));
            continue;
        }
        let last = *boundaries.last().unwrap_or(&0);
        if kf - last >= target_ms && duration_ms - kf >= target_ms / 4 {
            boundaries.push(kf);
            split_at.push(kf - ((kf - previous_kf) / 2).min(500));
        }
        previous_kf = kf;
    }
    boundaries.push(duration_ms);
    split_at.push(duration_ms);
    (boundaries, split_at)
}

/// Keyframe times, which are packet timestamps, from the start of `media`:
/// `-ss` and the output timeline count from the container's start time (often
/// far from zero in MPEG-TS).
pub fn from_start(keyframes: &[i64], media: &MediaInfo) -> Vec<i64> {
    let offset = media.start_ms.unwrap_or(0);
    keyframes.iter().map(|t| t.saturating_sub(offset)).collect()
}

/// Longest nudge past a remux boundary: just more than FFmpeg's back-off of
/// 3/23 s (130 ms).
const SEEK_NUDGE_MS: i64 = 140;

/// Whether a seek has to go past FFmpeg's back-off to land on the keyframe
/// asked for. FFmpeg seeks 3/23 s before the point when a stream has
/// B-frames and the demuxer doesn't seek by presentation time (all but MP4
/// and MOV), to be sure to land on a keyframe whose decoding timestamp comes
/// first. Unknown B-frames (media info from an older probe) count as
/// B-frames. Not in MPEG-TS and MPEG-PS: they have no index, so FFmpeg goes
/// to the last packet before the point, whatever it is, and copies from the
/// next keyframe on. A little before the keyframe is right there, and past
/// it is a keyframe late.
pub fn seeks_back(media: &MediaInfo) -> bool {
    let lands_on_it = match media.format_name.as_deref() {
        Some(name) => name.split(',').any(|n| matches!(n, "mov" | "mpegts" | "mpeg")),
        None => matches!(media.container.as_deref(), Some("mp4" | "mov" | "m4v" | "ts" | "mpeg")),
    };
    !lands_on_it && media.streams.iter().any(|s| s.kind == StreamKind::Video && s.has_b_frames != Some(false))
}

/// Where processes starting at each remux boundary seek. A seek lands on the
/// keyframe at or before its point, and stream copy keeps everything from
/// there, so a seek right at a boundary keyframe that FFmpeg moves back
/// (see [`seeks_back`]) would start one GOP early, in the previous segment.
/// It goes past the back-off then, but no further than halfway to the next
/// keyframe, which must not be the one found. Otherwise 1 ms past the
/// boundary is enough: rounding never selects the previous keyframe.
pub fn remux_seek_points(boundaries: &[i64], keyframes: &[i64], seeks_back: bool) -> Vec<i64> {
    let last = boundaries.len().saturating_sub(1);
    boundaries
        .iter()
        .enumerate()
        .map(|(k, &b)| {
            if k == 0 || k == last {
                return b;
            }
            if !seeks_back {
                return b + 1;
            }
            let next = keyframes.get(keyframes.partition_point(|&kf| kf <= b)).copied().unwrap_or(boundaries[last]);
            b + ((next - b) / 2).clamp(1, SEEK_NUDGE_MS)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::MEDIA_DEMUXERS;
    use transcoder_api::{
        AudioRequest, Capabilities, GpuPipeline, SubtitleBurnRequest, TranscodeOptions, VideoRequest,
    };

    fn ffmpeg_with(encoders: Vec<EncoderInfo>, tonemappers: Vec<Tonemapper>) -> Ffmpeg {
        Ffmpeg {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
            caps: Capabilities {
                ffmpeg_available: true,
                encoders,
                tonemappers,
                hwaccels: vec!["cuda".into(), "d3d11va".into()],
                subtitle_burn_image: true,
                subtitle_burn_text: true,
                readrate: true,
                noise_drop: true,
                ..Default::default()
            },
            segment_times_relative: true,
        }
    }

    fn x264() -> EncoderInfo {
        EncoderInfo {
            name: "libx264".into(),
            codec: VideoCodec::H264,
            hardware: false,
            accel: HwAccel::None,
            main10: false,
            low_power: false,
            max_sizes: Vec::new(),
            reorder_frames: None,
        }
    }

    fn nvenc() -> EncoderInfo {
        EncoderInfo {
            name: "h264_nvenc".into(),
            codec: VideoCodec::H264,
            hardware: true,
            accel: HwAccel::Nvenc,
            main10: false,
            low_power: false,
            max_sizes: Vec::new(),
            reorder_frames: None,
        }
    }

    fn hevc_nvenc() -> EncoderInfo {
        EncoderInfo { name: "hevc_nvenc".into(), codec: VideoCodec::Hevc, main10: true, ..nvenc() }
    }

    fn x265() -> EncoderInfo {
        EncoderInfo { name: "libx265".into(), codec: VideoCodec::Hevc, main10: true, ..x264() }
    }

    fn media(range: DynamicRange, dv_profile: Option<i64>) -> MediaInfo {
        MediaInfo {
            container: Some("mkv".into()),
            duration_ms: Some(60_000),
            streams: vec![
                MediaStream {
                    index: 0,
                    kind: StreamKind::Video,
                    codec: "hevc".into(),
                    width: Some(3840),
                    height: Some(2160),
                    dynamic_range: Some(range),
                    dv_profile,
                    dv_bl_compat: dv_profile.map(|p| if p == 5 { 0 } else { 1 }),
                    ..Default::default()
                },
                MediaStream {
                    index: 1,
                    kind: StreamKind::Audio,
                    codec: "eac3".into(),
                    channels: Some(6),
                    sample_rate: Some(48_000),
                    default: true,
                    ..Default::default()
                },
                MediaStream {
                    index: 2,
                    kind: StreamKind::Subtitle,
                    codec: "hdmv_pgs_subtitle".into(),
                    text_based: Some(false),
                    ..Default::default()
                },
                MediaStream {
                    index: 3,
                    kind: StreamKind::Subtitle,
                    codec: "subrip".into(),
                    text_based: Some(true),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    fn request() -> JobRequest {
        JobRequest {
            input: "/media/movie.mkv".into(),
            video: Some(VideoRequest { max_height: Some(1080), ..Default::default() }),
            audio: Some(AudioRequest::default()),
            options: TranscodeOptions::default(),
            ..Default::default()
        }
    }

    /// Quick Sync's decoder into its own frames, as jobs here ask for it: on
    /// Linux on its device made from VAAPI's.
    const QSV_DECODE_ARGS: &str = if QSV_ON_VAAPI {
        "-hwaccel qsv -hwaccel_device qs -hwaccel_output_format qsv"
    } else {
        "-hwaccel qsv -hwaccel_output_format qsv"
    };

    /// Quick Sync's device on Linux, on the render node the tests' computer
    /// has (none: the default).
    const QSV_VAAPI_DEVICES: &str = "-init_hw_device vaapi=va:/dev/dri/renderD128,driver=iHD -init_hw_device qsv=qs@va";

    fn args_string(plan: &Plan, start: u32, end: u32) -> String {
        args_string_with(plan, None, start, end)
    }

    /// [`args_string`] for a job whose encoder stands in for the plan's.
    fn args_string_with(plan: &Plan, encoder: Option<&EncoderInfo>, start: u32, end: u32) -> String {
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder,
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        plan.ffmpeg_args(&ctx, start, end)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_conversion_is_one_matroska_file_of_the_whole_media() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.options.throttle = false;
        let mut media = media(DynamicRange::Sdr, None);
        media.streams[1].language = Some("eng".into());
        (media.streams[3].language, media.streams[3].title) = (Some("fre".into()), Some("Forced".into()));
        media.streams.push(MediaStream {
            index: 4,
            kind: StreamKind::Subtitle,
            codec: "dvb_teletext".into(),
            ..Default::default()
        });
        media.streams.push(MediaStream {
            index: 5,
            kind: StreamKind::Subtitle,
            codec: "mov_text".into(),
            text_based: Some(true),
            ..Default::default()
        });
        let plan = Plan::build(&req, &media, &ff, None).unwrap();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: None,
            relative_split_times: true,
            preset: Some("fast"),
            shader_cache: None,
        };
        let args: Vec<String> = plan
            .file_args(&ctx, &media, Path::new("/work/conversions/abc.mkv.part"), FileContainer::Matroska)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let line = args.join(" ");
        assert!(line.ends_with("-f matroska /work/conversions/abc.mkv.part"), "{line}");
        assert!(line.contains("-c:v libx264") && line.contains("-preset fast"), "{line}");
        assert!(line.contains("-c:a aac"), "{line}");
        // The subtitles as they are, in their order; teletext has no place in Matroska.
        assert!(
            line.contains(
                "-map 0:2 -c:s:0 copy -map 0:3 -c:s:1 copy -metadata:s:s:1 language=fre -metadata:s:s:1 title=Forced"
            ),
            "{line}"
        );
        assert!(line.contains("-map 0:5 -c:s:2 srt -f matroska"), "{line}");
        assert!(line.contains("-metadata:s:a:0 language=eng"), "{line}");
        for absent in ["-segment", "-ss ", "-t ", "-readrate", "-output_ts_offset"] {
            assert!(!line.contains(absent), "{absent} in {line}");
        }
    }

    /// The automatic preset's rungs make streams of one shape: High profile,
    /// with the B-frames' two frames between decoding and showing. A move
    /// between them (a start's hand-over) is no jump in decoding times.
    #[test]
    fn the_automatic_presets_rungs_make_streams_alike() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.options.preset = Some(AUTO.into());
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        let auto = plan.video.clone().unwrap();
        let by_hand = VideoOut { preset: "ultrafast".into(), ..auto.clone() };
        let args = |v: &VideoOut, preset: &str| encoder_args(&x264(), v, Some(preset));
        assert!(args(&auto, "ultrafast").join(" ").contains("-x264-params bframes=3:8x8dct=1"));
        assert!(!args(&auto, "superfast").join(" ").contains("-x264-params"));
        assert!(!args(&by_hand, "ultrafast").join(" ").contains("-x264-params"), "x264's own when asked for");
        if !crate::testing::has_encoder("libx264") {
            return;
        }
        let dir = crate::testing::tempdir();
        // Its profile, B-frame delay, and its first packet's presentation
        // less decoding time (90 kHz).
        let shape = |preset: &str| {
            let out = dir.path().join(format!("{preset}.ts"));
            let made = std::process::Command::new("ffmpeg")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=size=640x360:rate=24",
                ])
                .args(["-t", "2"])
                .args(args(&auto, preset))
                .args(["-f", "mpegts"])
                .arg(&out)
                .output()
                .unwrap();
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
            let probe = |entries: &str, intervals: &[&str]| {
                let out = std::process::Command::new("ffprobe")
                    .args(["-v", "error", "-select_streams", "v", "-show_entries", entries, "-of", "csv=p=0"])
                    .args(intervals)
                    .arg(&out)
                    .output()
                    .unwrap();
                String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or_default().to_owned()
            };
            let stream = probe("stream=profile,has_b_frames", &[]);
            let packet = probe("packet=pts,dts", &["-read_intervals", "%+#1"]);
            let times = packet.split(',').filter(|t| !t.trim().is_empty());
            let delay = times.map(|t| t.trim().parse::<i64>().unwrap()).reduce(|pts, dts| pts - dts);
            (stream, delay)
        };
        let quick = shape(crate::adaptive::LADDER[0]);
        assert_eq!(quick, (String::from("High,2"), Some(7_500)));
        for preset in &crate::adaptive::LADDER[1..] {
            assert_eq!(shape(preset), quick, "{preset}");
        }
    }

    /// A process that starts past the beginning reads its sound from the
    /// input on its own, the encoder's reorder delay earlier, and up to as
    /// much before its end: where a process going on through its first
    /// keyframe would have started that segment's sound.
    #[test]
    fn a_process_past_the_beginning_starts_its_sound_as_one_going_on_would() {
        let mut req = request();
        req.options.preset = Some(AUTO.into());
        let film = media(DynamicRange::Sdr, None);
        let plan = Plan::build(&req, &film, &ffmpeg_with(vec![x264()], vec![]), None).unwrap();
        // Two frames at 24 a second: 83 ms. Converted, the sound from there
        // on.
        // It ends before the file does (segments made before come after
        // it): its own trim ends the sound as much before that, where a
        // length given to the reading would count from the keyframe the
        // seek landed on.
        let args = args_string(&plan, 3, 6);
        assert!(args.contains("-noaccurate_seek -ss 11.917 -itsoffset -0.083 "), "{args}");
        assert!(!args.contains("-itsoffset -0.083 -t "), "{args}");
        assert!(args.contains("-map 1:1 ") && args.contains("-af atrim=start=-0.083:end=11.917"), "{args}");
        assert!(args.contains("-output_ts_offset 12.000") && !args.contains("copypriorss"), "{args}");
        // Copied, its packets from there on.
        let mut copied = req.clone();
        copied.audio = Some(AudioRequest { mode: AudioMode::Copy, ..Default::default() });
        let plan_copied = Plan::build(&copied, &film, &ffmpeg_with(vec![x264()], vec![]), None).unwrap();
        let args = args_string(&plan_copied, 3, 6);
        assert!(args.contains("-ss 11.917 -itsoffset -0.083 ") && !args.contains("-noaccurate_seek"), "{args}");
        assert!(!args.contains("-itsoffset -0.083 -t "), "{args}");
        assert!(args.contains("-c:a copy -bsf:a noise=drop=lt(pts*tb\\,-0.083)+gte(pts*tb\\,11.917) "), "{args}");
        assert!(!args.contains("copypriorss"), "{args}");
        let to_end = args_string(&plan, 3, plan.segment_count());
        assert!(to_end.contains("-ss 11.917 -itsoffset -0.083 ") && !to_end.contains("-t "), "{to_end}");
        assert!(to_end.contains("-af atrim=start=-0.083") && !to_end.contains(":end="), "{to_end}");
        let copied_to_end = args_string(&plan_copied, 3, plan_copied.segment_count());
        assert!(copied_to_end.contains("noise=drop=lt(pts*tb\\,-0.083) "), "{copied_to_end}");
        // A frame every four seconds: the lead's two frames are longer than
        // a process of one segment, whose sound ends before its video
        // starts.
        let mut slides = film.clone();
        slides.streams[0].frame_rate = Some(0.25);
        let plan = Plan::build(&req, &slides, &ffmpeg_with(vec![x264()], vec![]), None).unwrap();
        let args = args_string(&plan, 3, 4);
        assert!(args.contains("-ss 4.000 -itsoffset -8.000 ") && !args.contains("-itsoffset -8.000 -t "), "{args}");
        assert!(args.contains("-af atrim=start=-8.000:end=-4.000"), "{args}");
        let plan = Plan::build(&copied, &slides, &ffmpeg_with(vec![x264()], vec![]), None).unwrap();
        let args = args_string(&plan, 3, 4);
        assert!(args.contains("noise=drop=lt(pts*tb\\,-8.000)+gte(pts*tb\\,-4.000) "), "{args}");
        // From the beginning, the sound starts with the video.
        assert!(!args_string(&plan, 0, 3).contains("-itsoffset"));
        // x264's own ultrafast, asked for, holds no frame back.
        req.options.preset = Some("ultrafast".into());
        let plan = Plan::build(&req, &film, &ffmpeg_with(vec![x264()], vec![]), None).unwrap();
        assert!(!args_string(&plan, 3, 6).contains("-itsoffset"));
        // Nor for a GPU's encoder whose delay start-up couldn't measure.
        req.options.preset = None;
        let plan = Plan::build(&req, &film, &ffmpeg_with(vec![nvenc()], vec![]), None).unwrap();
        let args = args_string(&plan, 3, 6);
        assert!(args.contains("h264_nvenc") && !args.contains("-itsoffset"), "{args}");
        // Measured, as for x264: NVENC's driver holding two frames back,
        // VAAPI's one (42 ms), another none.
        let measured = |req: &JobRequest, enc: EncoderInfo, frames: u8| {
            let enc = EncoderInfo { reorder_frames: Some(frames), ..enc };
            let plan = Plan::build(req, &film, &ffmpeg_with(vec![enc], vec![]), None).unwrap();
            args_string(&plan, 3, 6)
        };
        let args = measured(&req, nvenc(), 2);
        assert!(args.contains("-noaccurate_seek -ss 11.917 -itsoffset -0.083 "), "{args}");
        assert!(!args.contains("-itsoffset -0.083 -t "), "{args}");
        assert!(args.contains("-map 1:1 ") && args.contains("-af atrim=start=-0.083:end=11.917"), "{args}");
        let args = measured(&copied, nvenc(), 2);
        assert!(args.contains("-c:a copy -bsf:a noise=drop=lt(pts*tb\\,-0.083)+gte(pts*tb\\,11.917) "), "{args}");
        let vaapi = EncoderInfo { name: "h264_vaapi".into(), accel: HwAccel::Vaapi, ..nvenc() };
        let args = measured(&req, vaapi, 1);
        assert!(args.contains("h264_vaapi") && args.contains("-ss 11.958 -itsoffset -0.042 "), "{args}");
        assert!(!measured(&req, nvenc(), 0).contains("-itsoffset"));
        // x264 standing in for a GPU's encoder holds back its own two.
        let plan = Plan::build(&req, &film, &ffmpeg_with(vec![nvenc(), x264()], vec![]), None).unwrap();
        let stand_in = x264();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&stand_in),
            relative_split_times: true,
            preset: Some("veryfast"),
            shader_cache: None,
        };
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 3, 6).iter().map(|a| a.to_string_lossy().into()).collect();
        let args = args.join(" ");
        assert!(args.contains("libx264") && args.contains("-ss 11.917 -itsoffset -0.083 "), "{args}");
    }

    /// The sound is read with the video, as it was, where reading the input
    /// twice wouldn't do: an address is asked once at a time, and FFmpeg sets
    /// a jump in an MPEG-TS file's timestamps right for each reading by
    /// itself, which would leave the sound apart from the picture.
    #[test]
    fn an_address_or_a_file_whose_timestamps_jump_is_read_once() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.options.preset = Some(AUTO.into());
        let film = media(DynamicRange::Sdr, None);
        let inputs = |args: &str| args.split(' ').filter(|arg| *arg == "-i").count();
        let plan = Plan::build(&req, &film, &ff, None).unwrap();
        assert!(plan.sound_read_apart);
        assert_eq!(inputs(&args_string(&plan, 3, 6)), 2);

        let mut recording = film.clone();
        for (format, container) in [(Some("mpegts"), "ts"), (Some("mpeg"), "mpeg"), (Some("ogg"), "ogg"), (None, "ts")]
        {
            recording.format_name = format.map(String::from);
            recording.container = Some(container.into());
            let plan = Plan::build(&req, &recording, &ff, None).unwrap();
            assert!(!plan.sound_read_apart, "{format:?} {container}");
            let args = args_string(&plan, 3, 6);
            assert_eq!(inputs(&args), 1, "{args}");
            assert!(args.contains("-ss 12.000") && !args.contains("-itsoffset") && !args.contains("atrim"), "{args}");
        }

        // Copied sound, where FFmpeg's `noise` filter has no `drop` to cut
        // it with (before FFmpeg 5.1); converted sound is cut by `atrim`.
        let mut old = ffmpeg_with(vec![x264()], vec![]);
        old.caps.noise_drop = false;
        let mut copied = req.clone();
        copied.audio = Some(AudioRequest { mode: AudioMode::Copy, ..Default::default() });
        let plan = Plan::build(&copied, &film, &old, None).unwrap();
        assert!(!plan.sound_read_apart);
        assert_eq!(inputs(&args_string(&plan, 3, 6)), 1);
        assert!(Plan::build(&req, &film, &old, None).unwrap().sound_read_apart);

        req.input = "http://127.0.0.1:7539/api/strm/0123456789abcdef/media.mkv".into();
        let plan = Plan::build(&req, &film, &ff, None).unwrap();
        assert!(!plan.sound_read_apart);
        let args = args_string(&plan, 3, 6);
        assert_eq!(inputs(&args), 1, "{args}");
        assert!(!args.contains("-itsoffset"), "{args}");
    }

    #[test]
    fn a_conversion_to_mp4_makes_text_subtitles_its_own_and_tags_hevc_for_quicktime() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut media = media(DynamicRange::Sdr, None);
        media.streams.push(MediaStream {
            index: 4,
            kind: StreamKind::Subtitle,
            codec: "ass".into(),
            text_based: Some(true),
            ..Default::default()
        });
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: None,
            relative_split_times: true,
            preset: Some("fast"),
            shader_cache: None,
        };
        let line = |req: &JobRequest| {
            let plan = Plan::build(req, &media, &ff, Some(&[0])).unwrap();
            plan.file_args(&ctx, &media, Path::new("/work/conversions/abc.mp4.part"), FileContainer::Mp4)
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        };

        // The HEVC copied: tagged hvc1, as QuickTime wants it.
        let mut copy = request();
        copy.video.as_mut().unwrap().mode = VideoMode::Copy;
        let copied = line(&copy);
        assert!(copied.contains("-c:v copy"), "{copied}");
        assert!(copied.ends_with("-tag:v hvc1 -movflags +frag_keyframe+delay_moov+default_base_moof -min_frag_duration 10000000 -frag_duration 20000000 -flush_packets 1 -f mp4 pipe:1"), "{copied}");
        // SubRip and ASS made MP4's own text, in their order; the PGS pictures have no place.
        assert!(!copied.contains("0:2"), "{copied}");
        assert!(copied.contains("-map 0:3 -c:s:0 mov_text"), "{copied}");
        assert!(copied.contains("-map 0:4 -c:s:1 mov_text"), "{copied}");

        // Made H.264: no tag to change.
        let made = line(&request());
        assert!(made.contains("-c:v libx264"), "{made}");
        assert!(!made.contains("hvc1"), "{made}");
        assert!(made.ends_with("-movflags +frag_keyframe+delay_moov+default_base_moof -min_frag_duration 10000000 -frag_duration 20000000 -flush_packets 1 -f mp4 pipe:1"), "{made}");
    }

    #[test]
    fn uniform_layout_merges_tail() {
        let (b, s) = uniform_layout(10_500, 4_000);
        assert_eq!(b, vec![0, 4_000, 8_000, 10_500]);
        assert_eq!(s, vec![0, 3_500, 7_500, 10_000]);
        let (b, _) = uniform_layout(8_400, 4_000);
        assert_eq!(b, vec![0, 4_000, 8_400]);
    }

    /// A film of a minute by its container, its picture and sound ending
    /// where given.
    fn ending(picture: i64, sound: i64) -> MediaInfo {
        let mut film = media(DynamicRange::Sdr, None);
        film.format_name = Some("matroska,webm".into());
        film.streams[0].ends_ms = Some(picture);
        film.streams[1].ends_ms = Some(sound);
        film
    }

    /// A keyframe every two seconds.
    fn keyframes() -> Vec<i64> {
        (0..30).map(|k| k * 2_000).collect()
    }

    fn copying(sound: AudioMode) -> JobRequest {
        let mut req = request();
        req.video.as_mut().unwrap().mode = VideoMode::Copy;
        req.audio.as_mut().unwrap().mode = sound;
        req.segment_format = SegmentFormat::Fmp4;
        req
    }

    #[test]
    fn a_film_whose_tracks_agree_is_made_as_before() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let before = media(DynamicRange::Sdr, None);
        for (picture, sound) in
            [(60_000, 60_000), (59_960, 60_021), (59_100, 59_200), (59_600, 60_000), (60_000, 59_600)]
        {
            for req in [request(), copying(AudioMode::Copy), copying(AudioMode::Transcode)] {
                let made = |film: &MediaInfo| Plan::build(&req, film, &ff, Some(&keyframes())).unwrap();
                let (old, new) = (made(&before), made(&ending(picture, sound)));
                assert_eq!(new.duration_ms, 60_000, "where it counts as watched, and the next one comes");
                assert_eq!(
                    (&new.boundaries, &new.split_at, &new.seek_at),
                    (&old.boundaries, &old.split_at, &old.seek_at)
                );
                let last = new.segment_count();
                assert_eq!(new.window_end(0, last), last);
                for start in [0, last - 1] {
                    assert!(new.past_an_end(&before, start).is_none());
                    assert_eq!(args_string(&new, start, last), args_string(&old, start, last), "{picture} {sound}");
                }
            }
        }
    }

    #[test]
    fn a_film_ends_with_the_last_of_its_picture_and_sound() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let made = |film: &MediaInfo| Plan::build(&request(), film, &ff, None).unwrap();
        for (picture, sound) in [(30_000, 41_000), (41_000, 30_000), (41_000, 41_000)] {
            let plan = made(&ending(picture, sound));
            assert_eq!((plan.duration_ms, *plan.boundaries.last().unwrap()), (41_000, 41_000));
        }
        // One that doesn't say is taken to go on for as long as the file says.
        let mut film = ending(30_000, 41_000);
        film.streams[1].ends_ms = None;
        assert_eq!(made(&film).duration_ms, 60_000);
        // Without its sound, only the picture counts.
        let mute = JobRequest { audio: None, ..request() };
        assert_eq!(Plan::build(&mute, &ending(30_000, 41_000), &ff, None).unwrap().duration_ms, 30_000);
    }

    /// Whatever a file's packets say of its tracks, the job is as long as
    /// the file says at most.
    #[test]
    fn tracks_that_end_after_the_file_says_end_with_it() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let far = 400_000_000_000_000;
        for (picture, sound) in [(far, far + 20_000), (far + 20_000, far), (41_000, 44_000), (44_000, i64::MAX)] {
            let mut film = ending(picture, sound);
            film.duration_ms = Some(41_000);
            for (request, keyframes) in [(request(), None), (copying(AudioMode::Copy), Some(&keyframes()[..20]))] {
                let plan = Plan::build(&request, &film, &ff, keyframes).unwrap();
                assert_eq!((plan.duration_ms, plan.held_from, plan.sound_ends), (41_000, None, None));
                assert_eq!(plan.boundaries.last(), Some(&41_000), "{picture} {sound}");
            }
        }
    }

    #[test]
    fn past_its_end_a_converted_pictures_last_frame_stays() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let film = ending(30_000, 41_000);
        let plan = Plan::build(&request(), &film, &ff, None).unwrap();
        assert_eq!(plan.held_from, Some(8), "{:?}", plan.boundaries);
        assert_eq!(plan.boundaries[8], 30_000, "a segment ends where the picture does");
        assert_eq!((plan.window_end(3, 11), plan.window_end(3, 5), plan.window_end(8, 11)), (8, 5, 11));
        assert!(plan.past_an_end(&film, 7).is_none());
        let held = args_string(&plan.past_an_end(&film, 9).unwrap(), 9, 11);
        assert!(held.contains("-noaccurate_seek -ss 28.000 "), "{held}");
        assert!(held.contains("tpad=stop=-1:stop_mode=clone,trim=start=2.100,setpts=PTS-STARTPTS,"), "{held}");
        assert!(held.contains(" -max_interleave_delta 0 -t "), "it ends: {held}");
        assert!(!held.contains("-max_error_rate"), "read from a keyframe on, it tells: {held}");
        let recorded = Plan { seeks_by_picture: true, ..plan.clone() };
        let held = args_string(&recorded.past_an_end(&film, 9).unwrap(), 9, 11);
        assert!(held.contains("-max_error_rate 1 "), "whatever comes before a keyframe: {held}");
        assert!(!args_string(&recorded, 7, 8).contains("-max_error_rate"), "of the film itself, it tells");
        // It is made as the frames before it were, for the same init: decoded
        // on the GPU too, by options of its input's and not the sound's.
        let gpu = ffmpeg_with(vec![nvenc()], vec![]);
        let plan = Plan::build(&request(), &film, &gpu, None).unwrap();
        assert!(args_string(&plan, 7, 8).contains("-hwaccel "));
        let held = args_string(&plan.past_an_end(&film, 9).unwrap(), 9, 11);
        assert!(held.find("-hwaccel ") > held.find(" -i "), "{held}");
        assert_eq!(held.matches("-hwaccel ").count(), 1, "{held}");
        // Where a seek lands anywhere, from far enough before to find a
        // keyframe.
        let broadcast = MediaInfo { format_name: Some("mpegts".into()), ..film.clone() };
        let plan = Plan::build(&request(), &broadcast, &ff, None).unwrap();
        let held = args_string(&plan.past_an_end(&broadcast, 9).unwrap(), 9, 11);
        assert!(held.contains("-noaccurate_seek -ss 17.500 ") && held.contains("trim=start=12.600,"), "{held}");
    }

    #[test]
    fn past_its_end_a_copied_pictures_last_keyframe_stays() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let film = ending(30_000, 41_000);
        let mut plan = Plan::build(&copying(AudioMode::Copy), &film, &ff, Some(&keyframes()[..15])).unwrap();
        let from = plan.held_from.unwrap();
        let (last, before) = (plan.segment_count(), plan.clone());
        assert_eq!(plan.boundaries[from as usize..], [30_000, 33_666, 37_333, 41_000], "all alike");
        (plan.still, plan.decode_delay_ms) = (Some("/jobs/1/stills".into()), 80);
        // Four a segment and in MPEG-TS two at its end, as many as there are
        // segments, read as they are shown.
        for (format, each, all) in [(SegmentFormat::Ts, "0.611111", 18), (SegmentFormat::Fmp4, "0.916667", 12)] {
            plan.segment_format = format;
            let held = args_string(&plan.past_an_end(&film, from).unwrap(), from, last);
            let list = plan.stills_list().unwrap();
            assert_eq!(list.matches(&format!("file still\nduration {each}\n")).count(), all, "{list}");
            assert!(held.contains(" -f concat -auto_convert 0 -i file:/jobs/1/stills "), "{held}");
            assert!(held.contains(&format!(",noise=drop=gte(n\\,{all}) ")), "{held}");
            assert!(held.contains("-map 1:0 -c:v copy -bsf:v setts="), "{held}");
        }
        // One that couldn't be kept: the last segment with a picture goes on.
        let without = before.without_held_picture();
        assert_eq!((without.held_from, without.segment_count(), without.duration_ms), (None, from, 41_000));
        // Nor where it ends just before.
        let plan =
            Plan::build(&copying(AudioMode::Copy), &ending(39_000, 41_000), &ff, Some(&keyframes()[..20])).unwrap();
        assert_eq!((plan.held_from, plan.duration_ms), (None, 41_000));
        assert!(plan.boundaries[plan.boundaries.len() - 2] < 39_000);
    }

    #[test]
    fn stills_fill_a_segment_up_to_its_end() {
        let stills = Stills::of(4_000.0, SegmentFormat::Ts);
        assert_eq!(stills.a_segment(), 6);
        let times = stills.times(80);
        let at = "st(0\\,mod(N\\,6))*0+floor(N/6)*4+if(lt(ld(0)\\,4)\\,ld(0)*1\\,4-(6-ld(0))*0.060)";
        assert!(times.starts_with(&format!("setts=pts=({at})/TB:dts=({at}-0.080)/TB:duration=(")), "{times}");
        // None right before the end in fMP4, where each says how long it lasts.
        let stills = Stills::of(4_000.0, SegmentFormat::Fmp4);
        assert_eq!((stills.even, stills.a_segment()), (4, 4));
        assert_eq!(Stills::of(900.0, SegmentFormat::Ts).even, 1);
        assert_eq!(Stills::of(4_001.0, SegmentFormat::Ts).even, 5);
    }

    #[test]
    fn past_the_sounds_end_there_is_silence() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let film = ending(41_000, 30_000);
        let plan = Plan::build(&request(), &film, &ff, None).unwrap();
        assert_eq!((plan.sound_ends, plan.segment_for(30_000)), (Some(30_000), 7));
        assert_eq!((plan.window_end(3, 10), plan.window_end(3, 5), plan.window_end(8, 10)), (8, 5, 10));
        assert!(plan.past_an_end(&film, 7).is_none(), "it still has some");
        assert!(args_string(&plan, 7, 8).contains("-af apad"));
        assert!(!args_string(&plan, 3, 7).contains("apad"));
        let silent = args_string(&plan.past_an_end(&film, 8).unwrap(), 8, 10);
        assert!(silent.contains("anullsrc") && silent.contains(" -t "), "{silent}");
    }

    #[test]
    fn copied_sound_that_ends_well_before_the_picture_is_converted() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let made = |sound: i64| {
            Plan::build(&copying(AudioMode::Copy), &ending(41_000, sound), &ff, Some(&keyframes()[..20])).unwrap()
        };
        let plan = made(30_000);
        assert!(!plan.audio.as_ref().unwrap().copy);
        assert_eq!(plan.warnings, ["the sound ends before the picture: eac3 audio transcoded to AAC"]);
        // The server's own rule, which goes by where the picture ends rather
        // than by how long the file says it is.
        let mut longer = ending(41_000, 31_500);
        longer.duration_ms = Some(41_900);
        let plan = Plan::build(&copying(AudioMode::Copy), &longer, &ff, Some(&keyframes()[..20])).unwrap();
        assert!(plan.audio.as_ref().unwrap().copy && plan.duration_ms == 41_900);
        // Just before, it stays as it is, and no segment is without any.
        let plan = made(33_000);
        assert!(plan.audio.as_ref().unwrap().copy && plan.warnings.is_empty());
        assert_eq!(plan.duration_ms, 41_000);
        assert!(plan.boundaries[plan.boundaries.len() - 2] < 33_000, "{:?}", plan.boundaries);
    }

    #[test]
    fn a_remuxs_silence_starts_where_the_sound_before_it_ends() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let film = ending(41_000, 25_000);
        let mut plan = Plan::build(&copying(AudioMode::Transcode), &film, &ff, Some(&keyframes()[..20])).unwrap();
        (plan.still, plan.decode_delay_ms) = (Some("/jobs/1/still".into()), 80);
        plan.cuts_copies = true;
        let (at, last) = (plan.window_end(0, 100), plan.segment_count());
        // Both cut where the next keyframe comes in the file, 80 ms before it
        // is shown; the picture before that keyframe.
        let end = plan.boundaries[at as usize];
        let before = args_string(&plan, 0, at);
        assert!(before.contains(&format!("-af apad,atrim=end={} ", secs(end - 80))), "{before}");
        assert!(before.contains(&format!("key*gte(pts*tb\\,{})", secs(end - STILL_JITTER_MS))), "{before}");
        // Of a frame a second, decoded long before: some sound stays.
        let slow = Plan { decode_delay_ms: 9_000, ..plan.clone() };
        let one = args_string(&slow, at - 1, at);
        assert!(one.contains("-af apad,atrim=end=0.250 ") && one.contains("key*gte(pts*tb"), "{one}");
        let silent = args_string(&plan.past_an_end(&film, at).unwrap(), at, last);
        let offset = end - plan.seek_at[at as usize] - 80 + SILENCE_LATE_MS;
        assert!(silent.contains(&format!("-itsoffset {} -f lavfi", signed_secs(offset))), "{silent}");
        assert!(silent.contains(&format!("atrim=end={} ", secs(41_000 - plan.seek_at[at as usize]))), "{silent}");
        assert!(!silent.contains("-bsf:v"), "to the film's end");
    }

    #[test]
    fn keyframe_layout_groups_short_gops() {
        let kf = vec![0, 2_002, 4_004, 6_006, 8_008, 10_010, 12_012];
        let (b, s) = keyframe_layout(&kf, 13_000, 4_000);
        assert_eq!(b, vec![0, 4_004, 8_008, 13_000]);
        assert_eq!(s[1], 4_004 - 500);
        let kf = vec![0, 9_000, 18_000];
        let (b, _) = keyframe_layout(&kf, 20_000, 4_000);
        assert_eq!(b, vec![0, 9_000, 18_000, 20_000]);
    }

    #[test]
    fn segment_counts_are_bounded() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut m = media(DynamicRange::Sdr, None);
        // Damaged or crafted files: 31 years, 31 700 years.
        for secs in [1_000_000_000i64, 1_000_000_000_000] {
            m.duration_ms = Some(secs * 1000);
            let err = Plan::build(&request(), &m, &ff, None).unwrap_err();
            assert!(err.contains("not plausible"), "{err}");
        }
        // Nine days in 1 s segments would be 800 000 of them: segments get
        // longer instead.
        m.duration_ms = Some(MAX_DURATION_MS);
        let mut req = request();
        req.segment_seconds = Some(1.0);
        let plan = Plan::build(&req, &m, &ff, None).unwrap();
        assert_eq!(i64::from(plan.segment_count()), MAX_SEGMENTS);
        assert_eq!(plan.segment_seconds, 4.0);
        assert!(args_string(&plan, 0, 2).contains("-force_key_frames expr:gte(t,n_forced*4)"));
        // Ordinary lengths keep the segments they asked for.
        m.duration_ms = Some(3 * 3_600_000);
        let plan = Plan::build(&req, &m, &ff, None).unwrap();
        assert_eq!((plan.segment_seconds, plan.segment_count()), (1.0, 10_800));
    }

    #[test]
    fn segment_lookup() {
        let (boundaries, split_at) = uniform_layout(10_000, 4_000);
        let plan = Plan {
            duration_ms: 10_000,
            seek_at: boundaries.clone(),
            boundaries,
            split_at,
            segment_seconds: 4.0,
            video: None,
            audio: None,
            burn: None,
            throttle: false,
            catchup: false,
            warnings: vec![],
            segment_format: SegmentFormat::Ts,
            sound_read_apart: true,
            held_from: None,
            sound_ends: None,
            still: None,
            decode_delay_ms: 0,
            cuts_copies: false,
            seeks_by_picture: false,
        };
        assert_eq!(plan.segment_for(0), 0);
        assert_eq!(plan.segment_for(3_999), 0);
        assert_eq!(plan.segment_for(4_000), 1);
        assert_eq!(plan.segment_for(99_999), 2);
    }

    #[test]
    fn fits_within_limits() {
        assert_eq!(fit(3840, 2160, None, Some(1080)), (1920, 1080));
        assert_eq!(fit(1920, 800, Some(1280), Some(720)), (1280, 534));
        assert_eq!(fit(640, 480, None, Some(1080)), (640, 480));
        assert_eq!(fit(1440, 1080, Some(1920), Some(1080)), (1440, 1080));
        // Films wider than 16:9 fit the box by their width.
        assert_eq!(fit(3840, 2024, Some(1920), Some(1080)), (1920, 1012));
        assert_eq!(fit(3840, 1600, Some(1920), Some(1080)), (1920, 800));
    }

    #[test]
    fn hdr10_transcode_uses_nvenc_and_tonemapping() {
        let ff = ffmpeg_with(vec![nvenc(), x264()], vec![Tonemapper::Libplacebo, Tonemapper::Zscale]);
        let plan = Plan::build(&request(), &media(DynamicRange::Hdr10, None), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!(v.encoder.as_ref().unwrap().name, "h264_nvenc");
        assert_eq!(v.tonemap, Some(Tonemapper::Libplacebo));
        assert_eq!(v.hw_decode.as_deref(), Some("cuda"));
        assert_eq!((v.width, v.height), (1920, 1080));
        let a = plan.audio.as_ref().unwrap();
        assert!(!a.copy);
        assert_eq!(a.channels, 2);

        let args = args_string(&plan, 3, 8);
        assert!(args.contains("-init_hw_device vulkan=vk -filter_hw_device vk"));
        assert!(args.contains("-hwaccel cuda"));
        // Only media demuxers may open the file (no playlists pointing elsewhere).
        assert!(
            args.contains(&format!("-ss 12.000 -format_whitelist {MEDIA_DEMUXERS} -i file:/media/movie.mkv")),
            "{args}"
        );
        assert!(args.contains("-output_ts_offset 12.000"));
        assert!(args.contains("libplacebo=w=1920:h=1080"));
        // By the stream's metadata: every process makes the same frames.
        assert!(args.contains("range=tv:tonemapping=bt.2390:peak_detect=0"), "{args}");
        assert!(args.contains("-c:v h264_nvenc"));
        assert!(args.contains("-force_key_frames expr:gte(t,n_forced*4)"));
        // Splits for boundaries 16,20,24,28 s relative to the 12 s start, 0.5 s early.
        assert!(args.contains("-segment_times 3.500,7.500,11.500,15.500"), "{args}");
        assert!(args.contains("-segment_start_number 3"));
        assert!(args.contains("-t 20.000"));
        assert!(args.contains("-readrate 1 -readrate_initial_burst 120"));
    }

    /// HDR10 that says nothing of its brightness is tone mapped from 1000
    /// cd/m², where libplacebo takes a fallback peak (Pley's FFmpeg); HDR kept
    /// isn't tone mapped, and other FFmpeg builds don't get the option.
    #[test]
    fn libplacebo_gets_a_peak_for_hdr10_without_metadata_where_it_takes_one() {
        let mut ff = ffmpeg_with(vec![x264(), x265()], vec![Tonemapper::Libplacebo, Tonemapper::Zscale]);
        let m = ten_bit(media(DynamicRange::Hdr10, None));
        let args = args_string(&Plan::build(&request(), &m, &ff, None).unwrap(), 0, 2);
        assert!(!args.contains("fallback_peak"), "{args}");
        ff.caps.placebo_fallback_peak = true;
        let args = args_string(&Plan::build(&request(), &m, &ff, None).unwrap(), 0, 2);
        assert!(args.contains("tonemapping=bt.2390:peak_detect=0:fallback_peak=1000"), "{args}");
    }

    /// OpenCL's BT.2390 takes the same 1000 cd/m² for HDR10 whose frames
    /// carry no mastering display; HDR10 that does, or not known, goes by
    /// its own metadata.
    #[test]
    fn opencl_gets_a_peak_for_hdr10_without_metadata() {
        let mut ff = ffmpeg_with(vec![x264(), x265()], vec![Tonemapper::Opencl]);
        ff.caps.opencl_bt2390 = true;
        let args_for = |range: DynamicRange, has: Option<bool>| {
            let mut m = ten_bit(media(range, None));
            m.streams[0].hdr10_metadata = has;
            m.streams[0].hdr10plus = Some(range == DynamicRange::Hdr10plus);
            args_string(&Plan::build(&request(), &m, &ff, None).unwrap(), 0, 2)
        };
        // HDR10+ alike: OpenCL reads none of its dynamic metadata.
        for range in [DynamicRange::Hdr10, DynamicRange::Hdr10plus] {
            let args = |has| args_for(range, has);
            assert!(
                args(Some(false)).contains("tonemap=bt2390:tonemap_mode=max:desat=0:peak=10:"),
                "{range:?}: {}",
                args(Some(false))
            );
            assert!(!args(Some(true)).contains("peak=10"));
            assert!(!args(None).contains("peak=10"));
        }
        // FFmpeg's own, without BT.2390, is told it too.
        let own = ffmpeg_with(vec![x264()], vec![Tonemapper::Opencl]);
        let mut m = ten_bit(media(DynamicRange::Hdr10, None));
        for (has, curve) in
            [(Some(false), "tonemap=hable:desat=0:peak=10:t="), (Some(true), "tonemap=hable:desat=0:t=")]
        {
            m.streams[0].hdr10_metadata = has;
            let args = args_string(&Plan::build(&request(), &m, &own, None).unwrap(), 0, 2);
            assert!(args.contains(curve), "{args}");
        }
    }

    #[test]
    fn libplacebo_reuses_compiled_shaders() {
        // A prefix of file names in the folder; the drive's colon escaped for
        // the filter's options and again for the graph.
        assert_eq!(
            shader_cache_option(Path::new("C:/Users/Jo Smith/bosh-transcoder/libplacebo")).as_deref(),
            Some(r"shader_cache=C\\:/Users/Jo Smith/bosh-transcoder/libplacebo/")
        );
        assert_eq!(
            shader_cache_option(Path::new("/var/cache/bosh-transcoder/libplacebo/")).as_deref(),
            Some("shader_cache=/var/cache/bosh-transcoder/libplacebo/")
        );
        if cfg!(windows) {
            assert_eq!(
                shader_cache_option(Path::new(r"D:\cache\libplacebo")).as_deref(),
                Some(r"shader_cache=D\\:/cache/libplacebo/")
            );
        }
        // What the graph or the options would read: no cache rather than a failed job.
        for odd in ["/a,b/libplacebo", "/a;b", "/[x]", "/it's", "/a:b", "C:/a:b", ""] {
            assert_eq!(shader_cache_option(Path::new(odd)), None, "{odd}");
        }
        if !cfg!(windows) {
            assert_eq!(shader_cache_option(Path::new(r"/a\b")), None, "a backslash in a name");
        }

        let ff = ffmpeg_with(vec![nvenc(), x264()], vec![Tonemapper::Libplacebo]);
        let plan = Plan::build(&request(), &media(DynamicRange::Hdr10, None), &ff, None).unwrap();
        let cache = Path::new("/var/cache/bosh-transcoder/libplacebo");
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: None,
            relative_split_times: true,
            preset: None,
            shader_cache: Some(cache),
        };
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(
            args.join(" ")
                .contains("tonemapping=bt.2390:peak_detect=0:shader_cache=/var/cache/bosh-transcoder/libplacebo/,"),
            "{args:?}"
        );
        // Other tone mappers have no such cache.
        let ff = ffmpeg_with(vec![x264()], vec![Tonemapper::Zscale]);
        let plan = Plan::build(&request(), &media(DynamicRange::Hdr10, None), &ff, None).unwrap();
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(!args.join(" ").contains("shader_cache"));
    }

    fn ten_bit(mut m: MediaInfo) -> MediaInfo {
        m.streams[0].bit_depth = Some(10);
        m
    }

    #[test]
    fn profile_5_on_a_cpus_vulkan_tone_maps_at_fast() {
        // Where no GPU is: zscale first, libplacebo last for profile 5.
        let mut ff = ffmpeg_with(vec![x264()], vec![Tonemapper::Zscale, Tonemapper::Libplacebo]);
        ff.caps.dolby_vision = true;
        ff.caps.placebo_software = true;
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let plan = Plan::build(&request(), &p5, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.tonemap, v.tonemap_quality), (Some(Tonemapper::Libplacebo), TonemapQuality::Fast));
        assert!(args_string(&plan, 0, 2).contains(":upscaler=bilinear:downscaler=bilinear:dithering=none"));
        assert_eq!(plan.shared_quality(&ff.caps, &p5, 50.0), Some(TonemapQuality::Fast));

        // A GPU that wasn't measured keeps libplacebo at its best.
        ff.caps.placebo_software = false;
        let plan = Plan::build(&request(), &p5, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().tonemap_quality, TonemapQuality::High);
    }

    #[test]
    fn hdr_tone_maps_on_vulkan_and_encodes_with_the_usual_encoder() {
        let mut ff = ffmpeg_with(vec![nvenc(), x264()], vec![Tonemapper::Libplacebo]);
        ff.caps.vulkan_decode = vec!["hevc10".into()];
        ff.caps.vulkan_encode = true;
        let m = ten_bit(media(DynamicRange::DolbyVision, Some(5)));

        // Automatic: decoded and tone mapped on Vulkan, encoded with NVENC
        // after one download (browsers don't play h264_vulkan's 4K).
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Vulkan { encode_on_gpu: false });
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-hwaccel vulkan -hwaccel_device vk -hwaccel_output_format vulkan"), "{args}");
        assert!(args.contains("tonemapping=bt.2390:peak_detect=0,hwdownload,format=nv12[vout]"), "{args}");
        assert!(args.contains("-c:v h264_nvenc"), "{args}");
        assert_eq!(plan.video_plan(&m, None).unwrap().pipeline.as_deref(), Some("hybrid"));

        // Asked for Vulkan: everything stays on it.
        let mut req = request();
        req.options.hwaccel = HwAccel::Vulkan;
        let plan = Plan::build(&req, &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!(v.pipeline, Pipeline::Vulkan { encode_on_gpu: true });
        assert_eq!(v.encoder.as_ref().unwrap().name, "h264_vulkan");
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-hwaccel vulkan -hwaccel_device vk -hwaccel_output_format vulkan"), "{args}");
        assert!(args.contains("libplacebo=w=1920:h=1080:format=nv12"));
        assert!(!args.contains("hwdownload"));
        assert!(args.contains("-c:v h264_vulkan -rc_mode vbr"));
        assert!(args.contains("-bf 0"), "browsers don't play its B-frames: {args}");
        assert_eq!(plan.video_plan(&m, None).unwrap().pipeline.as_deref(), Some("gpu"));

        // An explicit NVENC preference keeps NVENC: one download after tone mapping.
        let mut req = request();
        req.options.hwaccel = HwAccel::Nvenc;
        let plan = Plan::build(&req, &m, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Vulkan { encode_on_gpu: false });
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("tonemapping=bt.2390:peak_detect=0,hwdownload,format=nv12[vout]"), "{args}");
        assert!(args.contains("-c:v h264_nvenc"));
        assert_eq!(plan.video_plan(&m, None).unwrap().pipeline.as_deref(), Some("hybrid"));

        // Codecs that failed the self-test (8-bit HEVC) stay on the
        // copy-through path.
        let mut eight = media(DynamicRange::Hdr10, None);
        eight.streams[0].bit_depth = Some(8);
        let plan = Plan::build(&request(), &eight, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Software);
    }

    /// A hardware encoder that stops short of the output's size (Rockchip's
    /// on RK3568, at 1080p) leaves it to the software one, saying so,
    /// rather than fail twice first (#306).
    #[test]
    fn outputs_larger_than_the_hardware_encoder_makes_are_encoded_in_software() {
        let mut ff = rockchip(&["hevc"], &[]);
        ff.caps.encoders[0].max_sizes = vec![(1920, 1080), (1080, 1920)];
        let uhd = media(DynamicRange::Sdr, None);
        assert_eq!(uhd.video().map(|v| (v.width, v.height)), Some((Some(3840), Some(2160))));
        let mut req = request();
        req.video.as_mut().unwrap().max_height = None;
        let plan = Plan::build(&req, &uhd, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.width, v.height, v.encoder.as_ref().unwrap().name.as_str()), (3840, 2160, "libx264"));
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("h264_rkmpp encodes up to 1920×1080 or 1080×1920: encoding 3840×2160")),
            "{:?}",
            plan.warnings
        );
        // MPP still decodes, RGA bringing its frames to x264.
        assert_eq!((v.pipeline, v.hw_decode.as_deref()), (Pipeline::Software, Some("rkmpp")));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains(RKMPP_DECODE_ARGS) && args.contains("hwdownload"), "{args}");
        // Made 1080p: Rockchip's.
        req.video.as_mut().unwrap().max_height = Some(1080);
        let plan = Plan::build(&req, &uhd, &ff, None).unwrap();
        assert_eq!(plan.encoder().unwrap().name, "h264_rkmpp");
    }

    /// Quick Sync encodes in low-power mode where its start-up test passed:
    /// H.264 without bitrate control per macroblock ([`QSV_VBR`]); the
    /// other encoder as before.
    #[test]
    fn quick_sync_encodes_in_low_power_mode_where_it_passed() {
        let args = |low_power: bool| {
            let enc = EncoderInfo {
                name: "h264_qsv".into(),
                codec: VideoCodec::H264,
                hardware: true,
                accel: HwAccel::Qsv,
                main10: false,
                low_power,
                max_sizes: Vec::new(),
                reorder_frames: None,
            };
            let plan = Plan::build(&request(), &media(DynamicRange::Sdr, None), &ffmpeg_with(vec![enc], vec![]), None)
                .unwrap();
            args_string(&plan, 0, 2)
        };
        let low_power = args(true);
        assert!(
            low_power.contains("-c:v h264_qsv -preset veryfast -look_ahead 0 -forced_idr 1 -g 9999 -low_power 1 -b:v "),
            "{low_power}"
        );
        assert!(!low_power.contains("-mbbrc"), "{low_power}");
        let other = args(false);
        assert!(
            other.contains("-c:v h264_qsv -preset veryfast -look_ahead 0 -forced_idr 1 -g 9999 -mbbrc 1"),
            "{other}"
        );
        assert!(!other.contains("-low_power"));
        // HEVC in low power keeps it: only H.264's was measured.
        let hevc = EncoderInfo {
            name: "hevc_qsv".into(),
            codec: VideoCodec::Hevc,
            hardware: true,
            accel: HwAccel::Qsv,
            main10: true,
            low_power: true,
            max_sizes: Vec::new(),
            reorder_frames: None,
        };
        let mut req = request();
        req.video.as_mut().unwrap().codec = VideoCodec::Hevc;
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ffmpeg_with(vec![hevc], vec![]), None).unwrap();
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-c:v hevc_qsv") && args.contains("-low_power 1 -mbbrc 1"), "{args}");
    }

    /// Each encoder's rate control: capped at the bitrate, variable below it.
    #[test]
    fn hardware_encoders_vary_their_bitrate_under_the_cap() {
        let line = |name: &str, accel: HwAccel| {
            let enc = EncoderInfo {
                name: name.into(),
                codec: VideoCodec::H264,
                hardware: true,
                accel,
                main10: false,
                low_power: false,
                max_sizes: Vec::new(),
                reorder_frames: None,
            };
            let plan = Plan::build(&request(), &media(DynamicRange::Sdr, None), &ffmpeg_with(vec![enc], vec![]), None)
                .unwrap();
            assert_eq!(plan.video.as_ref().unwrap().bitrate_kbps, 8000);
            let args = args_string(&plan, 0, 2);
            let from = args.find("-c:v").unwrap();
            args[from..args.find(" -force_key_frames").unwrap()].to_owned()
        };
        // NVENC as it was: VBR by quality (-cq), capped.
        assert_eq!(
            line("h264_nvenc", HwAccel::Nvenc),
            "-c:v h264_nvenc -preset p4 -tune hq -rc vbr -cq 23 -b:v 8000k -maxrate 8000k -bufsize 16000k \
             -forced-idr 1 -no-scenecut 1 -spatial-aq 1 -g 9999 -profile:v high"
        );
        // Quick Sync: a maxrate one bit above the bitrate is VBR, equal is CBR.
        assert_eq!(
            line("h264_qsv", HwAccel::Qsv),
            "-c:v h264_qsv -preset veryfast -look_ahead 0 -forced_idr 1 -g 9999 -mbbrc 1 \
             -b:v 8000k -maxrate 8000001 -bufsize 16000k -profile:v high"
        );
        // VAAPI: VBR said outright (equal rates would be CBR).
        assert_eq!(
            line("h264_vaapi", HwAccel::Vaapi),
            "-c:v h264_vaapi -rc_mode VBR -b:v 8000k -maxrate 8000k -bufsize 16000k -g 9999"
        );
        // AMF's own peak-constrained VBR, and VideoToolbox, as they were.
        assert_eq!(
            line("h264_amf", HwAccel::Amf),
            "-c:v h264_amf -usage transcoding -quality balanced -rc vbr_peak -forced_idr 1 -g 9999 \
             -b:v 8000k -maxrate 8000k -bufsize 16000k -profile:v high"
        );
        assert_eq!(
            line("h264_videotoolbox", HwAccel::Videotoolbox),
            "-c:v h264_videotoolbox -b:v 8000k -maxrate 8000k -bufsize 16000k -allow_sw 1 -realtime 1 -g 9999"
        );
    }

    /// The bitrate asked for is the one aimed for, whatever the size;
    /// without one, the size's.
    #[test]
    fn the_bitrate_asked_for_is_aimed_for() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let kbps = |max_height, max_bitrate_kbps| {
            let mut req = request();
            req.video = Some(VideoRequest { max_height, max_bitrate_kbps, ..Default::default() });
            Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap().video.unwrap().bitrate_kbps
        };
        assert_eq!(kbps(Some(1080), None), 8_000);
        assert_eq!(kbps(Some(1080), Some(19_808)), 19_808, "20 Mbps 1080p, not 1080p's 8");
        assert_eq!(kbps(None, Some(29_808)), 29_808, "30 Mbps 4K, not 4K's 20");
        assert_eq!(kbps(Some(480), Some(1_808)), 1_808);
        assert_eq!(kbps(Some(720), Some(2_000)), 2_000, "less than the size's");
        assert_eq!(kbps(Some(1080), Some(100)), 300, "never below 300 kbps");
    }

    #[test]
    fn sdr_uses_cuda_zero_copy_and_falls_back_with_software_encoder() {
        let mut ff = ffmpeg_with(vec![nvenc(), x264()], vec![]);
        ff.caps.gpu_pipelines = vec![transcoder_api::GpuPipeline {
            accel: HwAccel::Nvenc,
            codecs: vec!["hevc".into()],
            ..Default::default()
        }];
        let plan = Plan::build(&request(), &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Gpu(HwAccel::Nvenc));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-hwaccel cuda -hwaccel_output_format cuda"), "{args}");
        assert!(args.contains("[0:0]scale_cuda=w=1920:h=1080:format=nv12[vout]"));
        assert!(args.contains("-c:v h264_nvenc"));

        // Hardware sessions exhausted → software encoder → frames to
        // memory, scaled by the GPU first.
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&ff.caps.encoders[1]),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let args = args.join(" ");
        assert!(args.contains("-hwaccel cuda -hwaccel_output_format cuda -extra_hw_frames 8"), "{args}");
        assert!(
            args.contains("[0:0]scale_cuda=w=1920:h=1080:format=nv12,hwdownload,format=nv12,format=yuv420p[vout]"),
            "{args}"
        );
        assert!(!args.contains("flags=bicubic"), "{args}");
        assert!(args.contains("-c:v libx264"));

        // Burn-in needs CPU frames: scaled by the GPU, the subtitles drawn
        // on the 1080p frame.
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(3), external_path: None });
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.gpu_scale), (Pipeline::Software, Some(HwAccel::Nvenc)));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-hwaccel cuda -hwaccel_output_format cuda -extra_hw_frames 8"), "{args}");
        assert!(
            args.contains(
                "[0:0]scale_cuda=w=1920:h=1080:format=nv12,hwdownload,format=nv12,setpts=PTS+0.000/TB,subtitles="
            ),
            "{args}"
        );
        assert!(args.contains("-c:v h264_nvenc"), "{args}");
        // Picture subtitles go over the frame the GPU scaled.
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        let args = args_string(&plan, 0, 2);
        assert!(
            args.contains(
                "[0:0]scale_cuda=w=1920:h=1080:format=nv12,hwdownload,format=nv12[base];[0:2]scale=1920:-1[subs]"
            ),
            "{args}"
        );

        // Not at the source's size: nothing to scale, frames copied as they were.
        let mut small = media(DynamicRange::Sdr, None);
        (small.streams[0].width, small.streams[0].height) = (Some(1920), Some(1080));
        let plan = Plan::build(&req, &small, &ff, None).unwrap();
        let args = args_string(&plan, 0, 2);
        assert!(!args.contains("hwaccel_output_format") && !args.contains("scale_cuda"), "{args}");
        // Nor a codec the GPU pipeline didn't pass, nor interlaced video,
        // which is deinterlaced at its own size first.
        let mut h264 = media(DynamicRange::Sdr, None);
        h264.streams[0].codec = "h264".into();
        let mut interlaced = media(DynamicRange::Sdr, None);
        interlaced.streams[0].interlaced = Some(true);
        for m in [h264, interlaced] {
            let plan = Plan::build(&req, &m, &ff, None).unwrap();
            assert_eq!(plan.video.as_ref().unwrap().gpu_scale, None);
            let args = args_string(&plan, 0, 2);
            assert!(!args.contains("hwaccel_output_format") && !args.contains("scale_cuda"), "{args}");
            assert!(args.contains("scale=1920:1080:flags=bicubic"), "{args}");
        }
    }

    fn rkmpp() -> EncoderInfo {
        EncoderInfo { name: "h264_rkmpp".into(), accel: HwAccel::Rkmpp, ..nvenc() }
    }

    /// A Rockchip board: MPP's encoder, its decoder into RGA's scaler for
    /// the clips in `codecs`, RGA's P010 for those in `p010` (RGA3, the
    /// RK3588's), and zimg tone mapping on the CPU.
    fn rockchip(codecs: &[&str], p010: &[&str]) -> Ffmpeg {
        let mut ff = ffmpeg_with(vec![rkmpp(), x264()], vec![Tonemapper::Zscale]);
        ff.caps.hwaccels = vec!["rkmpp".into()];
        (ff.caps.h264_metadata, ff.caps.hevc_metadata) = (true, true);
        ff.caps.gpu_pipelines = vec![GpuPipeline {
            accel: HwAccel::Rkmpp,
            codecs: codecs.iter().map(|c| c.to_string()).collect(),
            p010: p010.iter().map(|c| c.to_string()).collect(),
            to_memory: codecs.iter().map(|c| c.to_string()).collect(),
            ..Default::default()
        }];
        ff
    }

    const RKMPP_DECODE_ARGS: &str =
        "-init_hw_device rkmpp=rk -hwaccel rkmpp -hwaccel_device rk -hwaccel_output_format drm_prime";

    #[test]
    fn rockchip_keeps_sdr_on_its_video_engines() {
        let ff = rockchip(&["hevc", "hevc10"], &["hevc10"]);
        let plan = Plan::build(&request(), &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.hw_decode.as_deref()), (Pipeline::Gpu(HwAccel::Rkmpp), Some("rkmpp")));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains(RKMPP_DECODE_ARGS), "{args}");
        assert!(
            args.contains("[0:0]scale_rkrga=w=1920:h=1080:format=nv12:force_original_aspect_ratio=disable[vout]"),
            "{args}"
        );
        // VBR under the cap, the keyframes where they are forced.
        assert!(args.contains("-c:v h264_rkmpp -rc_mode VBR -b:v 8000k -maxrate 8000k -bufsize 16000k"), "{args}");
        assert!(args.contains("-g 9999 -profile:v high -flags:v +low_delay"), "{args}");
        assert!(!args.contains("cuda") && !args.contains("-bsf:v"), "{args}");
        assert_eq!(plan.video_plan(&media(DynamicRange::Sdr, None), None).unwrap().pipeline.as_deref(), Some("gpu"));

        // A software encoder standing in: RGA brings the frames to memory.
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&ff.caps.encoders[1]),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let args = args.join(" ");
        assert!(args.contains(RKMPP_DECODE_ARGS), "{args}");
        assert!(
            args.contains(
                "[0:0]scale_rkrga=w=1920:h=1080:format=nv12:force_original_aspect_ratio=disable,\
                 hwdownload,format=nv12,format=yuv420p[vout]"
            ),
            "{args}"
        );
        assert!(args.contains("-c:v libx264") && !args.contains("low_delay"), "{args}");

        // Subtitles burned in: RGA scales, the CPU draws, MPP encodes NV12.
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(3), external_path: None });
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.gpu_scale), (Pipeline::Software, Some(HwAccel::Rkmpp)));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains(RKMPP_DECODE_ARGS), "{args}");
        assert!(
            args.contains("format=nv12:force_original_aspect_ratio=disable,hwdownload,format=nv12,setpts="),
            "{args}"
        );
        assert!(args.contains(",format=nv12[vout]") && args.contains("-c:v h264_rkmpp"), "{args}");

        // Kept at its size, the frames still come through RGA: 10 bits
        // never come to memory in Rockchip's own packed format.
        let mut req = request();
        req.video.as_mut().unwrap().max_height = None;
        let plan = Plan::build(&req, &ten_bit(media(DynamicRange::Sdr, None)), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!(v.scales_on_gpu(Pipeline::Software), Some(HwAccel::Rkmpp));
        assert_eq!(v.pipeline, Pipeline::Gpu(HwAccel::Rkmpp));
    }

    #[test]
    fn rockchip_brings_hdr_to_the_tone_mapper_through_rga() {
        // RGA3 makes P010: decoded by MPP, scaled by RGA, tone mapped on the
        // CPU at the output's size, encoded by MPP.
        let ff = rockchip(&["hevc", "hevc10"], &["hevc10"]);
        let hdr = ten_bit(media(DynamicRange::Hdr10, None));
        let plan = Plan::build(&request(), &hdr, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!(
            (v.pipeline, v.hw_decode.as_deref(), v.gpu_scale, v.tonemap),
            (Pipeline::Software, Some("rkmpp"), Some(HwAccel::Rkmpp), Some(Tonemapper::Zscale))
        );
        let args = args_string(&plan, 0, 2);
        assert!(args.contains(RKMPP_DECODE_ARGS), "{args}");
        assert!(
            args.contains(&format!(
                "[0:0]scale_rkrga=w=1920:h=1080:format=p010le:force_original_aspect_ratio=disable,hwdownload,\
                 format=p010le,setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc,\
                 {ZSCALE_TONEMAP},format=nv12[vout]"
            )),
            "{args}"
        );
        assert_eq!(plan.video_plan(&hdr, None).unwrap().pipeline.as_deref(), Some("hybrid"));
        // HDR10 whose probe said no depth (ffprobe couldn't open its
        // decoder) is 10-bit all the same; HDR the probe found 8-bit isn't.
        let unknown = media(DynamicRange::Hdr10, None);
        assert_eq!(unknown.streams[0].bit_depth, None);
        let v = Plan::build(&request(), &unknown, &ff, None).unwrap().video.unwrap();
        assert_eq!((v.hw_decode.as_deref(), v.gpu_scale), (Some("rkmpp"), Some(HwAccel::Rkmpp)));
        let mut eight = media(DynamicRange::Hdr10, None);
        eight.streams[0].bit_depth = Some(8);
        assert_eq!(
            cpu_decoding(&Plan::build(&request(), &eight, &ff, None).unwrap()).as_deref(),
            Some("no start-up test showed RGA bringing hevc to memory in 10 bits (P010)")
        );
        // It comes through RGA in P010 too where that passed from the
        // 8-bit clip.
        let both = rockchip(&["hevc", "hevc10"], &["hevc", "hevc10"]);
        let plan = Plan::build(&request(), &eight, &both, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.hw_decode.as_deref(), v.gpu_scale), (Some("rkmpp"), Some(HwAccel::Rkmpp)));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("format=p010le:force_original_aspect_ratio=disable,hwdownload,format=p010le"), "{args}");
        // Nor HDR whose probe said no depth in a codec that has none of
        // its own to fall back on, decoded by its 8-bit key.
        for key in ["h264", "vp9"] {
            let mut other = media(DynamicRange::Hdr10, None);
            other.streams[0].codec = key.into();
            let ff = rockchip(&["hevc", "hevc10", key], &["hevc10"]);
            assert_eq!(
                cpu_decoding(&Plan::build(&request(), &other, &ff, None).unwrap()),
                Some(format!("no start-up test showed RGA bringing {key} to memory in 10 bits (P010)"))
            );
        }

        // Dolby Vision that OpenCL tone maps by its metadata: FFmpeg's own
        // decoder brings it, on the CPU, where no start-up test saw
        // Rockchip's bring it (`rockchip_tone_maps_dolby_vision_read_by_its_
        // own_decoder`). HDR10 still comes through RGA.
        let mut opencl = rockchip(&["hevc", "hevc10"], &["hevc10"]);
        opencl.caps.tonemappers = vec![Tonemapper::Opencl, Tonemapper::Zscale];
        let dv = ten_bit(media(DynamicRange::DolbyVision, Some(8)));
        let v = Plan::build(&request(), &dv, &opencl, None).unwrap().video.unwrap();
        assert_eq!((v.tonemap, v.hw_decode.as_deref()), (Some(Tonemapper::Opencl), None));
        let v = Plan::build(&request(), &hdr, &opencl, None).unwrap().video.unwrap();
        assert_eq!((v.tonemap, v.hw_decode.as_deref()), (Some(Tonemapper::Opencl), Some("rkmpp")));
        // So does HDR10+: OpenCL reads none of it, only the static HDR10
        // metadata Rockchip's decoder brings too.
        let mut plus = ten_bit(media(DynamicRange::Hdr10plus, None));
        plus.streams[0].hdr10plus = Some(true);
        let v = Plan::build(&request(), &plus, &opencl, None).unwrap().video.unwrap();
        assert_eq!((v.tonemap, v.hw_decode.as_deref()), (Some(Tonemapper::Opencl), Some("rkmpp")));
        // Not Dolby Vision that also has HDR10+: OpenCL reads its metadata.
        let mut dv_plus = dv.clone();
        dv_plus.streams[0].hdr10plus = Some(true);
        let v = Plan::build(&request(), &dv_plus, &opencl, None).unwrap().video.unwrap();
        assert_eq!((v.tonemap, v.hw_decode.as_deref()), (Some(Tonemapper::Opencl), None));
        // The job says why the CPU decodes, and says nothing where it doesn't.
        assert_eq!(
            cpu_decoding(&Plan::build(&request(), &dv, &opencl, None).unwrap()).as_deref(),
            Some(
                "the tone mapper reads its Dolby Vision metadata, and no start-up test showed Rockchip's decoder bringing it"
            )
        );
        assert_eq!(cpu_decoding(&Plan::build(&request(), &hdr, &opencl, None).unwrap()), None);
        assert_eq!(cpu_decoding(&Plan::build(&request(), &plus, &opencl, None).unwrap()), None);

        // RGA2 (RK3568) makes none: the CPU decodes, as it scales.
        let ff = rockchip(&["hevc", "hevc10"], &[]);
        let plan = Plan::build(&request(), &hdr, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.hw_decode.as_deref(), v.gpu_scale), (None, None));
        let args = args_string(&plan, 0, 2);
        assert!(!args.contains("rkmpp=rk") && !args.contains("scale_rkrga"), "{args}");
        assert!(args.contains("-c:v h264_rkmpp"), "{args}");
        assert_eq!(
            cpu_decoding(&plan).as_deref(),
            Some("no start-up test showed RGA bringing hevc10 to memory in 10 bits (P010)")
        );
        // Nor where MPP's 10-bit test failed.
        let ff = rockchip(&["hevc"], &[]);
        assert_eq!(
            cpu_decoding(&Plan::build(&request(), &hdr, &ff, None).unwrap()).as_deref(),
            Some("no start-up test showed Rockchip's decoder taking hevc10")
        );
        // Nor where MPP can't read the chip's name, as in Docker without its
        // options: it takes the chip for one with H.264 alone.
        let mut ff = rockchip(&["h264"], &[]);
        ff.caps.rockchip_chip_unknown = true;
        assert_eq!(
            cpu_decoding(&Plan::build(&request(), &hdr, &ff, None).unwrap()).as_deref(),
            Some("Rockchip's MPP can't read the device tree, so it decodes no HEVC, VP9 or AV1")
        );
        // Not for a codec the older chips decode too: its own test failed.
        let mut sdr = media(DynamicRange::Sdr, None);
        sdr.streams[0].codec = "mpeg2video".into();
        assert_eq!(
            cpu_decoding(&Plan::build(&request(), &sdr, &ff, None).unwrap()).as_deref(),
            Some("no start-up test showed Rockchip's decoder taking mpeg2video")
        );
    }

    #[test]
    fn rockchip_decodes_what_reaches_memory_without_its_zero_copy_test() {
        // Its decoder's frames reach memory through RGA but failed the test
        // straight into its encoder: decoded on the chip all the same, and
        // brought to memory for the encoder, SDR and HDR alike.
        let mut ff = rockchip(&["hevc", "hevc10"], &["hevc10"]);
        ff.caps.gpu_pipelines[0].codecs.clear();
        for media in [media(DynamicRange::Sdr, None), ten_bit(media(DynamicRange::Hdr10, None))] {
            let plan = Plan::build(&request(), &media, &ff, None).unwrap();
            let v = plan.video.as_ref().unwrap();
            assert_eq!((v.pipeline, v.hw_decode.as_deref()), (Pipeline::Software, Some("rkmpp")));
            assert_eq!(cpu_decoding(&plan), None);
            let args = args_string(&plan, 0, 2);
            assert!(args.contains("scale_rkrga=w=1920:h=1080") && args.contains("hwdownload"), "{args}");
            assert!(args.contains("-c:v h264_rkmpp"), "{args}");
        }
    }

    #[test]
    fn a_software_encoder_standing_in_for_rockchips_gets_frames_it_can_read() {
        // Straight into its encoder passed, to memory didn't: x264 standing
        // in for MPP's encoder must never get MPP's frames on the device
        // (`drm_prime`), at the output's size or a smaller one.
        let mut ff = rockchip(&["hevc"], &[]);
        ff.caps.gpu_pipelines[0].to_memory.clear();
        let mut same_size = media(DynamicRange::Sdr, None);
        (same_size.streams[0].width, same_size.streams[0].height) = (Some(1920), Some(1080));
        for media in [media(DynamicRange::Sdr, None), same_size] {
            let plan = Plan::build(&request(), &media, &ff, None).unwrap();
            let args = args_string_with(&plan, Some(&ff.caps.encoders[1]), 0, 2);
            assert!(args.contains("-c:v libx264"), "{args}");
            // Nothing of the chip's: neither its decoder nor RGA.
            for chips in ["drm_prime", "-hwaccel rkmpp", "rkmpp=rk", "scale_rkrga", "hwdownload"] {
                assert!(!args.contains(chips), "{chips} in {args}");
            }
            let said = plan.video_plan(&media, Some(&ff.caps.encoders[1])).unwrap();
            assert_eq!(said.decoder.as_deref(), Some("cpu"));
            // So the CPU decodes for MPP's encoder too, and the job says
            // which test failed, even where MPP can't read the device tree.
            let v = plan.video.as_ref().unwrap();
            assert_eq!((v.pipeline, v.hw_decode.as_deref()), (Pipeline::Software, None));
            assert_eq!(cpu_decoding(&plan).as_deref(), Some("no start-up test showed RGA bringing hevc to memory"));
        }
        ff.caps.rockchip_chip_unknown = true;
        let plan = Plan::build(&request(), &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        assert_eq!(cpu_decoding(&plan).as_deref(), Some("no start-up test showed RGA bringing hevc to memory"));

        // Each codec by its own test: RGA brings 8-bit HEVC to memory here,
        // not 10-bit, which passed straight into the encoder alone.
        let mut ff = rockchip(&["hevc", "hevc10"], &[]);
        ff.caps.gpu_pipelines[0].to_memory = vec!["hevc".into()];
        let eight = Plan::build(&request(), &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        let v = eight.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.hw_decode.as_deref()), (Pipeline::Gpu(HwAccel::Rkmpp), Some("rkmpp")));
        let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Sdr, None)), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.hw_decode.as_deref()), (Pipeline::Software, None));
        assert_eq!(cpu_decoding(&plan).as_deref(), Some("no start-up test showed RGA bringing hevc10 to memory"));
        let args = args_string(&plan, 0, 2);
        assert!(!args.contains("drm_prime") && !args.contains("scale_rkrga"), "{args}");
    }

    /// Rockchip where its decoder brought Dolby Vision's metadata to memory
    /// (`rkmpp_dovi`), OpenCL tone mapping with BT.2390.
    fn rockchip_dovi() -> Ffmpeg {
        let mut ff = rockchip(&["hevc", "hevc10"], &["hevc10"]);
        ff.caps.tonemappers = vec![Tonemapper::Opencl, Tonemapper::Zscale];
        (ff.caps.opencl_bt2390, ff.caps.rkmpp_dovi) = (true, true);
        ff
    }

    #[test]
    fn rockchip_tone_maps_dolby_vision_read_by_its_own_decoder() {
        let ff = rockchip_dovi();
        // Profiles 5 and 8.1: RGA brings the frames to memory with their
        // metadata, which OpenCL tone maps them by.
        for profile in [5, 8] {
            let dv = ten_bit(media(DynamicRange::DolbyVision, Some(profile)));
            let plan = Plan::build(&request(), &dv, &ff, None).unwrap();
            let v = plan.video.as_ref().unwrap();
            assert_eq!((v.tonemap, v.hw_decode.as_deref()), (Some(Tonemapper::Opencl), Some("rkmpp")), "{profile}");
            assert_eq!(cpu_decoding(&plan), None);
            let args = args_string(&plan, 0, 2);
            assert!(
                args.contains("format=p010le:force_original_aspect_ratio=disable,hwdownload,format=p010le,")
                    && args.contains("format=p010,hwupload,tonemap_opencl="),
                "{args}"
            );
            // Where Rockchip's decoder fails, FFmpeg's own brings it.
            assert!(!args_string(&plan.without_rkmpp_decoding(), 0, 2).contains("rkrga"));
        }

        // Not where no start-up test saw the metadata come.
        let mut untested = rockchip_dovi();
        untested.caps.rkmpp_dovi = false;
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let plan = Plan::build(&request(), &p5, &untested, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().hw_decode, None);

        // Nor from AV1, whose Dolby Vision Rockchip's decoder doesn't read.
        let mut av1 = rockchip_dovi();
        av1.caps.gpu_pipelines[0].to_memory.push("av1".into());
        av1.caps.gpu_pipelines[0].p010.push("av1".into());
        let mut dv_av1 = ten_bit(media(DynamicRange::DolbyVision, Some(10)));
        dv_av1.streams[0].codec = "av1".into();
        let plan = Plan::build(&request(), &dv_av1, &av1, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().hw_decode, None);
        assert_eq!(
            cpu_decoding(&plan).as_deref(),
            Some(
                "the tone mapper reads its Dolby Vision metadata, which Rockchip's decoder reads from 10-bit HEVC alone, not av1"
            )
        );
        // AV1's HDR10 still comes through RGA.
        let mut hdr_av1 = ten_bit(media(DynamicRange::Hdr10, None));
        hdr_av1.streams[0].codec = "av1".into();
        assert!(Plan::build(&request(), &hdr_av1, &av1, None).unwrap().decodes_on_rkmpp());

        // Nor from a bare HEVC stream, whose packets have no presentation
        // times to match the metadata to frames by.
        let mut bare = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        bare.container = Some("hevc".into());
        let plan = Plan::build(&request(), &bare, &ff, None).unwrap();
        assert!(!plan.decodes_on_rkmpp());
        assert_eq!(
            cpu_decoding(&plan).as_deref(),
            Some(
                "the tone mapper reads its Dolby Vision metadata, which Rockchip's decoder matches to frames by \
                 presentation times this file's packets may not have"
            )
        );

        // Nor what libplacebo reads the metadata of.
        let mut placebo = rockchip_dovi();
        placebo.caps.tonemappers = vec![Tonemapper::Libplacebo, Tonemapper::Zscale];
        let plan = Plan::build(&request(), &p5, &placebo, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().tonemap, Some(Tonemapper::Libplacebo));
        assert_eq!(
            cpu_decoding(&plan).as_deref(),
            Some("libplacebo reads its Dolby Vision metadata, from FFmpeg's decoder alone")
        );
    }

    #[test]
    fn rockchip_turns_a_turned_picture_on_rga() {
        let mut ff = rockchip(&["hevc", "hevc10"], &["hevc10"]);
        ff.caps.rga_turns = true;
        let phone = |rotation: i64| {
            let mut m = media(DynamicRange::Sdr, None);
            (m.streams[0].width, m.streams[0].height, m.streams[0].rotation) = (Some(1920), Some(1080), Some(rotation));
            m.streams[0].mirrored = Some(false);
            m
        };
        // A quarter turn either way, as FFmpeg would turn it: 1920×1080
        // frames shown 608×1080, RGA's size the frames' before they turn.
        for (rotation, transpose) in [(-90, "clock"), (270, "clock"), (90, "cclock")] {
            let plan = Plan::build(&request(), &phone(rotation), &ff, None).unwrap();
            let v = plan.video.as_ref().unwrap();
            assert_eq!(
                (v.pipeline, v.hw_decode.as_deref(), v.rga_turn.map(|t| t.transpose)),
                (Pipeline::Gpu(HwAccel::Rkmpp), Some("rkmpp"), Some(transpose)),
                "{rotation}"
            );
            assert_eq!(cpu_decoding(&plan), None);
            let args = args_string(&plan, 0, 2);
            assert!(args.contains("-display_rotation:0 0 -i file:"), "{args}");
            assert!(
                args.contains(&format!(
                    "[0:0]vpp_rkrga=w=1080:h=608:format=nv12:transpose={transpose},setsar=1/1[vout]"
                )),
                "{args}"
            );
        }
        // Upside down: the same size.
        let args = args_string(&Plan::build(&request(), &phone(180), &ff, None).unwrap(), 0, 2);
        assert!(
            args.contains("[0:0]vpp_rkrga=w=1920:h=1080:format=nv12:transpose=reversal,setsar=1/1[vout]"),
            "{args}"
        );

        // A software encoder standing in: turned by RGA into memory.
        let plan = Plan::build(&request(), &phone(-90), &ff, None).unwrap();
        let args = args_string_with(&plan, Some(&ff.caps.encoders[1]), 0, 2);
        assert!(args.contains("-display_rotation:0 0"), "{args}");
        assert!(
            args.contains("vpp_rkrga=w=1080:h=608:format=nv12:transpose=clock,setsar=1/1,hwdownload,format=nv12"),
            "{args}"
        );
        // The CPU decoding where Rockchip's decoder failed: FFmpeg turns
        // the frames in memory again.
        let args = args_string(&plan.without_rkmpp_decoding(), 0, 2);
        assert!(!args.contains("display_rotation") && !args.contains("rkrga"), "{args}");
        assert!(args.contains("scale=608:1080:flags=bicubic"), "{args}");
        let args = args_string(&plan.without_gpu_decoding(), 0, 2);
        assert!(!args.contains("display_rotation") && !args.contains("rkrga"), "{args}");

        // HDR tone mapped on the CPU, turned as RGA makes its P010.
        let mut hdr = ten_bit(phone(-90));
        hdr.streams[0].dynamic_range = Some(DynamicRange::Hdr10);
        let args = args_string(&Plan::build(&request(), &hdr, &ff, None).unwrap(), 0, 2);
        assert!(args.contains("vpp_rkrga=w=1080:h=608:format=p010le:transpose=clock,setsar=1/1,hwdownload"), "{args}");

        // Anamorphic pixels turn with the picture: 1920×1080 at 4:3, turned
        // a quarter, are 3:4, told at the output's size (608×1080), as
        // MPP's stream is.
        let mut wide = phone(-90);
        wide.streams[0].sample_aspect_ratio = Some("4:3".into());
        let plan = Plan::build(&request(), &wide, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().rkmpp_sample_aspect(), Some((3645, 4864)));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("transpose=clock,setsar=3645/4864[vout]"), "{args}");
        // Told whatever writes it into MPP's stream: x264 standing in where
        // FFmpeg has no filter for that.
        let mut unwritten = rockchip(&["hevc", "hevc10"], &["hevc10"]);
        unwritten.caps.rga_turns = true;
        (unwritten.caps.h264_metadata, unwritten.caps.hevc_metadata) = (false, false);
        let plan = Plan::build(&request(), &wide, &unwritten, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().rkmpp_sample_aspect(), None);
        let args = args_string_with(&plan, Some(&unwritten.caps.encoders[1]), 0, 2);
        assert!(args.contains("transpose=clock,setsar=3645/4864,hwdownload"), "{args}");

        // Where RGA's turning wasn't tested, or by a turn it doesn't make:
        // the CPU decodes, and FFmpeg turns the frames.
        let untested = rockchip(&["hevc", "hevc10"], &["hevc10"]);
        let plan = Plan::build(&request(), &phone(-90), &untested, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().hw_decode, None);
        assert!(!args_string(&plan, 0, 2).contains("display_rotation"));
        assert_eq!(
            cpu_decoding(&plan).as_deref(),
            Some("the picture is turned, and no start-up test showed RGA turning it")
        );
        let plan = Plan::build(&request(), &phone(45), &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().rga_turn, None);
        assert_eq!(cpu_decoding(&plan).as_deref(), Some("the picture is turned by 45 degrees, which RGA doesn't turn"));
        // Nor a picture whose display matrix mirrors it too, or isn't
        // known not to: FFmpeg follows the mirroring, RGA's turn doesn't.
        for (mirrored, why) in [
            (Some(true), "the picture is mirrored as well as turned, which RGA's turning doesn't follow"),
            (None, "the picture is turned, and its probe didn't say whether it is mirrored too"),
        ] {
            let mut selfie = phone(90);
            selfie.streams[0].mirrored = mirrored;
            let plan = Plan::build(&request(), &selfie, &ff, None).unwrap();
            assert_eq!(plan.video.as_ref().unwrap().hw_decode, None, "{mirrored:?}");
            assert!(!args_string(&plan, 0, 2).contains("display_rotation"));
            assert_eq!(cpu_decoding(&plan).as_deref(), Some(why));
        }

        // RGA's limits on the frames as they are decoded: 1920 wide and 60
        // high, shown 60 wide, is within them; 60 wide, shown 1920 wide, isn't.
        let mut req = request();
        req.video.as_mut().unwrap().max_height = None;
        let thin = |w: i64, h: i64| {
            let mut m = phone(90);
            (m.streams[0].width, m.streams[0].height) = (Some(w), Some(h));
            Plan::build(&req, &m, &ff, None).unwrap()
        };
        assert!(thin(1920, 60).decodes_on_rkmpp());
        assert_eq!(cpu_decoding(&thin(60, 1920)).as_deref(), Some("RGA takes no video under 68 pixels wide (60x1920)"));

        // libplacebo on a Vulkan device that decodes the video doesn't take
        // it: FFmpeg can't turn Vulkan's frames, and RGA isn't on that route.
        let mut vulkan = rockchip(&["hevc", "hevc10"], &["hevc10"]);
        vulkan.caps.rga_turns = true;
        vulkan.caps.tonemappers = vec![Tonemapper::Libplacebo, Tonemapper::Zscale];
        vulkan.caps.vulkan_decode = vec!["hevc10".into()];
        let mut hdr = ten_bit(phone(-90));
        hdr.streams[0].dynamic_range = Some(DynamicRange::Hdr10);
        let v = Plan::build(&request(), &hdr, &vulkan, None).unwrap().video.unwrap();
        assert_eq!(v.tonemap, Some(Tonemapper::Libplacebo));
        assert!(!matches!(v.pipeline, Pipeline::Vulkan { .. }), "{:?}", v.pipeline);
        // As it doesn't where nothing is turned.
        let mut flat = hdr.clone();
        flat.streams[0].rotation = None;
        let v = Plan::build(&request(), &flat, &vulkan, None).unwrap().video.unwrap();
        assert!(matches!(v.pipeline, Pipeline::Vulkan { .. }), "{:?}", v.pipeline);
    }

    /// Why the job says the CPU decodes for Rockchip's encoder, if it does.
    fn cpu_decoding(plan: &Plan) -> Option<String> {
        plan.warnings.iter().find_map(|w| w.strip_prefix(CPU_DECODING_WARNING)).map(str::to_owned)
    }

    #[test]
    fn rockchip_leaves_to_the_cpu_what_its_engines_cant_take() {
        let ff = rockchip(&["hevc", "h264"], &[]);
        // Where the job decodes, and why it says the CPU does.
        let decoded_by = |req: &JobRequest, media: &MediaInfo| {
            let plan = Plan::build(req, media, &ff, None).unwrap();
            let why = cpu_decoding(&plan);
            let v = plan.video.unwrap();
            ((v.pipeline, v.hw_decode), why)
        };
        let cpu = |why: &str| ((Pipeline::Software, None), Some(why.to_owned()));
        // RGA scales within 8 times: 4K made 240 lines is 9 times.
        let mut small = request();
        small.video.as_mut().unwrap().max_height = Some(240);
        assert_eq!(
            decoded_by(&small, &media(DynamicRange::Sdr, None)),
            cpu("RGA scales 8 times at most, not 3840x2160 to 426x240")
        );
        small.video.as_mut().unwrap().max_height = Some(270);
        let (on_chip, why) = decoded_by(&small, &media(DynamicRange::Sdr, None));
        assert_eq!((on_chip.0, why), (Pipeline::Gpu(HwAccel::Rkmpp), None));
        // RGA3 takes nothing narrower than 68 pixels.
        let mut tiny = media(DynamicRange::Sdr, None);
        (tiny.streams[0].width, tiny.streams[0].height) = (Some(64), Some(48));
        assert_eq!(decoded_by(&request(), &tiny), cpu("RGA takes no video under 68 pixels wide (64x48)"));
        // Interlaced video is deinterlaced on the CPU, from the CPU's frames.
        let mut interlaced = media(DynamicRange::Sdr, None);
        interlaced.streams[0].interlaced = Some(true);
        assert_eq!(decoded_by(&request(), &interlaced), cpu("the video is interlaced"));
        // A codec its tests didn't pass (VP9 here): the CPU, MPP encoding.
        let mut vp9 = media(DynamicRange::Sdr, None);
        vp9.streams[0].codec = "vp9".into();
        assert_eq!(decoded_by(&request(), &vp9), cpu("no start-up test showed Rockchip's decoder taking vp9"));
        // Hardware decoding off.
        let mut off = request();
        off.options.hardware_decoding = false;
        assert_eq!(decoded_by(&off, &media(DynamicRange::Sdr, None)), cpu("hardware decoding is off"));
        // Other encoders' jobs say nothing of it.
        let x264 = ffmpeg_with(vec![x264()], vec![]);
        assert_eq!(cpu_decoding(&Plan::build(&request(), &vp9, &x264, None).unwrap()), None);
        assert!(rga_fits((1920, 1080), (240, 135)) && !rga_fits((1920, 1080), (238, 134)));
    }

    #[test]
    fn rockchip_says_the_pixel_shape_its_encoder_leaves_out() {
        let ff = rockchip(&["mpeg2video"], &[]);
        // An anamorphic DVD: 720×480, its pixels 32:27 (16:9).
        let mut dvd = media(DynamicRange::Sdr, None);
        dvd.streams[0].codec = "mpeg2video".into();
        (dvd.streams[0].width, dvd.streams[0].height) = (Some(720), Some(480));
        dvd.streams[0].sample_aspect_ratio = Some("32:27".into());
        let plan = Plan::build(&request(), &dvd, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Gpu(HwAccel::Rkmpp));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-bsf:v h264_metadata=sample_aspect_ratio=32/27"), "{args}");
        // Made smaller (360 lines, 540 wide), the pixels keep their shape.
        let mut req = request();
        req.video.as_mut().unwrap().max_height = Some(360);
        let v = Plan::build(&req, &dvd, &ff, None).unwrap().video.unwrap();
        assert_eq!(((v.width, v.height), v.rkmpp_sample_aspect()), ((540, 360), Some((32, 27))));
        // HEVC out: hevc_metadata.
        req.video.as_mut().unwrap().codec = VideoCodec::Hevc;
        let mut hevc = rockchip(&["mpeg2video"], &[]);
        hevc.caps.encoders.insert(0, EncoderInfo { name: "hevc_rkmpp".into(), codec: VideoCodec::Hevc, ..rkmpp() });
        let args = args_string(&Plan::build(&req, &dvd, &hevc, None).unwrap(), 0, 2);
        assert!(args.contains("-c:v hevc_rkmpp") && args.contains("-profile:v main"), "{args}");
        assert!(args.contains("-bsf:v hevc_metadata=sample_aspect_ratio=32/27"), "{args}");
        // Encoders that write it themselves get no filter.
        let nvidia = ffmpeg_with(vec![nvenc(), x264()], vec![]);
        assert!(!args_string(&Plan::build(&request(), &dvd, &nvidia, None).unwrap(), 0, 2).contains("-bsf:v"));
        // Square pixels say nothing.
        assert!(
            !args_string(&Plan::build(&request(), &media(DynamicRange::Sdr, None), &ff, None).unwrap(), 0, 2)
                .contains("-bsf:v")
        );
        assert_eq!(sample_aspect_at(64 * 720 * 288, 45 * 576 * 360), Some((64, 45)));
        assert_eq!(sample_aspect_at(4, 4), None);
        // Too large for 16 bits: to a 10000th.
        assert_eq!(sample_aspect_at(100_003, 50_000), Some((20_001, 10_000)));
    }

    #[test]
    fn rockchip_decoding_that_failed_goes_to_the_cpu() {
        let ff = rockchip(&["hevc"], &[]);
        let plan = Plan::build(&request(), &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        assert!(plan.decodes_on_rkmpp() && !plan.decodes_on_quick_sync());
        let taken = plan.without_rkmpp_decoding();
        let v = taken.video.as_ref().unwrap();
        assert!(!taken.decodes_on_rkmpp());
        assert_eq!((v.pipeline, v.hw_decode.as_deref(), v.gpu_scale), (Pipeline::Software, None, None));
        let args = args_string(&taken, 0, 2);
        assert!(!args.contains("rkmpp=rk") && !args.contains("scale_rkrga"), "{args}");
        assert!(args.contains("scale=1920:1080:flags=bicubic,format=nv12[vout]"), "{args}");
        assert!(args.contains("-c:v h264_rkmpp"), "the encoder stays: {args}");
        // Other plans are left as they are.
        let nvidia = ffmpeg_with(vec![nvenc(), x264()], vec![]);
        let plan = Plan::build(&request(), &media(DynamicRange::Sdr, None), &nvidia, None).unwrap();
        assert!(!plan.decodes_on_rkmpp());
        assert_eq!(args_string(&plan.without_rkmpp_decoding(), 0, 2), args_string(&plan, 0, 2));
    }

    /// HDR tone mapped by zimg or OpenCL comes to memory: the GPU scales it
    /// in 10 bits first, and the tone mapping works at the output's size.
    #[test]
    fn hdr_tone_mapped_on_the_cpu_is_scaled_by_the_gpu_first() {
        let mut ff = ffmpeg_with(vec![nvenc(), x264()], vec![Tonemapper::Zscale]);
        ff.caps.gpu_pipelines = vec![transcoder_api::GpuPipeline {
            accel: HwAccel::Nvenc,
            codecs: vec!["hevc10".into()],
            ..Default::default()
        }];
        let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Hdr10, None)), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!(
            (v.pipeline, v.tonemap, v.gpu_scale),
            (Pipeline::Software, Some(Tonemapper::Zscale), Some(HwAccel::Nvenc))
        );
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-hwaccel cuda -hwaccel_output_format cuda -extra_hw_frames 8"), "{args}");
        assert!(
            args.contains(&format!(
                "[0:0]scale_cuda=w=1920:h=1080:format=p010le,hwdownload,format=p010le,setparams=color_trc=smpte2084\
                 :color_primaries=bt2020:colorspace=bt2020nc,{ZSCALE_TONEMAP},format=yuv420p[vout]"
            )),
            "{args}"
        );

        // VAAPI (Intel and AMD graphics on Linux): its scaler makes 8 bits
        // only here, so HDR for OpenCL's tone mapping comes to memory whole.
        let ff = intel(HwAccel::Vaapi, false);
        let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Hdr10, None)), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.tonemap, v.gpu_scale), (Some(Tonemapper::Opencl), None));
        let args = args_string(&plan, 0, 2);
        assert!(!args.contains("hwaccel_output_format") && !args.contains("scale_vaapi"), "{args}");
        assert!(args.contains("tonemap_opencl=") && args.contains("scale=1920:1080:flags=bicubic"), "{args}");
        // FFmpeg's own tonemap_opencl gets Hable; one that has BT.2390
        // (jellyfin's, Pley's) goes by the stream's metadata and gets BT.2390.
        assert!(args.contains("tonemap_opencl=tonemap=hable:desat=0:t=bt709"), "{args}");
        let mut patched = intel(HwAccel::Vaapi, false);
        patched.caps.opencl_bt2390 = true;
        let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Hdr10, None)), &patched, None).unwrap();
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("tonemap_opencl=tonemap=bt2390:tonemap_mode=max:desat=0:t=bt709"), "{args}");
        // It reads Dolby Vision's metadata: a full enhancement layer's base
        // layer alone (the default) is told to leave it unread.
        let mut fel = ten_bit(media(DynamicRange::DolbyVision, Some(7)));
        fel.streams[0].dv_bl_compat = Some(6);
        fel.streams[0].dv_el = Some(DolbyVisionLayer::Fel);
        let args = args_string(&Plan::build(&request(), &fel, &patched, None).unwrap(), 0, 2);
        assert!(args.contains("tonemap=bt2390:tonemap_mode=max:desat=0:apply_dovi=0:t=bt709"), "{args}");
        // SDR with burned-in subtitles: scaled by VAAPI, uploaded back for its encoder.
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(3), external_path: None });
        let plan = Plan::build(&req, &ten_bit(media(DynamicRange::Sdr, None)), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.gpu_scale), (Pipeline::Software, Some(HwAccel::Vaapi)));
        let args = args_string(&plan, 0, 2);
        assert!(
            args.contains("-vaapi_device /dev/dri/renderD128 -hwaccel vaapi -hwaccel_output_format vaapi"),
            "{args}"
        );
        assert!(args.contains("[0:0]scale_vaapi=w=1920:h=1080:format=nv12,hwdownload,format=nv12,setpts="), "{args}");
        assert!(args.contains("format=nv12,hwupload=derive_device=vaapi[vout]"), "{args}");

        // libplacebo scales as it tone maps: its frames are left alone.
        let mut ff = ffmpeg_with(vec![nvenc(), x264()], vec![Tonemapper::Libplacebo]);
        ff.caps.gpu_pipelines = vec![transcoder_api::GpuPipeline {
            accel: HwAccel::Nvenc,
            codecs: vec!["hevc10".into()],
            ..Default::default()
        }];
        let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Hdr10, None)), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.hw_decode.as_deref(), v.gpu_scale), (Pipeline::Software, Some("cuda"), None));
        assert!(!args_string(&plan, 0, 2).contains("hwaccel_output_format"));
    }

    /// What an Intel N100 (or any recent Intel graphics) passes at start-up:
    /// Quick Sync's encoders on Windows (`Qsv`) or VAAPI's on Linux, their
    /// zero-copy pipeline for the codecs they decode, and Vulkan's decoder
    /// with libplacebo on the GPU (unless `vulkan` is false: an older
    /// driver), OpenCL and zimg.
    fn intel(accel: HwAccel, vulkan: bool) -> Ffmpeg {
        let prefix = if accel == HwAccel::Qsv { "qsv" } else { "vaapi" };
        let hw = |codec: VideoCodec, main10: bool| EncoderInfo {
            name: format!("{}_{prefix}", if codec == VideoCodec::H264 { "h264" } else { "hevc" }),
            codec,
            hardware: true,
            accel,
            main10,
            low_power: false,
            max_sizes: Vec::new(),
            reorder_frames: None,
        };
        let mappers = [Tonemapper::Libplacebo, Tonemapper::Opencl, Tonemapper::Zscale];
        let mappers = mappers.into_iter().filter(|m| vulkan || *m != Tonemapper::Libplacebo).collect();
        let mut ff =
            ffmpeg_with(vec![hw(VideoCodec::H264, false), hw(VideoCodec::Hevc, true), x264(), x265()], mappers);
        ff.caps.hwaccels = ["d3d11va", "qsv", "vaapi", "vulkan"].map(String::from).to_vec();
        let codecs: Vec<String> = ["h264", "hevc", "hevc10"].map(String::from).to_vec();
        ff.caps.gpu_pipelines =
            vec![transcoder_api::GpuPipeline { accel, codecs: codecs.clone(), ..Default::default() }];
        if vulkan {
            ff.caps.vulkan_decode = codecs.clone();
        }
        if accel == HwAccel::Vaapi {
            // The tone mappers' frames reach VAAPI's encoder from devices made from its.
            ff.caps.vaapi_tonemappers = ff.caps.tonemappers.clone();
            if vulkan {
                ff.caps.vaapi_vulkan_decode = codecs;
            }
        }
        ff
    }

    #[test]
    fn intel_graphics_keep_sdr_on_the_gpu_and_tone_map_on_vulkan() {
        for accel in [HwAccel::Qsv, HwAccel::Vaapi] {
            let ff = intel(accel, true);
            let encoder = if accel == HwAccel::Qsv { "h264_qsv" } else { "h264_vaapi" };

            // SDR: decoded, scaled and encoded without leaving the GPU.
            let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Sdr, None)), &ff, None).unwrap();
            let v = plan.video.as_ref().unwrap();
            assert_eq!(v.pipeline, Pipeline::Gpu(accel));
            let args = args_string(&plan, 0, 2);
            let scaler = if accel == HwAccel::Qsv {
                "vpp_qsv=w=1920:h=1080:format=nv12"
            } else {
                "scale_vaapi=w=1920:h=1080:format=nv12"
            };
            assert!(args.contains(&format!("[0:0]{scaler}[vout]")), "{args}");
            assert!(args.contains(&format!("-c:v {encoder}")), "{args}");

            // HDR10 to SDR: decoded and tone mapped (and scaled) on Vulkan,
            // one download of the 1080p frame to the encoder.
            let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Hdr10, None)), &ff, None).unwrap();
            let v = plan.video.as_ref().unwrap();
            assert_eq!(
                (v.pipeline, v.tonemap),
                (Pipeline::Vulkan { encode_on_gpu: false }, Some(Tonemapper::Libplacebo))
            );
            let args = args_string(&plan, 0, 2);
            assert!(args.contains("libplacebo=w=1920:h=1080:format=nv12"), "{args}");
            assert!(args.contains("hwdownload,format=nv12"), "{args}");
            assert!(args.contains(&format!("-c:v {encoder}")), "{args}");
            if accel == HwAccel::Vaapi {
                // VAAPI's encoders take frames in VAAPI's memory only: the
                // filters' Vulkan device is made from VAAPI's, and the frames
                // are uploaded to that rather than to Vulkan's.
                assert!(
                    args.contains(
                        "-init_hw_device vaapi=va:/dev/dri/renderD128 -init_hw_device vulkan=vk@va -filter_hw_device vk \
                         -hwaccel vulkan -hwaccel_device vk"
                    ),
                    "{args}"
                );
                assert!(
                    args.contains("hwdownload,format=nv12,format=nv12,hwupload=derive_device=vaapi[vout]"),
                    "{args}"
                );
                assert!(!args.contains("-vaapi_device"), "{args}");
            } else {
                assert!(args.contains("-init_hw_device vulkan=vk -filter_hw_device vk"), "{args}");
                // Quick Sync's device on Linux, for its encoder, made from
                // VAAPI's on Intel's render node; nothing of VAAPI's else.
                let qsv = if QSV_ON_VAAPI { QSV_VAAPI_DEVICES } else { "" };
                assert!(args.contains(&format!("-y {qsv}")), "{args}");
                assert!(!args.replace(qsv, "").contains("vaapi"), "{args}");
            }

            // An older driver without Vulkan: hardware decoding, OpenCL's tone
            // mapping, then the encoder. Quick Sync decodes the frames
            // itself and scales them in 10 bits before they come to memory;
            // VAAPI's scaler makes 8 bits only.
            let ff = intel(accel, false);
            let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Hdr10, None)), &ff, None).unwrap();
            let v = plan.video.as_ref().unwrap();
            assert_eq!((v.pipeline, v.tonemap), (Pipeline::Software, Some(Tonemapper::Opencl)));
            let decoder = if accel == HwAccel::Qsv { "qsv" } else { "vaapi" };
            assert_eq!(v.hw_decode.as_deref(), Some(decoder));
            let args = args_string(&plan, 0, 2);
            assert!(args.contains(&format!("-hwaccel {decoder}")), "{args}");
            assert!(args.contains(&format!("-c:v {encoder}")), "{args}");
            if decoder == "qsv" {
                assert!(args.contains(QSV_DECODE_ARGS), "{args}");
                // On Linux on Intel's render node, the encoder too.
                assert_eq!(args.contains(QSV_VAAPI_DEVICES), QSV_ON_VAAPI, "{args}");
                assert!(args.contains("[0:0]vpp_qsv=w=1920:h=1080:format=p010le,hwdownload,format=p010le,"), "{args}");
                assert!(!args.contains("scale=1920:1080:flags=bicubic"), "scaled once, on the GPU: {args}");
            }
            if accel == HwAccel::Vaapi {
                // OpenCL's device made from VAAPI's (Intel's OpenCL), the
                // frames uploaded back to it.
                assert!(
                    args.contains(
                        "-init_hw_device vaapi=va:/dev/dri/renderD128 -init_hw_device opencl=ocl@va -filter_hw_device ocl"
                    ),
                    "{args}"
                );
                assert!(args.contains("format=nv12,hwupload=derive_device=vaapi[vout]"), "{args}");
            } else {
                assert!(args.contains("-init_hw_device opencl=ocl -filter_hw_device ocl"), "{args}");
            }
        }
    }

    /// Quick Sync where Vulkan doesn't decode the codec (some Windows
    /// computers' Intel drivers give 10-bit HEVC to neither Vulkan nor
    /// Direct3D 11): it decodes the HDR itself and scales it to the output's
    /// size in 10 bits, and libplacebo tone maps that.
    #[test]
    fn quick_sync_decodes_and_scales_what_libplacebo_tone_maps() {
        let mut ff = intel(HwAccel::Qsv, true);
        ff.caps.vulkan_decode = vec!["h264".into(), "hevc".into()];
        let m = ten_bit(media(DynamicRange::Hdr10, None));
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.tonemap), (Pipeline::Software, Some(Tonemapper::Libplacebo)));
        let args = args_string(&plan, 0, 2);
        assert_eq!((v.hw_decode.as_deref(), v.gpu_scale), (Some("qsv"), Some(HwAccel::Qsv)));
        assert!(args.contains(&format!("-init_hw_device vulkan=vk -filter_hw_device vk {QSV_DECODE_ARGS}")), "{args}");
        if QSV_ON_VAAPI {
            assert!(args.contains(&format!("{QSV_VAAPI_DEVICES} -init_hw_device vulkan=vk")), "{args}");
        }
        assert!(
            args.contains(
                "[0:0]vpp_qsv=w=1920:h=1080:format=p010le,hwdownload,format=p010le,libplacebo=w=1920:h=1080:format=nv12"
            ),
            "{args}"
        );
        // libplacebo reads 1080p, but Quick Sync decodes and scales the
        // 4K on the same GPU: the source's pixels count.
        let need = plan.tonemap_need(&m).unwrap();
        assert!((need - tonemap_need(3840 * 2160, 1920 * 1080, 24.0)).abs() < 1e-9, "{need}");
        // Frames Quick Sync scales stay on the GPU: the CPU never decodes
        // them instead (its frames would meet vpp_qsv in memory).
        assert!(!plan.decodes_on_shared_engine());

        // Dolby Vision and HDR10+ keep FFmpeg's own decoder, which reads
        // their metadata for libplacebo: profile 5's colors are in it.
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let mut hdr10plus = ten_bit(media(DynamicRange::Hdr10plus, None));
        hdr10plus.streams[0].hdr10plus = Some(true);
        for source in [&p5, &hdr10plus] {
            for req in [request(), hdr_request(transcoder_api::OutputRange::Hdr10)] {
                let plan = Plan::build(&req, source, &ff, None).unwrap();
                let v = plan.video.as_ref().unwrap();
                if v.tonemap != Some(Tonemapper::Libplacebo) {
                    continue; // HDR10+ kept as it is: nothing for libplacebo to read
                }
                let decoder = if cfg!(windows) { "d3d11va" } else { "vaapi" };
                assert_eq!(
                    (v.pipeline, v.hw_decode.as_deref(), v.gpu_scale),
                    (Pipeline::Software, Some(decoder), None)
                );
                let args = args_string(&plan, 0, 2);
                assert!(!args.contains("-hwaccel qsv") && !args.contains("vpp_qsv"), "{args}");
            }
        }
        // Nor profile 5 that OpenCL tone maps by its metadata (BT.2390,
        // Pley's FFmpeg) where there's no Vulkan.
        let mut ff = intel(HwAccel::Qsv, false);
        ff.caps.opencl_bt2390 = true;
        let plan = Plan::build(&request(), &p5, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!(v.tonemap, Some(Tonemapper::Opencl));
        assert_ne!(v.hw_decode.as_deref(), Some("qsv"));
        let args = args_string(&plan, 0, 2);
        assert!(!args.contains("-hwaccel qsv") && !args.contains("vpp_qsv"), "{args}");
        // HDR10+ is HDR10 to OpenCL: Quick Sync decodes and scales it.
        let plan = Plan::build(&request(), &hdr10plus, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!(
            (v.tonemap, v.hw_decode.as_deref(), v.gpu_scale),
            (Some(Tonemapper::Opencl), Some("qsv"), Some(HwAccel::Qsv))
        );
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-hwaccel qsv") && args.contains("vpp_qsv"), "{args}");
        assert!(!args.contains("apply_dovi=0"), "{args}");
    }

    /// Picture subtitles are burned in on the CPU. Quick Sync decodes and
    /// scales the video first where its size changes; 8-bit video kept at
    /// its size comes from Direct3D 11's decoder (VAAPI's on Linux), whose
    /// copy to memory costs the CPU less.
    #[test]
    fn quick_sync_scales_video_before_subtitles_are_burned_in() {
        let ff = intel(HwAccel::Qsv, true);
        let mut m = media(DynamicRange::Sdr, None);
        (m.streams[0].codec, m.streams[0].width, m.streams[0].height) = ("h264".into(), Some(1920), Some(1080));
        let burn = |max_height| {
            let mut req = request();
            req.video.as_mut().unwrap().max_height = Some(max_height);
            req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
            Plan::build(&req, &m, &ff, None).unwrap()
        };
        let plan = burn(720);
        let v = plan.video.as_ref().unwrap();
        let args = args_string(&plan, 0, 2);
        assert_eq!((v.pipeline, v.hw_decode.as_deref()), (Pipeline::Software, Some("qsv")));
        assert!(args.contains(QSV_DECODE_ARGS), "{args}");
        assert!(args.contains("[0:0]vpp_qsv=w=1280:h=720:format=nv12,hwdownload,format=nv12[base]"), "{args}");
        let plan = burn(1080);
        let v = plan.video.as_ref().unwrap();
        let decoder = if cfg!(windows) { "d3d11va" } else { "vaapi" };
        assert_eq!((v.pipeline, v.hw_decode.as_deref(), v.gpu_scale), (Pipeline::Software, Some(decoder), None));
    }

    /// Quick Sync lays picture subtitles on 8-bit SDR itself where its
    /// start-up test passed, on its device made from Direct3D 11's (VAAPI's
    /// on Linux): at the source's size, then scaled; on the CPU for x264
    /// standing in.
    #[test]
    fn quick_sync_lays_picture_subtitles_on_without_leaving_the_gpu() {
        let mut ff = intel(HwAccel::Qsv, true);
        ff.caps.qsv_overlay = true;
        let mut m = media(DynamicRange::Sdr, None);
        (m.streams[0].codec, m.streams[0].width, m.streams[0].height) = ("h264".into(), Some(1920), Some(1080));
        let burn = |max_height| {
            let mut req = request();
            req.video.as_mut().unwrap().max_height = Some(max_height);
            req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
            Plan::build(&req, &m, &ff, None).unwrap()
        };
        let plan = burn(720);
        let v = plan.video.as_ref().unwrap();
        assert_eq!(v.pipeline, Pipeline::Gpu(HwAccel::Qsv));
        let args = args_string(&plan, 0, 2);
        let devices = if QSV_ON_VAAPI {
            QSV_VAAPI_DEVICES
        } else {
            "-init_hw_device d3d11va=dx:,vendor_id=0x8086 -init_hw_device qsv=qs@dx"
        };
        let decode = "-filter_hw_device qs -hwaccel qsv -hwaccel_device qs -hwaccel_output_format qsv";
        assert!(args.contains(&format!("{devices} {decode}")), "{args}");
        assert!(
            args.contains(
                "[0:2]scale=1920:-1,crop=iw:'min(ih,1080)':0:'ih-oh',format=bgra,hwupload=extra_hw_frames=16[subs];\
                 [0:0][subs]overlay_qsv=x=(main_w-overlay_w)/2:y=main_h-overlay_h:eof_action=repeat:repeatlast=1,\
                 vpp_qsv=w=1280:h=720:format=nv12[vout]"
            ),
            "{args}"
        );
        // Kept at its size: no scaler after.
        let args = args_string(&burn(1080), 0, 2);
        assert!(args.contains("eof_action=repeat:repeatlast=1[vout]"), "{args}");
        // A film cropped to 2.40:1: a 16:9 canvas is cut to its 800 lines,
        // from the bottom, where Quick Sync can place it.
        let mut cropped = m.clone();
        cropped.streams[0].height = Some(800);
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        let args = args_string(&Plan::build(&req, &cropped, &ff, None).unwrap(), 0, 2);
        assert!(args.contains("[0:2]scale=1920:-1,crop=iw:'min(ih,800)':0:'ih-oh',format=bgra"), "{args}");

        // x264 standing in: scaled by Quick Sync, laid on in memory.
        let x264 = x264();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&x264),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let args = args.join(" ");
        assert!(!args.contains("overlay_qsv"), "{args}");
        assert!(args.contains("[0:0]vpp_qsv=w=1280:h=720:format=nv12,hwdownload,format=nv12[base]"), "{args}");

        // Without the start-up test passed, as before.
        ff.caps.qsv_overlay = false;
        let mut req = request();
        req.video.as_mut().unwrap().max_height = Some(720);
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        let plan = Plan::build(&req, &m, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Software);
    }

    /// Where the GPU falls behind, Quick Sync's scaler tone maps HDR10 that
    /// it decodes and scales, in libplacebo's place: on the GPU into its own
    /// encoder, to memory for x264 standing in or for burned-in subtitles.
    #[test]
    fn quick_sync_tone_maps_hdr10_in_libplacebos_place() {
        let mut ff = intel(HwAccel::Qsv, true);
        // Vulkan doesn't decode 10-bit HEVC (Iris Xe's driver doesn't).
        ff.caps.vulkan_decode = vec!["h264".into(), "hevc".into()];
        let mut m = ten_bit(media(DynamicRange::Hdr10, None));
        m.streams[0].hdr10_metadata = Some(true);
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        assert!(!plan.quick_sync_could_tonemap(&m, false));
        ff.caps.qsv_tonemap = true;
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        assert!(plan.quick_sync_could_tonemap(&m, true));
        let share = Share {
            quality: TonemapQuality::Fast,
            cpu_decode: false,
            quick_sync: true,
            base_layer: false,
            opencl: false,
        };
        let intel = plan.with_share(share);
        let v = intel.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.tonemap), (Pipeline::Gpu(HwAccel::Qsv), Some(Tonemapper::QuickSync)));
        let args = args_string(&intel, 0, 2);
        assert!(args.contains(QSV_DECODE_ARGS), "{args}");
        assert!(!args.contains("vulkan") && !args.contains("libplacebo"), "{args}");
        // The test media is untagged: tagged first, Quick Sync leaving
        // unknown colors as they are.
        let mapped = qsv_tonemap(1920, 1080);
        assert!(
            args.contains(&format!(
                "[0:0]setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc,{mapped}[vout]"
            )),
            "{args}"
        );
        if QSV_ON_VAAPI {
            // VAAPI's curve, the frames mapped to its device and back.
            assert!(
                mapped.ends_with(
                    "procamp=1:brightness=16,hwmap=derive_device=vaapi,format=vaapi,\
                     tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709,hwmap=derive_device=qsv,format=qsv"
                ),
                "{mapped}"
            );
            assert!(args.contains(&format!("{QSV_VAAPI_DEVICES} -filter_hw_device qs {QSV_DECODE_ARGS}")), "{args}");
        } else {
            assert!(
                mapped.ends_with(
                    "procamp=1:brightness=16,vpp_qsv=tonemap=1:format=nv12,\
                     setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709"
                ),
                "{mapped}"
            );
        }
        let shown = intel.video_plan(&m, None).unwrap();
        assert_eq!((shown.tonemap, shown.tonemap_quality), (Some(Tonemapper::QuickSync), None));
        assert_eq!(shown.pipeline.as_deref(), Some("gpu"));
        let json = serde_json::to_string(&shown).unwrap();
        assert!(json.contains(r#""tonemap":"vpp_qsv""#), "{json}");

        // x264 standing in: the tone mapped frames come to memory.
        let x264 = x264();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&x264),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let args: Vec<String> =
            intel.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let args = args.join(" ");
        assert!(args.contains(QSV_DECODE_ARGS), "{args}");
        assert!(args.contains(&format!("{mapped},hwdownload,format=nv12,format=yuv420p[vout]")), "{args}");

        // Subtitles burned in over the tone mapped frame, in memory.
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        let burned = Plan::build(&req, &m, &ff, None).unwrap();
        assert!(burned.quick_sync_could_tonemap(&m, true));
        let burned = burned.with_share(share);
        assert_eq!(burned.video.as_ref().unwrap().pipeline, Pipeline::Software);
        let args = args_string(&burned, 0, 2);
        assert!(args.contains(&format!("{mapped},hwdownload,format=nv12[base]")), "{args}");

        // Not HDR kept, nor HLG: libplacebo's, as planned.
        let kept = Plan::build(&hdr_request(transcoder_api::OutputRange::Hdr10), &m, &ff, None).unwrap();
        assert!(!kept.quick_sync_could_tonemap(&m, true));
        let hlg = ten_bit(media(DynamicRange::Hlg, None));
        let plan = Plan::build(&request(), &hlg, &ff, None).unwrap();
        assert!(!plan.quick_sync_could_tonemap(&hlg, true));

        // Nor libplacebo asked for.
        let mut req = request();
        req.options.tonemap = TonemapMode::Libplacebo;
        assert!(!Plan::build(&req, &m, &ff, None).unwrap().quick_sync_could_tonemap(&m, true));

        // Tagged HDR10 goes to Quick Sync as it is.
        let mut tagged = m.clone();
        tagged.streams[0].color_transfer = Some("smpte2084".into());
        tagged.streams[0].color_primaries = Some("bt2020".into());
        tagged.streams[0].color_space = Some("bt2020nc".into());
        let args = args_string(&Plan::build(&request(), &tagged, &ff, None).unwrap().with_share(share), 0, 2);
        assert!(args.contains("[0:0]vpp_qsv=w=1920:h=1080:format=p010le,vpp_qsv=procamp="), "{args}");

        // Video without HDR10's static metadata, or not known to carry it:
        // Quick Sync's scaler would pass its picture through, untouched.
        for metadata in [Some(false), None] {
            let mut bare = m.clone();
            bare.streams[0].hdr10_metadata = metadata;
            let plan = Plan::build(&request(), &bare, &ff, None).unwrap();
            assert!(!plan.quick_sync_could_tonemap(&bare, true), "{metadata:?}");
        }
    }

    /// An fMP4 job keeps the init segment its first process wrote: where
    /// Quick Sync's encoder would code frames from its scaler at another
    /// size than from memory (720 lines are 736 from the scaler, 720 from
    /// memory), a job moved to Quick Sync's tone mapping still feeds it from
    /// memory, as libplacebo's processes do.
    #[test]
    fn an_fmp4_job_moved_to_quick_sync_keeps_its_init_segment() {
        assert!(qsv_codes_alike(VideoCodec::H264, 1920, 1080));
        assert!(!qsv_codes_alike(VideoCodec::H264, 1280, 720));
        assert!(!qsv_codes_alike(VideoCodec::H264, 3840, 2160));
        assert!(qsv_codes_alike(VideoCodec::Hevc, 1280, 720), "HEVC's height is rounded to 32 either way");
        assert!(!qsv_codes_alike(VideoCodec::Hevc, 720, 404), "720 is 720 or 736 wide");

        let mut ff = intel(HwAccel::Qsv, true);
        ff.caps.vulkan_decode = vec!["h264".into(), "hevc".into()];
        ff.caps.qsv_tonemap = true;
        let mut m = ten_bit(media(DynamicRange::Hdr10, None));
        m.streams[0].hdr10_metadata = Some(true);
        let share = Share {
            quality: TonemapQuality::Fast,
            cpu_decode: false,
            quick_sync: true,
            base_layer: false,
            opencl: false,
        };
        let moved = |height: u32, format: SegmentFormat| {
            let mut req = request();
            req.video.as_mut().unwrap().max_height = Some(height);
            req.segment_format = format;
            let plan = Plan::build(&req, &m, &ff, None).unwrap();
            assert!(plan.quick_sync_could_tonemap(&m, true));
            plan.with_share(share)
        };
        // 720p in fMP4: tone mapped by Quick Sync, then to memory.
        let plan = moved(720, SegmentFormat::Fmp4);
        assert_eq!(plan.segment_format, SegmentFormat::Fmp4);
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.tonemap), (Pipeline::Software, Some(Tonemapper::QuickSync)));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains(&format!("{},hwdownload,format=nv12", qsv_tonemap(1280, 720))), "{args}");
        // 1080p in fMP4, and 720p in transport stream segments, which have
        // no init segment: on the GPU all the way.
        for plan in [moved(1080, SegmentFormat::Fmp4), moved(720, SegmentFormat::Ts)] {
            assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Gpu(HwAccel::Qsv));
        }
    }

    /// Dolby Vision profile 7 with a full enhancement layer is made from its
    /// HDR10 base layer alone: FFmpeg as released doesn't read the layer,
    /// and the metadata's brightness is of
    /// the picture with it. As HDR10, Quick Sync decodes it, and libplacebo
    /// is told to leave the metadata unread whichever decoder brings the
    /// frames.
    #[test]
    fn profile_7s_full_enhancement_layer_is_made_from_its_base_layer() {
        let mut ff = intel(HwAccel::Qsv, true);
        ff.caps.vulkan_decode = vec!["h264".into(), "hevc".into()];
        ff.caps.qsv_tonemap = true;
        let p7 = |layer: Option<DolbyVisionLayer>| {
            let mut m = ten_bit(media(DynamicRange::DolbyVision, Some(7)));
            m.streams[0].dv_bl_compat = Some(6);
            m.streams[0].dv_el = layer;
            m.streams[0].hdr10_metadata = Some(true);
            m
        };
        let fel = p7(Some(DolbyVisionLayer::Fel));
        let own_decoder = if cfg!(windows) { "d3d11va" } else { "vaapi" };

        // Planned as HDR10 is.
        let plan = Plan::build(&request(), &fel, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert!(v.base_layer_only && !v.qsv_base_layer);
        assert_eq!(
            (v.tonemap, v.hw_decode.as_deref(), v.gpu_scale),
            (Some(Tonemapper::Libplacebo), Some("qsv"), Some(HwAccel::Qsv))
        );
        let args = args_string(&plan, 0, 2);
        assert!(args.contains(QSV_DECODE_ARGS), "{args}");
        assert!(args.contains("tonemapping=bt.2390:peak_detect=0:apply_dolbyvision=0"), "{args}");
        // And tone mapped by Quick Sync where the GPU falls behind.
        assert!(plan.quick_sync_could_tonemap(&fel, true));

        // A minimal layer's metadata matches its base layer, and a layer
        // not known isn't taken for a full one: read.
        // Profile 8.1 has no layer.
        let p81 = ten_bit(media(DynamicRange::DolbyVision, Some(8)));
        for other in [p7(Some(DolbyVisionLayer::Mel)), p7(None), p81] {
            let plan = Plan::build(&request(), &other, &ff, None).unwrap();
            let v = plan.video.as_ref().unwrap();
            assert!(!v.base_layer_only);
            assert_eq!((v.hw_decode.as_deref(), v.gpu_scale), (Some(own_decoder), None));
            assert!(!args_string(&plan, 0, 2).contains("apply_dolbyvision"));
        }

        // HDR10+ in the base layer is the base layer's own: FFmpeg's decoder
        // reads it for libplacebo, the Dolby Vision metadata still unread.
        let mut hybrid = fel.clone();
        hybrid.streams[0].hdr10plus = Some(true);
        let plan = Plan::build(&request(), &hybrid, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert!(v.base_layer_only);
        assert_eq!((v.hw_decode.as_deref(), v.gpu_scale), (Some(own_decoder), None));
        assert!(args_string(&plan, 0, 2).contains("peak_detect=0:apply_dolbyvision=0"));

        // On other GPUs, whose decoders read the metadata, and on the CPU:
        // libplacebo leaves it unread all the same.
        let nvidia = ffmpeg_with(vec![nvenc(), x264()], vec![Tonemapper::Libplacebo, Tonemapper::Zscale]);
        let software = ffmpeg_with(vec![x264()], vec![Tonemapper::Libplacebo, Tonemapper::Zscale]);
        for ff in [&nvidia, &software] {
            let plan = Plan::build(&request(), &fel, ff, None).unwrap();
            assert!(args_string(&plan, 0, 2).contains("peak_detect=0:apply_dolbyvision=0"));
        }

        // HDR kept is the base layer already: nothing for libplacebo to read.
        let kept = Plan::build(&hdr_request(transcoder_api::OutputRange::Hdr10), &fel, &ff, None).unwrap();
        assert_eq!(kept.video.as_ref().unwrap().tonemap, None);
    }

    /// Dolby Vision over an HDR10 base layer and HDR10+ keep FFmpeg's own
    /// decoder for libplacebo, which reads their metadata. Where the
    /// computer falls behind, Quick Sync decodes, scales and tone maps the
    /// base layer instead, without the frames leaving the GPU.
    #[test]
    fn quick_sync_takes_over_the_hdr10_base_layer_of_dolby_vision_and_hdr10plus() {
        let mut ff = intel(HwAccel::Qsv, true);
        ff.caps.vulkan_decode = vec!["h264".into(), "hevc".into()];
        ff.caps.qsv_tonemap = true;
        let with_metadata = |mut m: MediaInfo| {
            m.streams[0].hdr10_metadata = Some(true);
            m
        };
        let p81 = with_metadata(ten_bit(media(DynamicRange::DolbyVision, Some(8))));
        let mut p7 = with_metadata(ten_bit(media(DynamicRange::DolbyVision, Some(7))));
        p7.streams[0].dv_bl_compat = Some(6);
        let mut plus = with_metadata(ten_bit(media(DynamicRange::Hdr10plus, None)));
        plus.streams[0].hdr10plus = Some(true);
        let share = Share {
            quality: TonemapQuality::Fast,
            cpu_decode: false,
            quick_sync: true,
            base_layer: false,
            opencl: false,
        };
        for source in [&p81, &p7, &plus] {
            let plan = Plan::build(&request(), source, &ff, None).unwrap();
            let v = plan.video.as_ref().unwrap();
            // As planned: FFmpeg's decoder, libplacebo reading the metadata.
            let decoder = if cfg!(windows) { "d3d11va" } else { "vaapi" };
            assert_eq!(
                (v.tonemap, v.hw_decode.as_deref(), v.gpu_scale),
                (Some(Tonemapper::Libplacebo), Some(decoder), None)
            );
            assert!(v.qsv_base_layer && plan.quick_sync_would_decode());
            assert!(plan.quick_sync_could_tonemap(source, true));
            let intel = plan.with_share(share);
            let v = intel.video.as_ref().unwrap();
            assert_eq!((v.pipeline, v.tonemap), (Pipeline::Gpu(HwAccel::Qsv), Some(Tonemapper::QuickSync)));
            assert_eq!((v.hw_decode.as_deref(), v.gpu_scale), (Some("qsv"), Some(HwAccel::Qsv)));
            let args = args_string(&intel, 0, 2);
            assert!(args.contains(QSV_DECODE_ARGS), "{args}");
            assert!(args.contains(&qsv_tonemap(1920, 1080)), "{args}");
            assert!(!args.contains("libplacebo") && !args.contains("d3d11va"), "{args}");
            assert_eq!(intel.video_plan(source, None).unwrap().decoder.as_deref(), Some("qsv"));

            // Where FFmpeg's decoder failed on the GPU, Quick Sync decodes
            // and scales the base layer for libplacebo, as it does HDR10:
            // the CPU doesn't decode in its place.
            let taken = plan.with_share(Share { quick_sync: false, base_layer: true, ..share });
            let v = taken.video.as_ref().unwrap();
            assert_eq!((v.pipeline, v.tonemap), (Pipeline::Software, Some(Tonemapper::Libplacebo)));
            assert_eq!((v.hw_decode.as_deref(), v.gpu_scale), (Some("qsv"), Some(HwAccel::Qsv)));
            let args = args_string(&taken, 0, 2);
            assert!(args.contains(QSV_DECODE_ARGS) && !args.contains("d3d11va"), "{args}");
            assert!(
                args.contains("vpp_qsv=w=1920:h=1080:format=p010le,hwdownload,format=p010le,libplacebo=w=1920:h=1080"),
                "{args}"
            );
        }
        // Profile 5 has no HDR10 under its metadata, and a base layer
        // without HDR10's static metadata nothing for Quick Sync to tone
        // map by.
        let p5 = with_metadata(ten_bit(media(DynamicRange::DolbyVision, Some(5))));
        let plan = Plan::build(&request(), &p5, &ff, None).unwrap();
        assert!(!plan.quick_sync_would_decode() && !plan.quick_sync_could_tonemap(&p5, true));
        let mut bare = p81.clone();
        bare.streams[0].hdr10_metadata = Some(false);
        assert!(!Plan::build(&request(), &bare, &ff, None).unwrap().quick_sync_could_tonemap(&bare, true));
        // Nor where Vulkan decodes it straight into libplacebo's memory,
        // its metadata with it: nothing there for Quick Sync to relieve.
        let mut vulkan = intel(HwAccel::Qsv, true);
        vulkan.caps.qsv_tonemap = true;
        let plan = Plan::build(&request(), &p81, &vulkan, None).unwrap();
        assert!(matches!(plan.video.as_ref().unwrap().pipeline, Pipeline::Vulkan { .. }));
        assert!(!plan.quick_sync_would_decode() && !plan.quick_sync_could_tonemap(&p81, true));
        // Nor with hardware decoding off, or libplacebo asked for.
        let mut req = request();
        req.options.hardware_decoding = false;
        assert!(!Plan::build(&req, &p81, &ff, None).unwrap().quick_sync_would_decode());
        let mut req = request();
        req.options.tonemap = TonemapMode::Libplacebo;
        assert!(!Plan::build(&req, &p81, &ff, None).unwrap().quick_sync_could_tonemap(&p81, true));
    }

    /// Dolby Vision keeps FFmpeg's own decoder for libplacebo, which reads
    /// its metadata. Where the computer falls behind and FFmpeg can
    /// (`qsv_opencl_dovi`), OpenCL tone maps it by that metadata instead,
    /// without the frames leaving the GPU: profile 5 too, which has no base
    /// layer for Quick Sync to tone map.
    #[test]
    fn opencl_tone_maps_dolby_vision_by_its_metadata_where_libplacebo_cant_keep_up() {
        let mut ff = intel(HwAccel::Qsv, true);
        ff.caps.vulkan_decode = vec!["h264".into(), "hevc".into()];
        ff.caps.qsv_tonemap = true;
        ff.caps.opencl_bt2390 = true;
        let with_metadata = |mut m: MediaInfo| {
            m.streams[0].hdr10_metadata = Some(true);
            m
        };
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let p81 = with_metadata(ten_bit(media(DynamicRange::DolbyVision, Some(8))));
        let mut p7 = with_metadata(ten_bit(media(DynamicRange::DolbyVision, Some(7))));
        p7.streams[0].dv_bl_compat = Some(6);
        p7.streams[0].dv_el = Some(DolbyVisionLayer::Mel);
        let share = Share {
            quality: TonemapQuality::Fast,
            cpu_decode: false,
            quick_sync: false,
            base_layer: false,
            opencl: true,
        };

        // Not with an FFmpeg that failed its start-up test: the share
        // changes nothing but libplacebo's quality.
        let plan = Plan::build(&request(), &p81, &ff, None).unwrap();
        assert!(!plan.opencl_could_tonemap());
        assert_eq!(plan.with_share(share).video.as_ref().unwrap().tonemap, Some(Tonemapper::Libplacebo));

        ff.caps.qsv_opencl_dovi = true;
        // Only from FFmpeg's decoder on Direct3D 11, which is Windows'.
        if !cfg!(windows) {
            assert!(!Plan::build(&request(), &p81, &ff, None).unwrap().opencl_could_tonemap());
            return;
        }
        let devices = "-init_hw_device d3d11va=dx:,vendor_id=0x8086 -init_hw_device qsv=qs@dx \
                       -init_hw_device opencl=ocl@dx -filter_hw_device qs -hwaccel d3d11va -hwaccel_device dx \
                       -hwaccel_output_format d3d11";
        let mapped = "hwmap=derive_device=qsv,vpp_qsv=w=1920:h=1080:format=p010le:passthrough=0,\
                      hwmap=derive_device=opencl:mode=read,tonemap_opencl=tonemap=bt2390:tonemap_mode=max:desat=0:\
                      t=bt709:m=bt709:p=bt709:r=tv:format=nv12";
        for source in [&p5, &p81, &p7] {
            let plan = Plan::build(&request(), source, &ff, None).unwrap();
            // As planned: FFmpeg's decoder, libplacebo reading the metadata.
            let v = plan.video.as_ref().unwrap();
            assert_eq!(
                (v.pipeline, v.tonemap, v.hw_decode.as_deref(), v.gpu_scale),
                (Pipeline::Software, Some(Tonemapper::Libplacebo), Some("d3d11va"), None)
            );
            assert!(plan.opencl_could_tonemap());
            let moved = plan.with_share(share);
            let v = moved.video.as_ref().unwrap();
            assert_eq!(
                (v.pipeline, v.tonemap, v.hw_decode.as_deref(), v.gpu_scale),
                (Pipeline::Gpu(HwAccel::Qsv), Some(Tonemapper::Opencl), Some("d3d11va"), None)
            );
            let args = args_string(&moved, 0, 2);
            assert!(args.contains(&format!("-y {devices} ")), "{args}");
            // The test media is untagged, as profile 5 is: tagged first.
            assert!(
                args.contains(&format!(
                    "[0:0]setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc,{mapped},\
                     hwmap=derive_device=qsv:mode=write:reverse=1,format=qsv[vout] -map [vout] -c:v h264_qsv"
                )),
                "{args}"
            );
            for other in ["vulkan", "libplacebo", "hwdownload", "hwupload", "-hwaccel qsv"] {
                assert!(!args.contains(other), "{other}: {args}");
            }
            let shown = moved.video_plan(source, None).unwrap();
            assert_eq!((shown.tonemap, shown.tonemap_quality), (Some(Tonemapper::Opencl), None));
            assert_eq!((shown.decoder.as_deref(), shown.pipeline.as_deref()), (Some("d3d11va"), Some("gpu")));
            // Without the share, and with Quick Sync's: as before.
            let kept = plan.with_share(Share { opencl: false, ..share });
            assert_eq!(kept.video.as_ref().unwrap().tonemap, Some(Tonemapper::Libplacebo));
        }

        // x264 standing in: tone mapped the same, then copied to memory.
        let plan = Plan::build(&request(), &p5, &ff, None).unwrap();
        let x264 = x264();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&x264),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let moved = plan.with_share(share);
        let args: Vec<String> =
            moved.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let args = args.join(" ");
        assert!(args.contains(devices), "{args}");
        assert!(args.contains(&format!("{mapped},hwdownload,format=nv12,format=yuv420p[vout]")), "{args}");
        assert!(!args.contains("reverse=1"), "{args}");
        assert_eq!(moved.video_plan(&p5, Some(&x264)).unwrap().pipeline.as_deref(), Some("hybrid"));

        // Subtitles burned in over the tone mapped frame, in memory.
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        let burned = Plan::build(&req, &p5, &ff, None).unwrap();
        assert!(burned.opencl_could_tonemap());
        let burned = burned.with_share(share);
        assert_eq!(burned.video.as_ref().unwrap().pipeline, Pipeline::Software);
        let args = args_string(&burned, 0, 2);
        assert!(args.contains(devices), "{args}");
        assert!(args.contains(&format!("{mapped},hwdownload,format=nv12[base]")), "{args}");

        // Tagged video goes to Quick Sync's scaler as it is.
        let mut tagged = p81.clone();
        tagged.streams[0].color_transfer = Some("smpte2084".into());
        tagged.streams[0].color_primaries = Some("bt2020".into());
        tagged.streams[0].color_space = Some("bt2020nc".into());
        let args = args_string(&Plan::build(&request(), &tagged, &ff, None).unwrap().with_share(share), 0, 2);
        assert!(args.contains("[0:0]hwmap=derive_device=qsv,vpp_qsv=w=1920:h=1080"), "{args}");

        // libplacebo's alone: where it is asked for, HDR kept, and the video
        // Vulkan decodes straight into its memory.
        let could = |req: &JobRequest, m: &MediaInfo, ff: &Ffmpeg| {
            let plan = Plan::build(req, m, ff, None).unwrap();
            assert_ne!(plan.with_share(share).video.as_ref().unwrap().tonemap, Some(Tonemapper::Opencl));
            plan.opencl_could_tonemap()
        };
        let mut req = request();
        req.options.tonemap = TonemapMode::Libplacebo;
        assert!(!could(&req, &p81, &ff));
        assert!(!could(&hdr_request(transcoder_api::OutputRange::Hdr10), &p5, &ff));
        let mut vulkan = intel(HwAccel::Qsv, true);
        vulkan.caps.qsv_opencl_dovi = true;
        assert!(!could(&request(), &p81, &vulkan));
        // Nor with hardware decoding off, or a software encoder asked for:
        // the frames are FFmpeg's decoder's on the GPU, for Quick Sync's.
        let mut req = request();
        req.options.hardware_decoding = false;
        assert!(!could(&req, &p81, &ff));
        let mut req = request();
        req.options.hwaccel = HwAccel::None;
        assert!(!could(&req, &p81, &ff));
        // Nor Dolby Vision over HLG (profile 8.4) or in AV1 (profile 10).
        // HDR10 and HDR10+ go there by HDR10's metadata (see
        // `opencl_tone_maps_hdr10_where_libplacebo_cant_keep_up`).
        let mut p84 = p81.clone();
        p84.streams[0].dv_bl_compat = Some(4);
        let mut p10 = with_metadata(ten_bit(media(DynamicRange::DolbyVision, Some(10))));
        p10.streams[0].codec = "av1".into();
        for other in [&p84, &p10] {
            assert!(!could(&request(), other, &ff));
        }

        // Profile 7 with a full enhancement layer is its HDR10 base layer:
        // Quick Sync's, as HDR10 is.
        let mut fel = p7.clone();
        fel.streams[0].dv_el = Some(DolbyVisionLayer::Fel);
        let plan = Plan::build(&request(), &fel, &ff, None).unwrap();
        assert!(!plan.opencl_could_tonemap() && plan.quick_sync_could_tonemap(&fel, true));
    }

    /// HDR10 goes to OpenCL on Dolby Vision's route from the start, and
    /// HDR10+ where libplacebo can't keep up (`qsv_opencl_dovi`), by HDR10's
    /// static metadata and BT.2390 on ICtCp's intensity, before Quick Sync's
    /// own tone mapping: from FFmpeg's decoder on Direct3D 11 in place of
    /// Quick Sync's, the frames never leaving the GPU. HDR10 that says
    /// nothing of its brightness is tone mapped from 1000 cd/m², as
    /// libplacebo does it. Not HLG, nor where libplacebo is asked for.
    #[test]
    fn opencl_tone_maps_hdr10_where_libplacebo_cant_keep_up() {
        let mut ff = intel(HwAccel::Qsv, true);
        ff.caps.vulkan_decode = vec!["h264".into(), "hevc".into()];
        ff.caps.qsv_tonemap = true;
        ff.caps.opencl_bt2390 = true;
        ff.caps.qsv_opencl_dovi = true;
        ff.caps.qsv_opencl_hdr10 = true;
        let share = Share {
            quality: TonemapQuality::Fast,
            cpu_decode: false,
            quick_sync: false,
            base_layer: false,
            opencl: true,
        };
        let mut hdr10 = ten_bit(media(DynamicRange::Hdr10, None));
        hdr10.streams[0].hdr10_metadata = Some(true);
        hdr10.streams[0].color_transfer = Some("smpte2084".into());
        hdr10.streams[0].color_primaries = Some("bt2020".into());
        hdr10.streams[0].color_space = Some("bt2020nc".into());
        let plan = Plan::build(&request(), &hdr10, &ff, None).unwrap();
        // Only from FFmpeg's decoder on Direct3D 11, which is Windows'.
        if !cfg!(windows) {
            assert!(!plan.opencl_could_tonemap());
            return;
        }
        // As planned: Quick Sync decodes and scales it for libplacebo.
        let v = plan.video.as_ref().unwrap();
        assert_eq!(
            (v.pipeline, v.tonemap, v.hw_decode.as_deref(), v.gpu_scale),
            (Pipeline::Software, Some(Tonemapper::Libplacebo), Some("qsv"), Some(HwAccel::Qsv))
        );
        assert!(plan.opencl_could_tonemap() && plan.quick_sync_could_tonemap(&hdr10, true));
        // From the start, whatever libplacebo's speed.
        assert!(plan.opencl_first());
        let moved = plan.with_share(share);
        let v = moved.video.as_ref().unwrap();
        assert_eq!(
            (v.pipeline, v.tonemap, v.hw_decode.as_deref(), v.gpu_scale),
            (Pipeline::Gpu(HwAccel::Qsv), Some(Tonemapper::Opencl), Some("d3d11va"), None)
        );
        let devices = "-init_hw_device d3d11va=dx:,vendor_id=0x8086 -init_hw_device qsv=qs@dx \
                       -init_hw_device opencl=ocl@dx -filter_hw_device qs -hwaccel d3d11va -hwaccel_device dx \
                       -hwaccel_output_format d3d11";
        let mapped = |curve: &str| {
            format!(
                "[0:0]hwmap=derive_device=qsv,vpp_qsv=w=1920:h=1080:format=p010le:passthrough=0,\
                 hwmap=derive_device=opencl:mode=read,tonemap_opencl={curve}:t=bt709:m=bt709:p=bt709:r=tv:format=nv12,\
                 hwmap=derive_device=qsv:mode=write:reverse=1,format=qsv[vout] -map [vout] -c:v h264_qsv"
            )
        };
        let args = args_string(&moved, 0, 2);
        assert!(args.contains(&format!("-y {devices} ")), "{args}");
        assert!(args.contains(&mapped(&format!("{OPENCL_BT2390_HDR10}:apply_dovi=0"))), "{args}");
        for other in ["vulkan", "libplacebo", "hwdownload", "hwupload", "-hwaccel qsv"] {
            assert!(!args.contains(other), "{other}: {args}");
        }
        let shown = moved.video_plan(&hdr10, None).unwrap();
        assert_eq!(
            (shown.tonemap, shown.decoder.as_deref(), shown.pipeline.as_deref()),
            (Some(Tonemapper::Opencl), Some("d3d11va"), Some("gpu"))
        );
        // Quick Sync's share, where OpenCL failed: as before.
        let quick_sync = plan.with_share(Share { opencl: false, quick_sync: true, ..share });
        assert_eq!(quick_sync.video.as_ref().unwrap().tonemap, Some(Tonemapper::QuickSync));

        // Without metadata of its brightness, which Quick Sync's tone
        // mapping can't take: from 1000 cd/m².
        let mut unknown = hdr10.clone();
        unknown.streams[0].hdr10_metadata = Some(false);
        let plan = Plan::build(&request(), &unknown, &ff, None).unwrap();
        assert!(plan.opencl_could_tonemap() && !plan.quick_sync_could_tonemap(&unknown, true));
        let args = args_string(&plan.with_share(share), 0, 2);
        assert!(args.contains(&mapped(&format!("{OPENCL_BT2390_HDR10}:apply_dovi=0:peak=10"))), "{args}");

        // HDR10+ from FFmpeg's decoder as planned (libplacebo reads its
        // scene metadata), by its HDR10 metadata once moved.
        let mut plus = hdr10.clone();
        plus.streams[0].dynamic_range = Some(DynamicRange::Hdr10plus);
        plus.streams[0].hdr10plus = Some(true);
        let plan = Plan::build(&request(), &plus, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().hw_decode.as_deref(), Some("d3d11va"));
        // Only where libplacebo, which reads its scene metadata, can't keep up.
        assert!(plan.opencl_could_tonemap() && !plan.opencl_first());
        let moved = plan.with_share(share);
        assert_eq!(moved.video.as_ref().unwrap().tonemap, Some(Tonemapper::Opencl));
        // By the curve nearer libplacebo's picture, which it moves from.
        assert!(args_string(&moved, 0, 2).contains(&mapped(OPENCL_BT2390)));

        // Subtitles burned in over the tone mapped frame, in memory.
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        let burned = Plan::build(&req, &hdr10, &ff, None).unwrap().with_share(share);
        assert_eq!(burned.video.as_ref().unwrap().pipeline, Pipeline::Software);
        let args = args_string(&burned, 0, 2);
        assert!(args.contains(devices) && args.contains("format=nv12,hwdownload,format=nv12[base]"), "{args}");

        // Not HLG, which OpenCL makes darker than libplacebo does, nor where
        // libplacebo is asked for, nor 8-bit HEVC, which the start-up test
        // didn't try.
        let hlg = ten_bit(media(DynamicRange::Hlg, None));
        assert!(!Plan::build(&request(), &hlg, &ff, None).unwrap().opencl_could_tonemap());
        let mut req = request();
        req.options.tonemap = TonemapMode::Libplacebo;
        assert!(!Plan::build(&req, &hdr10, &ff, None).unwrap().opencl_could_tonemap());
        let mut eight = hdr10.clone();
        eight.streams[0].bit_depth = Some(8);
        assert!(!Plan::build(&request(), &eight, &ff, None).unwrap().opencl_could_tonemap());
        // Nor without HDR10's own start-up test's passing, Dolby Vision's
        // whatever it does.
        ff.caps.qsv_opencl_hdr10 = false;
        assert!(!Plan::build(&request(), &hdr10, &ff, None).unwrap().opencl_could_tonemap());
        ff.caps.qsv_opencl_hdr10 = true;
        ff.caps.qsv_opencl_dovi = false;
        assert!(Plan::build(&request(), &hdr10, &ff, None).unwrap().opencl_first());
    }

    /// libplacebo gets Dolby Vision's frames whole through memory, which
    /// bounds how many it tone maps whatever its quality. Where OpenCL could
    /// take the video, that is counted: 4K at 60 frames a second falls
    /// behind on a GPU that would keep it ahead by its tone mapping alone,
    /// and starts on OpenCL.
    #[test]
    fn dolby_visions_whole_frames_count_where_opencl_could_take_them() {
        let mut ff = intel(HwAccel::Qsv, true);
        ff.caps.vulkan_decode = vec!["h264".into(), "hevc".into()];
        // What an Iris Xe measures.
        let iris = TonemapSpeed { high: 54.0, balanced: 79.0, fast: 118.0 };
        ff.caps.tonemap_speed = Some(iris);
        let at = |fps: f64| {
            let mut m = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
            m.streams[0].frame_rate = Some(fps);
            m
        };
        let (film, sport) = (at(24.0), at(60.0));
        const UHD: u64 = 3840 * 2160;
        const HD: u64 = 1920 * 1080;

        // Without OpenCL to take it, as any 4K video made 1080p.
        let plan = Plan::build(&request(), &sport, &ff, None).unwrap();
        assert_eq!(plan.tonemap_need(&sport), Some(tonemap_need(UHD, HD, 60.0)));
        assert!(!plan.tonemapping_falls_behind(Some(&iris), &sport, 0.0));

        ff.caps.qsv_opencl_dovi = true;
        let plan = Plan::build(&request(), &sport, &ff, None).unwrap();
        if !cfg!(windows) {
            assert_eq!(plan.tonemap_need(&sport), Some(tonemap_need(UHD, HD, 60.0)));
            return;
        }
        // 7 ms a frame of the 13.9 ms that keep 60 frames a second ahead.
        let need = plan.tonemap_need(&sport).unwrap();
        assert!((need - 84.0 / (1.0 - 1.2 * 60.0 * 0.007)).abs() < 1e-9, "{need}");
        assert!(plan.tonemapping_falls_behind(Some(&iris), &sport, 0.0));
        assert_eq!(plan.video.as_ref().unwrap().tonemap_quality, TonemapQuality::Fast);
        // A film keeps libplacebo at its best, and two of them at `fast`.
        let plan = Plan::build(&request(), &film, &ff, None).unwrap();
        let need = plan.tonemap_need(&film).unwrap();
        assert!((need - 33.6 / (1.0 - 1.2 * 24.0 * 0.007)).abs() < 1e-9, "{need}");
        assert!(!plan.tonemapping_falls_behind(Some(&iris), &film, need));
        assert_eq!(plan.video.as_ref().unwrap().tonemap_quality, TonemapQuality::High);
        assert_eq!(plan.shared_quality(&ff.caps, &film, need), Some(TonemapQuality::Fast));
        // 1080p's frames are a quarter of the work to bring.
        let mut hd = at(60.0);
        (hd.streams[0].width, hd.streams[0].height) = (Some(1920), Some(1080));
        let need = Plan::build(&request(), &hd, &ff, None).unwrap().tonemap_need(&hd).unwrap();
        assert!((need - tonemap_need(HD, HD, 60.0) / (1.0 - 1.2 * 60.0 * 0.007 / 4.0)).abs() < 1e-9, "{need}");
        // 4K at 120 frames a second: more than any GPU measures.
        let need = Plan::build(&request(), &at(120.0), &ff, None).unwrap().tonemap_need(&at(120.0)).unwrap();
        assert!((need - 1680.0).abs() < 1e-9, "{need}");
    }

    /// HDR kept on Quick Sync stays on the GPU in 10 bits where its start-up
    /// test passed for the codec; elsewhere it comes to memory.
    #[test]
    fn quick_sync_keeps_hdr_on_the_gpu_where_it_passed_in_10_bits() {
        let mut ff = intel(HwAccel::Qsv, true);
        let m = ten_bit(media(DynamicRange::Hdr10, None));
        let plan = Plan::build(&hdr_request(transcoder_api::OutputRange::Hdr10), &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!(v.pipeline, Pipeline::Software, "not tried in 10 bits");
        // Scaled in 10 bits by Quick Sync before it comes to memory.
        assert_eq!((v.hw_decode.as_deref(), v.gpu_scale), (Some("qsv"), Some(HwAccel::Qsv)));
        let args = args_string(&plan, 0, 2);
        assert!(
            args.contains("[0:0]vpp_qsv=w=1920:h=1080:format=p010le,hwdownload,format=p010le,format=p010le[vout]"),
            "{args}"
        );

        ff.caps.gpu_pipelines[0].main10 = vec!["hevc10".into()];
        let plan = Plan::build(&hdr_request(transcoder_api::OutputRange::Hdr10), &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.hw_decode.as_deref()), (Pipeline::Gpu(HwAccel::Qsv), Some("qsv")));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains(QSV_DECODE_ARGS), "{args}");
        assert!(args.contains("[0:0]vpp_qsv=w=1920:h=1080:format=p010le[vout]"), "{args}");
        assert!(args.contains("-c:v hevc_qsv") && args.contains("-profile:v main10"), "{args}");
        assert!(args.contains("-color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc"), "{args}");

        // x265 standing in: the frames come down in 10 bits.
        let x265 = x265();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&x265),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let args = args.join(" ");
        assert!(args.contains(QSV_DECODE_ARGS), "{args}");
        assert!(
            args.contains("[0:0]vpp_qsv=w=1920:h=1080:format=p010le,hwdownload,format=p010le,format=yuv420p10le[vout]"),
            "{args}"
        );
        assert!(args.contains("-c:v libx265") && args.contains("-profile:v main10"), "{args}");
    }

    /// A software encoder standing in for Quick Sync's (its sessions all
    /// taken, or its encoder failing) gets frames in memory: Quick Sync's
    /// decoder keeps them on the GPU, so its scaler brings them down.
    #[test]
    fn a_software_encoder_standing_in_for_quick_sync_gets_frames_in_memory() {
        let ff = intel(HwAccel::Qsv, true);
        let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Sdr, None)), &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Gpu(HwAccel::Qsv));
        let x264 = x264();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&x264),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let args = args.join(" ");
        assert!(args.contains(QSV_DECODE_ARGS), "{args}");
        assert!(
            args.contains("[0:0]vpp_qsv=w=1920:h=1080:format=nv12,hwdownload,format=nv12,format=yuv420p[vout]"),
            "{args}"
        );
        assert!(args.contains("-c:v libx264"), "{args}");

        // Kept at its size, the same: Quick Sync's frames don't come down by themselves.
        let mut m = media(DynamicRange::Sdr, None);
        (m.streams[0].codec, m.streams[0].width, m.streams[0].height) = ("h264".into(), Some(1920), Some(1080));
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Gpu(HwAccel::Qsv));
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let args = args.join(" ");
        assert!(args.contains(QSV_DECODE_ARGS), "{args}");
        assert!(
            args.contains("[0:0]vpp_qsv=w=1920:h=1080:format=nv12,hwdownload,format=nv12,format=yuv420p[vout]"),
            "{args}"
        );
    }

    /// Video the start-up tests never decoded (4:2:2 H.264, 4:4:4) stays off
    /// the GPU pipelines and Quick Sync's decoder: for example, Intel's
    /// decoders fail on 4:2:2 H.264, where Direct3D 11's leaves it to the CPU.
    #[test]
    fn video_that_isnt_4_2_0_stays_off_the_gpu_pipelines() {
        let ff = intel(HwAccel::Qsv, true);
        let mut m = media(DynamicRange::Sdr, None);
        m.streams[0].codec = "h264".into(); // 4K made 1080p
        m.streams[0].pix_fmt = Some("yuv420p".into());
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Gpu(HwAccel::Qsv));
        m.streams[0].pix_fmt = Some("yuv422p".into());
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        let decoder = if cfg!(windows) { "d3d11va" } else { "vaapi" };
        assert_eq!((v.pipeline, v.hw_decode.as_deref(), v.gpu_scale), (Pipeline::Software, Some(decoder), None));
    }

    /// VAAPI's encoders where the start-up test found that no GPU tone
    /// mapper's frames reach them (AMD's OpenCL, which can't share VAAPI's
    /// memory, or a Vulkan device that couldn't be made from VAAPI's).
    #[test]
    fn vaapi_encoders_take_tone_mapped_frames_only_from_mappers_that_reach_them() {
        let mut ff = intel(HwAccel::Vaapi, true);
        ff.caps.vaapi_tonemappers = vec![Tonemapper::Zscale];
        ff.caps.vaapi_vulkan_decode.clear();
        let m = ten_bit(media(DynamicRange::Hdr10, None));

        // zimg on the CPU, its frames uploaded to VAAPI's only device.
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.tonemap), (Pipeline::Software, Some(Tonemapper::Zscale)));
        assert_eq!(v.encoder.as_ref().unwrap().name, "h264_vaapi");
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-vaapi_device /dev/dri/renderD128 -hwaccel vaapi"), "{args}");
        assert!(!args.contains("init_hw_device"), "{args}");
        assert!(args.contains("format=yuv420p,format=nv12,hwupload=derive_device=vaapi[vout]"), "{args}");

        // libplacebo's Vulkan device couldn't be made from VAAPI's: Vulkan
        // decoding then goes without it, and the job uses zimg.
        ff.caps.vaapi_tonemappers = vec![Tonemapper::Opencl, Tonemapper::Zscale];
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.tonemap), (Pipeline::Software, Some(Tonemapper::Opencl)));

        // Dolby Vision 5 keeps its colors: libplacebo, and x264 since its
        // frames don't reach VAAPI's encoder.
        ff.caps.vaapi_tonemappers = vec![Tonemapper::Zscale];
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let plan = Plan::build(&request(), &p5, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.tonemap, v.encoder.as_ref().unwrap().name.as_str()), (Some(Tonemapper::Libplacebo), "libx264"));
        assert!(plan.warnings.iter().any(|w| w.contains("don't reach the VAAPI encoder")), "{:?}", plan.warnings);
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-init_hw_device vulkan=vk -filter_hw_device vk"), "{args}");
        assert!(!args.contains("vaapi"), "{args}");

        // Only OpenCL, which doesn't reach it: tone mapped all the same, by x264.
        ff.caps.tonemappers = vec![Tonemapper::Opencl];
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.tonemap, v.encoder.as_ref().unwrap().name.as_str()), (Some(Tonemapper::Opencl), "libx264"));

        // HDR kept, converted by libplacebo: not to VAAPI's encoder, so it is
        // tone mapped (by zimg) instead.
        ff.caps.tonemappers = vec![Tonemapper::Libplacebo, Tonemapper::Zscale];
        ff.caps.vaapi_tonemappers = vec![Tonemapper::Zscale];
        let hlg = ten_bit(media(DynamicRange::Hlg, None));
        let plan = Plan::build(&hdr_request(transcoder_api::OutputRange::Hdr10), &hlg, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.hdr, v.tonemap), (None, Some(Tonemapper::Zscale)));
        assert!(plan.warnings.iter().any(|w| w.contains("libplacebo's frames")), "{:?}", plan.warnings);
    }

    /// AMD's Vega graphics on Windows (a Ryzen 5600U): AMF encodes and
    /// libplacebo runs on Vulkan, but the driver has no Vulkan video decoding.
    #[test]
    fn libplacebo_without_vulkan_decoding_has_the_encoders_gpu_decode() {
        let amf = EncoderInfo {
            name: "h264_amf".into(),
            codec: VideoCodec::H264,
            hardware: true,
            accel: HwAccel::Amf,
            main10: false,
            low_power: false,
            max_sizes: Vec::new(),
            reorder_frames: None,
        };
        let mut ff = ffmpeg_with(vec![amf, x264()], vec![Tonemapper::Libplacebo, Tonemapper::Opencl]);
        ff.caps.hwaccels = ["d3d11va", "vulkan"].map(String::from).to_vec();
        let m = ten_bit(media(DynamicRange::DolbyVision, Some(7)));

        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.tonemap), (Pipeline::Software, Some(Tonemapper::Libplacebo)));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-init_hw_device vulkan=vk -filter_hw_device vk"), "{args}");
        assert!(!args.contains("-hwaccel vulkan"), "{args}");
        // NV12, which AMF takes as it is.
        assert!(args.contains("libplacebo=w=1920:h=1080:format=nv12"), "{args}");
        assert!(args.contains("-c:v h264_amf"), "{args}");
        let shown = plan.video_plan(&m, None).unwrap();
        if cfg!(windows) {
            // Decoded by the GPU's video engine, through memory to libplacebo.
            assert!(args.contains("-hwaccel d3d11va"), "{args}");
            assert_eq!((shown.decoder.as_deref(), shown.pipeline.as_deref()), (Some("d3d11va"), Some("hybrid")));
        }
    }

    fn amf() -> EncoderInfo {
        EncoderInfo {
            name: "h264_amf".into(),
            codec: VideoCodec::H264,
            hardware: true,
            accel: HwAccel::Amf,
            main10: false,
            low_power: false,
            max_sizes: Vec::new(),
            reorder_frames: None,
        }
    }

    /// libplacebo's speed measured on a Ryzen 5 5600G's Radeon (Vega 7).
    const VEGA_7: TonemapSpeed = TonemapSpeed { high: 36.6, balanced: 55.9, fast: 64.2 };

    #[test]
    fn tone_mapping_does_what_the_gpu_keeps_ahead_of_real_time() {
        let (uhd, hd) = (3840 * 2160, 1920 * 1080);
        let film = tonemap_need(uhd, uhd, 23.976);
        // An integrated Radeon keeps a 4K film ahead at Balanced, 1080p at High.
        assert_eq!(tonemap_quality(&VEGA_7, film), TonemapQuality::Balanced);
        assert_eq!(tonemap_quality(&VEGA_7, tonemap_need(uhd, hd, 23.976)), TonemapQuality::High);
        // Two 4K films at once: as fast as it goes.
        assert_eq!(tonemap_quality(&VEGA_7, 2.0 * film), TonemapQuality::Fast);
        // A bigger GPU does all of libplacebo's work, for two films too.
        let big = TonemapSpeed { high: 240.0, balanced: 300.0, fast: 320.0 };
        assert_eq!(tonemap_quality(&big, 2.0 * film), TonemapQuality::High);
        // A quality whose options this FFmpeg refused (measured 0) is never taken.
        let old = TonemapSpeed { high: 20.0, balanced: 0.0, fast: 0.0 };
        assert_eq!(tonemap_quality(&old, film), TonemapQuality::High);
        // Where none keeps ahead, `fast` measured no faster than `balanced`
        // (an RTX 5070's) buys no time: `balanced`. Within 5 % is as fast.
        let rtx = TonemapSpeed { high: 120.1, balanced: 133.3, fast: 133.3 };
        assert_eq!(tonemap_quality(&rtx, 8.0 * film), TonemapQuality::Balanced);
        let near = TonemapSpeed { fast: 138.0, ..rtx };
        assert_eq!(tonemap_quality(&near, 8.0 * film), TonemapQuality::Balanced);
        let faster = TonemapSpeed { fast: 150.0, ..rtx };
        assert_eq!(tonemap_quality(&faster, 8.0 * film), TonemapQuality::Fast);
    }

    #[test]
    fn the_gpu_falls_behind_where_even_the_fastest_quality_is_too_slow() {
        let (uhd, hd) = (3840 * 2160, 1920 * 1080);
        let (film, made_hd) = (tonemap_need(uhd, uhd, 23.976), tonemap_need(uhd, hd, 23.976));
        // Fast as it measures sampling the source directly.
        let vega = TonemapSpeed { fast: 84.0, ..VEGA_7 };
        assert!(!tonemap_falls_behind(&vega, film));
        // Two 4K films at once; made 1080p, three.
        assert!(tonemap_falls_behind(&vega, 2.0 * film));
        assert!(!tonemap_falls_behind(&vega, 2.0 * made_hd));
        assert!(tonemap_falls_behind(&vega, 3.0 * made_hd));
        // One of each: what they need together, 1080p's less than 4K's.
        assert!(!tonemap_falls_behind(&vega, film + made_hd));
        let big = TonemapSpeed { high: 240.0, balanced: 300.0, fast: 320.0 };
        assert!(!tonemap_falls_behind(&big, 3.0 * film));
        // Nothing measured: not known to.
        assert!(!tonemap_falls_behind(&TonemapSpeed::default(), 2.0 * film));
    }

    #[test]
    fn a_job_tone_maps_at_the_quality_its_gpu_keeps_ahead_of_the_player() {
        let mut ff = ffmpeg_with(vec![amf(), x264()], vec![Tonemapper::Libplacebo]);
        ff.caps.tonemap_speed = Some(VEGA_7);
        let mut req = request();
        req.video.as_mut().unwrap().max_height = None;
        let mut m = ten_bit(media(DynamicRange::Hdr10, None));
        m.streams[0].frame_rate = Some(23.976);

        let mut plan = Plan::build(&req, &m, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().tonemap_quality, TonemapQuality::Balanced);
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("tonemapping=bt.2390:peak_detect=0:upscaler=bilinear:contrast_recovery=0,"), "{args}");
        assert_eq!(plan.video_plan(&m, None).unwrap().tonemap_quality, Some(TonemapQuality::Balanced));
        // Another 4K film on the GPU.
        let film = plan.tonemap_need(&m).unwrap();
        plan.share_tonemapping(&ff.caps, &m, film);
        assert_eq!(plan.video.as_ref().unwrap().tonemap_quality, TonemapQuality::Fast);
        // Its renditions look the same.
        let mut lower = Plan::build(&request(), &m, &ff, None).unwrap();
        assert_eq!(lower.video.as_ref().unwrap().tonemap_quality, TonemapQuality::High);
        lower.tone_map_like(&plan);
        assert_eq!(lower.video.as_ref().unwrap().tonemap_quality, TonemapQuality::Fast);

        // Not measured (no libplacebo on a GPU, an older cache): all of its work.
        ff.caps.tonemap_speed = None;
        let plan = Plan::build(&req, &m, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().tonemap_quality, TonemapQuality::High);
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("tonemapping=bt.2390:peak_detect=0,"), "{args}");
    }

    #[test]
    fn fast_tone_mapping_samples_the_source_where_the_picture_shrinks_by_half_at_most() {
        let uhd = (3840, 2160);
        let fast = |out, sdr| placebo_quality_options(TonemapQuality::Fast, uhd, out, sdr);
        // 4K and 1080p: no picture between libplacebo's passes but the
        // output's, in 8 bits when it is SDR.
        let direct = ":skip_aa=1:extra_opts=force_low_bit_depth_fbos=yes";
        assert!(fast(uhd, true).ends_with(&format!(":contrast_recovery=0{direct}")), "{}", fast(uhd, true));
        assert!(fast((1920, 1080), true).ends_with(direct));
        let scope = placebo_quality_options(TonemapQuality::Fast, (3840, 1600), (1920, 800), true);
        assert!(scope.ends_with(direct), "{scope}");
        // HDR kept: in 16 bits.
        assert!(fast((1920, 1080), false).ends_with(":contrast_recovery=0:skip_aa=1"));
        // Smaller than half: anti-aliased, as before.
        assert!(!fast((1280, 720), true).contains("skip_aa"));
        // The other qualities as they were.
        let at = |q| placebo_quality_options(q, uhd, (1920, 1080), true);
        assert_eq!(at(TonemapQuality::Balanced), ":upscaler=bilinear:contrast_recovery=0");
        assert_eq!(at(TonemapQuality::High), "");
    }

    #[test]
    fn a_share_of_the_gpu_sets_the_quality_and_can_move_the_decoding_to_the_cpu() {
        // VAAPI decoding into memory for libplacebo (no Vulkan decoder), then
        // encoding on the same video engine.
        let mut ff = intel(HwAccel::Vaapi, true);
        ff.caps.vulkan_decode.clear();
        ff.caps.vaapi_vulkan_decode.clear();
        let m = ten_bit(media(DynamicRange::Hdr10, None));
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.hw_decode.as_deref()), (Pipeline::Software, Some("vaapi")));
        assert!(plan.decodes_on_shared_engine());
        assert!(args_string(&plan, 0, 2).contains("-hwaccel vaapi "));
        assert_eq!(plan.source_rate(&m).map(|(pixels, _)| pixels), Some(3840 * 2160));
        // 4K made 1080p: an integrated Radeon keeps two ahead, not three.
        let vega = TonemapSpeed { fast: 84.0, ..VEGA_7 };
        let film = plan.tonemap_need(&m).unwrap();
        assert!(!plan.tonemapping_falls_behind(Some(&vega), &m, film));
        assert!(plan.tonemapping_falls_behind(Some(&vega), &m, 2.0 * film));
        assert!(!plan.tonemapping_falls_behind(None, &m, 2.0 * film));

        let shared = plan.with_share(Share {
            quality: TonemapQuality::Fast,
            cpu_decode: true,
            quick_sync: false,
            base_layer: false,
            opencl: false,
        });
        let args = args_string(&shared, 0, 2);
        assert!(!args.contains("-hwaccel "), "{args}");
        assert!(args.contains("contrast_recovery=0:skip_aa=1:extra_opts=force_low_bit_depth_fbos=yes"), "{args}");
        assert!(args.contains("-init_hw_device vulkan=vk@va -filter_hw_device vk"), "{args}");
        assert!(args.contains("hwupload=derive_device=vaapi[vout]"), "{args}");
        // The GPU keeps decoding where the share leaves it the decoding.
        let kept = plan.with_share(Share {
            quality: TonemapQuality::Balanced,
            cpu_decode: false,
            quick_sync: false,
            base_layer: false,
            opencl: false,
        });
        assert!(args_string(&kept, 0, 2).contains("-hwaccel vaapi "));

        // NVIDIA's decoder works apart from its encoder.
        let mut ff = ffmpeg_with(vec![nvenc(), x264()], vec![Tonemapper::Libplacebo]);
        ff.caps.hwaccels = vec!["cuda".into()];
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().hw_decode.as_deref(), Some("cuda"));
        assert!(!plan.decodes_on_shared_engine());
        // AMF's on Windows decodes with Direct3D 11.
        let mut ff = ffmpeg_with(vec![amf(), x264()], vec![Tonemapper::Libplacebo]);
        ff.caps.hwaccels = vec!["d3d11va".into()];
        ff.caps.amf_upload = true;
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        assert_eq!(plan.decodes_on_shared_engine(), cfg!(windows));
        // SDR video isn't tone mapped: it stays on the GPU it is decoded on.
        let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Sdr, None)), &ff, None).unwrap();
        assert!(!plan.decodes_on_shared_engine());
    }

    #[test]
    fn amf_gets_its_frames_uploaded_to_the_gpu() {
        let mut ff = ffmpeg_with(vec![amf(), x264()], vec![Tonemapper::Libplacebo]);
        ff.caps.hwaccels = vec!["d3d11va".into()];
        ff.caps.amf_upload = true;
        let m = ten_bit(media(DynamicRange::Hdr10, None));
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        let args = args_string(&plan, 0, 2);
        // The AMD GPU is the filters' device; libplacebo makes a Vulkan one of its own.
        assert!(args.contains("-init_hw_device d3d11va=dx:,vendor_id=0x1002 -filter_hw_device dx"), "{args}");
        assert!(!args.contains("vulkan=vk"), "{args}");
        assert!(args.contains("libplacebo=w=1920:h=1080:format=nv12:"), "{args}");
        assert!(args.contains(",format=nv12,hwupload[vout]"), "{args}");
        if cfg!(windows) {
            assert!(args.contains("-hwaccel d3d11va -hwaccel_device dx"), "{args}");
        }

        // A software encoder standing in takes frames from memory, as before.
        let stand_in = x264();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&stand_in),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let line =
            plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
        assert!(!line.contains("d3d11va=dx") && !line.contains("hwupload"), "{line}");
        assert!(line.contains("-init_hw_device vulkan=vk -filter_hw_device vk"), "{line}");
        assert!(line.contains("libplacebo=w=1920:h=1080:format=yuv420p:"), "{line}");

        // OpenCL uploads to its own device: AMF copies from memory then.
        let mut ff = ffmpeg_with(vec![amf(), x264()], vec![Tonemapper::Opencl]);
        ff.caps.amf_upload = true;
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        assert!(!plan.video.as_ref().unwrap().amf_upload);
    }

    #[test]
    fn h264_from_amf_says_its_colour_primaries() {
        let mut ff = ffmpeg_with(vec![amf(), x264()], vec![Tonemapper::Libplacebo]);
        ff.caps.h264_metadata = true;
        // Tone mapped: BT.709, which h264_amf leaves unsaid.
        let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Hdr10, None)), &ff, None).unwrap();
        assert!(args_string(&plan, 0, 2).contains("-bsf:v h264_metadata=colour_primaries=1 "));
        // A software encoder standing in says them itself.
        let stand_in = x264();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&stand_in),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let line =
            plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
        assert!(!line.contains("h264_metadata"), "{line}");
        // SDR keeps the source's (a DVD's BT.601), and says nothing of unknown ones.
        let mut sd = media(DynamicRange::Sdr, None);
        sd.streams[0].color_primaries = Some("bt470bg".into());
        let plan = Plan::build(&request(), &sd, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().vui_primaries, Some(5));
        let plan = Plan::build(&request(), &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().vui_primaries, None);
        // An FFmpeg without the filter: as before.
        ff.caps.h264_metadata = false;
        let plan = Plan::build(&request(), &ten_bit(media(DynamicRange::Hdr10, None)), &ff, None).unwrap();
        assert!(!args_string(&plan, 0, 2).contains("h264_metadata"));
    }

    #[test]
    fn eight_bit_video_is_scaled_on_direct3d_11_into_amf() {
        let mut ff = ffmpeg_with(vec![amf(), x264()], vec![]);
        ff.caps.hwaccels = vec!["d3d11va".into()];
        ff.caps.gpu_pipelines =
            vec![GpuPipeline { accel: HwAccel::Amf, codecs: vec!["h264".into()], ..Default::default() }];
        let mut m = media(DynamicRange::Sdr, None);
        m.streams[0].codec = "h264".into();
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::D3d11 { encode_on_gpu: true });
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("[0:0]scale_d3d11=width=1920:height=1080:format=nv12[vout]"), "{args}");
        // HEVC didn't pass the self-test: through memory.
        let plan = Plan::build(&request(), &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        assert_eq!(plan.video.unwrap().pipeline, Pipeline::Software);
    }

    #[test]
    fn dolby_vision_profile5_requires_libplacebo() {
        let ff = ffmpeg_with(vec![x264()], vec![Tonemapper::Zscale]);
        let plan = Plan::build(&request(), &media(DynamicRange::DolbyVision, Some(5)), &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().tonemap, Some(Tonemapper::Zscale));
        assert!(plan.warnings.iter().any(|w| w.contains("Dolby Vision")));
        // Its frames are untagged, which zimg refuses: they are tagged PQ
        // BT.2020 so the transcode works (with off colors, as warned).
        let args = args_string(&plan, 0, 2);
        assert!(
            args.contains(
                "setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc,zscale=w=1920:h=1080:t=linear"
            ),
            "{args}"
        );

        let ff = ffmpeg_with(vec![x264()], vec![Tonemapper::Opencl, Tonemapper::Libplacebo]);
        let plan = Plan::build(&request(), &media(DynamicRange::DolbyVision, Some(5)), &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().tonemap, Some(Tonemapper::Libplacebo));
        assert!(!args_string(&plan, 0, 2).contains("setparams"), "libplacebo reads the RPU");
        let plan = Plan::build(&request(), &media(DynamicRange::DolbyVision, Some(8)), &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().tonemap, Some(Tonemapper::Opencl));
        assert!(args_string(&plan, 0, 2).contains("setparams=color_trc=smpte2084"));
    }

    #[test]
    fn only_unknown_colour_properties_are_filled_in() {
        let mut stream = MediaStream { kind: StreamKind::Video, ..Default::default() };
        assert_eq!(
            untagged_hdr_fix(&stream).as_deref(),
            Some("setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc")
        );
        stream.color_transfer = Some("arib-std-b67".into());
        stream.color_primaries = Some("bt2020".into());
        stream.color_space = Some("unknown".into());
        assert_eq!(untagged_hdr_fix(&stream).as_deref(), Some("setparams=colorspace=bt2020nc"));
        stream.color_space = Some("bt2020nc".into());
        assert_eq!(untagged_hdr_fix(&stream), None, "HLG keeps its transfer");
        stream.color_transfer = Some("smpte2084".into());
        stream.color_space = Some("ipt-c2".into());
        assert_eq!(untagged_hdr_fix(&stream).as_deref(), Some("setparams=colorspace=bt2020nc"), "profile 5's matrix");
        // Tagged HDR10 through zimg: nothing added.
        let ff = ffmpeg_with(vec![x264()], vec![Tonemapper::Zscale]);
        let mut m = media(DynamicRange::Hdr10, None);
        m.streams[0].color_transfer = Some("smpte2084".into());
        m.streams[0].color_primaries = Some("bt2020".into());
        m.streams[0].color_space = Some("bt2020nc".into());
        let plan = Plan::build(&request(), &m, &ff, None).unwrap();
        assert!(!args_string(&plan, 0, 2).contains("setparams"));
    }

    /// A request for HEVC in `range`, at 1080p.
    fn hdr_request(range: transcoder_api::OutputRange) -> JobRequest {
        let mut req = request();
        let video = req.video.as_mut().unwrap();
        (video.codec, video.dynamic_range) = (VideoCodec::Hevc, range);
        req
    }

    /// NVENC for H.264 and HEVC (Main 10), x264 and x265, libplacebo on
    /// Vulkan, 10-bit HEVC decoded straight into CUDA and Vulkan memory.
    fn hdr_ffmpeg() -> Ffmpeg {
        let mut ff = ffmpeg_with(vec![nvenc(), hevc_nvenc(), x264(), x265()], vec![Tonemapper::Libplacebo]);
        ff.caps.vulkan_decode = vec!["hevc10".into()];
        ff.caps.gpu_pipelines = vec![transcoder_api::GpuPipeline {
            accel: HwAccel::Nvenc,
            codecs: vec!["hevc10".into()],
            ..Default::default()
        }];
        ff
    }

    #[test]
    fn hdr10_is_kept_in_hevc_main_10_on_the_gpu() {
        use transcoder_api::OutputRange;
        let ff = hdr_ffmpeg();
        let m = ten_bit(media(DynamicRange::Hdr10, None));
        let plan = Plan::build(&hdr_request(OutputRange::Hdr10), &m, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!(v.hdr, Some(HdrOut { range: DynamicRange::Hdr10, convert: false }));
        assert_eq!((v.tonemap, v.pipeline), (None, Pipeline::Gpu(HwAccel::Nvenc)));
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        let args = args_string(&plan, 0, 2);
        // Decoded, scaled to 10 bits and encoded without leaving the GPU;
        // the frames' HDR10 metadata goes with them to the encoder.
        assert!(args.contains("-hwaccel cuda -hwaccel_output_format cuda"), "{args}");
        assert!(args.contains("[0:0]scale_cuda=w=1920:h=1080:format=p010le[vout]"), "{args}");
        assert!(args.contains("-c:v hevc_nvenc"), "{args}");
        assert!(args.contains("-profile:v main10"), "{args}");
        assert!(args.contains("-color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc"), "{args}");
        assert!(!args.contains("libplacebo"), "{args}");
        let vp = plan.video_plan(&m, None).unwrap();
        assert_eq!((vp.codec_out.as_str(), vp.dynamic_range_out), ("hevc", Some(DynamicRange::Hdr10)));
        assert_eq!((vp.encoder.as_deref(), vp.tonemap), (Some("hevc_nvenc"), None));

        // Hardware sessions ran out: x265 in 10 bits, from the CPU.
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&ff.caps.encoders[3]),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let args = args.join(" ");
        // Scaled by the GPU in 10 bits, x265's planar format on the CPU.
        assert!(args.contains("-hwaccel cuda -hwaccel_output_format cuda -extra_hw_frames 8"), "{args}");
        assert!(
            args.contains("scale_cuda=w=1920:h=1080:format=p010le,hwdownload,format=p010le,format=yuv420p10le[vout]"),
            "{args}"
        );
        assert!(args.contains("-c:v libx265"), "{args}");
        assert!(args.contains("repeat-headers=1 -profile:v main10 -dolbyvision 0"), "{args}");
        assert!(args.contains("-color_trc smpte2084"), "{args}");

        // Without a zero-copy pipeline: decoded on the GPU, scaled on the CPU.
        let mut ff = hdr_ffmpeg();
        ff.caps.gpu_pipelines.clear();
        let plan = Plan::build(&hdr_request(OutputRange::Hdr10), &m, &ff, None).unwrap();
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-hwaccel cuda ") && !args.contains("hwaccel_output_format"), "{args}");
        assert!(args.contains("scale=1920:1080:flags=bicubic,format=p010le[vout]"), "{args}");

        // Dolby Vision 8.1 and 7 are their HDR10 base layer: kept as it is,
        // the Dolby Vision metadata left out.
        for profile in [8, 7] {
            let m = ten_bit(media(DynamicRange::DolbyVision, Some(profile)));
            let plan = Plan::build(&hdr_request(OutputRange::Hdr10), &m, &hdr_ffmpeg(), None).unwrap();
            let v = plan.video.as_ref().unwrap();
            assert_eq!((v.hdr.map(|h| h.convert), v.tonemap), (Some(false), None), "P{profile}");
        }
    }

    #[test]
    fn other_hdr_formats_are_converted_by_libplacebo() {
        use transcoder_api::OutputRange;
        let ff = hdr_ffmpeg();
        // Dolby Vision profile 5 to HDR10: libplacebo applies the RPU, on
        // Vulkan, then one 10-bit download for NVENC.
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let plan = Plan::build(&hdr_request(OutputRange::Hdr10), &p5, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!(v.hdr, Some(HdrOut { range: DynamicRange::Hdr10, convert: true }));
        assert_eq!((v.tonemap, v.pipeline), (Some(Tonemapper::Libplacebo), Pipeline::Vulkan { encode_on_gpu: false }));
        let args = args_string(&plan, 0, 2);
        assert!(
            args.contains(
                "libplacebo=w=1920:h=1080:format=p010:colorspace=bt2020nc:color_primaries=bt2020:color_trc=smpte2084:\
                 range=tv:tonemapping=bt.2390:peak_detect=0,hwdownload,format=p010[vout]"
            ),
            "{args}"
        );
        assert!(args.contains("-c:v hevc_nvenc") && args.contains("-profile:v main10"), "{args}");

        // HLG to HDR10 for a screen that shows only HDR10; kept as it is for
        // one that shows HLG.
        let hlg = ten_bit(media(DynamicRange::Hlg, None));
        let plan = Plan::build(&hdr_request(OutputRange::Hdr10), &hlg, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().hdr, Some(HdrOut { range: DynamicRange::Hdr10, convert: true }));
        let plan = Plan::build(&hdr_request(OutputRange::Hlg), &hlg, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.hdr, v.tonemap), (Some(HdrOut { range: DynamicRange::Hlg, convert: false }), None));
        assert!(args_string(&plan, 0, 2).contains("-color_trc arib-std-b67"));
        // Dolby Vision 8.4 is HLG underneath.
        let mut p84 = ten_bit(media(DynamicRange::DolbyVision, Some(8)));
        p84.streams[0].dv_bl_compat = Some(4);
        let plan = Plan::build(&hdr_request(OutputRange::Hlg), &p84, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().hdr.map(|h| h.convert), Some(false));
        // HDR10 to HLG, for a screen that shows HLG alone, in software
        // (no Vulkan decoding): libplacebo outputs 10 bits.
        let mut ff = hdr_ffmpeg();
        ff.caps.vulkan_decode.clear();
        let plan =
            Plan::build(&hdr_request(OutputRange::Hlg), &ten_bit(media(DynamicRange::Hdr10, None)), &ff, None).unwrap();
        let args = args_string(&plan, 0, 2);
        assert!(
            args.contains("libplacebo=w=1920:h=1080:format=p010le:colorspace=bt2020nc:color_primaries=bt2020:color_trc=arib-std-b67"),
            "{args}"
        );
        assert!(args.contains("format=p010le[vout]"), "{args}");
    }

    #[test]
    fn hdr_is_tone_mapped_when_it_cant_be_kept() {
        use transcoder_api::OutputRange;
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let sdr = |plan: &Plan| plan.video.as_ref().unwrap().hdr.is_none();
        // H.264 asked for.
        let mut req = hdr_request(OutputRange::Hdr10);
        req.video.as_mut().unwrap().codec = VideoCodec::H264;
        let plan = Plan::build(&req, &p5, &hdr_ffmpeg(), None).unwrap();
        assert!(sdr(&plan) && plan.warnings.iter().any(|w| w.contains("HEVC only")), "{:?}", plan.warnings);
        assert_eq!(plan.video.as_ref().unwrap().encoder.as_ref().unwrap().name, "h264_nvenc");
        // Subtitles drawn onto the video.
        let mut req = hdr_request(OutputRange::Hdr10);
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(3), external_path: None });
        let plan = Plan::build(&req, &p5, &hdr_ffmpeg(), None).unwrap();
        assert!(sdr(&plan) && plan.warnings.iter().any(|w| w.contains("subtitles")), "{:?}", plan.warnings);
        assert_eq!(plan.video.as_ref().unwrap().tonemap, Some(Tonemapper::Libplacebo));
        // A conversion without libplacebo.
        let mut ff = hdr_ffmpeg();
        ff.caps.tonemappers = vec![Tonemapper::Zscale];
        let plan = Plan::build(&hdr_request(OutputRange::Hdr10), &p5, &ff, None).unwrap();
        assert!(sdr(&plan) && plan.warnings.iter().any(|w| w.contains("libplacebo")), "{:?}", plan.warnings);
        assert_eq!(plan.video.as_ref().unwrap().tonemap, Some(Tonemapper::Zscale));
        // ...though HDR10 itself needs none.
        let plan = Plan::build(&hdr_request(OutputRange::Hdr10), &ten_bit(media(DynamicRange::Hdr10, None)), &ff, None)
            .unwrap();
        assert!(!sdr(&plan));
        // No 10-bit HEVC encoder: HEVC in SDR.
        let ff =
            ffmpeg_with(vec![nvenc(), EncoderInfo { main10: false, ..hevc_nvenc() }], vec![Tonemapper::Libplacebo]);
        let plan = Plan::build(&hdr_request(OutputRange::Hdr10), &p5, &ff, None).unwrap();
        assert!(sdr(&plan) && plan.warnings.iter().any(|w| w.contains("10-bit")), "{:?}", plan.warnings);
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("color_trc=bt709") && args.contains("-profile:v main "), "{args}");
        assert_eq!(plan.video_plan(&p5, None).unwrap().dynamic_range_out, Some(DynamicRange::Sdr));
        // SDR video, and SDR asked for: nothing to say.
        let plan = Plan::build(&hdr_request(OutputRange::Hdr10), &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        assert!(sdr(&plan) && plan.warnings.is_empty());
        let plan = Plan::build(&hdr_request(OutputRange::Sdr), &p5, &hdr_ffmpeg(), None).unwrap();
        assert!(sdr(&plan) && plan.warnings.is_empty(), "{:?}", plan.warnings);
    }

    /// A phone's portrait video: 1920×1080 frames turned by the display
    /// matrix. FFmpeg turns frames in memory only (`-autorotate`), so they
    /// stay there, and the plan is made at the size they are shown.
    #[test]
    fn turned_video_is_planned_as_it_is_shown() {
        let mut ff = ffmpeg_with(vec![nvenc(), x264()], vec![Tonemapper::Libplacebo]);
        ff.caps.gpu_pipelines = vec![transcoder_api::GpuPipeline {
            accel: HwAccel::Nvenc,
            codecs: vec!["hevc".into(), "hevc10".into()],
            ..Default::default()
        }];
        ff.caps.vulkan_decode = vec!["hevc10".into()];
        let phone = |range: DynamicRange, rotation: i64| {
            let mut m = media(range, None);
            (m.streams[0].width, m.streams[0].height, m.streams[0].rotation) = (Some(1920), Some(1080), Some(rotation));
            m
        };

        for rotation in [90, -90, 270] {
            let plan = Plan::build(&request(), &phone(DynamicRange::Sdr, rotation), &ff, None).unwrap();
            let v = plan.video.as_ref().unwrap();
            assert_eq!((v.src_width, v.src_height, v.width, v.height), (1080, 1920, 608, 1080), "{rotation}");
            // Not the zero-copy pipeline, nor scaled by the GPU: hardware
            // decoded into memory, turned, then scaled to the shown shape.
            assert_eq!((v.pipeline, v.gpu_scale, v.hw_decode.as_deref()), (Pipeline::Software, None, Some("cuda")));
            let args = args_string(&plan, 0, 2);
            assert!(args.contains("-hwaccel cuda -readrate"), "{args}");
            assert!(!args.contains("hwaccel_output_format") && !args.contains("noautorotate"), "{args}");
            assert!(args.contains("[0:0]scale=608:1080:flags=bicubic,format=yuv420p[vout]"), "{args}");
            let shown = plan.video_plan(&phone(DynamicRange::Sdr, rotation), None).unwrap();
            assert_eq!((shown.width_in, shown.height_in), (Some(1080), Some(1920)));
        }

        // Upside down: the same size, turned in memory too.
        let plan = Plan::build(&request(), &phone(DynamicRange::Sdr, 180), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.width, v.height, v.pipeline), (1920, 1080, Pipeline::Software));

        // HDR: libplacebo takes the frames from memory, not from Vulkan's decoder.
        let plan = Plan::build(&request(), &ten_bit(phone(DynamicRange::Hdr10, -90)), &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.tonemap), (Pipeline::Software, Some(Tonemapper::Libplacebo)));
        let args = args_string(&plan, 0, 2);
        assert!(!args.contains("-hwaccel vulkan") && args.contains("libplacebo=w=608:h=1080"), "{args}");

        // Subtitles drawn for the picture as it is shown.
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(3), external_path: None });
        let plan = Plan::build(&req, &phone(DynamicRange::Sdr, 90), &ff, None).unwrap();
        assert!(args_string(&plan, 0, 2).contains(":original_size=1080x1920,"));

        // Copied into MPEG-TS it would play on its side: transcoded instead.
        let mut req = request();
        req.video = Some(VideoRequest { mode: VideoMode::Copy, ..Default::default() });
        let kf: Vec<i64> = (0..30).map(|i| i * 2_000).collect();
        let plan = Plan::build(&req, &phone(DynamicRange::Sdr, 90), &ff, Some(&kf)).unwrap();
        assert!(!plan.video.as_ref().unwrap().copy);
        assert!(plan.warnings.iter().any(|w| w.contains("turned")), "{:?}", plan.warnings);
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, Some(&kf)).unwrap();
        assert!(plan.video.as_ref().unwrap().copy);
    }

    /// Copied sound beside transcoded video leaves out the packets before
    /// the seek point the seek landed on: it starts where a process going on
    /// through would have started the segment's sound, the encoder's reorder
    /// delay before the video, or with the video for an encoder that holds
    /// no frame back.
    #[test]
    fn copied_audio_after_a_restart_leaves_out_what_came_before_the_seek() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.audio = Some(AudioRequest { mode: AudioMode::Copy, ..Default::default() });
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        assert!(plan.audio.as_ref().unwrap().copy && !plan.video.as_ref().unwrap().copy);
        let args = args_string(&plan, 3, 8);
        assert!(args.contains("-ss 11.917 -itsoffset -0.083"), "{args}");
        assert!(
            args.contains("-c:a copy -bsf:a noise=drop=lt(pts*tb\\,-0.083)+gte(pts*tb\\,19.917) -map_metadata"),
            "{args}"
        );
        req.options.preset = Some("ultrafast".into());
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        let args = args_string(&plan, 3, 8);
        assert!(args.contains("-ss 12.000") && args.contains("-c:a copy -copypriorss:a 0 -map_metadata"), "{args}");
        req.options.preset = None;
        // Nothing to leave out from the start.
        assert!(!args_string(&plan, 0, 8).contains("copypriorss"));
        // A remux keeps the sound from its keyframe, with its video.
        req.video = Some(VideoRequest { mode: VideoMode::Copy, ..Default::default() });
        let kf: Vec<i64> = (0..30).map(|i| i * 2_000).collect();
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, Some(&kf)).unwrap();
        let args = args_string(&plan, 3, 8);
        assert!(args.contains("-noaccurate_seek") && !args.contains("copypriorss"), "{args}");
        // Converted sound has no packets to leave out.
        let mut req = request();
        req.audio = Some(AudioRequest::default());
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        assert!(!args_string(&plan, 3, 8).contains("copypriorss"));
    }

    #[test]
    fn copy_needs_keyframes() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.video = Some(VideoRequest { mode: VideoMode::Copy, ..Default::default() });
        req.audio = Some(AudioRequest { mode: AudioMode::Copy, ..Default::default() });
        let m = media(DynamicRange::Sdr, None);

        let plan = Plan::build(&req, &m, &ff, None).unwrap();
        assert!(!plan.video.as_ref().unwrap().copy);
        assert!(plan.warnings.iter().any(|w| w.contains("keyframe")));

        let kf: Vec<i64> = (0..30).map(|i| i * 2_000).collect();
        let plan = Plan::build(&req, &m, &ff, Some(&kf)).unwrap();
        assert!(plan.video.as_ref().unwrap().copy);
        assert!(plan.audio.as_ref().unwrap().copy, "eac3 can be copied into MPEG-TS");
        let args = args_string(&plan, 2, 4);
        // Matroska with B-frames (or none known): past FFmpeg's back-off,
        // with the split for 12 s counted from the 8 s keyframe.
        assert!(args.contains("-noaccurate_seek -ss 8.140"), "{args}");
        assert!(args.contains("-output_ts_offset 8.140"), "{args}");
        assert!(args.contains("-segment_times 3.500 "), "{args}");
        assert!(args.contains("-t 7.860"), "ends at the 16 s boundary: {args}");
        assert!(args.contains("-c:v copy"));
        assert!(!args.contains("-force_key_frames"));
        assert!(!args_string(&plan, 0, 2).contains("-ss"), "nothing to seek at the start");

        // MP4 seeks by presentation time: no back-off to get past.
        let mut mp4 = media(DynamicRange::Sdr, None);
        mp4.format_name = Some("mov,mp4,m4a,3gp,3g2,mj2".into());
        let plan = Plan::build(&req, &mp4, &ff, Some(&kf)).unwrap();
        assert!(args_string(&plan, 2, 4).contains("-noaccurate_seek -ss 8.001"));
        // Neither does Matroska without B-frames.
        let mut no_b = media(DynamicRange::Sdr, None);
        no_b.streams[0].has_b_frames = Some(false);
        let plan = Plan::build(&req, &no_b, &ff, Some(&kf)).unwrap();
        assert!(args_string(&plan, 2, 4).contains("-ss 8.001"));

        // MPEG-TS style start time: keyframe timestamps are absolute, the layout is not.
        let mut ts = media(DynamicRange::Sdr, None);
        ts.start_ms = Some(600_000);
        let kf: Vec<i64> = (0..30).map(|i| 600_000 + i * 2_000).collect();
        let plan = Plan::build(&req, &ts, &ff, Some(&kf)).unwrap();
        assert!(plan.video.as_ref().unwrap().copy);
        assert_eq!(&plan.boundaries[..3], &[0, 4_000, 8_000]);
        assert_eq!(plan.segment_count(), 15);
    }

    #[test]
    fn remux_seeks_stay_between_the_boundary_and_the_next_keyframe() {
        let kf = [0, 1_000, 1_100, 1_200, 4_000, 4_200, 9_000];
        let boundaries = [0, 1_000, 4_000, 9_000, 10_000];
        // Past the 130 ms back-off where the next keyframe allows it,
        // halfway to it where it is closer.
        assert_eq!(remux_seek_points(&boundaries, &kf, true), vec![0, 1_050, 4_100, 9_140, 10_000]);
        assert_eq!(remux_seek_points(&boundaries, &kf, false), vec![0, 1_001, 4_001, 9_001, 10_000]);

        let mut m = media(DynamicRange::Sdr, None);
        assert!(seeks_back(&m), "Matroska, B-frames unknown");
        m.streams[0].has_b_frames = Some(true);
        m.format_name = Some("avi".into());
        assert!(seeks_back(&m));
        m.format_name = Some("mpegts".into());
        assert!(!seeks_back(&m), "MPEG-TS goes on to the next keyframe");
        m.format_name = Some("mpeg".into());
        assert!(!seeks_back(&m), "MPEG-PS too");
        m.format_name = Some("mov,mp4,m4a,3gp,3g2,mj2".into());
        assert!(!seeks_back(&m), "MP4 seeks by presentation time");
        m.format_name = None;
        m.container = Some("mp4".into());
        assert!(!seeks_back(&m));
        m.container = Some("mkv".into());
        m.streams[0].has_b_frames = Some(false);
        assert!(!seeks_back(&m), "no B-frames, no back-off");
    }

    /// FFmpeg with libx264, as the tests that make clips need it.
    fn real_ffmpeg() -> bool {
        crate::testing::has_encoder("libx264")
    }

    /// First packet time of each stream kind (`v`, `a`) in an MPEG-TS file.
    fn first_packet(file: &Path, stream: &str) -> f64 {
        let out = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", stream, "-show_entries", "packet=pts_time", "-of", "csv=p=0"])
            .arg(file)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().trim_end_matches(',').parse::<f64>().ok())
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn remux_restarts_start_their_segments_on_their_boundaries() {
        if !real_ffmpeg() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("b-frames.mkv");
        // H.264 with B-frames and a keyframe every second, AC3 audio.
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=s=320x240:r=24:d=12", "-f", "lavfi", "-i", "sine=r=48000:d=12"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-bf", "2", "-g", "24", "-sc_threshold", "0"])
            .args(["-c:a", "ac3"])
            .arg(&input)
            .status()
            .unwrap();
        assert!(made.success());
        let probed = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
            .arg(&input)
            .output()
            .unwrap();
        let m = crate::probe::parse_ffprobe_json(&probed.stdout, &input).unwrap();
        assert_eq!(m.video().unwrap().has_b_frames, Some(true));

        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.video = Some(VideoRequest { mode: VideoMode::Copy, ..Default::default() });
        req.audio = Some(AudioRequest { mode: AudioMode::Transcode, ..Default::default() });
        req.segment_seconds = Some(2.0);
        req.options.throttle = false;
        let kf: Vec<i64> = (0..12).map(|s| s * 1_000).collect();
        let plan = Plan::build(&req, &m, &ff, Some(&kf)).unwrap();
        assert_eq!(&plan.boundaries[..4], &[0, 2_000, 4_000, 6_000]);

        // The whole file from the start, then from the boundary at 4 s.
        let ctx =
            ArgsContext { input: &input, encoder: None, relative_split_times: true, preset: None, shader_cache: None };
        let run = |name: &str, start: u32| {
            let out = dir.path().join(name);
            std::fs::create_dir(&out).unwrap();
            let args = plan.ffmpeg_args(&ctx, start, plan.segment_count());
            let ok = std::process::Command::new("ffmpeg").args(&args).current_dir(&out).output().unwrap();
            assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
            out
        };
        let whole = run("whole", 0);
        let resumed = run("resumed", 2);
        for n in 2..plan.segment_count() {
            let (a, b) = (whole.join(format!("{n}.ts")), resumed.join(format!("{n}.ts")));
            let (expected, got) = (first_packet(&a, "v"), first_packet(&b, "v"));
            assert!((expected - got).abs() < 0.001, "segment {n} starts at {got}, not {expected}");
        }
        // The converted audio starts with the video, not at the seek point.
        let first = resumed.join("2.ts");
        let (video, audio) = (first_packet(&first, "v"), first_packet(&first, "a"));
        assert!((audio - video).abs() < 0.1, "audio at {audio}, video at {video}");
    }

    #[test]
    fn image_subtitles_are_overlaid() {
        let ff = ffmpeg_with(vec![x264()], vec![Tonemapper::Zscale]);
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        let args = args_string(&plan, 0, 2);
        // The 4K frame goes to 1080p first, then the subtitles' canvas,
        // fitted to its width, is laid on it.
        assert!(args.contains("scale=1920:1080:flags=bicubic[base];"), "{args}");
        assert!(args.contains("[0:2]scale=1920:-1[subs];[base][subs]overlay=x=(W-w)/2:y=H-h"), "{args}");
        assert!(args.contains("[ov]format=yuv420p[vout]"), "{args}");
        assert!(!args.contains("-ss"));
    }

    #[test]
    fn text_subtitles_use_libass_with_offset() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(3), external_path: None });
        let plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        assert!(matches!(plan.burn, Some(Burn::Text { .. })));
        let args = args_string(&plan, 5, 6);
        assert!(args.contains("setpts=PTS+20.000/TB,subtitles=filename=burn.ass:original_size="), "{args}");
        assert!(args.contains("-segment_time 999999"));
    }

    #[test]
    fn text_subtitles_are_drawn_with_the_attached_fonts() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(3), external_path: None });
        let mut plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        plan.use_fonts(Some(PathBuf::from("/cache/subtitles/k.fonts")));
        let args = args_string(&plan, 0, 2);
        assert!(
            args.contains("subtitles=filename=burn.ass:fontsdir=/cache/subtitles/k.fonts:original_size="),
            "{args}"
        );
        // Picture subtitles have no fonts.
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        let mut plan = Plan::build(&req, &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        plan.use_fonts(Some(PathBuf::from("/cache/subtitles/k.fonts")));
        assert!(!args_string(&plan, 0, 2).contains("fontsdir"));
    }

    #[test]
    fn paths_in_filters_are_escaped_twice() {
        assert_eq!(filter_path(Path::new("/var/cache/bosh/k.fonts")), "/var/cache/bosh/k.fonts");
        // `'` and `\` are escaped for the option, then each backslash and the
        // `'` again for the graph; `:` once, `,` and `[` for the graph only.
        assert_eq!(filter_path(Path::new("/a'b/c:d/e,f[g]")), r"/a\\\'b/c\\:d/e\,f\[g\]");
        if cfg!(windows) {
            assert_eq!(filter_path(Path::new(r"C:\bosh\cache\k.fonts")), r"C\\:/bosh/cache/k.fonts");
        }
    }

    /// FFmpeg finds the fonts in a folder whose name needs escaping.
    #[test]
    fn ffmpeg_reads_fonts_from_an_escaped_folder() {
        if !crate::testing::has_filter("subtitles") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "it's [a], fonts; dir" } else { "it's [a], fonts; dir: x" };
        let fonts = dir.path().join(name);
        std::fs::create_dir(&fonts).unwrap();
        std::fs::write(fonts.join("0.ttf"), b"not really a font").unwrap();
        let ass = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Text\n";
        std::fs::write(dir.path().join("burn.ass"), ass).unwrap();
        let graph = format!("[0:v]subtitles=filename=burn.ass:fontsdir={}[vout]", filter_path(&fonts));
        let ran = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "verbose", "-f", "lavfi", "-i", "color=s=64x64:d=0.1"])
            .args(["-filter_complex", &graph, "-map", "[vout]", "-frames:v", "1", "-f", "null", "-"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "{log}");
        assert!(log.contains("Loading font file") && log.contains("0.ttf"), "{log}");
    }

    #[test]
    fn audio_only_job() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let req =
            JobRequest { input: "/music/a.flac".into(), audio: Some(AudioRequest::default()), ..Default::default() };
        let m = MediaInfo {
            duration_ms: Some(200_000),
            streams: vec![MediaStream {
                index: 0,
                kind: StreamKind::Audio,
                codec: "flac".into(),
                channels: Some(2),
                sample_rate: Some(96_000),
                ..Default::default()
            }],
            ..Default::default()
        };
        let plan = Plan::build(&req, &m, &ff, None).unwrap();
        let args = args_string(&plan, 0, 3);
        assert!(args.contains("-vn"));
        assert!(args.contains("-c:a aac -ac 2 -b:a 192k -ar 48000"));
    }

    /// `media` with its audio replaced by one track of `codec`.
    fn with_audio(codec: &str, channels: i64, sample_rate: i64) -> MediaInfo {
        let mut m = media(DynamicRange::Sdr, None);
        let a = &mut m.streams[1];
        (a.codec, a.channels, a.sample_rate) = (codec.into(), Some(channels), Some(sample_rate));
        m
    }

    fn audio_args(codec: AudioCodec, channels: Option<u32>, source: &MediaInfo) -> (Plan, String) {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.audio = Some(AudioRequest { codec, channels, ..Default::default() });
        let plan = Plan::build(&req, source, &ff, None).unwrap();
        let args = args_string(&plan, 0, 2);
        (plan, args)
    }

    #[test]
    fn surround_tracks_that_need_fmp4_are_converted_in_ts() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        for codec in ["flac", "opus", "alac"] {
            let media = with_audio(codec, 6, 48_000);
            let mut req = request();
            req.audio = Some(AudioRequest { mode: AudioMode::Copy, ..Default::default() });
            assert!(!Plan::build(&req, &media, &ff, None).unwrap().audio.unwrap().copy);
            req.segment_format = SegmentFormat::Fmp4;
            assert!(Plan::build(&req, &media, &ff, None).unwrap().audio.unwrap().copy);
            req.video = None;
            assert!(!Plan::build(&req, &media, &ff, None).unwrap().audio.unwrap().copy);
        }
    }

    #[test]
    fn audio_is_resampled_to_the_rate_asked_for() {
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let cd = with_audio("aac", 2, 44_100);
        let mut req = request();
        req.audio = Some(AudioRequest { sample_rate: Some(48_000), ..Default::default() });
        let args = args_string(&Plan::build(&req, &cd, &ff, None).unwrap(), 0, 2);
        assert!(args.contains("-ar 48000"), "{args}");
        // At that rate already, or not asked: as it is.
        let dvd = with_audio("aac", 2, 48_000);
        let args = args_string(&Plan::build(&req, &dvd, &ff, None).unwrap(), 0, 2);
        assert!(!args.contains("-ar "), "{args}");
        for asked in [None, Some(4_000)] {
            req.audio = Some(AudioRequest { sample_rate: asked, ..Default::default() });
            let args = args_string(&Plan::build(&req, &cd, &ff, None).unwrap(), 0, 2);
            assert!(!args.contains("-ar "), "{asked:?}: {args}");
        }
        // AAC takes 96 kHz; AC-3 doesn't.
        req.audio = Some(AudioRequest { sample_rate: Some(96_000), ..Default::default() });
        let args = args_string(&Plan::build(&req, &cd, &ff, None).unwrap(), 0, 2);
        assert!(args.contains("-ar 96000"), "{args}");
        req.audio = Some(AudioRequest { codec: AudioCodec::Ac3, sample_rate: Some(96_000), ..Default::default() });
        let args = args_string(&Plan::build(&req, &cd, &ff, None).unwrap(), 0, 2);
        assert!(!args.contains("-ar "), "{args}");
    }

    #[test]
    fn audio_is_converted_to_e_ac_3_or_ac_3_in_5_1() {
        let truehd = with_audio("truehd", 8, 48_000);
        let (plan, args) = audio_args(AudioCodec::Eac3, Some(6), &truehd);
        assert!(args.contains("-map 0:1 -c:a eac3 -ac 6 -b:a 640k"), "{args}");
        assert!(!args.contains("-ar 48000"), "already 48 kHz");
        let out = plan.audio_plan(&truehd).unwrap();
        assert_eq!((out.codec_out.as_str(), out.channels_out, out.bitrate_kbps), ("eac3", Some(6), Some(640)));

        // DTS at 96 kHz: AC-3 takes 48 kHz at most.
        let dts = with_audio("dts", 6, 96_000);
        let (_, args) = audio_args(AudioCodec::Ac3, Some(6), &dts);
        assert!(args.contains("-c:a ac3 -ac 6 -b:a 640k -ar 48000"), "{args}");

        // 7.1 asked for: the AC-3 family stops at 5.1, AAC doesn't.
        let (_, args) = audio_args(AudioCodec::Eac3, Some(8), &truehd);
        assert!(args.contains("-c:a eac3 -ac 6 -b:a 640k"), "{args}");
        let (_, args) = audio_args(AudioCodec::Aac, Some(8), &truehd);
        assert!(args.contains("-c:a aac -ac 8 -b:a 512k"), "{args}");

        // Never more channels than the source; stereo is 192 kbit/s.
        let stereo = with_audio("flac", 2, 44_100);
        let (_, args) = audio_args(AudioCodec::Eac3, Some(6), &stereo);
        assert!(args.contains("-c:a eac3 -ac 2 -b:a 192k"), "{args}");

        // Copies stay copies, and the default is still stereo AAC.
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.audio = Some(AudioRequest { mode: AudioMode::Copy, codec: AudioCodec::Eac3, ..Default::default() });
        let plan = Plan::build(&req, &with_audio("ac3", 6, 48_000), &ff, None).unwrap();
        assert!(args_string(&plan, 0, 2).contains("-c:a copy"));
        let plan = Plan::build(&req, &truehd, &ff, None).unwrap();
        assert_eq!(plan.warnings, ["truehd audio transcoded to E-AC-3"]);
        let (_, args) = audio_args(AudioCodec::default(), None, &truehd);
        assert!(args.contains("-c:a aac -ac 2 -b:a 192k"), "{args}");
    }

    #[test]
    fn surround_made_stereo_keeps_dialogue_up_front_without_clipping() {
        let track = |codec: &str, channels: i64, layout: &str| {
            let mut m = with_audio(codec, channels, 48_000);
            m.streams[1].channel_layout = Some(layout.into());
            m
        };
        // A DTS-HD MA 7.1 is decoded from its 5.1 core, made 7.1 again first.
        let mut ma = track("dts", 8, "7.1");
        ma.streams[1].profile = Some("DTS-HD MA".into());
        for (m, layout, filter) in [
            (track("eac3", 6, "5.1(side)"), "5.1(side)", DOWNMIX_51),
            (track("aac", 6, "5.1"), "5.1", DOWNMIX_51),
            (track("ac3", 5, "5.0(side)"), "5.0(side)", DOWNMIX_51),
            (track("aac", 8, "7.1"), "7.1", DOWNMIX_71),
            (ma, "7.1 DTS-HD MA", DOWNMIX_71),
        ] {
            let (plan, args) = audio_args(AudioCodec::Aac, Some(2), &m);
            assert_eq!(plan.audio.as_ref().unwrap().downmix, Some(filter), "{layout}");
            assert!(args.contains(&format!("-map 0:1 -af {filter} -c:a aac -ac 2 -b:a 192k")), "{args}");
        }
        assert!(DOWNMIX_51.contains("pan=stereo|c0=c0+c2+0.707*c4|c1=c1+c2+0.707*c5,alimiter=limit=0.794:level=false"));
        // E-AC-3 in stereo too.
        let (_, args) = audio_args(AudioCodec::Eac3, Some(2), &track("eac3", 6, "5.1(side)"));
        assert!(args.contains(&format!("-af {DOWNMIX_51} -c:a eac3 -ac 2")), "{args}");

        // Left to -ac 2: surround kept, stereo or other layouts, TrueHD
        // decoded to stereo by its decoder, an unknown layout, copies.
        let none = |m: &MediaInfo, codec: AudioCodec, channels: u32| {
            let (plan, args) = audio_args(codec, Some(channels), m);
            assert_eq!(plan.audio.as_ref().unwrap().downmix, None, "{args}");
            assert!(!args.contains(" -af "), "{args}");
        };
        none(&track("eac3", 6, "5.1(side)"), AudioCodec::Eac3, 6);
        none(&track("aac", 2, "stereo"), AudioCodec::Aac, 2);
        none(&track("aac", 4, "quad"), AudioCodec::Aac, 2);
        none(&track("aac", 8, "7.1(wide)"), AudioCodec::Aac, 2);
        none(&track("truehd", 8, "7.1"), AudioCodec::Aac, 2);
        none(&with_audio("eac3", 6, 48_000), AudioCodec::Aac, 2);
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.audio = Some(AudioRequest { mode: AudioMode::Copy, ..Default::default() });
        let plan = Plan::build(&req, &track("ac3", 6, "5.1(side)"), &ff, None).unwrap();
        assert_eq!(plan.audio.as_ref().unwrap().downmix, None);
    }

    #[test]
    fn lossless_audio_is_decoded_only_as_far_as_the_conversion_keeps() {
        let input = |args: &str| args.split(" -i ").next().unwrap().to_owned();
        // TrueHD 7.1: its 2.0 substream for stereo, its 5.1 one for 5.1.
        let truehd = with_audio("truehd", 8, 48_000);
        let (_, args) = audio_args(AudioCodec::Aac, Some(2), &truehd);
        assert!(input(&args).contains("-downmix:1 stereo"), "{args}");
        let (_, args) = audio_args(AudioCodec::Eac3, Some(6), &truehd);
        assert!(input(&args).contains("-downmix:1 5.1"), "{args}");
        // 7.1 kept (AAC): all of it.
        let (_, args) = audio_args(AudioCodec::Aac, Some(8), &truehd);
        assert!(!args.contains("-downmix"), "{args}");
        // DTS-HD Master Audio: its core, for any conversion of 5.1 or fewer.
        let mut ma = with_audio("dts", 8, 48_000);
        ma.streams[1].profile = Some("DTS-HD MA + DTS:X".into());
        let (_, args) = audio_args(AudioCodec::Eac3, Some(6), &ma);
        assert!(input(&args).contains("-core_only:1 1"), "{args}");
        // A core-only DTS track, and a copy, are left as they are.
        let (_, args) = audio_args(AudioCodec::Ac3, Some(6), &with_audio("dts", 6, 48_000));
        assert!(!args.contains("-core_only"), "{args}");
        let ff = ffmpeg_with(vec![x264()], vec![]);
        let mut req = request();
        req.audio = Some(AudioRequest { mode: AudioMode::Copy, codec: AudioCodec::Eac3, ..Default::default() });
        let plan = Plan::build(&req, &with_audio("eac3", 8, 48_000), &ff, None).unwrap();
        assert!(!args_string(&plan, 0, 2).contains("-downmix"));
    }

    /// One stream's fields as ffprobe reports them: `codec_name=eac3`, ….
    fn probe_stream(file: &Path, stream: &str, entries: &str) -> std::collections::HashMap<String, String> {
        let out = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", stream, "-show_entries"])
            .arg(format!("stream={entries}"))
            .args(["-of", "default=noprint_wrappers=1"])
            .arg(file)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
            .collect()
    }

    /// How many times [`make_sample`] tries.
    const SAMPLE_TRIES: usize = 5;

    /// Runs FFmpeg to make a test's sample, again when it crashes: FFmpeg's
    /// experimental DTS encoder (`dca`) reads past its buffer now and then
    /// and dies of SIGBUS or SIGSEGV, a few times in a hundred (FFmpeg 9 on
    /// macOS, #246). A sample that fails without crashing fails at once.
    fn make_sample(command: impl Fn() -> std::process::Command) -> std::process::Output {
        let mut tries = 0;
        loop {
            tries += 1;
            let out = command().output().unwrap();
            if out.status.success() || !crashed(&out.status) || tries == SAMPLE_TRIES {
                return out;
            }
            eprintln!("FFmpeg crashed making a sample ({:?}): trying again", out.status);
        }
    }

    /// Whether a process ended by a signal rather than exiting.
    fn crashed(status: &std::process::ExitStatus) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::process::ExitStatusExt::signal(status).is_some()
        }
        #[cfg(not(unix))]
        {
            // Windows: an access violation's exception code is the exit code.
            status.code().is_some_and(|code| code < 0)
        }
    }

    #[cfg(unix)]
    #[test]
    fn samples_are_made_again_only_when_ffmpeg_crashes() {
        let ran = std::cell::Cell::new(0);
        let script = |body: &str| {
            let body = body.to_owned();
            let ran = &ran;
            move || {
                ran.set(ran.get() + 1);
                let mut cmd = std::process::Command::new("sh");
                cmd.args(["-c", &body]);
                cmd
            }
        };
        assert!(make_sample(script("exit 0")).status.success());
        assert_eq!(ran.replace(0), 1);
        assert!(!make_sample(script("echo no >&2; exit 1")).status.success());
        assert_eq!(ran.replace(0), 1, "a plain failure isn't tried again");
        assert!(!make_sample(script("kill -BUS $$")).status.success());
        assert_eq!(ran.replace(0), SAMPLE_TRIES, "a crash is, so many times");
    }

    #[test]
    fn surround_sources_become_e_ac_3_5_1_segments() {
        if !real_ffmpeg() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        // Local samples made here: H.264 with a keyframe every second, and
        // 5.1 audio as AC-3 or DTS.
        for (name, codec) in [("ac3.mkv", "ac3"), ("dts.mkv", "dca")] {
            let input = dir.path().join(name);
            let made = make_sample(|| {
                let mut cmd = std::process::Command::new("ffmpeg");
                cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"])
                    .args(["-f", "lavfi", "-i", "testsrc2=s=320x240:r=24:d=6"])
                    .args(["-f", "lavfi", "-i", "sine=f=440:r=48000:d=6"])
                    .args(["-filter_complex", "[1:a]pan=5.1(side)|FL=c0|FR=c0|FC=c0|LFE=c0|SL=c0|SR=c0[a]"])
                    .args(["-map", "0:v", "-map", "[a]"])
                    .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "24", "-sc_threshold", "0"])
                    .args(["-c:a", codec, "-strict", "-2"])
                    .arg(&input);
                cmd
            });
            assert!(made.status.success(), "{name}: {:?} {}", made.status, String::from_utf8_lossy(&made.stderr));
            let probed = std::process::Command::new("ffprobe")
                .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
                .arg(&input)
                .output()
                .unwrap();
            let m = crate::probe::parse_ffprobe_json(&probed.stdout, &input).unwrap();
            let source = m.default_audio().unwrap();
            assert_eq!((source.codec.as_str(), source.channels), (if codec == "dca" { "dts" } else { codec }, Some(6)));

            // A remux for a TV with a 5.1 output: the video copied, the audio
            // converted to E-AC-3 5.1.
            let ff = ffmpeg_with(vec![x264()], vec![]);
            let mut req = request();
            req.video = Some(VideoRequest { mode: VideoMode::Copy, ..Default::default() });
            req.audio = Some(AudioRequest { codec: AudioCodec::Eac3, channels: Some(6), ..Default::default() });
            req.segment_seconds = Some(2.0);
            req.options.throttle = false;
            let kf: Vec<i64> = (0..6).map(|s| s * 1_000).collect();
            let plan = Plan::build(&req, &m, &ff, Some(&kf)).unwrap();
            let out = dir.path().join(name.replace(".mkv", ""));
            std::fs::create_dir(&out).unwrap();
            let ctx = ArgsContext {
                input: &input,
                encoder: None,
                relative_split_times: true,
                preset: None,
                shader_cache: None,
            };
            let args = plan.ffmpeg_args(&ctx, 0, plan.segment_count());
            let ran = std::process::Command::new("ffmpeg").args(&args).current_dir(&out).output().unwrap();
            assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));

            for n in 0..plan.segment_count() {
                let segment = out.join(format!("{n}.ts"));
                let audio = probe_stream(&segment, "a", "codec_name,channels,channel_layout,sample_rate,bit_rate");
                assert_eq!(audio.get("codec_name").map(String::as_str), Some("eac3"), "{name} {n}: {audio:?}");
                assert_eq!(audio.get("channels").map(String::as_str), Some("6"), "{name} {n}: {audio:?}");
                assert!(audio.get("channel_layout").is_some_and(|l| l.starts_with("5.1")), "{audio:?}");
                assert_eq!(audio.get("sample_rate").map(String::as_str), Some("48000"), "{name} {n}");
                assert_eq!(audio.get("bit_rate").map(String::as_str), Some("640000"), "{name} {n}");
                let video = probe_stream(&segment, "v", "codec_name");
                assert_eq!(video.get("codec_name").map(String::as_str), Some("h264"), "copied");
            }
        }
    }

    #[test]
    fn fmp4_processes_write_one_fragmented_mp4_on_stdout() {
        let ff = ffmpeg_with(vec![x264(), x265()], vec![Tonemapper::Zscale]);
        let mut req = request();
        req.segment_format = SegmentFormat::Fmp4;
        let sdr = media(DynamicRange::Sdr, None);
        let plan = Plan::build(&req, &sdr, &ff, None).unwrap();
        assert_eq!(plan.segment_format, SegmentFormat::Fmp4);
        let args = args_string(&plan, 3, 8);
        assert!(
            args.contains(
                "-f mp4 -movflags +frag_keyframe+empty_moov+default_base_moof+delay_moov+frag_discont+skip_trailer \
                 -movie_timescale 1000 -write_tmcd 0 -flush_packets 1 pipe:1"
            ),
            "{args}"
        );
        assert!(args.ends_with(" pipe:1"), "{args}");
        assert!(!args.contains("-segment"), "cut by the transcoder: {args}");
        assert!(!args.contains("hvc1"), "H.264: {args}");
        // Seeking, its absolute times and the window are those of MPEG-TS.
        assert!(args.contains("-ss 12.000") && args.contains("-output_ts_offset 12.000"), "{args}");
        assert!(args.contains("-avoid_negative_ts disabled -t 20.000"), "{args}");
        assert!(args.contains("-force_key_frames expr:gte(t,n_forced*4)"), "{args}");
        // Past the end of the sound: silence like it, for as long as there
        // is a picture. Copied sound can't be.
        let mut surround = sdr.clone();
        surround.streams[1].channel_layout = Some("5.1(side)".into());
        surround.streams[1].sample_rate = Some(48_000);
        let silent = args_string(&plan.with_silence(&surround, true), 3, 8);
        assert!(
            silent.contains(
                " -itsoffset 0.000 -f lavfi -i anullsrc=sample_rate=48000:channel_layout=5.1(side) -output_ts_offset"
            ),
            "{silent}"
        );
        assert!(silent.contains(" -map 1:0 -shortest ") && !silent.contains(" -map 0:1 "), "{silent}");
        assert!(!args_string(&plan.with_silence(&surround, false), 3, 8).contains("-shortest"));
        surround.streams[1].channel_layout = Some("stereo[x];[x]anullsink;amovie=a".into());
        surround.streams[1].channels = Some(6);
        surround.streams[1].sample_rate = Some(i64::MAX);
        let odd = args_string(&plan.with_silence(&surround, true), 3, 8);
        assert!(odd.contains(" -i anullsrc=sample_rate=48000:channel_layout=6c -output_ts_offset"), "{odd}");
        let sound = |args: &str| args[args.find("-c:a").unwrap()..].to_owned();
        assert_eq!(sound(&silent), sound(&args), "converted as the sound is");
        let mut copied = plan.clone();
        copied.audio.as_mut().unwrap().copy = true;
        assert!(!args_string(&copied.with_silence(&surround, true), 3, 8).contains("anullsrc"));
        // Encoded frames at a constant rate, as the segment muxer has them.
        assert!(args.contains("-fps_mode:v cfr -f mp4"), "{args}");

        // HEVC, encoded or copied, is tagged as Apple's players take it.
        let mut hevc = req.clone();
        hevc.video.as_mut().unwrap().codec = VideoCodec::Hevc;
        let plan = Plan::build(&hevc, &sdr, &ff, None).unwrap();
        assert!(args_string(&plan, 0, 8).contains("-tag:v hvc1 -fps_mode:v cfr -f mp4"));
        let mut copy = req.clone();
        copy.video = Some(VideoRequest { mode: VideoMode::Copy, ..Default::default() });
        let kf: Vec<i64> = (0..30).map(|i| i * 2_000).collect();
        let plan = Plan::build(&copy, &media(DynamicRange::Hdr10, None), &ff, Some(&kf)).unwrap();
        assert!(plan.video.as_ref().unwrap().copy && plan.segment_format == SegmentFormat::Fmp4);
        assert!(args_string(&plan, 2, 8).contains("-c:v copy"));
        assert!(args_string(&plan, 2, 8).contains("-tag:v hvc1 -f mp4"), "a copy keeps its timing");
        assert!(!args_string(&plan, 2, 8).contains("-fps_mode"));

        // Asked for MPEG-TS, nothing changes.
        let plan = Plan::build(&request(), &sdr, &ff, None).unwrap();
        assert_eq!(plan.segment_format, SegmentFormat::Ts);
        let args = args_string(&plan, 3, 8);
        assert!(args.contains("-f segment -segment_format mpegts") && !args.contains("movflags"), "{args}");
    }

    #[test]
    fn fmp4_is_made_for_video_dolby_vision_remuxes_included() {
        let ff = ffmpeg_with(vec![x264()], vec![Tonemapper::Zscale]);
        let kf: Vec<i64> = (0..30).map(|i| i * 2_000).collect();
        let fmp4 = |video: Option<VideoRequest>| JobRequest { video, segment_format: SegmentFormat::Fmp4, ..request() };
        // Audio only: MPEG-TS, which Apple's players take its sound in.
        let plan = Plan::build(&fmp4(None), &media(DynamicRange::Sdr, None), &ff, None).unwrap();
        assert_eq!(plan.segment_format, SegmentFormat::Ts);
        assert_eq!(plan.init_dolby_vision(&media(DynamicRange::Sdr, None)), None);

        // A remux of Dolby Vision, whatever is done with it: fMP4, its init
        // given the record the stream has once edited.
        let dv = |profile: i64| {
            let mut m = media(DynamicRange::DolbyVision, Some(profile));
            m.streams[0].dv_level = Some(6);
            m
        };
        let config = |profile, el, compat| DoviConfig { profile, level: 6, rpu: true, el, bl: true, compat };
        for (profile, mode, record, tag) in [
            (8, DolbyVisionMode::Copy, None, "hvc1"),
            (8, DolbyVisionMode::Signal, Some(config(8, false, 1)), "hvc1"),
            (7, DolbyVisionMode::To81, Some(config(8, false, 1)), "hvc1"),
            (7, DolbyVisionMode::Signal, Some(config(7, true, 1)), "hvc1"),
            (5, DolbyVisionMode::Signal, Some(config(5, false, 0)), "dvh1"),
            // Profile 5 can't be made 8.1: named as it is.
            (5, DolbyVisionMode::To81, Some(config(5, false, 0)), "dvh1"),
            (5, DolbyVisionMode::Copy, None, "hvc1"),
        ] {
            let copy = VideoRequest { mode: VideoMode::Copy, dolby_vision: mode, ..Default::default() };
            let plan = Plan::build(&fmp4(Some(copy)), &dv(profile), &ff, Some(&kf)).unwrap();
            assert_eq!(plan.segment_format, SegmentFormat::Fmp4, "{profile} {mode:?}");
            assert_eq!(plan.init_dolby_vision(&dv(profile)), Some(record), "{profile} {mode:?}");
            let args = args_string(&plan, 0, 8);
            assert!(args.contains(&format!("-tag:v {tag} -f mp4")), "{profile} {mode:?}: {args}");
            assert_eq!(plan.segment_edits().is_some(), mode == DolbyVisionMode::To81 && profile == 7);
        }
        let strip = VideoRequest { mode: VideoMode::Copy, strip_hdr10plus: true, ..Default::default() };
        let hdr10plus = media(DynamicRange::Hdr10plus, None);
        let plan = Plan::build(&fmp4(Some(strip)), &hdr10plus, &ff, Some(&kf)).unwrap();
        assert!(plan.segment_edits().is_some());
        assert_eq!(plan.segment_format, SegmentFormat::Fmp4);
        assert_eq!(plan.init_dolby_vision(&hdr10plus), None, "no Dolby Vision: FFmpeg's init as it is");
        // Dolby Vision transcoded is video like any other.
        let plan = Plan::build(&fmp4(request().video), &dv(8), &ff, None).unwrap();
        assert!(!plan.video.as_ref().unwrap().copy);
        assert_eq!(plan.segment_format, SegmentFormat::Fmp4);
        assert_eq!(plan.init_dolby_vision(&dv(8)), None);
        assert!(plan.warnings.iter().all(|w| !w.contains("MPEG-TS")), "{:?}", plan.warnings);
    }

    fn videotoolbox() -> EncoderInfo {
        EncoderInfo {
            name: "h264_videotoolbox".into(),
            codec: VideoCodec::H264,
            hardware: true,
            accel: HwAccel::Videotoolbox,
            ..x264()
        }
    }

    /// NVIDIA's GPU with its decode, scale and encode pipeline for every
    /// test clip, zimg on the CPU, and nothing of its own tone mapping or
    /// subtitles until a test says so.
    fn nvidia() -> Ffmpeg {
        let mut ff = ffmpeg_with(vec![nvenc(), x264()], vec![Tonemapper::Zscale]);
        ff.caps.gpu_pipelines = vec![GpuPipeline {
            accel: HwAccel::Nvenc,
            codecs: vec!["h264".into(), "hevc".into(), "hevc10".into()],
            ..Default::default()
        }];
        ff
    }

    /// The same on a Mac, through VideoToolbox.
    fn mac() -> Ffmpeg {
        let mut ff = ffmpeg_with(vec![videotoolbox(), x264()], vec![Tonemapper::Zscale]);
        ff.caps.hwaccels = vec!["videotoolbox".into()];
        ff.caps.gpu_pipelines = vec![GpuPipeline {
            accel: HwAccel::Videotoolbox,
            codecs: vec!["h264".into(), "hevc".into(), "hevc10".into()],
            ..Default::default()
        }];
        ff
    }

    /// Where its start-up test passed, NVIDIA's GPU tone maps HDR10 itself
    /// in Automatic, from its decoder into NVENC, in place of zimg; the CPU
    /// takes over for a software encoder standing in, or the CPU's decoding.
    /// Its status names it.
    #[test]
    fn nvidias_gpu_tone_maps_hdr_itself_where_its_test_passed() {
        let mut ff = nvidia();
        let mut hdr10 = ten_bit(media(DynamicRange::Hdr10, None));
        hdr10.streams[0].hdr10_metadata = Some(true);
        // As before without the test passed: scaled by CUDA, zimg.
        let plan = Plan::build(&request(), &hdr10, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().tonemap, Some(Tonemapper::Zscale));
        assert!(!plan.tonemaps_on_own_gpu());

        ff.caps.cuda_tonemap = true;
        let plan = Plan::build(&request(), &hdr10, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.tonemap), (Pipeline::Gpu(HwAccel::Nvenc), Some(Tonemapper::Cuda)));
        assert!(plan.tonemaps_on_own_gpu());
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-hwaccel cuda -hwaccel_output_format cuda -extra_hw_frames 8"), "{args}");
        assert!(
            args.contains(
                "[0:0]setparams=color_trc=smpte2084:color_primaries=bt2020:colorspace=bt2020nc,\
                 scale_cuda=w=1920:h=1080:format=p010le,tonemap_cuda=tonemap=bt2390:tonemap_mode=max:desat=0:apply_dovi=0\
                 :t=bt709:m=bt709:p=bt709:format=nv12[vout]"
            ),
            "{args}"
        );
        assert!(args.contains("-c:v h264_nvenc") && !args.contains("zscale"), "{args}");
        let shown = plan.video_plan(&hdr10, None).unwrap();
        assert_eq!((shown.tonemap, shown.pipeline.as_deref()), (Some(Tonemapper::Cuda), Some("gpu")));
        let json = serde_json::to_string(&shown).unwrap();
        assert!(json.contains(r#""tonemap":"tonemap_cuda""#), "{json}");

        // x264 standing in: zimg, from frames CUDA scaled.
        let x264 = x264();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&x264),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let args: Vec<String> = plan.ffmpeg_args(&ctx, 0, 2).iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let args = args.join(" ");
        assert!(
            args.contains("scale_cuda=w=1920:h=1080:format=p010le,hwdownload") && args.contains("zscale="),
            "{args}"
        );
        assert!(!args.contains("tonemap_cuda"), "{args}");
        let shown = plan.video_plan(&hdr10, Some(&x264)).unwrap();
        assert_eq!(shown.tonemap, Some(Tonemapper::Zscale));
        // The CPU decoding: zimg from frames it decoded.
        let on_cpu = plan.without_gpu_decoding();
        let v = on_cpu.video.as_ref().unwrap();
        assert_eq!(
            (v.pipeline, v.tonemap, v.hw_decode.as_deref()),
            (Pipeline::Software, Some(Tonemapper::Zscale), None)
        );
        assert!(!args_string(&on_cpu, 0, 2).contains("tonemap_cuda"));

        // Without HDR10's brightness: from 1000 cd/m², in tens of them.
        hdr10.streams[0].hdr10_metadata = Some(false);
        let args = args_string(&Plan::build(&request(), &hdr10, &ff, None).unwrap(), 0, 2);
        assert!(args.contains("tonemap_cuda=tonemap=bt2390:tonemap_mode=max:desat=0:apply_dovi=0:peak=100:"), "{args}");
        hdr10.streams[0].hdr10_metadata = Some(true);

        // Profile 5 reshaped by its metadata, without a word of off colors;
        // zimg taking over, which doesn't reshape it, says so again; Pley's
        // tonemapx does, and says nothing.
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let plan = Plan::build(&request(), &p5, &ff, None).unwrap();
        assert!(plan.tonemaps_on_own_gpu());
        let off = |p: &Plan| p.warnings.iter().filter(|w| *w == crate::ffmpeg::DOLBY_VISION_P5_OFF_COLORS).count();
        assert_eq!((off(&plan), off(&plan.without_gpu_tonemapping())), (0, 1));
        let mut pley = with_tonemapx(nvidia());
        pley.caps.cuda_tonemap = true;
        let on_cpu = Plan::build(&request(), &p5, &pley, None).unwrap().without_gpu_tonemapping();
        assert_eq!((off(&on_cpu), on_cpu.video.unwrap().cpu_tonemap.reshapes()), (0, true));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("tonemap_cuda=tonemap=bt2390:tonemap_mode=max:desat=0:t=bt709"), "{args}");

        // HLG, profile 8.1 by its HDR10 base layer and HDR10+ by HDR10's
        // metadata too; not profile 8.2, whose frames are tagged neither PQ
        // nor HLG, which the tone mapper refuses.
        let mut hlg = ten_bit(media(DynamicRange::Hlg, None));
        hlg.streams[0].color_transfer = Some("arib-std-b67".into());
        let p81 = ten_bit(media(DynamicRange::DolbyVision, Some(8)));
        let mut plus = ten_bit(media(DynamicRange::Hdr10plus, None));
        (plus.streams[0].hdr10plus, plus.streams[0].hdr10_metadata) = (Some(true), Some(true));
        for source in [&hlg, &p81, &plus] {
            let plan = Plan::build(&request(), source, &ff, None).unwrap();
            assert!(plan.tonemaps_on_own_gpu(), "{:?}", source.streams[0].dynamic_range());
            let args = args_string(&plan, 0, 2);
            assert!(args.contains(":apply_dovi=0:t=bt709") && !args.contains("zscale"), "{args}");
        }
        // Profile 8.1 whose base layer says nothing of its brightness is
        // tone mapped from 1000 cd/m², as HDR10 is, not PQ's 10,000.
        let mut p81_unknown = p81.clone();
        p81_unknown.streams[0].hdr10_metadata = Some(false);
        let args = args_string(&Plan::build(&request(), &p81_unknown, &ff, None).unwrap(), 0, 2);
        assert!(args.contains("tonemap_cuda=tonemap=bt2390:tonemap_mode=max:desat=0:apply_dovi=0:peak=100:"), "{args}");
        let mut p82 = p81.clone();
        p82.streams[0].dv_bl_compat = Some(2);
        p82.streams[0].color_transfer = Some("bt709".into());
        assert!(!Plan::build(&request(), &p82, &ff, None).unwrap().tonemaps_on_own_gpu());

        // Not in libplacebo's place, nor where another is asked for, nor
        // interlaced, nor where the CPU has no tone mapping to take over.
        let mut placebo = nvidia();
        placebo.caps.cuda_tonemap = true;
        placebo.caps.tonemappers = vec![Tonemapper::Libplacebo, Tonemapper::Zscale];
        let v = Plan::build(&request(), &hdr10, &placebo, None).unwrap().video.unwrap();
        assert_eq!(v.tonemap, Some(Tonemapper::Libplacebo));
        let mut zscale = request();
        zscale.options.tonemap = TonemapMode::Zscale;
        assert_eq!(Plan::build(&zscale, &hdr10, &ff, None).unwrap().video.unwrap().tonemap, Some(Tonemapper::Zscale));
        let mut interlaced = hdr10.clone();
        interlaced.streams[0].interlaced = Some(true);
        assert!(!Plan::build(&request(), &interlaced, &ff, None).unwrap().tonemaps_on_own_gpu());
        let mut no_cpu = nvidia();
        no_cpu.caps.cuda_tonemap = true;
        no_cpu.caps.tonemappers = vec![];
        assert!(!Plan::build(&request(), &hdr10, &no_cpu, None).unwrap().tonemaps_on_own_gpu());
        // Subtitles it can't lay on keep it to the CPU.
        let mut req = request();
        req.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        assert!(!Plan::build(&req, &hdr10, &ff, None).unwrap().tonemaps_on_own_gpu());
        ff.caps.cuda_overlay = true;
        let plan = Plan::build(&req, &hdr10, &ff, None).unwrap();
        assert!(plan.tonemaps_on_own_gpu());
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("overlay_cuda=") && args.contains("tonemap_cuda="), "{args}");
    }

    /// NVIDIA's GPU lays subtitles on SDR itself where its start-up tests
    /// passed: pictures uploaded for `overlay_cuda`, fitted and placed as
    /// the CPU's overlay places them, text drawn by `subtitles_cuda`.
    #[test]
    fn nvidias_gpu_lays_subtitles_on_where_its_tests_passed() {
        let mut ff = nvidia();
        let sdr = media(DynamicRange::Sdr, None);
        let mut pictures = request();
        pictures.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        let mut text = request();
        text.subtitle = Some(SubtitleBurnRequest { stream_index: Some(3), external_path: None });
        for req in [&pictures, &text] {
            assert_eq!(Plan::build(req, &sdr, &ff, None).unwrap().video.unwrap().pipeline, Pipeline::Software);
        }
        ff.caps.cuda_overlay = true;
        let plan = Plan::build(&pictures, &sdr, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Gpu(HwAccel::Nvenc));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains(&CUDA_UPLOAD_DECODE.join(" ")), "{args}");
        assert!(
            args.contains(
                "[0:2]scale=1920:-2,crop=iw:'min(ih,1080)':0:'ih-oh',format=yuva420p,hwupload=extra_hw_frames=16[subs];\
                 [0:0]scale_cuda=w=1920:h=1080:format=nv12[base];[base][subs]overlay_cuda=\
                 x=(main_w-overlay_w)/2:y=main_h-overlay_h:eof_action=pass:repeatlast=0[vout]"
            ),
            "{args}"
        );
        // Text needs its own test.
        assert_eq!(Plan::build(&text, &sdr, &ff, None).unwrap().video.unwrap().pipeline, Pipeline::Software);
        ff.caps.cuda_subtitles = true;
        let plan = Plan::build(&text, &sdr, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Gpu(HwAccel::Nvenc));
        let args = args_string(&plan, 2, 4);
        let offset = secs(plan.boundaries[2]);
        assert!(
            args.contains(&format!(
                "[0:0]scale_cuda=w=1920:h=1080:format=nv12,setpts=PTS+{offset}/TB,subtitles_cuda=filename=burn.ass\
                 :original_size=3840x2160,setpts=PTS-{offset}/TB[vout]"
            )),
            "{args}"
        );
        assert!(!args.contains("-init_hw_device"), "{args}");
        // Where its filter fails on the video, the CPU lays them on, as
        // where the start-up tests had failed: NVIDIA's decoder and encoder
        // kept, the frames through memory.
        for req in [&pictures, &text] {
            let plan = Plan::build(req, &sdr, &ff, None).unwrap();
            let on_cpu = plan.without_own_gpu_filters();
            assert!(plan.burns_on_own_gpu() && !on_cpu.burns_on_own_gpu());
            let untested = Plan::build(req, &sdr, &nvidia(), None).unwrap();
            assert_eq!(args_string(&on_cpu, 2, 4), args_string(&untested, 2, 4));
            assert_eq!(on_cpu.video_plan(&sdr, None), untested.video_plan(&sdr, None));
        }
        // Without subtitles, nothing of the kind.
        assert!(!Plan::build(&request(), &sdr, &ff, None).unwrap().burns_on_own_gpu());
    }

    /// On a Mac, Metal tone maps HDR between VideoToolbox's decoder and its
    /// encoder where its start-up test passed, and lays subtitles on:
    /// pictures on a transparent picture of the frame's size, uploaded to
    /// VideoToolbox's device, text drawn by libass on the frames.
    #[test]
    fn the_macs_gpu_tone_maps_and_lays_subtitles_on_with_metal() {
        let mut ff = mac();
        let mut hdr10 = ten_bit(media(DynamicRange::Hdr10, None));
        hdr10.streams[0].hdr10_metadata = Some(true);
        hdr10.streams[0].color_transfer = Some("smpte2084".into());
        hdr10.streams[0].color_primaries = Some("bt2020".into());
        hdr10.streams[0].color_space = Some("bt2020nc".into());
        assert!(!Plan::build(&request(), &hdr10, &ff, None).unwrap().tonemaps_on_own_gpu());
        ff.caps.vt_tonemap = true;
        let plan = Plan::build(&request(), &hdr10, &ff, None).unwrap();
        let v = plan.video.as_ref().unwrap();
        assert_eq!((v.pipeline, v.tonemap), (Pipeline::Gpu(HwAccel::Videotoolbox), Some(Tonemapper::Videotoolbox)));
        let args = args_string(&plan, 0, 2);
        assert!(args.contains("-y -hwaccel videotoolbox -hwaccel_output_format videotoolbox_vld -readrate"), "{args}");
        assert!(
            args.contains(
                "[0:0]tonemap_videotoolbox=w=1920:h=1080:lut=1:apply_dovi=0:t=bt709:m=bt709:p=bt709:r=tv:format=nv12[vout]"
            ),
            "{args}"
        );
        let shown = plan.video_plan(&hdr10, None).unwrap();
        assert_eq!(shown.tonemap, Some(Tonemapper::Videotoolbox));
        // The CPU decoding: zimg, from frames that came whole.
        let v = plan.without_gpu_decoding().video.unwrap();
        assert_eq!((v.tonemap, v.gpu_scale), (Some(Tonemapper::Zscale), None));
        // With tonemap_lut, the table the GPU reads, for HLG too; profile 5
        // by the GPU's curve for it, reshaped.
        let mut table = with_tonemapx(mac());
        (table.caps.vt_tonemap, table.caps.tonemap_lut) = (true, true);
        let mut hlg = ten_bit(media(DynamicRange::Hlg, None));
        hlg.streams[0].color_transfer = Some("arib-std-b67".into());
        for source in [&hdr10, &hlg] {
            let plan = Plan::build(&request(), source, &table, None).unwrap();
            assert!(plan.tonemaps_on_own_gpu());
            let on_cpu = plan.without_gpu_decoding();
            let args = args_string(&on_cpu, 0, 2);
            assert!(
                args.contains("tonemap_lut=w=1920:h=1080:apply_dovi=0:format=yuv420p,format=yuv420p[vout]"),
                "{args}"
            );
            assert_eq!(on_cpu.video_plan(source, None).unwrap().tonemap, Some(Tonemapper::TonemapLut));
        }
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let on_cpu = Plan::build(&request(), &p5, &table, None).unwrap().without_gpu_decoding();
        assert!(on_cpu.warnings.is_empty(), "{:?}", on_cpu.warnings);
        assert!(args_string(&on_cpu, 0, 2).contains(&tonemapx(None, true, false)));
        // Profile 5: BT.2390 on the GPU, reshaped.
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let plan = Plan::build(&request(), &p5, &ff, None).unwrap();
        assert!(plan.tonemaps_on_own_gpu());
        let args = args_string(&plan, 0, 2);
        assert!(
            args.contains("tonemap_videotoolbox=w=1920:h=1080:tonemap=bt2390:tonemap_mode=max:desat=0:t="),
            "{args}"
        );
        // Profile 7 made from its base layer: its HDR10, by the table.
        let mut fel = ten_bit(media(DynamicRange::DolbyVision, Some(7)));
        fel.streams[0].dv_el = Some(DolbyVisionLayer::Fel);
        let args = args_string(&Plan::build(&request(), &fel, &ff, None).unwrap(), 0, 2);
        assert!(args.contains("lut=1:apply_dovi=0:t="), "{args}");

        // Pictures and text, each where its test passed.
        let mut pictures = request();
        pictures.subtitle = Some(SubtitleBurnRequest { stream_index: Some(2), external_path: None });
        let mut text = request();
        text.subtitle = Some(SubtitleBurnRequest { stream_index: Some(3), external_path: None });
        let sdr = media(DynamicRange::Sdr, None);
        assert_eq!(Plan::build(&pictures, &sdr, &ff, None).unwrap().video.unwrap().pipeline, Pipeline::Software);
        assert!(!Plan::build(&text, &hdr10, &ff, None).unwrap().tonemaps_on_own_gpu());
        (ff.caps.vt_overlay, ff.caps.vt_subtitles) = (true, true);
        // Text over SDR: drawn on the frames in their own memory.
        let plan = Plan::build(&text, &sdr, &ff, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().pipeline, Pipeline::Gpu(HwAccel::Videotoolbox));
        let args = args_string(&plan, 0, 2);
        assert!(
            args.contains(
                "[0:0]scale_vt=w=1920:h=1080:format=nv12,setpts=PTS+0.000/TB,subtitles_videotoolbox=filename=burn.ass\
                 :original_size=3840x2160,setpts=PTS-0.000/TB[vout]"
            ),
            "{args}"
        );
        assert!(!args.contains("-init_hw_device"), "{args}");
        let args = args_string(&Plan::build(&pictures, &sdr, &ff, None).unwrap(), 0, 2);
        assert!(args.contains("-init_hw_device videotoolbox=vt -filter_hw_device vt -hwaccel videotoolbox"), "{args}");
        assert!(
            args.contains(
                "[0:2]scale=1920:-2,crop=iw:'min(ih,1080)':0:'ih-oh',format=bgra,pad=1920:1080:0:'oh-ih':color=black@0,\
                 hwupload[subs];[0:0]scale_vt=w=1920:h=1080:format=nv12[base];\
                 [base][subs]overlay_videotoolbox=eof_action=pass:repeatlast=0[vout]"
            ),
            "{args}"
        );
        let plan = Plan::build(&text, &hdr10, &ff, None).unwrap();
        assert!(plan.tonemaps_on_own_gpu());
        let args = args_string(&plan, 0, 2);
        assert!(
            args.contains(
                "[0:0]tonemap_videotoolbox=w=1920:h=1080:lut=1:apply_dovi=0:t=bt709:m=bt709:p=bt709:r=tv:format=nv12,\
                 setpts=PTS+0.000/TB,subtitles_videotoolbox=filename=burn.ass:original_size=3840x2160,\
                 setpts=PTS-0.000/TB[vout]"
            ),
            "{args}"
        );

        // A conversion with x264 standing in: scaled and tone mapped on the CPU.
        let plan = Plan::build(&request(), &hdr10, &ff, None).unwrap();
        let x264 = x264();
        let ctx = ArgsContext {
            input: Path::new("/media/movie.mkv"),
            encoder: Some(&x264),
            relative_split_times: true,
            preset: None,
            shader_cache: None,
        };
        let args = plan.file_args(&ctx, &hdr10, Path::new("/work/conversions/abc.mkv.part"), FileContainer::Matroska);
        let args = args.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
        assert!(args.contains("zscale=") && args.contains("-c:v libx264"), "{args}");
        assert!(!args.contains("tonemap_videotoolbox") && !args.contains("scale_vt"), "{args}");

        // Frames tagged neither PQ nor HLG (profile 8.2, over SDR), which
        // the GPU's tone mapper refuses: the CPU's.
        let mut p82 = ten_bit(media(DynamicRange::DolbyVision, Some(8)));
        p82.streams[0].dv_bl_compat = Some(2);
        p82.streams[0].color_transfer = Some("bt709".into());
        assert!(!Plan::build(&request(), &p82, &ff, None).unwrap().tonemaps_on_own_gpu());
    }

    /// `ff` whose CPU tone maps with Pley's FFmpeg's tonemapx.
    fn with_tonemapx(mut ff: Ffmpeg) -> Ffmpeg {
        ff.caps.tonemapx = true;
        ff.caps.ffmpeg_version = Some("9.1-pley".into());
        ff
    }

    /// `m` tagged PQ and BT.2020, with HDR10 metadata giving `peak`.
    fn mastered(mut m: MediaInfo, peak: Option<u32>) -> MediaInfo {
        let v = &mut m.streams[0];
        (v.hdr10_metadata, v.hdr10_peak, v.bit_depth) = (Some(peak.is_some()), peak, Some(10));
        (v.color_transfer, v.color_primaries) = (Some("smpte2084".into()), Some("bt2020".into()));
        v.color_space = Some("bt2020nc".into());
        m
    }

    #[test]
    fn tonemapx_is_never_told_a_peak_that_turns_highlights_dark() {
        for (peak, told) in [
            (None, 100.0),
            (Some(0), 100.0),
            (Some(250), 100.0),
            (Some(1000), 100.0),
            (Some(1234), 123.4),
            (Some(4000), 400.0),
            (Some(65_535), 1000.0),
        ] {
            assert_eq!(tonemapx(peak, false, false), format!("{TONEMAPX}:peak={told}:apply_dovi=0:format=yuv420p"));
        }
        // Profile 5's own is in the metadata it is reshaped by, which stops
        // the process on P010 frames made NV12.
        assert_eq!(tonemapx(None, true, false), format!("{TONEMAPX}:format=yuv420p"));
        assert_eq!(tonemapx(None, true, true), format!("{TONEMAPX}:format=yuv420p"));
        assert_eq!(tonemapx(None, false, true), format!("{TONEMAPX}:peak=100:apply_dovi=0:format=nv12"));
    }

    /// The CPU tone maps with tonemapx where FFmpeg has it, at the output's
    /// size: HDR10, HDR10+ and Dolby Vision over an HDR10 base layer, by the
    /// peak their HDR10 metadata gives. HLG and frames tagged SDR stay with
    /// zimg's chain. A job's status names the filter.
    #[test]
    fn the_cpu_tone_maps_pq_with_tonemapx() {
        let ff = with_tonemapx(ffmpeg_with(vec![x264()], vec![Tonemapper::Zscale]));
        let mut p7 = media(DynamicRange::DolbyVision, Some(7));
        p7.streams[0].dv_el = Some(DolbyVisionLayer::Fel);
        for source in [
            media(DynamicRange::Hdr10, None),
            media(DynamicRange::Hdr10plus, None),
            media(DynamicRange::DolbyVision, Some(8)),
            p7,
        ] {
            let source = mastered(source, Some(4000));
            let plan = Plan::build(&request(), &source, &ff, None).unwrap();
            let args = args_string(&plan, 0, 2);
            let curve = tonemapx(Some(4000), false, false);
            assert!(
                args.contains(&format!("[0:0]scale=1920:1080:flags=bicubic,{curve},format=yuv420p[vout]")),
                "{args}"
            );
            let shown = plan.video_plan(&source, None).unwrap();
            assert_eq!(shown.tonemap, Some(Tonemapper::Tonemapx));
            assert!(serde_json::to_string(&shown).unwrap().contains(r#""tonemap":"tonemapx""#));
        }
        // Kept at its size: nothing scales.
        let hdr10 = mastered(media(DynamicRange::Hdr10, None), None);
        let mut whole = request();
        whole.video.as_mut().unwrap().max_height = None;
        let args = args_string(&Plan::build(&whole, &hdr10, &ff, None).unwrap(), 0, 2);
        assert!(args.contains(&format!("[0:0]{},format=yuv420p[vout]", tonemapx(None, false, false))), "{args}");

        let mut hlg = mastered(media(DynamicRange::Hlg, None), None);
        hlg.streams[0].color_transfer = Some("arib-std-b67".into());
        let mut p84 = mastered(media(DynamicRange::DolbyVision, Some(8)), None);
        (p84.streams[0].dv_bl_compat, p84.streams[0].color_transfer) = (Some(4), Some("arib-std-b67".into()));
        let mut p82 = mastered(media(DynamicRange::DolbyVision, Some(8)), None);
        (p82.streams[0].dv_bl_compat, p82.streams[0].color_transfer) = (Some(2), Some("bt709".into()));
        // Tagged HLG by its frames, whatever Dolby Vision's record says.
        let mut misnamed = p84.clone();
        misnamed.streams[0].dv_bl_compat = None;
        for source in [&hlg, &p84, &misnamed, &p82] {
            let plan = Plan::build(&request(), source, &ff, None).unwrap();
            let args = args_string(&plan, 0, 2);
            assert!(args.contains(&format!("[0:0]{},format=yuv420p[vout]", zscale_tonemap(1920, 1080))), "{args}");
            assert_eq!(plan.video_plan(source, None).unwrap().tonemap, Some(Tonemapper::Zscale));
        }
    }

    /// Frames a GPU decoded and scaled come in P010, and go on in NV12 as
    /// tonemapx makes them, except profile 5's, which it reshapes from
    /// planar ones.
    #[test]
    fn tonemapx_takes_the_gpus_frames_as_they_come() {
        let ff = with_tonemapx(nvidia());
        let hdr10 = mastered(media(DynamicRange::Hdr10, None), Some(1000));
        let args = args_string(&Plan::build(&request(), &hdr10, &ff, None).unwrap(), 0, 2);
        let scaled = "scale_cuda=w=1920:h=1080:format=p010le,hwdownload,format=p010le";
        let curve = tonemapx(Some(1000), false, true);
        assert!(args.contains(&format!("[0:0]{scaled},{curve},format=nv12[vout]")), "{args}");
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let plan = Plan::build(&request(), &p5, &ff, None).unwrap();
        let tags = untagged_hdr_fix(&p5.streams[0]).unwrap();
        let args = args_string(&plan, 0, 2);
        let curve = tonemapx(None, true, true);
        assert!(args.contains(&format!("[0:0]{scaled},{tags},{curve},format=yuv420p[vout]")), "{args}");
    }

    /// Profile 5 is reshaped by Pley's tonemapx, from a decoder that brings
    /// its metadata: not Quick Sync's, and Rockchip's where its start-up
    /// test saw it. libplacebo on a CPU's Vulkan gives it up. No other
    /// tonemapx is given it, and it is then decoded as before.
    #[test]
    fn tonemapx_reshapes_profile_5_where_its_metadata_comes() {
        let p5 = ten_bit(media(DynamicRange::DolbyVision, Some(5)));
        let ff = with_tonemapx(ffmpeg_with(vec![x264()], vec![Tonemapper::Zscale, Tonemapper::Libplacebo]));
        let plan = Plan::build(&request(), &p5, &ff, None).unwrap();
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        assert_eq!(plan.video_plan(&p5, None).unwrap().tonemap, Some(Tonemapper::Tonemapx));
        let curve = tonemapx(None, true, false);
        assert!(args_string(&plan, 0, 2).contains(&format!("scale=1920:1080:flags=bicubic,{curve}")));

        let mut qsv = with_tonemapx(intel(HwAccel::Qsv, false));
        qsv.caps.tonemappers = vec![Tonemapper::Zscale];
        assert!(!Plan::build(&request(), &p5, &qsv, None).unwrap().decodes_on_quick_sync());
        let hdr10 = mastered(media(DynamicRange::Hdr10, None), Some(1000));
        assert!(Plan::build(&request(), &hdr10, &qsv, None).unwrap().decodes_on_quick_sync());

        let mut rk = with_tonemapx(rockchip(&["hevc", "hevc10"], &["hevc10"]));
        let decoder = |ff: &Ffmpeg| Plan::build(&request(), &p5, ff, None).unwrap().video.unwrap().hw_decode;
        assert_eq!(decoder(&rk), None);
        rk.caps.rkmpp_dovi = true;
        assert_eq!(decoder(&rk).as_deref(), Some("rkmpp"));

        rk.caps.rkmpp_dovi = false;
        rk.caps.ffmpeg_version = Some("7.1.3-Jellyfin".into());
        let plan = Plan::build(&request(), &p5, &rk, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().hw_decode.as_deref(), Some("rkmpp"));
        assert!(plan.warnings.iter().any(|w| w == crate::ffmpeg::DOLBY_VISION_P5_OFF_COLORS));
        assert!(args_string(&plan, 0, 2).contains(&tonemapx(None, false, true)));
    }

    /// Media info that doesn't say HDR10's peak, or its metadata, has the
    /// first frames read again only for a tone mapper told either.
    #[test]
    fn hdr10_metadata_is_wanted_only_where_a_tone_mapper_is_told_it() {
        let cpu = with_tonemapx(ffmpeg_with(vec![x264()], vec![Tonemapper::Zscale]));
        let zimg = ffmpeg_with(vec![x264()], vec![Tonemapper::Zscale]);
        let opencl = ffmpeg_with(vec![x264()], vec![Tonemapper::Opencl]);
        let placebo = with_tonemapx(ffmpeg_with(vec![x264()], vec![Tonemapper::Libplacebo]));
        let wants = |ff: &Ffmpeg, m: &MediaInfo| Plan::build(&request(), m, ff, None).unwrap().wants_hdr10_metadata(m);
        let mut m = ten_bit(media(DynamicRange::Hdr10, None));
        for (metadata, peak, on_cpu, on_opencl) in [
            (None, None, true, true),
            (Some(true), None, true, false),
            (Some(true), Some(1000), false, false),
            (Some(false), None, true, false),
            (Some(false), Some(1500), false, false),
        ] {
            (m.streams[0].hdr10_metadata, m.streams[0].hdr10_peak) = (metadata, peak);
            assert_eq!((wants(&cpu, &m), wants(&opencl, &m)), (on_cpu, on_opencl), "{metadata:?} {peak:?}");
            assert!(!wants(&zimg, &m) && !wants(&placebo, &m), "{metadata:?} {peak:?}");
        }
        // NVIDIA's reads the peak itself; the CPU taking over is told it.
        let mut cuda = nvidia();
        cuda.caps.cuda_tonemap = true;
        (m.streams[0].hdr10_metadata, m.streams[0].hdr10_peak) = (Some(true), None);
        assert_eq!(Plan::build(&request(), &m, &cuda, None).unwrap().video.unwrap().tonemap, Some(Tonemapper::Cuda));
        assert!(!wants(&cuda, &m) && wants(&with_tonemapx(cuda), &m));
        // Taking over, it goes on from the GPU's 1000 cd/m² where there is
        // no mastering display, and by the peak where there is.
        let mut cuda = with_tonemapx(nvidia());
        cuda.caps.cuda_tonemap = true;
        for (metadata, told) in [(false, None), (true, Some(4000))] {
            (m.streams[0].hdr10_metadata, m.streams[0].hdr10_peak) = (Some(metadata), Some(4000));
            let cpu = Plan::build(&request(), &m, &cuda, None).unwrap().without_gpu_tonemapping();
            assert!(args_string(&cpu, 0, 2).contains(&tonemapx(told, false, true)), "{}", args_string(&cpu, 0, 2));
        }
        // The Mac's GPU reads the light levels, so the CPU is told them.
        let mut mac = with_tonemapx(mac());
        mac.caps.vt_tonemap = true;
        m.streams[0].hdr10_metadata = Some(false);
        let plan = Plan::build(&request(), &m, &mac, None).unwrap();
        assert_eq!(plan.video.as_ref().unwrap().tonemap, Some(Tonemapper::Videotoolbox));
        assert!(args_string(&plan.without_gpu_tonemapping(), 0, 2).contains(":peak=400:"));
        // Dolby Vision on OpenCL goes by its own metadata.
        assert!(!wants(&opencl, &ten_bit(media(DynamicRange::DolbyVision, Some(8)))));
        // Nor for what isn't HDR10, or isn't the first video, whose frames
        // are the ones read.
        assert!(!wants(&cpu, &ten_bit(media(DynamicRange::DolbyVision, Some(5)))));
        assert!(!wants(&cpu, &ten_bit(media(DynamicRange::Hlg, None))));
    }
}
