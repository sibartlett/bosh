use api::testing::history::{browser_and_system, keep_code, keep_of};
use playback::Keep;

#[test]
fn a_browser_and_its_system_are_read_from_its_user_agent() {
    use targets::{Browser, System};
    let firefox = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";
    assert_eq!(browser_and_system(firefox), (Some(Browser::Firefox), Some(System::Windows)));
    let edge =
        "Mozilla/5.0 (Windows NT 10.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36 Edg/140.0";
    assert_eq!(browser_and_system(edge).0, Some(Browser::Edge));
    let safari = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
    assert_eq!(browser_and_system(safari), (Some(Browser::Safari), Some(System::Iphone)));
    let chrome = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";
    assert_eq!(browser_and_system(chrome), (Some(Browser::Chrome), Some(System::Mac)));
    assert_eq!(browser_and_system(""), (None, None));
}

#[test]
fn keeps_read_back_as_written() {
    for keep in [Keep::ThreeMonths, Keep::OneYear, Keep::TwoYears, Keep::Forever] {
        assert_eq!(keep_of(keep_code(keep)), Some(keep));
    }
    assert_eq!(keep_of("6m"), None);
}
