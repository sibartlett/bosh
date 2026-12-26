//! Which copy a download takes where none is named
//! (playback.md#converted-downloads): the one rule, which asking for a
//! download goes by and a work says beforehand, so no client repeats it.

use std::collections::HashSet;

use catalog::{CopyToPlay, WorkToPlay};
use transcoder_api::MediaInfo;
use uuid::Uuid;

use super::{Convertible, Decodes, Size, SizeOffered, offered, subtitles_in};
use crate::offered::{download_audio, each_once};

/// What a work's downloads can be made at and of.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Offered {
    /// Each size, the largest first, with the copy it takes, no language
    /// asked for: none where no copy can be downloaded.
    pub sizes: Vec<SizeOffered>,
    /// The languages that, asked for, take other copies than those.
    pub languages: Vec<OfferedIn>,
}

/// The sizes a download can be made at in the languages asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedIn {
    /// The audio's, as a copy's track names it; `None` with none asked for.
    pub audio: Option<String>,
    /// The subtitles': any one of these. Empty with none asked for.
    pub subtitles: Vec<String>,
    pub sizes: Vec<SizeOffered>,
}

/// The copy a download of `work` at `size` takes, for a device that
/// `decodes`, where none is named, among those offered for download: one that can be read now, else one
/// to wait for ([`best`]'s, the usual one). Of those:
///
/// 1. The audio comes first: those with the language `audio` asks for, as
///    more than commentary; else, with none asked for or none having it,
///    those heard in the usual one's (the profile's `languages`, else the
///    file's default).
/// 2. Then the subtitles: those lacking the fewest of `subtitles`, then
///    those with most in the very region or script asked for.
/// 3. Then the size, by [`best`]'s order: one too small to make it is
///    taken where only it has the languages.
pub(super) fn chosen<'a>(
    work: &'a WorkToPlay,
    size: Size,
    audio: Option<&str>,
    subtitles: &[String],
    languages: &[String],
    addressed: &HashSet<Uuid>,
    decodes: Decodes,
) -> Option<&'a CopyToPlay> {
    let copies = candidates(work, addressed, decodes);
    let heard: Vec<_> = copies.iter().map(|c| c.heard(audio, languages)).collect();
    let shown: Vec<_> = copies.iter().map(|c| c.shown(subtitles)).collect();
    take(&copies, size, &heard, &shown).map(|c| c.copy)
}

/// What downloads of `work` can be made at and of ([`Offered`]), its audio
/// heard in the profile's `languages`, for a device that `decodes`: as
/// [`chosen`] takes each copy.
pub(super) fn offered_of(
    work: &WorkToPlay,
    languages: &[String],
    addressed: &HashSet<Uuid>,
    decodes: Decodes,
) -> Offered {
    let copies = candidates(work, addressed, decodes);
    let sizes_with = |heard: &[Heard], shown: &[Shown]| -> Vec<SizeOffered> {
        let offered = Size::ALL.into_iter().filter_map(|size| {
            // Never a size larger than the copy taken for it.
            let c = take(&copies, size, heard, shown).filter(|c| c.made.makes(size))?;
            Some(SizeOffered { size, copy: c.copy.id, kbps: size.download_kbps(c.made.original_kbps)? })
        });
        offered.collect()
    };
    // Each copy's part in it is worked out once for each language.
    let heard = |audio: Option<&str>| copies.iter().map(|c| c.heard(audio, languages)).collect::<Vec<_>>();
    let shown = |asked: &[String]| copies.iter().map(|c| c.shown(asked)).collect::<Vec<_>>();
    let none = shown(&[]);
    let mut offered = Offered { sizes: sizes_with(&heard(None), &none), languages: Vec::new() };
    if copies.len() < 2 {
        return offered;
    }
    // The subtitles the same copies have go together: most languages do.
    let mut subtitles: Vec<(Vec<Shown>, Vec<String>)> = Vec::new();
    for language in each_once(copies.iter().flat_map(Candidate::subtitles)) {
        let shown = shown(std::slice::from_ref(&language));
        match subtitles.iter_mut().find(|(same, _)| *same == shown) {
            Some((_, languages)) => languages.push(language),
            None => subtitles.push((shown, vec![language])),
        }
    }
    let audios = each_once(copies.iter().flat_map(|c| download_audio(&c.media)));
    for audio in std::iter::once(None).chain(audios.into_iter().map(Some)) {
        let heard = heard(audio.as_deref());
        let alone = sizes_with(&heard, &none);
        let mut with: Vec<OfferedIn> = Vec::new();
        for (shown, languages) in &subtitles {
            let sizes = sizes_with(&heard, shown);
            if sizes == alone {
                continue;
            }
            match with.iter_mut().find(|same| same.sizes == sizes) {
                Some(same) => same.subtitles.extend_from_slice(languages),
                None => with.push(OfferedIn { audio: audio.clone(), subtitles: languages.clone(), sizes }),
            }
        }
        if alone != offered.sizes {
            offered.languages.push(OfferedIn { audio, subtitles: Vec::new(), sizes: alone });
        }
        offered.languages.append(&mut with);
    }
    offered
}

/// A copy that can be downloaded.
pub(super) struct Candidate<'a> {
    copy: &'a CopyToPlay,
    pub(super) made: Convertible,
    pub(super) media: MediaInfo,
}

/// What's heard in a download of a copy.
#[derive(Clone, PartialEq, Eq)]
struct Heard {
    /// The language asked for, as more than commentary.
    asked: bool,
    /// The language, `None` when undetermined, and whether it's an extra's
    /// (commentary, say).
    language: Option<String>,
    extra: bool,
}

/// The subtitles asked for that a copy hasn't, then those it has only in
/// another region or script.
type Shown = (usize, usize);

impl<'a> Candidate<'a> {
    /// `work`'s `copy` as a download is made of it for a device that
    /// `decodes`, else why it can't be.
    pub(super) fn of(work: &WorkToPlay, copy: &'a CopyToPlay, decodes: Decodes) -> Result<Self, &'static str> {
        let mut media = offered(copy)?;
        crate::original::mark(&mut media, work.original_language.as_deref());
        let made = Convertible::of(copy, &media, decodes).ok_or("no_video")?;
        Ok(Self { copy, made, media })
    }

    fn heard(&self, audio: Option<&str>, languages: &[String]) -> Heard {
        let track = crate::offered::audio_heard(&self.media, audio, languages);
        let asked = audio.is_some_and(|asked| crate::decide::audio_of_language(&self.media, asked).is_some());
        let extra = track.is_some_and(crate::decide::is_extra);
        Heard { asked: asked && !extra, language: track.and_then(crate::subtitles::language), extra }
    }

    fn shown(&self, asked: &[String]) -> Shown {
        asked.iter().fold((0, 0), |(lacking, close), language| match subtitles_in(&self.media, language) {
            None => (lacking + 1, close),
            Some(track) if crate::subtitles::tag(track) != crate::language::tag(language) => (lacking, close + 1),
            Some(_) => (lacking, close),
        })
    }

    /// The languages of subtitles it can be asked for in, as its page names them.
    fn subtitles(&self) -> impl Iterator<Item = String> + use<> {
        crate::offered::download_subtitles(&self.media).into_iter().map(|subtitles| subtitles.language)
    }
}

/// `work`'s copies that can be downloaded, in their order: the newest first.
fn candidates<'a>(work: &'a WorkToPlay, addressed: &HashSet<Uuid>, decodes: Decodes) -> Vec<Candidate<'a>> {
    let offered = work.copies.iter().filter(|copy| !addressed.contains(&copy.id));
    offered.filter_map(|copy| Candidate::of(work, copy, decodes).ok()).collect()
}

/// [`chosen`]'s rule, with what's `heard` in each copy and `shown` with it.
fn take<'a, 'c>(
    copies: &'a [Candidate<'c>],
    size: Size,
    heard: &[Heard],
    shown: &[Shown],
) -> Option<&'a Candidate<'c>> {
    let usual = best(copies, 0..copies.len(), size)?;
    let asked = |n: &usize| heard[*n].asked;
    let mut of: Vec<_> =
        (0..copies.len()).filter(|n| copies[*n].copy.reachable() == copies[usual].copy.reachable()).collect();
    if of.iter().any(asked) {
        of.retain(asked);
    } else {
        of.retain(|n| heard[*n] == heard[usual]);
    }
    let fewest = of.iter().map(|n| shown[*n]).min()?;
    best(copies, of.into_iter().filter(|n| shown[*n] == fewest), size).map(|n| &copies[n])
}

/// The usual copy for `size` among `of`: one that can be read now, else
/// one to wait for. For a size of the ladder, the smallest that makes it
/// (a download is never made larger than its copy), else the largest; for
/// the original, the largest up to the ladder's top (what it's made at
/// where it can't be copied), of those one whose video is copied as it
/// is, then the smallest. Then the newest.
fn best(copies: &[Candidate<'_>], of: impl IntoIterator<Item = usize>, size: Size) -> Option<usize> {
    let top = i64::from(Size::P1080.lines().unwrap_or(1080));
    // The first of the best: copies come newest first.
    of.into_iter().min_by_key(|n| {
        let Candidate { copy, made, .. } = &copies[*n];
        let lines = made.lines();
        let rank = match size.lines() {
            None => (false, -lines.min(top), made.original_kbps.is_none(), lines),
            Some(asked) if lines >= i64::from(asked) => (false, lines, false, 0),
            Some(_) => (true, -lines, false, 0),
        };
        (!copy.reachable(), rank)
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{copy, with_tracks, work};
    use super::*;

    #[test]
    fn a_download_takes_playbacks_choice_of_the_copies_it_can_read() {
        // Newest first: a 4K HEVC, a 1080p H.264, a 720p H.264.
        let film = work(vec![
            copy(1, "hevc", 3840, 2160, true),
            copy(2, "h264", 1920, 1080, true),
            copy(3, "h264", 1280, 720, true),
        ]);
        let none = HashSet::new();
        let taken = |work: &WorkToPlay, size, addressed: &HashSet<Uuid>| {
            chosen(work, size, None, &[], &[], addressed, Decodes::default()).map(|c| c.id.as_u128())
        };
        let id = |work: &WorkToPlay, size| taken(work, size, &none);
        assert_eq!(id(&film, Size::Original), Some(2), "of the largest the ladder makes, one copied as it is");
        assert_eq!(id(&film, Size::P1080), Some(2), "the smallest that makes the size");
        assert_eq!(id(&film, Size::P720), Some(3));
        assert_eq!(id(&film, Size::P360), Some(3));
        let large = work(vec![copy(1, "hevc", 3840, 2160, true), copy(2, "h264", 1280, 720, true)]);
        assert_eq!(id(&large, Size::P1080), Some(1), "never one smaller than the size, where one makes it");
        let small = work(vec![copy(1, "h264", 1280, 720, true), copy(2, "h264", 960, 540, true)]);
        assert_eq!(id(&small, Size::P1080), Some(1), "else the largest");
        let rip = work(vec![copy(1, "hevc", 3840, 2160, true), copy(2, "h264", 720, 480, true)]);
        assert_eq!(id(&rip, Size::Original), Some(1), "not a small copy only because it's copied as it is");
        let away = work(vec![copy(1, "h264", 1920, 1080, false), copy(2, "h264", 3840, 2160, true)]);
        assert_eq!(id(&away, Size::P1080), Some(2), "one that can be read now first");
        assert_eq!(id(&away, Size::Original), Some(2));
        let both = work(vec![copy(1, "h264", 3840, 2160, true), copy(2, "h264", 1920, 1080, true)]);
        assert_eq!(id(&both, Size::Original), Some(2), "of those copied as they are, the smallest that's as large");
        let asleep = work(vec![copy(1, "h264", 1920, 1080, false)]);
        assert_eq!(id(&asleep, Size::P720), Some(1), "else one that can't, to wait for");
        let addressed = HashSet::from([Uuid::from_u128(2)]);
        assert_eq!(taken(&film, Size::P1080, &addressed), Some(1), "none at an address");
        let hevc = work(vec![copy(1, "hevc", 1920, 1080, true)]);
        assert_eq!(id(&hevc, Size::Original), Some(1), "made at a size instead");
    }

    #[test]
    fn a_copy_with_the_audio_asked_for_comes_before_one_without_it() {
        let with = |copy, languages| with_tracks(copy, languages, &[]);
        let taken = |copies: &[&CopyToPlay], size, audio| {
            let work = work(copies.iter().copied().cloned().collect());
            chosen(&work, size, audio, &[], &[], &HashSet::new(), Decodes::default()).map(|c| c.id.as_u128())
        };
        let french = Some("fr");
        let hd = with(copy(1, "h264", 1920, 1080, true), &["eng"]);
        let uhd = with(copy(2, "hevc", 3840, 2160, true), &["eng", "fre"]);
        let small = with(copy(3, "h264", 1280, 720, true), &["fre"]);
        let both = with(copy(4, "h264", 1920, 1080, true), &["eng", "fre"]);
        assert_eq!(taken(&[&hd, &uhd], Size::P1080, None), Some(1));
        assert_eq!(taken(&[&hd, &uhd], Size::P1080, french), Some(2));
        assert_eq!(taken(&[&hd, &uhd], Size::P1080, Some("en")), Some(1), "the usual one has it");
        assert_eq!(taken(&[&hd, &uhd], Size::P1080, Some("de")), Some(1), "none has it");
        assert_eq!(taken(&[&hd, &uhd, &both], Size::P1080, french), Some(4), "of those, the smallest that makes it");
        assert_eq!(taken(&[&hd, &small], Size::P720, french), Some(3));
        assert_eq!(taken(&[&hd, &small], Size::P1080, french), Some(3), "though it's made smaller");
        assert_eq!(taken(&[&hd, &small, &uhd], Size::P1080, french), Some(2), "but not over one that makes it");
        // The original: one copied as it is, else one made at a size.
        assert_eq!(taken(&[&hd, &uhd], Size::Original, french), Some(2));
        assert_eq!(taken(&[&hd, &uhd, &both], Size::Original, french), Some(4));
        // One that can't be read now waits behind one that can.
        let away = with(copy(7, "h264", 1920, 1080, false), &["fre"]);
        assert_eq!(taken(&[&hd, &away], Size::P1080, french), Some(1));
        assert_eq!(taken(&[&away], Size::P1080, french), Some(7));
        // Commentary isn't the audio asked for, though it's what's heard where that's all there is.
        let talked_over = with(copy(8, "h264", 1920, 1080, true), &["eng", "xfre"]);
        assert_eq!(taken(&[&hd, &talked_over], Size::P1080, french), Some(1));
        assert_eq!(taken(&[&talked_over, &uhd], Size::P1080, french), Some(2));
        assert_eq!(taken(&[&talked_over], Size::P1080, french), Some(8));
    }

    #[test]
    fn a_copy_with_the_subtitles_asked_for_comes_after_the_audio_and_before_the_size() {
        let taken = |copies: &[&CopyToPlay], size, audio, subtitles: &[&str], languages: &[&str]| {
            let work = work(copies.iter().copied().cloned().collect());
            let named = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
            let copy =
                chosen(&work, size, audio, &named(subtitles), &named(languages), &HashSet::new(), Decodes::default());
            copy.map(|c| c.id.as_u128())
        };
        let hd = with_tracks(copy(1, "h264", 1920, 1080, true), &["eng", "fre"], &["eng"]);
        let uhd = with_tracks(copy(2, "hevc", 3840, 2160, true), &["eng"], &["eng", "xger"]);
        let small = with_tracks(copy(3, "h264", 1280, 720, true), &["eng"], &["ger", "spa"]);
        let all = [&hd, &uhd, &small];
        let at = |subtitles: &[&str]| taken(&all, Size::P1080, None, subtitles, &[]);
        assert_eq!([at(&[]), at(&["en"]), at(&["it"])], [Some(1); 3], "the usual one, where none has them too");
        assert_eq!(at(&["de"]), Some(2), "though they're pictures");
        assert_eq!(at(&["es"]), Some(3), "though it's made smaller");
        assert_eq!(at(&["de", "en"]), Some(2), "both of them");
        assert_eq!(at(&["de", "es"]), Some(3));
        // The audio first: the one asked for…
        assert_eq!(taken(&all, Size::P1080, Some("fr"), &["de"], &[]), Some(1));
        assert_eq!(taken(&all, Size::P1080, Some("en"), &["de"], &[]), Some(2));
        // …or, with none asked for or none having it, the one that would be heard: never another for the subtitles.
        let dub = with_tracks(copy(4, "h264", 1920, 1080, true), &["ita", "eng"], &["eng", "ger", "spa"]);
        assert_eq!(taken(&[&hd, &dub], Size::P1080, None, &["es"], &[]), Some(1), "it plays in Italian");
        assert_eq!(taken(&[&hd, &dub], Size::P1080, Some("ja"), &["es"], &[]), Some(1));
        assert_eq!(taken(&[&hd, &dub], Size::P1080, Some("en"), &["es"], &[]), Some(4));
        assert_eq!(
            taken(&[&hd, &dub], Size::P1080, None, &["es"], &["en"]),
            Some(4),
            "in English, as the profile has it"
        );
        // Commentary alone, heard for want of better, isn't given up for them either.
        let talk = with_tracks(copy(5, "h264", 1920, 1080, true), &["eng", "xjpn"], &[]);
        assert_eq!(taken(&[&talk, &dub], Size::P1080, Some("ja"), &["es"], &[]), Some(5));
        // One that can't be read now waits behind one that can.
        let away = with_tracks(copy(6, "h264", 1920, 1080, false), &["eng"], &["spa"]);
        assert_eq!(taken(&[&hd, &away], Size::P1080, None, &["es"], &[]), Some(1));
        // The very region asked for, else another of the language's.
        let european = with_tracks(copy(7, "h264", 1920, 1080, true), &["eng"], &["pt-PT"]);
        let brazilian = with_tracks(copy(8, "h264", 1920, 1080, true), &["eng"], &["pt-BR"]);
        let of = |copies: &[&CopyToPlay], asked| taken(copies, Size::P1080, None, &[asked], &[]);
        assert_eq!(of(&[&hd, &european, &brazilian], "pt-BR"), Some(8));
        assert_eq!(of(&[&hd, &european], "pt-BR"), Some(7));
    }

    #[test]
    fn a_work_says_the_copies_its_languages_take_as_asking_for_them_does() {
        let copies = [
            with_tracks(copy(1, "h264", 1920, 1080, true), &["eng"], &["eng"]),
            with_tracks(copy(2, "hevc", 3840, 2160, true), &["en", "fre", "xger"], &["en", "xspa", "ita"]),
            with_tracks(copy(3, "h264", 1280, 720, true), &["fre", "ger"], &["spa"]),
            with_tracks(copy(4, "h264", 960, 540, false), &["jpn"], &["jpn"]),
        ];
        let work = work(copies.to_vec());
        let none = HashSet::new();
        let said_of = offered_of(&work, &[], &none, Decodes::default());
        let listed: Vec<_> = said_of.languages.iter().map(|x| (x.audio.as_deref(), x.subtitles.join(" "))).collect();
        assert_eq!(
            listed,
            [
                (None, "spa ita".into()),
                // The usual copy of the small sizes plays in French.
                (Some("eng"), String::new()),
                (Some("eng"), "spa ita".into()),
                (Some("en"), String::new()),
                (Some("en"), "spa ita".into()),
                (Some("fre"), String::new()),
                (Some("fre"), "eng en ita".into()),
                (Some("ger"), String::new()),
                // Its copy can't be read now: as with no audio asked for.
                (Some("jpn"), "spa ita".into()),
            ],
            "only what changes them"
        );
        // Every audio, with every subtitles, found as a client does: as listed, else as the audio alone, else as none.
        let audios = [None, Some("eng"), Some("en"), Some("fre"), Some("ger"), Some("jpn")];
        for audio in audios {
            for subtitles in [None, Some("eng"), Some("en"), Some("spa"), Some("ita"), Some("jpn")] {
                let listed = |subtitles: Option<&str>| {
                    let mut listed = said_of.languages.iter().filter(|x| x.audio.as_deref() == audio);
                    listed.find(|x| match subtitles {
                        Some(language) => x.subtitles.iter().any(|s| s == language),
                        None => x.subtitles.is_empty(),
                    })
                };
                let said = listed(subtitles).or_else(|| listed(None)).map_or(&said_of.sizes, |x| &x.sizes);
                let asked: Vec<_> = subtitles.map(str::to_owned).into_iter().collect();
                for size in Size::ALL {
                    let taken = chosen(&work, size, audio, &asked, &[], &none, Decodes::default()).unwrap();
                    match said.iter().find(|s| s.size == size) {
                        Some(said) => assert_eq!(said.copy, taken.id, "{size:?}, {audio:?}, {subtitles:?}"),
                        None => assert!(
                            !Convertible::of(taken, &offered(taken).unwrap(), Decodes::default()).unwrap().makes(size),
                            "{size:?}, {audio:?}, {subtitles:?}"
                        ),
                    }
                }
            }
        }
    }

    #[test]
    fn each_size_a_download_is_offered_at_names_the_copy_it_takes() {
        let offered = |copies: &[CopyToPlay]| {
            let offered = offered_of(&work(copies.to_vec()), &[], &HashSet::new(), Decodes::default());
            assert_eq!(offered.languages, [], "they have none");
            offered.sizes.into_iter().map(|s| (s.size.as_str(), s.copy.as_u128(), s.kbps)).collect::<Vec<_>>()
        };
        // The newest is 4K in HEVC; the sizes come of the others, as `plan` takes them.
        let film =
            [copy(1, "hevc", 3840, 2160, true), copy(2, "h264", 1920, 1080, true), copy(3, "h264", 1280, 720, true)];
        let sizes =
            [("original", 2, 5_192), ("1080p", 2, 8_192), ("720p", 3, 4_192), ("540p", 3, 2_192), ("360p", 3, 892)];
        assert_eq!(offered(&film), sizes);
        // Never larger than the copy, which can't be copied as it is here; the smallest whatever it is.
        assert_eq!(offered(&[copy(1, "hevc", 960, 540, true)]), [("540p", 1, 2_192), ("360p", 1, 892)]);
        assert_eq!(offered(&[copy(1, "hevc", 320, 240, true)]), [("360p", 1, 892)]);
        // The larger copy can't be read now: what the other one makes.
        let asleep = [copy(1, "h264", 1920, 1080, false), copy(2, "hevc", 1280, 720, true)];
        assert_eq!(offered(&asleep).first(), Some(&("720p", 2, 4_192)));
        assert_eq!(offered(&[]), []);
    }
}
