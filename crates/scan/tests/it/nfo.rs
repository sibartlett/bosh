//! Local cast and tags over successive scans.

#![allow(clippy::unwrap_used)]

use crate::scan::{OLD, setup};

#[tokio::test]
async fn a_movie_takes_its_cast_and_public_tags_again_when_the_nfo_changes() {
    let s = setup().await;
    s.file("Audit Alpha (2025).mp4", 300_000);
    let path = "Audit Alpha (2025).nfo";
    s.text(
        path,
        "<movie><actor><name>Sample Actor</name></actor><actor><name>Sample Actor</name></actor>
        <tag>Sample</tag><tag>Sample</tag><lockdata>true</lockdata></movie>",
        OLD,
    );
    assert_eq!(s.scan().await.nfos, 1);
    let work = sqlx::query_scalar("SELECT id FROM works").fetch_one(s.db.read()).await.unwrap();
    let tags = async || s.catalog.work_facts(&[work]).await.unwrap()[&work].tags.clone();
    let cast = async || s.catalog.credits(work).await.unwrap();
    assert_eq!(tags().await, ["Sample"]);
    assert!(s.catalog.work_labels(work).await.unwrap().is_empty());
    let initial = cast().await;
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].name, "Sample Actor");
    assert_eq!(s.scan().await.nfos, 0);
    assert_eq!(cast().await, initial);

    // An older scan cached the same size and time without importing the cast or tags.
    let mut tx = s.db.write().await.unwrap();
    sqlx::raw_sql(
        "UPDATE files SET sidecars = json_remove(sidecars, '$[0].reader');
                   DELETE FROM credits;
                   DELETE FROM work_tags WHERE kind = 'tag'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.scan().await.nfos, 1);
    assert_eq!(cast().await, initial);
    assert_eq!(tags().await, ["Sample"]);
    assert_eq!(s.scan().await.nfos, 0);
    s.text(
        path,
        "<movie><actor><name>New Actor</name></actor><actor><name>Sample Actor</name><role>Lead</role></actor>
        <tag>New</tag><lockdata>true</lockdata></movie>",
        OLD + 1,
    );
    assert_eq!(s.scan().await.nfos, 1);
    let changed = cast().await;
    assert_eq!(changed.len(), 2);
    assert_eq!(changed[0].name, "New Actor");
    assert_eq!(changed[1].person, initial[0].person);
    assert_eq!(changed[1].character, "Lead");
    assert_eq!(tags().await, ["New"]);
    s.text(path, "<movie><lockdata>true</lockdata></movie>", OLD + 2);
    assert_eq!(s.scan().await.nfos, 1);
    assert!(cast().await.is_empty());
    assert!(tags().await.is_empty());
}
