use api::testing::profile_limits::fingerprint;
use catalog::{Access, Rule};
use uuid::Uuid;

fn rule(age: Option<u8>, hidden: &[&str]) -> Rule {
    Rule { age, hidden: hidden.iter().map(|l| (*l).to_owned()).collect(), ..Rule::default() }
}

#[test]
fn a_fingerprint_changes_with_what_a_profile_sees_and_only_then() {
    let all = fingerprint(&Access::everything());
    assert_eq!(all.len(), 16);
    let a = Uuid::from_u128(1);
    let b = Uuid::from_u128(2);
    let one = fingerprint(&Access::new(Some(vec![a]), vec![]));
    let both = fingerprint(&Access::new(Some(vec![a, b]), vec![]));
    assert!(all != one && one != both && all != both);
    assert_eq!(both, fingerprint(&Access::new(Some(vec![b, a]), vec![])), "the libraries' order says nothing");
    assert_ne!(fingerprint(&Access::nothing()), all, "no library isn't every library");

    let twelve = fingerprint(&Access::new(None, vec![rule(Some(12), &[])]));
    assert_ne!(twelve, all);
    assert_ne!(twelve, fingerprint(&Access::new(None, vec![rule(Some(7), &[])])));
    let labels = fingerprint(&Access::new(None, vec![rule(None, &["horror", "gore"])]));
    assert_eq!(labels, fingerprint(&Access::new(None, vec![rule(None, &["gore", "horror"])])));
    assert_ne!(labels, fingerprint(&Access::new(None, vec![rule(None, &["horror"])])));
    assert_eq!(labels, fingerprint(&Access::new(None, vec![rule(None, &["Horror", "GORE", "gore"])])));
    // Two rules, own and its main profile's, in either order.
    assert_eq!(
        fingerprint(&Access::new(None, vec![rule(Some(12), &[]), rule(None, &["x"])])),
        fingerprint(&Access::new(None, vec![rule(None, &["x"]), rule(Some(12), &[])])),
    );
}
