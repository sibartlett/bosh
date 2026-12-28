//! Run alone so the decode count and the process peak belong to this test.

use super::*;

pub(super) static DECODES: AtomicU64 = AtomicU64::new(0);

impl Resizer {
    pub(super) async fn prepared(&self) {
        // Each queued picture holds a permit until all its writes have finished.
        let _done = self.inner.waiting.acquire_many(u32::try_from(PREPARED_AT_MOST).unwrap()).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "measure cold card preparation in a release build"]
async fn preparing_large_cards() {
    let dir = tempfile::tempdir().unwrap();
    let context = Context::system();
    let cpu = CpuPool::new(2);
    let poster = tests::jpeg_of(2000, 3000);
    let hash = hash_of(&poster);
    let mut expected = Vec::new();
    for width in CARD_WIDTHS {
        let ask = Ask { max_width: Some(*width), ..Ask::default() };
        let made = Resizer::uncached().bytes(poster.clone(), &ask).await.unwrap();
        assert!(made.variant.is_some());
        expected.push((ask, made));
    }
    let before = DECODES.load(Ordering::Relaxed);
    let start = context.clock().elapsed();
    let mut bytes = 0;
    for i in 0..16 {
        let resizer = Resizer::new(context.clone(), dir.path().join(i.to_string()), cpu.clone());
        let original = poster.clone();
        resizer.prepare(&hash, (2000, 3000), CARD_WIDTHS, move || async move { Ok(Some(original)) });
        resizer.prepared().await;
        for (ask, reference) in &expected {
            let card = resizer.made(&hash, ask, async { Ok(None) }).await.unwrap().unwrap();
            assert_eq!(&card, reference);
            bytes += card.bytes.len();
        }
    }
    let elapsed = context.clock().elapsed() - start;
    let decodes = DECODES.load(Ordering::Relaxed) - before;
    println!("16 cold pairs: {decodes} decodes, {bytes} bytes, {elapsed:?}");
}

/// A page of cache misses with sizes remembered from the scan. Use the same
/// pixels with a different JPEG comment for each work so every result can
/// be checked against one reference resize.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "measure a burst of requests in a release build"]
async fn delivering_posters() {
    let dir = tempfile::tempdir().unwrap();
    let context = Context::system();
    let resizer = Resizer::new(context.clone(), dir.path().join("pictures"), CpuPool::new(2));
    let blobs = crate::Blobs::new(dir.path().join("blobs")).with_resizer(resizer.clone());
    let (width, height) = (1000, 1500);
    let mut poster = Vec::new();
    {
        let mut seed = 1_u32;
        let pixels = RgbImage::from_fn(width, height, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [_, r, g, b] = seed.to_le_bytes();
            image::Rgb([r, g, b])
        });
        JpegEncoder::new_with_quality(&mut poster, 90).encode_image(&pixels).unwrap();
    }
    let ask = Ask { max_width: Some(480), ..Ask::default() };
    let reference = Resizer::uncached().bytes(poster.clone(), &ask).await.unwrap();
    assert_eq!(picture::read(&reference.bytes), Some((Format::Jpeg, 480, 720)));
    poster.splice(2..2, [0xff, 0xfe, 0, 3, 0]);
    let mut hashes = Vec::new();
    for i in 0..48 {
        poster[6] = i;
        let hash = blobs.put(poster.clone()).await.unwrap();
        resizer.remember(&hash, Size { width, height, written: false });
        hashes.push(hash);
    }
    let before = DECODES.load(Ordering::Relaxed);
    let start = context.clock().elapsed();
    let mut times = futures_util::future::join_all(hashes.iter().map(|hash| async {
        let made = blobs.made(hash, &ask).await.unwrap().unwrap();
        let elapsed = context.clock().elapsed() - start;
        assert_eq!(made.bytes, reference.bytes);
        elapsed.as_micros()
    }))
    .await;
    times.sort_unstable();
    let decodes = DECODES.load(Ordering::Relaxed) - before;
    assert_eq!(decodes, 48);
    println!("{} bytes per source, {} per card, {decodes} decodes, us {times:?}", poster.len(), reference.bytes.len());
}
