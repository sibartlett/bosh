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
