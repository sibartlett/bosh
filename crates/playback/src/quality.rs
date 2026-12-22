//! Quality (playback.md#quality): Pley's menu, the qualities a copy offers,
//! the server's own quality for a copy it converts, what a conversion at a
//! quality is asked for, and the sizes a stream comes in for a player that
//! moves between them (playback.md#several-sizes). The numbers are Pley's
//! (its `docs/QUALITY.md` and its server's `playback.rs`).

use transcoder_api::{VariantRequest, VideoRequest, default_video_kbps};

/// What a person chose in the Quality menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quality {
    /// The file as it is, converting only what the device can't play.
    Original,
    /// Original until it doesn't play well (playback.md#automatic).
    Auto,
    /// A ceiling on bitrate and lines.
    Fixed(QualityId),
}

impl Quality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Auto => "auto",
            Self::Fixed(id) => id.as_str(),
        }
    }

    /// By its id in the menu; `None` for one this server doesn't know.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "original" => Some(Self::Original),
            "auto" => Some(Self::Auto),
            _ => QualityId::named(name).map(Self::Fixed),
        }
    }
}

/// One of the menu's fixed qualities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum QualityId {
    M30,
    M15,
    M20,
    M12,
    M8,
    M4,
    M2,
}

impl QualityId {
    /// The menu's fixed qualities, in its order.
    pub const ALL: [Self; 7] = [Self::M30, Self::M15, Self::M20, Self::M12, Self::M8, Self::M4, Self::M2];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::M30 => "30m",
            Self::M15 => "15m",
            Self::M20 => "20m",
            Self::M12 => "12m",
            Self::M8 => "8m",
            Self::M4 => "4m",
            Self::M2 => "2m",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|q| q.as_str() == name)
    }

    /// Its bitrate, kbit/s: sound and video together.
    pub fn kbps(self) -> u32 {
        match self {
            Self::M30 => 30_000,
            Self::M15 => 15_000,
            Self::M20 => 20_000,
            Self::M12 => 12_000,
            Self::M8 => 8_000,
            Self::M4 => 4_000,
            Self::M2 => 2_000,
        }
    }

    /// Its box's height: 2160, 1080, 720 or 480.
    pub fn lines(self) -> u32 {
        match self {
            Self::M30 | Self::M15 => 2160,
            Self::M20 | Self::M12 | Self::M8 => 1080,
            Self::M4 => 720,
            Self::M2 => 480,
        }
    }
}

/// What a copy is, for its qualities: its video's size and its bitrate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CopySize {
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// Bits a second, sound and video.
    pub bitrate: Option<i64>,
}

impl CopySize {
    /// Its bitrate in kbit/s, when known.
    pub fn kbps(self) -> Option<u32> {
        self.bitrate.filter(|b| *b > 0).map(|b| u32::try_from(b / 1000).unwrap_or(u32::MAX))
    }

    /// The lines it's named by, when its size is known: both its sides.
    /// One side alone may be a portrait copy's long one, which would name
    /// it too big, so it names nothing.
    pub fn lines(self) -> Option<u32> {
        (self.width.unwrap_or(0) > 0 && self.height.unwrap_or(0) > 0).then(|| lines(self.width, self.height))
    }
}

/// A quality a copy offers: its id, and the bitrate and lines it plays at
/// for that copy, by which clients name it ("8 Mbps 720p" for a 720p
/// copy's `8m`). The lines are `None` for a copy whose size isn't known:
/// it's named by its bitrate alone ("8 Mbps").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offered {
    pub id: QualityId,
    pub kbps: u32,
    pub lines: Option<u32>,
}

/// The lines qualities are named by for a `width`×`height` video: 2160,
/// 1080, 720 or 480, by its width too (a 1920×800 film is 1080p); 1080
/// when neither is known.
pub fn lines(width: Option<i64>, height: Option<i64>) -> u32 {
    // Measured as a landscape picture: a portrait one's lines are its
    // width.
    let (w, h) = match (width.unwrap_or(0), height.unwrap_or(0)) {
        (w, h) if w > 0 && h > w => (h, w),
        size => size,
    };
    if w >= 3800 || h >= 2100 {
        2160
    } else if w >= 1800 || h >= 1000 || (w <= 0 && h <= 0) {
        1080
    } else if w >= 1200 || h >= 700 {
        720
    } else {
        480
    }
}

/// The fixed qualities a copy offers (playback.md#quality): each that
/// makes it smaller, with fewer lines or at most 80 % of its bitrate (every
/// one when neither is known), named by the copy's own lines when it's
/// shorter, and by no lines when its size isn't known
/// ([`CopySize::lines`]); once for each bitrate and lines, tallest first
/// then highest (by the quality's own lines where the copy's aren't
/// named).
pub fn offered(copy: CopySize) -> Vec<Offered> {
    let own = copy.lines();
    let kbps = copy.kbps();
    let mut out: Vec<Offered> = Vec::new();
    for id in QualityId::ALL {
        let known = own.is_some() || kbps.is_some();
        let fewer_lines = own.is_some_and(|l| id.lines() < l);
        let lighter = kbps.is_some_and(|k| f64::from(id.kbps()) <= f64::from(k) * 0.8);
        if known && !fewer_lines && !lighter {
            continue;
        }
        let shown = own.map(|l| id.lines().min(l));
        if out.iter().any(|o| (o.kbps, o.lines) == (id.kbps(), shown)) {
            continue;
        }
        out.push(Offered { id, kbps: id.kbps(), lines: shown });
    }
    // Unnamed, by the quality's own lines still: Automatic's steps down
    // never raise them (automatic::rungs).
    let tall = |o: &Offered| o.lines.unwrap_or(o.id.lines());
    out.sort_by(|a, b| tall(b).cmp(&tall(a)).then(b.kbps.cmp(&a.kbps)));
    out
}

/// The server's own quality for a copy it converts at the Original
/// (Pley's `closest_quality_within`): the copy's lines (1080 when its size
/// isn't known), no more than `most_lines` (a decoder's), at the highest
/// bitrate up to half again the copy's, or those lines' lowest for a copy
/// with fewer bits than any.
pub fn server_choice(copy: CopySize, most_lines: Option<u32>) -> QualityId {
    let own = copy.lines().unwrap_or(1080);
    let tier = match most_lines {
        Some(most) => [2160, 1080, 720, 480].into_iter().find(|l| *l <= own && *l <= most).unwrap_or(480),
        None => own,
    };
    let cap = copy.bitrate.filter(|b| *b > 0).map(|b| b as f64 * 1.5 / 1000.0);
    // Highest bitrate first.
    let mut at = QualityId::ALL.into_iter().filter(|q| q.lines() == tier).collect::<Vec<_>>();
    at.sort_by_key(|q| std::cmp::Reverse(q.kbps()));
    at.iter()
        .copied()
        .find(|q| cap.is_none_or(|cap| f64::from(q.kbps()) <= cap))
        .or(at.last().copied())
        .unwrap_or(QualityId::M8)
}

/// The least a conversion's video is asked for.
const LEAST_VIDEO_KBPS: u32 = 500;

/// What a conversion's video at `quality` aims for, kbit/s: its bitrate
/// less the sound's, `sound_kbps` (surround's included: the video gives up
/// what it takes, playback.md#quality), never above half again the copy's
/// own.
pub fn video_kbps(quality: QualityId, copy: CopySize, sound_kbps: u32) -> u32 {
    Budget::new(quality, copy, None).video_kbps(sound_kbps)
}

/// What a conversion's video and sound share, so its video's bitrate can be
/// worked out again should the sound change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// Both, kbit/s.
    total: u32,
    /// The most the device's decoder takes of video.
    decoder: Option<u32>,
}

impl Budget {
    pub fn new(quality: QualityId, copy: CopySize, decoder: Option<u32>) -> Self {
        let most = copy.kbps().map_or(u32::MAX, |k| k.saturating_add(k / 2));
        Self { total: quality.kbps().min(most), decoder }
    }

    /// What the video gets beside sound of `sound_kbps`.
    pub fn video_kbps(self, sound_kbps: u32) -> u32 {
        let kbps = self.total.saturating_sub(sound_kbps).max(LEAST_VIDEO_KBPS);
        self.decoder.map_or(kbps, |most| most.min(kbps))
    }
}

/// The width of a 16:9 box `lines` tall, even.
pub fn box_width(lines: i64) -> i64 {
    (lines * 16 / 9 + 1) / 2 * 2
}

/// The lines of the sizes below a conversion's own, each a 16:9 picture's.
const LADDER_LINES: [i64; 4] = [1080, 720, 540, 360];

/// The lower sizes of a conversion of a `width`×`height` video as `top`
/// asks, for a player that moves between them by itself
/// (playback.md#several-sizes): its own size at the bitrate that size gets
/// when `top` asks for more, then 1080p, 720p, 540p and 360p at 8, 4, 2
/// and 0.7 Mbps, never more than the size above, leaving out one with over
/// two thirds of the bits of the size above. Pley's `ladder`.
pub fn ladder(width: Option<i64>, height: Option<i64>, top: &VideoRequest) -> Vec<VariantRequest> {
    let (w, h) = (width.unwrap_or(1920).max(2), height.unwrap_or(1080).max(2));
    // The conversion's own size, as the transcoder fits it.
    let scale = [top.max_width.map(|m| f64::from(m) / w as f64), top.max_height.map(|m| f64::from(m) / h as f64)]
        .into_iter()
        .flatten()
        .fold(1.0f64, f64::min);
    let (w, h) = ((w as f64 * scale) as i64, (h as f64 * scale) as i64);
    // Sizes measured as a landscape picture's; a portrait one's boxes
    // stand on their side.
    let portrait = h > w;
    let (w, h) = if portrait { (h, w) } else { (w, h) };
    let lines = h.max(w * 9 / 16);
    let cap = top.max_bitrate_kbps.unwrap_or(u32::MAX);
    let own = default_video_kbps(w, h);
    let mut above = top.max_bitrate_kbps.map_or(own, |kbps| kbps.max(300));
    let mut rungs = Vec::new();
    if own < above {
        rungs.push(VariantRequest {
            max_width: top.max_width,
            max_height: top.max_height,
            max_bitrate_kbps: Some(own),
        });
        above = own;
    }
    for rung in LADDER_LINES.into_iter().filter(|l| *l < lines * 9 / 10) {
        let width = box_width(rung);
        let kbps = default_video_kbps(width, rung).min(cap);
        if u64::from(kbps) * 3 > u64::from(above) * 2 {
            continue;
        }
        let (width, height) = if portrait { (rung, width) } else { (width, rung) };
        rungs.push(VariantRequest {
            max_width: u32::try_from(width).ok(),
            max_height: u32::try_from(height).ok(),
            max_bitrate_kbps: Some(kbps),
        });
        above = kbps;
    }
    rungs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(width: i64, height: i64, mbps: f64) -> CopySize {
        CopySize { width: Some(width), height: Some(height), bitrate: Some((mbps * 1e6) as i64) }
    }

    fn ids(offered: &[Offered]) -> Vec<&'static str> {
        offered.iter().map(|o| o.id.as_str()).collect()
    }

    #[test]
    fn a_4k_copy_offers_every_quality_that_makes_it_smaller() {
        let o = offered(copy(3840, 2160, 60.0));
        assert_eq!(ids(&o), ["30m", "15m", "20m", "12m", "8m", "4m", "2m"]);
        let o = offered(copy(3840, 2160, 20.0));
        assert_eq!(ids(&o), ["15m", "20m", "12m", "8m", "4m", "2m"], "30 Mbps isn't smaller than 20");
    }

    #[test]
    fn a_shorter_copy_names_qualities_by_its_own_lines_once() {
        let o = offered(copy(1280, 720, 12.0));
        // 30m to 12m aren't at most 80 % of 12 Mbps, nor fewer lines.
        assert_eq!(ids(&o), ["8m", "4m", "2m"]);
        assert_eq!((o[0].kbps, o[0].lines), (8_000, Some(720)), "named \"8 Mbps 720p\"");
        let film = offered(copy(1920, 800, 25.0));
        assert_eq!(ids(&film), ["20m", "15m", "12m", "8m", "4m", "2m"], "15m is 1080p's 15: below 20");
    }

    #[test]
    fn a_copy_of_unknown_size_and_bitrate_offers_every_quality() {
        let o = offered(CopySize::default());
        assert_eq!(ids(&o), ["30m", "15m", "20m", "12m", "8m", "4m", "2m"], "by the qualities' own lines");
        assert!(o.iter().all(|o| o.lines.is_none()), "named by bitrate alone: {o:?}");
    }

    #[test]
    fn the_servers_own_quality_keeps_the_copys_lines() {
        assert_eq!(server_choice(copy(3840, 2160, 60.0), None), QualityId::M30);
        assert_eq!(server_choice(copy(3840, 2160, 12.0), None), QualityId::M15);
        assert_eq!(server_choice(copy(3840, 2160, 8.0), None), QualityId::M15, "the lowest 4K for a light file");
        assert_eq!(server_choice(copy(1920, 1080, 10.0), None), QualityId::M12, "up to half again its own");
        assert_eq!(server_choice(copy(1920, 800, 40.0), None), QualityId::M20);
        assert_eq!(server_choice(copy(3840, 2160, 60.0), Some(1080)), QualityId::M20, "a 1080p decoder");
        assert_eq!(server_choice(CopySize::default(), None), QualityId::M20);
    }

    #[test]
    fn a_conversion_leaves_room_for_sound_and_is_never_far_above_the_copy() {
        assert_eq!(video_kbps(QualityId::M8, copy(1920, 1080, 20.0), 192), 7_808);
        assert_eq!(video_kbps(QualityId::M4, copy(1920, 1080, 2.0), 192), 2_808, "half again 2 Mbps");
        assert_eq!(video_kbps(QualityId::M2, CopySize::default(), 192), 1_808);
        // Surround converted to AC-3 takes 640: the video gives it up.
        assert_eq!(video_kbps(QualityId::M2, CopySize::default(), 640), 1_360);
        // Never below the least.
        assert_eq!(video_kbps(QualityId::M2, CopySize::default(), 1_800), 500);
    }

    #[test]
    fn a_portrait_copys_lines_are_its_width() {
        assert_eq!(lines(Some(720), Some(1280)), 720);
        let o = offered(copy(1080, 1920, 10.0));
        assert!(o.iter().all(|o| o.lines.is_some_and(|l| l <= 1080)), "{o:?}");
    }

    #[test]
    fn a_copy_with_one_side_known_isnt_named_by_it() {
        // A portrait copy 1080 wide whose width isn't known: its height
        // would name it 4K.
        let tall = CopySize { width: None, height: Some(1920), bitrate: Some(10_000_000) };
        assert_eq!(tall.lines(), None);
        let o = offered(tall);
        assert_eq!(ids(&o), ["8m", "4m", "2m"], "those at most 80 % of its bitrate");
        assert!(o.iter().all(|o| o.lines.is_none()), "{o:?}");
        assert_eq!(server_choice(tall, None), QualityId::M12, "as a copy of unknown size: 1080p");
        let wide = CopySize { width: Some(1920), height: None, bitrate: None };
        assert_eq!(wide.lines(), None);
    }

    #[test]
    fn sizes_go_down_a_ladder() {
        let top = VideoRequest {
            max_width: Some(1920),
            max_height: Some(1080),
            max_bitrate_kbps: Some(19_808),
            ..VideoRequest::default()
        };
        let rungs = ladder(Some(3840), Some(2160), &top);
        let heights: Vec<_> = rungs.iter().map(|r| (r.max_height, r.max_bitrate_kbps)).collect();
        assert_eq!(
            heights,
            [(Some(1080), Some(8_000)), (Some(720), Some(4_000)), (Some(540), Some(2_000)), (Some(360), Some(700))]
        );
        let low = VideoRequest { max_height: Some(480), max_width: Some(854), max_bitrate_kbps: Some(1_808), ..top };
        let rungs = ladder(Some(1920), Some(1080), &low);
        assert_eq!(rungs.iter().map(|r| r.max_height).collect::<Vec<_>>(), [Some(480), Some(360)], "480p's own bits");
    }
}
