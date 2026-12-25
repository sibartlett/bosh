use api::testing::address::jellyfin_device;
use axum::http::HeaderMap;

#[test]
fn a_jellyfin_apps_device_is_read_from_its_header() {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-emby-authorization",
        r#"MediaBrowser Client="Infuse", Device="Living%20room%20TV", DeviceId="x", Version="8""#.parse().unwrap(),
    );
    assert_eq!(jellyfin_device(&headers).as_deref(), Some("Living room TV"));
    assert_eq!(jellyfin_device(&HeaderMap::new()), None);
}
