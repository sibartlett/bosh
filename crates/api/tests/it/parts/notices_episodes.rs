use api::testing::notices::episodes::{ids, run};
use catalog::EpisodePlace;
use uuid::Uuid;

#[test]
fn episodes_merged_since_count_once() {
    let [a, b] = [1, 2].map(Uuid::from_u128);
    assert_eq!(ids("new_episodes", &serde_json::to_string(&[b, a, b]).unwrap_or_default()), [a, b]);
}

#[test]
fn only_one_run_of_episodes_is_spelled_out() {
    let words = |at: &[(Option<i64>, Option<i64>)]| {
        let ids: Vec<_> = (1..=at.len() as u128).map(Uuid::from_u128).collect();
        let place = |&(season, number): &(_, _)| EpisodePlace {
            show: Uuid::nil(),
            show_title: String::new(),
            season,
            number,
            last_number: None,
        };
        run("en", &ids, &ids.iter().copied().zip(at.iter().map(place)).collect())
    };
    let at = |season, number| (Some(season), Some(number));
    assert_eq!(words(&[at(2, 1)]).as_deref(), Some("Season 2, episode 1"));
    assert_eq!(words(&[at(3, 4), at(3, 2), at(3, 3)]).as_deref(), Some("Season 3, episodes 2 to 4"));
    assert_eq!(words(&[at(0, 3)]).as_deref(), Some("Special 3"));
    assert_eq!(words(&[at(0, 3), at(0, 4)]).as_deref(), Some("Specials 3 to 4"));
    for scattered in
        [vec![at(1, 1), at(1, 3)], vec![at(1, 9), at(2, 10)], vec![(Some(1), None)], vec![(None, Some(1))], vec![]]
    {
        assert_eq!(words(&scattered), None, "{scattered:?}");
    }
}
