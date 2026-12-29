//! The local files and synthetic TMDB connection shared by Swiftfin and Moonfin tests.
use super::*;
use integrations::{Registry, Role, SecretKey};
use metadata_tmdb::Tmdb;

pub(super) async fn open(
    context: &Context,
    db: &db::Db,
    dir: &tempfile::TempDir,
) -> (FakeTmdb, integrations::Connections, Uuid) {
    let tmdb = FakeTmdb::start(KEY, Vec::new()).await;
    tmdb.add_show(severance());
    tmdb.add_show(bluey());
    let mut registry = Registry::new();
    registry.register(Arc::new(sources_local::Local)).unwrap();
    registry.register(Arc::new(Tmdb::at(tmdb.api()))).unwrap();
    let connections = integrations::Connections::new(
        context.clone(),
        db.clone(),
        registry,
        SecretKey::derive(&[1; 32]),
        dir.path().join("cache"),
    );
    let connection = sources_local::this_computer(&connections).await.unwrap();
    let provider = connections.registry().get("tmdb").unwrap().clone();
    let info = connections
        .store()
        .create(provider.as_ref(), "TMDB", &[Role::MetadataProvider], json!({ "api_key": KEY }))
        .await
        .unwrap();
    connections.open(info.id).await.unwrap();
    (tmdb, connections, connection)
}
