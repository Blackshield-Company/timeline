mod support;

use chrono::{TimeZone, Utc};
use serde_json::Value;
use std::fs;
use support::TestDir;
use timeline::{parse_timestamp, Event, Store};

fn sample_event(at: &str, description: &str) -> Event {
    Event {
        at: parse_timestamp(at).unwrap(),
        description: description.to_string(),
        source: "field log".to_string(),
        subject: None,
        location: None,
        lat: None,
        lon: None,
    }
}

#[test]
fn store_load_missing_returns_empty_without_creating_file() {
    let dir = TestDir::new("store-missing");
    let path = dir.path("timeline.json");

    let store = Store::load(&path).unwrap();

    assert!(store.events.is_empty());
    assert!(!path.exists());
}

#[test]
fn store_round_trip_preserves_order_values_and_omits_none_fields() {
    let dir = TestDir::new("store-roundtrip");
    let path = dir.path("nested-name.json");
    let mut first = sample_event("2026-09-18T09:00:00-04:00", "Later local time");
    first.source = "Café camera #1".to_string();
    let mut second = sample_event("2026-09-18T11:00:00Z", "Earlier UTC, second in file");
    second.subject = Some("Alex".to_string());
    second.location = Some("North Pier".to_string());
    second.lat = Some(-33.8688);
    second.lon = Some(151.2093);
    let store = Store {
        events: vec![first.clone(), second.clone()],
    };

    store.save(&path).unwrap();

    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains('\n'));
    let json: Value = serde_json::from_str(&raw).unwrap();
    let saved_first = &json["events"][0];
    for key in ["subject", "location", "lat", "lon"] {
        assert!(
            saved_first.get(key).is_none(),
            "{key} should be omitted: {raw}"
        );
    }
    assert_eq!(json["events"][1]["lat"], -33.8688);
    assert_eq!(json["events"][1]["subject"], "Alex");

    let loaded = Store::load(&path).unwrap();
    assert_eq!(loaded.events, vec![first, second]);
    assert_eq!(
        loaded.events[0].at,
        Utc.with_ymd_and_hms(2026, 9, 18, 13, 0, 0).unwrap()
    );
}

#[test]
fn store_load_applies_serde_defaults_and_normalizes_offsets() {
    let dir = TestDir::new("store-defaults");
    let empty_path = dir.path("empty-object.json");
    fs::write(&empty_path, "{}").unwrap();
    assert!(Store::load(&empty_path).unwrap().events.is_empty());

    let minimal_path = dir.path("minimal.json");
    fs::write(
        &minimal_path,
        r#"{"events":[{"at":"2026-09-18T09:15:00-04:00","description":"Sighting","source":"log"}]}"#,
    )
    .unwrap();
    let loaded = Store::load(&minimal_path).unwrap();
    assert_eq!(loaded.events.len(), 1);
    let event = &loaded.events[0];
    assert_eq!(
        event.at,
        Utc.with_ymd_and_hms(2026, 9, 18, 13, 15, 0).unwrap()
    );
    assert_eq!(event.subject, None);
    assert_eq!(event.location, None);
    assert_eq!(event.lat, None);
    assert_eq!(event.lon, None);
}

#[test]
fn store_load_distinguishes_read_and_parse_failures_with_path_context() {
    let dir = TestDir::new("store-load-errors");

    let as_directory = dir.path("directory-store.json");
    fs::create_dir(&as_directory).unwrap();
    let read_err = Store::load(&as_directory).unwrap_err();
    assert!(
        format!("{read_err:#}").contains(&format!("failed to read {}", as_directory.display())),
        "unexpected read error: {read_err:#}"
    );

    for (name, contents) in [
        ("broken-syntax.json", "{\"events\": ["),
        (
            "missing-source.json",
            r#"{"events":[{"at":"2026-09-18T09:00:00Z","description":"x"}]}"#,
        ),
        (
            "bad-event-time.json",
            r#"{"events":[{"at":"not-a-time","description":"x","source":"s"}]}"#,
        ),
    ] {
        let path = dir.path(name);
        fs::write(&path, contents).unwrap();
        let before = fs::read(&path).unwrap();
        let err = Store::load(&path).unwrap_err();
        assert!(
            format!("{err:#}").contains(&format!("failed to parse {}", path.display())),
            "expected parse context for {name}, got: {err:#}"
        );
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[test]
fn store_save_failure_reports_destination_without_partial_file() {
    let dir = TestDir::new("store-save-error");
    let path = dir.path("missing-parent/timeline.json");
    let store = Store {
        events: vec![sample_event("2026-09-18", "Unsaved")],
    };

    let err = store.save(&path).unwrap_err();

    assert!(
        format!("{err:#}").contains(&format!("failed to write {}", path.display())),
        "unexpected save error: {err:#}"
    );
    assert!(!path.exists());
}

#[test]
fn store_add_event_rejects_invalid_events_without_mutating_or_saving() {
    let dir = TestDir::new("store-add-validation");
    let path = dir.path("timeline.json");
    let invalid = [
        ("blank description", "   ", "log", Some(0.0), Some(0.0)),
        ("blank source", "Sighting", "\t", Some(0.0), Some(0.0)),
        ("NaN latitude", "Sighting", "log", Some(f64::NAN), Some(0.0)),
        (
            "infinite latitude",
            "Sighting",
            "log",
            Some(f64::INFINITY),
            Some(0.0),
        ),
        ("high latitude", "Sighting", "log", Some(90.1), Some(0.0)),
        ("low latitude", "Sighting", "log", Some(-90.1), Some(0.0)),
        (
            "NaN longitude",
            "Sighting",
            "log",
            Some(0.0),
            Some(f64::NAN),
        ),
        (
            "infinite longitude",
            "Sighting",
            "log",
            Some(0.0),
            Some(f64::NEG_INFINITY),
        ),
        ("high longitude", "Sighting", "log", Some(0.0), Some(180.1)),
        ("low longitude", "Sighting", "log", Some(0.0), Some(-180.1)),
    ];

    for (label, description, source, lat, lon) in invalid {
        let mut store = Store::default();
        let mut event = sample_event("2026-09-18T09:00:00Z", description);
        event.source = source.to_string();
        event.lat = lat;
        event.lon = lon;

        let result = store.add_event(event, &path);

        assert!(result.is_err(), "{label} was accepted");
        assert!(store.events.is_empty(), "{label} remained in memory");
        assert!(!path.exists(), "{label} created a store file");
    }

    let mut store = Store::default();
    let mut valid = sample_event("2026-09-18T09:00:00Z", "Boundary sighting");
    valid.lat = Some(-90.0);
    valid.lon = Some(180.0);
    store.add_event(valid.clone(), &path).unwrap();
    assert_eq!(store.events, vec![valid.clone()]);
    assert_eq!(Store::load(&path).unwrap().events, vec![valid]);
}

#[test]
fn store_add_event_save_failure_rolls_back_new_event() {
    let dir = TestDir::new("store-add-rollback");
    let path = dir.path("missing-parent/timeline.json");
    let original = sample_event("2026-09-18T09:00:00Z", "Existing");
    let mut store = Store {
        events: vec![original.clone()],
    };

    let result = store.add_event(sample_event("2026-09-18T10:00:00Z", "Unsaved"), &path);

    assert!(result.is_err());
    assert_eq!(store.events, vec![original]);
    assert!(!path.exists());
}

#[test]
fn sorted_events_is_stable_non_mutating_and_returns_independent_values() {
    let mut store = Store {
        events: vec![
            sample_event("2026-09-18T10:00:00Z", "late"),
            sample_event("2026-09-18T09:00:00Z", "tie-first"),
            sample_event("2026-09-18T09:00:00Z", "tie-second"),
            sample_event("2026-09-18T08:00:00Z", "early"),
        ],
    };
    store.events[1].subject = Some("Original".to_string());
    let original = store.events.clone();

    let mut sorted = store.sorted_events();
    let descs: Vec<&str> = sorted.iter().map(|e| e.description.as_str()).collect();
    assert_eq!(descs, vec!["early", "tie-first", "tie-second", "late"]);
    assert_eq!(store.events, original);

    sorted[1].description.clear();
    sorted.clear();
    assert_eq!(store.events, original);
}

#[test]
fn timestamps_trim_and_normalize_offsets_and_fractional_seconds() {
    let dt = parse_timestamp("  2026-09-18T14:32:00.123456789+05:30  ").unwrap();
    assert_eq!(
        dt,
        Utc.with_ymd_and_hms(2026, 9, 18, 9, 2, 0).unwrap()
            + chrono::Duration::nanoseconds(123_456_789)
    );
    assert_eq!(dt.timestamp_subsec_nanos(), 123_456_789);

    let western = parse_timestamp("2026-09-18T09:00:00-04:00").unwrap();
    assert_eq!(
        western,
        Utc.with_ymd_and_hms(2026, 9, 18, 13, 0, 0).unwrap()
    );

    let midnight = parse_timestamp("  2024-02-29  ").unwrap();
    assert_eq!(
        midnight,
        Utc.with_ymd_and_hms(2024, 2, 29, 0, 0, 0).unwrap()
    );
}

#[test]
fn timestamps_observe_gregorian_century_leap_rules() {
    assert!(parse_timestamp("2000-02-29").is_ok());
    assert!(parse_timestamp("2024-02-29").is_ok());
    for invalid in ["1900-02-29", "2100-02-29", "2026-02-29"] {
        assert!(
            parse_timestamp(invalid).is_err(),
            "{invalid} is not a leap day"
        );
    }
}

#[test]
fn timestamps_reject_invalid_dates_and_missing_timezones() {
    for input in [
        "",
        "   ",
        "not a date",
        "2026-13-01",
        "2026-00-10",
        "2026-09-00",
        "2026-09-18T14:32:00",
        "2026-09-18 14:32:00",
        "09/18/2026",
    ] {
        let err = parse_timestamp(input).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains(&format!("unrecognized timestamp '{input}'")),
            "unexpected error for {input:?}: {msg}"
        );
        assert!(msg.contains("expected RFC3339 or YYYY-MM-DD"), "{msg}");
    }
}
