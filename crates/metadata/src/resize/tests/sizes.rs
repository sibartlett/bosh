use super::*;

#[test]
fn card_requests_round_up_to_a_few_widths() {
    let plain = Ask::default();
    assert_eq!(plan(2000, 3000, &plain), None, "nothing asked");
    assert_eq!(plan(2000, 3000, &ask(500)).map(|p| p.width), Some(600));
    assert_eq!(plan(2000, 3000, &ask(480)).map(|p| p.width), Some(480));
    assert_eq!(plan(2000, 3000, &ask(5000)), None, "never larger");
    assert_eq!(plan(300, 450, &ask(290)), None, "rounded up past it: as it is");
    // Height bounds it too: 300 high is 200 wide, rounded to 240.
    let high = Ask { max_height: Some(300), ..Ask::default() };
    assert_eq!(plan(2000, 3000, &high).map(|p| p.width), Some(240));
    // Width and height together are both bounds; Jellyfin would
    // stretch.
    let both = Ask { width: Some(1000), height: Some(300), ..Ask::default() };
    assert_eq!(plan(2000, 3000, &both).map(|p| p.width), Some(240));
    // A fill box is covered: 400 by 400 from 2:3 is 400 wide.
    let fill = Ask { fill_width: Some(400), fill_height: Some(400), ..Ask::default() };
    assert_eq!(plan(2000, 3000, &fill).map(|p| p.width), Some(400));
    let fill = Ask { fill_width: Some(400), fill_height: Some(900), ..Ask::default() };
    assert_eq!(plan(2000, 3000, &fill).map(|p| p.width), Some(600));
    // Within the bounds still.
    let fill = Ask { fill_height: Some(900), max_width: Some(300), ..Ask::default() };
    assert_eq!(plan(2000, 3000, &fill).map(|p| p.width), Some(320));
    // Zero is none.
    assert_eq!(plan(2000, 3000, &ask(0)), None);
}

#[test]
fn strict_bounds_share_one_scale_and_keep_at_least_one_pixel() {
    let fit = |w, h, ask: Ask| {
        let plan = plan(w, h, &Ask { exact: true, ..ask }).unwrap();
        target((w, h), Orientation::NoTransforms, plan, 0, false).unwrap()
    };
    let high = Ask { max_height: Some(280), ..Ask::default() };
    assert_eq!(fit(640, 960, high), (187, 280));
    assert_eq!(fit(640, 960, Ask { max_width: Some(480), ..high }), (187, 280));
    assert_eq!(fit(640, 960, Ask { fill_width: Some(500), ..high }), (187, 280));
    assert_eq!(fit(640, 960, Ask { width: Some(160), ..high }), (160, 240));
    assert_eq!(fit(960, 640, Ask { height: Some(240), ..ask(500) }), (360, 240));
    assert_eq!(fit(2, 960, high), (1, 280));
    assert_eq!(fit(1, 960, high), (1, 280));
    assert_eq!(fit(960, 1, ask(1)), (1, 1));
    assert_eq!(fit(100, 150, ask(29)), (29, 44));
    for width in WIDTHS {
        for n in [width - 1, *width, width + 1] {
            assert_eq!(fit(4000, 4000, ask(n)), (n, n));
        }
    }
}

#[tokio::test]
async fn exact_copies_survive_restart_without_overwriting_card_or_other_height() {
    let dir = tempfile::tempdir().unwrap();
    let start = || Resizer::new(context(), dir.path(), CpuPool::new(1));
    let poster = on_its_side(&jpeg_of(960, 640));
    let hash = hash_of(&poster);
    let load = || async { Ok(Some(poster.clone())) };
    let moonfin = Ask { exact: true, max_height: Some(280), ..Ask::default() };
    let home = Ask { exact: true, format: Want::Jpeg, ..ask(500) };
    assert_ne!(home.etag(&hash), Ask { exact: false, ..home }.etag(&hash));
    let before = start();
    for (request, expected) in [(ask(200), (240, 360)), (moonfin, (187, 280)), (home, (500, 750))] {
        let made = before.made(&hash, &request, load()).await.unwrap().unwrap();
        assert_eq!(seen_size(&made.bytes), Some(expected));
        assert_eq!(start().made(&hash, &request, unread()).await.unwrap(), Some(made));
    }
    // A different height at the same width mustn't reuse the 280-high copy.
    let odd = Ask { exact: true, ..ask(187) };
    let made = before.made(&hash, &odd, load()).await.unwrap().unwrap();
    assert_eq!(seen_size(&made.bytes), Some((187, 281)));
    assert!(start().made(&hash, &odd, unread()).await.is_err(), "uncommon sizes aren't stored");
    assert_eq!(seen_size(&start().made(&hash, &moonfin, unread()).await.unwrap().unwrap().bytes), Some((187, 280)));
}

#[tokio::test]
async fn a_square_box_keeps_the_edges_and_reports_the_format_it_made() {
    // A center crop would lose both stripes. WebP output falls back to
    // JPEG for an opaque source, PNG for a transparent one.
    let stripes = RgbImage::from_fn(80, 120, |_, y| {
        let value = if (12..108).contains(&y) { 0 } else { 255 };
        Rgb([value; 3])
    });
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 90).encode_image(&stripes).unwrap();
    let ask = Ask { exact: true, width: Some(60), height: Some(60), format: Want::named("Webp"), ..Ask::default() };
    let resizer = Resizer::uncached();
    let made = resizer.bytes(bytes, &ask).await.unwrap();
    assert_eq!(made.format, Some(Format::Jpeg));
    let image = image::load_from_memory(&made.bytes).unwrap().to_luma8();
    assert_eq!(image.dimensions(), (40, 60));
    for y in [2, 57] {
        assert!(image.get_pixel(20, y).0[0] > 240);
    }
    assert!(image.get_pixel(20, 30).0[0] < 15);
    let made = resizer.bytes(png_of(80, 120, true), &ask).await.unwrap();
    assert_eq!(made.format, Some(Format::Png));
    assert_eq!(seen_size(&made.bytes), Some((40, 60)));
}
