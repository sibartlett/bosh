#![allow(clippy::unwrap_used)]

use catalog::{Library, WorkAccess, WorkChecked};
use uuid::Uuid;

use super::*;

/// November 2026, the mockup's today.
const NOW: Month = Month { year: 2026, month: 11 };

fn work(min_age: Option<u8>, labels: &[&str]) -> WorkAccess {
    WorkAccess {
        kind: "movie".into(),
        min_age,
        labels: labels.iter().map(|l| (*l).to_owned()).collect(),
        own_labels: Vec::new(),
    }
}

fn strings(labels: &[&str]) -> Vec<String> {
    labels.iter().map(|l| (*l).to_owned()).collect()
}

/// Whether `limits` let a profile see `work` now.
fn sees(limits: &Limits, work: &WorkAccess) -> bool {
    Effective::of(limits, None, NOW).access.allows(work)
}

/// The three ways to set an age limit, each coming to 12 in November
/// 2026: 12A in the UK, a plain 12, and a birthday in March 2014.
fn ages() -> [AgeLimit; 3] {
    [
        AgeLimit::Rating { country: "GB".into(), rating: "12A".into() },
        AgeLimit::Age { age: 12 },
        AgeLimit::Birthday { month: 3, year: 2014 },
    ]
}

#[test]
fn every_kind_of_age_limit_comes_to_an_age() {
    for age in ages() {
        assert_eq!(age.age_in(NOW), Some(12), "{age:?}");
    }
    assert_eq!(AgeLimit::Rating { country: "US".into(), rating: "PG-13".into() }.age_in(NOW), Some(13));
    // A rating its system doesn't have holds to all ages only: never none.
    assert_eq!(AgeLimit::Rating { country: "GB".into(), rating: "PG-13".into() }.age_in(NOW), Some(0));
}

#[test]
fn a_birthday_goes_up_on_the_first_of_its_month_and_ends_at_21() {
    let born = AgeLimit::Birthday { month: 3, year: 2014 };
    assert_eq!(born.age_in(Month { year: 2027, month: 2 }), Some(12));
    assert_eq!(born.age_in(Month { year: 2027, month: 3 }), Some(13));
    assert_eq!(born.next_birthday(NOW), Some((Month { year: 2027, month: 3 }, Some(13))));
    // A birthday this month went up on its first.
    let november = AgeLimit::Birthday { month: 11, year: 2016 };
    assert_eq!(november.age_in(NOW), Some(10));
    assert_eq!(november.next_birthday(NOW), Some((Month { year: 2027, month: 11 }, Some(11))));
    // At 21 the limit ends: no age limit at all.
    let grown = AgeLimit::Birthday { month: 3, year: 2005 };
    assert_eq!(grown.age_in(NOW), None);
    let nearly = AgeLimit::Birthday { month: 12, year: 2005 };
    assert_eq!(nearly.age_in(NOW), Some(20));
    assert_eq!(nearly.next_birthday(NOW), Some((Month { year: 2026, month: 12 }, None)));
    // A baby is 0.
    assert_eq!(AgeLimit::Birthday { month: 11, year: 2026 }.age_in(NOW), Some(0));
}

#[test]
fn months_are_read_from_milliseconds() {
    assert_eq!(Month::of_ms(0), Month { year: 1970, month: 1 });
    assert_eq!(Month::of_ms(1_795_000_000_000), Month { year: 2026, month: 11 });
    assert_eq!(Month::of_ms(951_782_400_000), Month { year: 2000, month: 2 });
    assert_eq!(Month { year: 2026, month: 12 }.next(), Month { year: 2027, month: 1 });
}

/// Every kind of age limit, with each way shown labels show, against works
/// above and within the limit, unrated, and labeled.
#[test]
fn every_age_limit_with_every_label_mode() {
    let within = work(Some(12), &[]);
    let above = work(Some(15), &[]);
    let unrated = work(None, &[]);
    let above_shown = work(Some(18), &["Family Night"]);
    let unrated_shown = work(None, &["Family Night"]);
    for age in ages() {
        // No labels: the age alone, unrated works hidden by default.
        let plain = Limits { age: Some(age.clone()), ..Limits::default() };
        assert!(sees(&plain, &within), "{age:?}");
        assert!(!sees(&plain, &above), "{age:?}");
        assert!(!sees(&plain, &unrated), "{age:?}");
        assert!(!sees(&plain, &above_shown), "{age:?}");
        let unrated_too = Limits { unrated: true, ..plain.clone() };
        assert!(sees(&unrated_too, &unrated), "{age:?}");
        assert!(!sees(&unrated_too, &above), "{age:?}");

        // As well as the rest: labeled works past the limit, and unrated.
        let as_well = Limits { shown: strings(&["Family Night"]), show: ShowMode::AsWell, ..plain.clone() };
        assert!(sees(&as_well, &within), "{age:?}");
        assert!(!sees(&as_well, &above), "{age:?}");
        assert!(sees(&as_well, &above_shown), "{age:?}");
        assert!(sees(&as_well, &unrated_shown), "{age:?}");
        assert!(!sees(&as_well, &unrated), "{age:?}");

        // Instead of the rest: only labeled works, whatever their rating.
        let instead = Limits { show: ShowMode::Instead, ..as_well.clone() };
        assert!(!sees(&instead, &within), "{age:?}");
        assert!(sees(&instead, &above_shown), "{age:?}");
        assert!(sees(&instead, &unrated_shown), "{age:?}");
        assert!(!sees(&instead, &unrated), "{age:?}");
    }
}

#[test]
fn without_an_age_limit_shown_labels_show_only_them_or_nothing_changes() {
    let within = work(Some(12), &[]);
    let rated_18 = work(Some(18), &[]);
    let shown = work(Some(18), &["Family Night"]);
    // "Only show works with these labels".
    let only = Limits { shown: strings(&["Family Night"]), show: ShowMode::Instead, ..Limits::default() };
    assert!(sees(&only, &shown));
    assert!(!sees(&only, &within));
    // Left over from a removed age limit: they do nothing.
    let leftover = Limits { show: ShowMode::AsWell, ..only.clone() };
    assert!(sees(&leftover, &within) && sees(&leftover, &rated_18) && sees(&leftover, &shown));
    assert!(Effective::of(&leftover, None, NOW).access.is_everything());
    // "Only" with no labels is no limit.
    let empty = Limits { show: ShowMode::Instead, ..Limits::default() };
    assert!(Effective::of(&empty, None, NOW).access.is_everything());
}

#[test]
fn a_hidden_label_wins_over_everything() {
    let scary = work(Some(0), &["Scary", "Family Night"]);
    let hidden = strings(&["scary"]);
    let shown = strings(&["Family Night"]);
    let cases = [
        Limits { hidden: hidden.clone(), ..Limits::default() },
        Limits { hidden: hidden.clone(), shown: shown.clone(), show: ShowMode::Instead, ..Limits::default() },
        Limits { hidden: hidden.clone(), shown: shown.clone(), show: ShowMode::AsWell, ..Limits::default() },
    ];
    for limits in cases.into_iter().chain(ages().into_iter().flat_map(|age| {
        [ShowMode::AsWell, ShowMode::Instead].map(|show| Limits {
            age: Some(age.clone()),
            unrated: true,
            hidden: hidden.clone(),
            shown: shown.clone(),
            show,
            ..Limits::default()
        })
    })) {
        assert!(!sees(&limits, &scary), "{limits:?}");
    }
}

#[test]
fn a_profile_is_held_within_its_main_profiles_limits() {
    let library = Uuid::from_u128(1);
    let other = Uuid::from_u128(2);
    let main = Limits {
        libraries: Some(vec![library]),
        age: Some(AgeLimit::Age { age: 12 }),
        hidden: strings(&["Scary"]),
        streams: 2,
        conversion: false,
        ..Limits::default()
    };
    // The child's own limits are wider; the main profile's still hold.
    let child = Limits {
        libraries: Some(vec![library, other]),
        age: Some(AgeLimit::Age { age: 8 }),
        shown: strings(&["Family Night"]),
        streams: 3,
        ..Limits::default()
    };
    let effective = Effective::of(&child, Some(&main), NOW);
    assert_eq!(effective.access.libraries(), Some(&[library][..]));
    assert_eq!(effective.playing, Playing { streams: 2, conversion: false, downloads: false });
    // Family Night shows the child past 8, but never past the main's 12.
    assert!(effective.access.allows(&work(Some(12), &["Family Night"])));
    assert!(!effective.access.allows(&work(Some(15), &["Family Night"])));
    assert!(!effective.access.allows(&work(Some(0), &["Scary"])));
    // A main profile with no library limit leaves the child's own.
    let open = Effective::of(&child, Some(&Limits::default()), NOW);
    assert_eq!(open.access.libraries().map(<[Uuid]>::len), Some(2));
}

#[test]
fn a_main_profile_sets_limits_only_within_its_own() {
    let library = Uuid::from_u128(1);
    let main = Limits {
        libraries: Some(vec![library]),
        age: Some(AgeLimit::Age { age: 12 }),
        streams: 2,
        ..Limits::default()
    };
    let narrower =
        Limits { libraries: Some(vec![library]), age: Some(AgeLimit::Age { age: 8 }), streams: 1, ..Limits::default() };
    assert_eq!(narrower.within(&main, NOW), Ok(()));
    let field = |limits: Limits| limits.within(&main, NOW).unwrap_err().field;
    assert_eq!(field(Limits { libraries: None, ..narrower.clone() }), "libraries");
    assert_eq!(field(Limits { libraries: Some(vec![Uuid::from_u128(2)]), ..narrower.clone() }), "libraries");
    assert_eq!(field(Limits { age: None, ..narrower.clone() }), "age");
    assert_eq!(field(Limits { age: Some(AgeLimit::Age { age: 15 }), ..narrower.clone() }), "age");
    assert_eq!(field(Limits { unrated: true, ..narrower.clone() }), "unrated");
    assert_eq!(field(Limits { streams: 3, ..narrower.clone() }), "streams");
    // A label shown past the age limit is the child's own: the main
    // profile's limits still apply over it.
    assert_eq!(Limits { shown: strings(&["Family Night"]), ..narrower }.within(&main, NOW), Ok(()));
}

#[test]
fn limits_are_checked() {
    let field = |limits: Limits| limits.check(NOW).unwrap_err().field;
    assert_eq!(Limits::default().check(NOW), Ok(()));
    assert_eq!(field(Limits { age: Some(AgeLimit::Age { age: 22 }), ..Limits::default() }), "age");
    let rating = AgeLimit::Rating { country: "GB".into(), rating: "PG-13".into() };
    assert_eq!(field(Limits { age: Some(rating), ..Limits::default() }), "age");
    for (month, year) in [(0, 2014), (13, 2014), (3, 1899), (12, 2026)] {
        let born = AgeLimit::Birthday { month, year };
        assert_eq!(field(Limits { age: Some(born), ..Limits::default() }), "age", "{month} {year}");
    }
    assert_eq!(field(Limits { streams: 0, ..Limits::default() }), "streams");
    assert_eq!(field(Limits { hidden: strings(&[" "]), ..Limits::default() }), "hidden");
    let born = Limits { age: Some(AgeLimit::Birthday { month: 3, year: 2014 }), ..Limits::default() };
    assert_eq!(born.check(NOW), Ok(()));
    assert_eq!(born.check_for_invitation(NOW), Ok(()), "an invitation's limit may grow with them too");
}

#[test]
fn limits_read_as_json_with_defaults() {
    let limits: Limits = serde_json::from_str(r#"{"age": {"how": "age", "age": 8}}"#).unwrap();
    assert_eq!(limits, Limits { age: Some(AgeLimit::Age { age: 8 }), ..Limits::default() });
    let json = serde_json::to_value(Limits::default()).unwrap();
    assert_eq!(json["show"], "as_well");
    assert_eq!(json["streams"], 3);
    assert_eq!(json["downloads"], false);
}

fn checked(min_age: Option<u8>, labels: &[&str], libraries: &[(u128, &str)]) -> WorkChecked {
    WorkChecked {
        id: Uuid::from_u128(9),
        title: "Toy Story 5".into(),
        year: Some(2026),
        content_rating: min_age.map(|a| a.to_string()),
        access: work(min_age, labels),
        libraries: libraries
            .iter()
            .map(|(id, name)| Library { id: Uuid::from_u128(*id), name: (*name).into(), kind: "movies".into() })
            .collect(),
    }
}

#[test]
fn check_says_why_in_order() {
    let kids = Limits {
        libraries: Some(vec![Uuid::from_u128(1)]),
        age: Some(AgeLimit::Age { age: 8 }),
        hidden: strings(&["Scary"]),
        shown: strings(&["Family Night"]),
        ..Limits::default()
    };
    // The reasons' keys, by their last name.
    let words = |v: &Verdict| {
        v.reasons
            .iter()
            .map(|r| (r.against, r.text.key().rsplit('.').next().unwrap_or_default().to_owned()))
            .collect::<Vec<_>>()
    };
    let why = |r: &crate::Reason| r.text.key().rsplit('.').next().unwrap_or_default().to_owned();
    let v = check(&checked(Some(0), &[], &[(2, "Movies")]), "Kids", &kids, None, NOW);
    assert!(!v.sees);
    assert_eq!(words(&v), [(true, "notInLibraries".to_owned())]);
    let v = check(&checked(Some(0), &["Scary"], &[(1, "Kids Movies")]), "Kids", &kids, None, NOW);
    assert_eq!(words(&v), [(false, "inLibraries".to_owned()), (true, "hidden".to_owned())]);
    let v = check(&checked(Some(12), &["Family Night"], &[(1, "Kids Movies")]), "Kids", &kids, None, NOW);
    assert!(v.sees);
    assert_eq!(why(&v.reasons[1]), "aboveAgeLabelled");
    let v = check(&checked(None, &[], &[(1, "Kids Movies")]), "Kids", &kids, None, NOW);
    assert_eq!(why(&v.reasons[1]), "unratedHidden");
    // The main profile's own limits come first.
    let main = Limits { age: Some(AgeLimit::Age { age: 10 }), ..Limits::default() };
    let v =
        check(&checked(Some(12), &["Family Night"], &[(1, "Kids Movies")]), "Kids", &kids, Some((&main, "Sam")), NOW);
    assert!(!v.sees);
    assert_eq!(why(v.reasons.last().unwrap()), "mainFirst");
    assert!(v.reasons.last().unwrap().text.to_string().starts_with("Sam's own limits come first"));
}

#[test]
fn a_summary_says_each_limit() {
    let library = Library { id: Uuid::from_u128(1), name: "Kids Movies".into(), kind: "movies".into() };
    let kids = Limits {
        libraries: Some(vec![library.id]),
        age: Some(AgeLimit::Birthday { month: 3, year: 2017 }),
        hidden: strings(&["Scary"]),
        shown: strings(&["Family Night"]),
        streams: 1,
        conversion: false,
        ..Limits::default()
    };
    let lines: Vec<String> = summary(&kids, &[library], NOW).iter().map(|l| l.text.to_string()).collect();
    assert_eq!(
        lines,
        [
            "Only Kids Movies.",
            "Works for 9 and under, going up to 10 on March 1, 2027. The limit ends at 21.",
            "No unrated works, unless a label shows them.",
            "Never anything labeled Scary.",
            "Also works labeled Family Night, whatever their rating.",
            "1 stream at once.",
            "Only copies that play as they are.",
        ]
    );
}

#[test]
fn limits_kept_past_their_checks_never_lose_a_label() {
    let many: Vec<String> =
        (0..60).map(|n| format!("Label {n}")).chain(["label 0".to_owned(), "  ".to_owned()]).collect();
    let limits = Limits { hidden: many.clone(), shown: vec!["x".repeat(80)], ..Limits::default() };
    let kept = limits.clone().kept();
    assert_eq!(kept.hidden.len(), 60, "each once, blanks dropped, none lost");
    assert_eq!(kept.shown, [("x".repeat(80))]);
    assert!(limits.cleaned().hidden.is_empty(), "cleaning can't keep the list whole");
}

#[test]
fn doing_more_is_any_of_what_a_profile_may_do_past_seeing() {
    let kid = Limits { live_tv: LiveTv { watch: false, record: false }, ..Limits::default() };
    let teen = Limits::default();
    assert!(Doing::of(&teen, None).more_than(&Doing::of(&kid, None)));
    assert!(!Doing::of(&kid, None).more_than(&Doing::of(&teen, None)));
    // The main profile's caps what its other profiles do.
    assert!(!Doing::of(&teen, Some(&kid)).more_than(&Doing::of(&kid, None)));
    let downloads = Limits { downloads: true, ..Limits::default() };
    assert!(Doing::of(&downloads, None).more_than(&Doing::of(&teen, None)));
    let fewer = Limits { streams: 1, ..Limits::default() };
    assert!(Doing::of(&teen, None).more_than(&Doing::of(&fewer, None)));
    assert!(Doing::everything().more_than(&Doing::of(&teen, None)));
    assert!(!Doing::of(&teen, None).more_than(&Doing::of(&teen, None)));
}

#[test]
fn a_birthday_limits_dates_are_written_as_the_editor_writes_them() {
    let age = |month, year| {
        let limits = Limits { age: Some(AgeLimit::Birthday { month, year }), ..Limits::default() };
        summary(&limits, &[], NOW).into_iter().find(|l| l.kind == LineKind::Age).unwrap().text
    };
    // Turning 21 next month: the day the limit ends.
    assert_eq!(age(12, 2005).render("en"), "Works for 20 and under, until December 1, 2026, when the limit ends.");
    assert_eq!(
        age(1, 2016).render("en"),
        "Works for 10 and under, going up to 11 on January 1, 2027. The limit ends at 21."
    );
    // In a language the server hasn't, English's words.
    assert_eq!(age(1, 2016).render("de"), age(1, 2016).render("en"));
}
