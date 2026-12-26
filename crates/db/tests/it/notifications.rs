//! Producer events commit with the action. No report, address or credential
//! is copied into the queue.

#![allow(clippy::unwrap_used)]

#[tokio::test]
async fn only_administrator_main_profiles_get_the_move_and_only_the_account_holder_gets_security() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let mut tx = db.write().await.unwrap();
    for query in [
        "INSERT INTO accounts(id,name,created) VALUES (x'01','sam',0),(x'02','alex',0)",
        "INSERT INTO profiles(id,account_id,name,role,main,created) VALUES
            (x'03',x'01','sam',1,1,0),(x'04',x'01','robin',2,0,0),(x'05',x'02','alex',3,1,0)",
        "INSERT INTO moving_in_runs(id,kind,state,step,server_id,server_name,address,account_id,profile_id,choices,started)
            VALUES(x'06','first','running','report','server','library','private',x'01',x'03','{}',1)",
        "UPDATE moving_in_runs SET state='stopped',why='failed'",
        "UPDATE moving_in_runs SET state='running'",
        "UPDATE moving_in_runs SET state='finished',report='private'",
        "UPDATE moving_in_runs SET state='finished'",
        "INSERT INTO app_passwords(id,password_hash,account_id,profile_id,name,created)
            VALUES(x'07',x'08',x'01',x'04','private',1)",
        "UPDATE accounts SET password_hash='private' WHERE id=x'02'",
    ] {
        sqlx::query(query).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    let rows: Vec<String> =
        sqlx::query_scalar("SELECT hex(profile)||' '||kind||' '||detail FROM notification_events ORDER BY seq")
            .fetch_all(db.read())
            .await
            .unwrap();
    assert_eq!(
        rows,
        [
            "03 move_finished stopped",
            "03 move_finished finished",
            "03 security app_password",
            "05 security password_changed",
        ]
    );
    let mut tx = db.write().await.unwrap();
    sqlx::query("DELETE FROM accounts").execute(&mut *tx).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM notification_events").fetch_one(&mut *tx).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_requests_wants_are_told_of_as_each_is_met_instead_of_the_list_entry() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let mut tx = db.write().await.unwrap();
    for query in [
        "INSERT INTO accounts(id,name,created) VALUES (x'01','sam',0)",
        "INSERT INTO profiles(id,account_id,name,role,main,created) VALUES (x'02',x'01','sam',3,1,0)",
        "INSERT INTO libraries(id,name,kind,position,language,country,created,seq)
         VALUES(x'03','Shows','shows',0,'en','US',0,1)",
        "INSERT INTO works(id,kind,root_id,language,title,sort_title,origin,seq) VALUES
         (x'04','show',x'04','en','Show','Show','provider',1),
         (x'05','episode',x'04','en','A','A','provider',2),
         (x'06','episode',x'04','en','B','B','provider',3)",
        "INSERT INTO work_states(profile_id,work_id,listed,seq) VALUES(x'02',x'04',1,1)",
        "INSERT INTO requests(id,profile_id,work_id,library_id,connection_id,episodes,seasons,made,seq,title_id)
         VALUES(x'07',x'02',x'04',x'03',x'08','seasons','[1]',1,1,1)",
        "INSERT INTO wants(id,work_id,reason,library_id,state,since,seq) VALUES
         (x'09',x'05','request',x'03','wanted',1,1),(x'10',x'06','request',x'03','wanted',1,2)",
        "INSERT INTO want_requests VALUES(x'09',x'07'),(x'10',x'07')",
        "INSERT INTO notification_events(profile,kind,subject,detail) VALUES(x'02','list_available',x'04','[]')",
        "UPDATE wants SET state='met', ended=7 WHERE id=x'09'",
        "UPDATE wants SET state='met', ended=8 WHERE id=x'10'",
        "UPDATE wants SET state='met', ended=9 WHERE id=x'10'",
    ] {
        sqlx::query(query).execute(&mut *tx).await.unwrap();
    }
    // Whether each made the request ready for its profile is the worker's to tell.
    let told: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT category, since FROM notification_inbox ORDER BY seq")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
    let told: Vec<_> = told.iter().map(|(category, since)| (category.as_str(), *since)).collect();
    assert_eq!(told, [("superseded", None), ("requests", Some(7)), ("requests", Some(8))]);
    // With Requests off on every channel, the list's notice is the one there is.
    for (requests, expected) in [
        (r#"{"bosh":false,"push":false,"email":false}"#, "list_available"),
        (r#"{"bosh":false,"push":true}"#, "superseded"),
    ] {
        sqlx::query("INSERT OR REPLACE INTO notification_settings VALUES(x'02', ?1)")
            .bind(format!(r#"{{"kinds":{{"requests":{requests}}}}}"#))
            .execute(&mut *tx)
            .await
            .unwrap();
        let first: String = sqlx::query_scalar("SELECT category FROM notification_inbox ORDER BY seq LIMIT 1")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(first, expected, "{requests}");
    }
}

#[tokio::test]
async fn handing_the_server_over_appoints_no_new_administrator() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let mut tx = db.write().await.unwrap();
    for query in [
        "INSERT INTO accounts(id,name,created) VALUES (x'01','sam',0),(x'02','alex',0),(x'03','robin',0)",
        "INSERT INTO profiles(id,account_id,name,role,main,created) VALUES
            (x'04',x'01','sam',1,1,0),(x'05',x'02','alex',2,1,0),(x'06',x'03','robin',3,1,0)",
        "DELETE FROM notification_events",
        "UPDATE profiles SET role=2 WHERE id=x'04'",
        "UPDATE profiles SET role=1 WHERE id=x'05'",
        "UPDATE profiles SET role=2 WHERE id=x'06'",
    ] {
        sqlx::query(query).execute(&mut *tx).await.unwrap();
    }
    let appointed: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT hex(subject) FROM notification_events WHERE kind='new_administrator'")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
    assert_eq!(appointed, ["06"]);
}
