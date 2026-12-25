use api::testing::connections::{HealthView, worded};
use api::testing::language::Lang;
use integrations::Health;

#[test]
fn a_reason_comes_with_what_goes_in_its_words() {
    let limited = Health::Degraded { reason: integrations::Reason::new("rate_limited").with("seconds", "30") };
    let view = serde_json::to_value(HealthView::new(limited)).unwrap_or_default();
    assert_eq!(
        view,
        serde_json::json!({ "state": "degraded", "reason": "rate_limited", "reason_values": { "seconds": "30" } })
    );
    let online = serde_json::to_value(HealthView::new(Health::Online)).unwrap_or_default();
    assert_eq!(online, serde_json::json!({ "state": "online" }));
}

#[test]
fn a_connection_awaiting_retry_doesnt_report_a_past_dns_outage() {
    let health = Health::offline(integrations::Reason::new("dns_down"));
    let view = serde_json::to_value(HealthView::new(health)).unwrap_or_default();
    assert_eq!(view, serde_json::json!({ "state": "offline" }));
}

#[test]
fn a_schemas_titles_and_descriptions_are_worded() {
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "api_key": { "title": "connections.integrations.tmdb.apiKey", "description": "not a key" },
            "title": { "type": "string" },
        },
    });
    let worded = worded(schema, Lang("en"));
    assert_eq!(worded["properties"]["api_key"]["title"], "API key");
    assert_eq!(worded["properties"]["api_key"]["description"], "not a key", "words that aren't a key stay");
    assert_eq!(worded["properties"]["title"], serde_json::json!({ "type": "string" }), "a setting called title");
}
