//! Integration tests for the timeline core library.
//! All test data is fictional.

use chrono::TimeZone;
use chrono::Utc;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use timeline::{
    detect_conflicts, import_csv, parse_timestamp, render_markdown, Confidence, Conflict, Event,
    Store,
};

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "timeline-test-{}-{name}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn event(
    at: &str,
    desc: &str,
    source: &str,
    subject: Option<&str>,
    location: Option<&str>,
) -> Event {
    Event {
        at: parse_timestamp(at).unwrap(),
        description: desc.to_string(),
        source: source.to_string(),
        subject: subject.map(str::to_string),
        location: location.map(str::to_string),
        lat: None,
        lon: None,
    }
}

#[test]
fn timestamps_parse_rfc3339_and_plain_dates() {
    let dt = parse_timestamp("2026-09-18T14:32:00Z").unwrap();
    assert_eq!(dt, Utc.with_ymd_and_hms(2026, 9, 18, 14, 32, 0).unwrap());

    let date = parse_timestamp("2026-09-18").unwrap();
    assert_eq!(date, Utc.with_ymd_and_hms(2026, 9, 18, 0, 0, 0).unwrap());

    assert!(parse_timestamp("not a date").is_err());
}

#[test]
fn store_sorts_events_chronologically() {
    let store = Store {
        events: vec![
            event("2026-09-18T15:00:00Z", "third", "s1", None, None),
            event("2026-09-18T09:00:00Z", "first", "s1", None, None),
            event("2026-09-18T12:00:00Z", "second", "s1", None, None),
        ],
    };
    let sorted = store.sorted_events();
    let descs: Vec<&str> = sorted.iter().map(|e| e.description.as_str()).collect();
    assert_eq!(descs, vec!["first", "second", "third"]);
}

#[test]
fn csv_import_parses_all_columns() {
    let dir = std::env::temp_dir().join(format!("timeline-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("import.csv");
    std::fs::write(
        &path,
        "at,desc,source,subject,location\n\
         2026-09-18T09:15:00Z,Phone call placed,phone records,Alex Merren,Dockside\n\
         2026-09-18,Seen near pier,witness statement #2,Alex Merren,\n",
    )
    .unwrap();

    let events = import_csv(&path).unwrap();
    std::fs::remove_dir_all(&dir).ok();

    assert_eq!(events.len(), 2);
    assert_eq!(events[0].description, "Phone call placed");
    assert_eq!(events[0].source, "phone records");
    assert_eq!(events[0].subject.as_deref(), Some("Alex Merren"));
    assert_eq!(events[0].location.as_deref(), Some("Dockside"));
    // Date-only row normalizes to midnight UTC.
    assert_eq!(
        events[1].at,
        Utc.with_ymd_and_hms(2026, 9, 18, 0, 0, 0).unwrap()
    );
    // Empty location column becomes None.
    assert_eq!(events[1].location, None);
}

#[test]
fn csv_import_allows_optional_trailing_coordinate_columns() {
    let dir = TestDir::new("csv-flexible");

    let extra_path = dir.path("extra-coords.csv");
    std::fs::write(
        &extra_path,
        "at,desc,source,subject,location\n\
         2026-09-18T09:00:00Z,No coords,phone records,Alex Merren,Dockside\n\
         2026-09-18T09:30:00Z,With coords,camera,Alex Merren,Ridgeline Pass,36.0,-80.5\n",
    )
    .unwrap();
    let events = import_csv(&extra_path).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].lat, None);
    assert_eq!(events[0].lon, None);
    assert_eq!(events[1].lat, Some(36.0));
    assert_eq!(events[1].lon, Some(-80.5));

    let omitted_trailing_path = dir.path("omitted-trailing.csv");
    std::fs::write(
        &omitted_trailing_path,
        "at,desc,source,subject,location,lat,lon\n\
         2026-09-18T09:00:00Z,Missing trailing fields,phone records,Alex Merren,Dockside\n\
         2026-09-18T09:30:00Z,Present fields,camera,Alex Merren,Ridgeline Pass,40.0,-81.0\n",
    )
    .unwrap();
    let events = import_csv(&omitted_trailing_path).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].lat, None);
    assert_eq!(events[0].lon, None);
    assert_eq!(events[1].lat, Some(40.0));
    assert_eq!(events[1].lon, Some(-81.0));
}

#[test]
fn csv_import_rejects_invalid_coordinates_instead_of_dropping_them() {
    let dir = TestDir::new("csv-bad-coords");
    for (name, lat, lon) in [
        ("text.csv", "not-a-number", "-80.0"),
        ("nan.csv", "NaN", "-80.0"),
        ("inf.csv", "36.0", "inf"),
        ("lat-range.csv", "91.5", "-80.0"),
        ("lon-range.csv", "36.0", "-181"),
    ] {
        let path = dir.path(name);
        std::fs::write(
            &path,
            format!(
                "at,desc,source,subject,location,lat,lon\n2026-09-18T09:00:00Z,Sighting,phone,Alex,Dockside,{lat},{lon}\n"
            ),
        )
        .unwrap();
        let err = import_csv(&path).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("CSV line 2"),
            "expected line-numbered coordinate error for {name}, got: {msg}"
        );
    }

    let ok_path = dir.path("bounds.csv");
    std::fs::write(
        &ok_path,
        "at,desc,source,subject,location,lat,lon\n\
         2026-09-18T09:00:00Z,North pole,phone,Alex,Arctic,90.0,180.0\n\
         2026-09-18T10:00:00Z,South pole,phone,Alex,Antarctic,-90.0,-180.0\n",
    )
    .unwrap();
    let events = import_csv(&ok_path).unwrap();
    assert_eq!(events[0].lat, Some(90.0));
    assert_eq!(events[1].lon, Some(-180.0));
}

#[test]
fn csv_import_reports_physical_line_numbers_with_blank_and_multiline_rows() {
    let dir = TestDir::new("csv-line-numbers");
    let path = dir.path("multiline.csv");
    std::fs::write(
        &path,
        "at,desc,source,subject,location\n\
         \n\
         2026-09-18T09:00:00Z,\"Valid event\n\
         spanning two lines\",phone,Alex,Dockside\n\
         not-a-date,Bad timestamp,phone,Alex,Dockside\n",
    )
    .unwrap();
    let err = import_csv(&path).unwrap_err();
    let msg = format!("{err:#}");
    assert!(
        msg.contains("CSV line 5"),
        "expected physical line 5 in error, got: {msg}"
    );
}

#[test]
fn conflicts_flag_impossible_travel() {
    // Same fictional subject at two different fictional locations 10 minutes apart.
    let events = vec![
        event(
            "2026-09-18T09:00:00Z",
            "Debit card used",
            "bank records",
            Some("Alex Merren"),
            Some("Dockside"),
        ),
        event(
            "2026-09-18T09:10:00Z",
            "Toll booth camera hit",
            "highway authority",
            Some("Alex Merren"),
            Some("Ridgeline Pass"),
        ),
    ];
    let conflicts = detect_conflicts(&events, 30);
    assert!(
        conflicts.iter().any(|c| matches!(
            c,
            Conflict::ImpossibleTravel { subject, .. } if subject == "Alex Merren"
        )),
        "expected an ImpossibleTravel conflict, got: {conflicts:?}"
    );
}

#[test]
fn conflicts_flag_duplicate_descriptions_across_sources() {
    let events = vec![
        event(
            "2026-09-18T09:00:00Z",
            "Warehouse door forced",
            "patrol log",
            None,
            None,
        ),
        event(
            "2026-09-18T09:05:00Z",
            "Warehouse door forced",
            "security camera",
            None,
            None,
        ),
    ];
    let conflicts = detect_conflicts(&events, 30);
    assert!(
        conflicts
            .iter()
            .any(|c| matches!(c, Conflict::DuplicateDescription { .. })),
        "expected a DuplicateDescription conflict, got: {conflicts:?}"
    );
}

#[test]
fn clean_timeline_has_no_conflicts() {
    // Fictional but plausible: same subject, locations 3 hours apart — plenty of travel time.
    let events = vec![
        event(
            "2026-09-18T09:00:00Z",
            "Checked into motel",
            "motel register",
            Some("Alex Merren"),
            Some("Dockside"),
        ),
        event(
            "2026-09-18T12:00:00Z",
            "Fuel purchase",
            "card processor",
            Some("Alex Merren"),
            Some("Ridgeline Pass"),
        ),
        event(
            "2026-09-18T12:30:00Z",
            "Fuel purchase",
            "card processor",
            Some("Jordan Vale"),
            Some("Ridgeline Pass"),
        ),
    ];
    let conflicts = detect_conflicts(&events, 30);
    assert!(
        conflicts.is_empty(),
        "expected no conflicts, got: {conflicts:?}"
    );
}

#[test]
fn export_produces_markdown() {
    let events = vec![
        event(
            "2026-09-18T09:00:00Z",
            "Checked into motel",
            "motel register",
            Some("Alex Merren"),
            Some("Dockside"),
        ),
        event(
            "2026-09-18T08:00:00Z",
            "Left apartment",
            "door camera",
            None,
            None,
        ),
    ];
    let md = render_markdown(&events, "Evidence Timeline");
    assert!(md.starts_with("# Evidence Timeline"));
    assert!(md.contains("- **2026-09-18T08:00:00+00:00** — Left apartment *(source: door camera)*"));
    assert!(md.contains("*(source: motel register)*"));
    assert!(md.contains("subject: `Alex Merren`"));
    assert!(md.contains("location: `Dockside`"));
    // Sorted: the 08:00 event must appear before the 09:00 event.
    let first = md.find("Left apartment").unwrap();
    let second = md.find("Checked into motel").unwrap();
    assert!(first < second);
}

#[test]
fn coordinates_flag_a_drive_that_misses_the_flat_window() {
    let mut first = event(
        "2026-09-18T09:00:00Z",
        "Debit card used",
        "bank records",
        Some("Alex Merren"),
        Some("Dockside"),
    );
    first.lat = Some(36.0);
    first.lon = Some(-80.0);
    let mut second = event(
        "2026-09-18T10:30:00Z",
        "Toll booth camera hit",
        "highway authority",
        Some("Alex Merren"),
        Some("Ridgeline Pass"),
    );
    second.lat = Some(40.0);
    second.lon = Some(-80.0);

    let conflicts = detect_conflicts(&[first, second], 30);
    let Conflict::ImpossibleTravel {
        gap_minutes,
        required_minutes,
        confidence,
        ..
    } = &conflicts[0]
    else {
        panic!("expected a drive-time conflict, got: {conflicts:?}");
    };
    assert_eq!(*gap_minutes, 90);
    assert!(required_minutes.unwrap() > 90);
    assert_eq!(*confidence, Confidence::High);
}

#[test]
fn same_place_ignoring_case_is_not_a_conflict() {
    let events = vec![
        event(
            "2026-09-18T09:00:00Z",
            "Debit card used",
            "bank records",
            Some("Alex Merren"),
            Some("dockside"),
        ),
        event(
            "2026-09-18T09:05:00Z",
            "Witness saw him",
            "statement",
            Some("Alex Merren"),
            Some("Dockside"),
        ),
    ];
    assert!(detect_conflicts(&events, 30).is_empty());
}

#[test]
fn antipodal_sightings_do_not_produce_zero_minute_drive_estimates() {
    let mut first = event(
        "2026-09-18T09:00:00Z",
        "Sighting one",
        "sensor a",
        Some("Alex Merren"),
        Some("South Dock"),
    );
    first.lat = Some(-58.051393000000004);
    first.lon = Some(-23.542221000000012);
    let mut second = event(
        "2026-09-18T10:00:00Z",
        "Sighting two",
        "sensor b",
        Some("Alex Merren"),
        Some("North Station"),
    );
    second.lat = Some(58.051393080900006);
    second.lon = Some(156.45777901239998);

    let conflicts = timeline::detect_conflicts_at(&[first, second], 30, 45.0);
    let Some(Conflict::ImpossibleTravel {
        required_minutes,
        confidence,
        gap_minutes,
        ..
    }) = conflicts.first()
    else {
        panic!("antipodal sightings one hour apart must be flagged: {conflicts:?}");
    };
    let required = required_minutes.expect("coordinates present");
    assert!(
        required > 10_000,
        "expected a multi-hour drive estimate, got {required} minutes (gap {gap_minutes})"
    );
    assert_eq!(*confidence, Confidence::High);
}

#[test]
fn non_finite_speed_does_not_produce_zero_minute_drive_estimates() {
    let mut first = event(
        "2026-09-18T09:00:00Z",
        "Sighting one",
        "sensor a",
        Some("Alex Merren"),
        Some("Dockside"),
    );
    first.lat = Some(36.0);
    first.lon = Some(-80.0);
    let mut second = event(
        "2026-09-18T09:10:00Z",
        "Sighting two",
        "sensor b",
        Some("Alex Merren"),
        Some("Ridgeline Pass"),
    );
    second.lat = Some(36.5);
    second.lon = Some(-80.0);

    for mph in [f64::NAN, f64::INFINITY] {
        let conflicts = timeline::detect_conflicts_at(&[first.clone(), second.clone()], 30, mph);
        let Some(Conflict::ImpossibleTravel {
            required_minutes, ..
        }) = conflicts.first()
        else {
            panic!("flat window should still flag pair at mph={mph}");
        };
        assert_eq!(
            *required_minutes, None,
            "non-finite speed {mph} must not yield a drive estimate"
        );
    }
}

#[test]
fn impossible_travel_is_not_masked_by_unlocated_intermediate_events() {
    let events = vec![
        event(
            "2026-09-18T09:00:00Z",
            "Debit card used",
            "bank records",
            Some("Alex Merren"),
            Some("Dockside"),
        ),
        event(
            "2026-09-18T09:05:00Z",
            "Phone call without location tag",
            "phone records",
            Some("Alex Merren"),
            None,
        ),
        event(
            "2026-09-18T09:10:00Z",
            "Toll booth camera hit",
            "highway authority",
            Some("Alex Merren"),
            Some("Ridgeline Pass"),
        ),
    ];
    let conflicts = detect_conflicts(&events, 30);
    assert!(
        conflicts.iter().any(|c| matches!(
            c,
            Conflict::ImpossibleTravel { first, second, .. }
                if first.location.as_deref() == Some("Dockside")
                    && second.location.as_deref() == Some("Ridgeline Pass")
        )),
        "expected Dockside-to-Ridgeline travel conflict despite unlocated middle event, got: {conflicts:?}"
    );
}

#[test]
fn blank_subjects_and_locations_are_not_treated_as_real_places_or_people() {
    let blank_loc = event(
        "2026-09-18T09:00:00Z",
        "First sighting",
        "s1",
        Some("Alex Merren"),
        Some("   "),
    );
    let real_loc = event(
        "2026-09-18T09:05:00Z",
        "Second sighting",
        "s2",
        Some("Alex Merren"),
        Some("Dockside"),
    );
    assert!(
        detect_conflicts(&[blank_loc, real_loc], 30).is_empty(),
        "a blank location should be treated as unknown, not a distinct place"
    );

    let first_blank_subject = event(
        "2026-09-18T09:00:00Z",
        "First sighting",
        "s1",
        Some(""),
        Some("Dockside"),
    );
    let second_blank_subject = event(
        "2026-09-18T09:05:00Z",
        "Second sighting",
        "s2",
        Some("   "),
        Some("Ridgeline Pass"),
    );
    assert!(
        detect_conflicts(&[first_blank_subject, second_blank_subject], 30).is_empty(),
        "events with blank subjects must not be grouped as the same person"
    );
}

#[test]
fn conflict_output_order_is_deterministic() {
    let events = vec![
        event(
            "2026-09-18T09:00:00Z",
            "Bravo duplicate",
            "src-a",
            Some("Zed"),
            Some("Loc A"),
        ),
        event(
            "2026-09-18T09:05:00Z",
            "Bravo duplicate",
            "src-b",
            Some("Zed"),
            Some("Loc B"),
        ),
        event(
            "2026-09-18T10:00:00Z",
            "Alpha duplicate",
            "src-c",
            Some("Amy"),
            Some("Loc C"),
        ),
        event(
            "2026-09-18T10:05:00Z",
            "Alpha duplicate",
            "src-d",
            Some("Amy"),
            Some("Loc D"),
        ),
    ];

    let first = detect_conflicts(&events, 30);
    for _ in 0..20 {
        assert_eq!(detect_conflicts(&events, 30), first);
    }

    let subjects: Vec<&str> = first
        .iter()
        .filter_map(|c| match c {
            Conflict::ImpossibleTravel { subject, .. } => Some(subject.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(subjects, vec!["Amy", "Zed"]);

    let dupes: Vec<&str> = first
        .iter()
        .filter_map(|c| match c {
            Conflict::DuplicateDescription { description, .. } => Some(description.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(dupes, vec!["Alpha duplicate", "Bravo duplicate"]);
}

#[test]
fn extreme_window_minutes_does_not_overflow_or_panic() {
    let events = vec![
        event(
            "2026-09-18T09:00:00Z",
            "Sighting one",
            "s1",
            Some("Alex Merren"),
            Some("Dockside"),
        ),
        event(
            "2026-09-18T09:05:00Z",
            "Sighting two",
            "s2",
            Some("Alex Merren"),
            Some("Ridgeline Pass"),
        ),
    ];
    assert_eq!(detect_conflicts(&events, i64::MAX).len(), 1);
    assert!(detect_conflicts(&events, i64::MIN).is_empty());
}

fn run_cli(dir: &TestDir, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_timeline"))
        .args(args)
        .current_dir(&dir.0)
        .output()
        .unwrap()
}

#[test]
fn cli_add_rejects_blank_required_fields_and_invalid_coordinates() {
    let dir = TestDir::new("cli-add-validation");
    assert!(run_cli(&dir, &["init"]).status.success());

    let bad_args: &[&[&str]] = &[
        &[
            "add",
            "--at",
            "2026-09-18T09:00:00Z",
            "--desc",
            "   ",
            "--source",
            "log",
        ],
        &[
            "add",
            "--at",
            "2026-09-18T09:00:00Z",
            "--desc",
            "Sighting",
            "--source",
            "",
        ],
        &[
            "add",
            "--at",
            "2026-09-18T09:00:00Z",
            "--desc",
            "Sighting",
            "--source",
            "log",
            "--lat",
            "NaN",
        ],
        &[
            "add",
            "--at",
            "2026-09-18T09:00:00Z",
            "--desc",
            "Sighting",
            "--source",
            "log",
            "--lat",
            "95",
        ],
        &[
            "add",
            "--at",
            "2026-09-18T09:00:00Z",
            "--desc",
            "Sighting",
            "--source",
            "log",
            "--lon",
            "-180.5",
        ],
        &[
            "add",
            "--at",
            "2026-09-18T09:00:00Z",
            "--desc",
            "Sighting",
            "--source",
            "log",
            "--lon",
            "inf",
        ],
    ];
    for args in bad_args {
        let out = run_cli(&dir, args);
        assert!(
            !out.status.success(),
            "expected add to fail for args {args:?}, succeeded with stdout: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
    let store = Store::load(&dir.path("timeline.json")).unwrap();
    assert!(store.events.is_empty());

    let ok = run_cli(
        &dir,
        &[
            "add",
            "--at",
            "2026-09-18T09:00:00Z",
            "--desc",
            "  Seen near pier  ",
            "--source",
            "  patrol log  ",
            "--subject",
            "   ",
            "--location",
            "",
            "--lat",
            "90",
            "--lon",
            "-180",
        ],
    );
    assert!(
        ok.status.success(),
        "valid add failed: {}",
        String::from_utf8_lossy(&ok.stderr)
    );

    let store = Store::load(&dir.path("timeline.json")).unwrap();
    assert_eq!(store.events.len(), 1);
    let ev = &store.events[0];
    assert_eq!(ev.description, "Seen near pier");
    assert_eq!(ev.source, "patrol log");
    assert_eq!(ev.subject, None);
    assert_eq!(ev.location, None);
    assert_eq!(ev.lat, Some(90.0));
    assert_eq!(ev.lon, Some(-180.0));

    let ok_negative = run_cli(
        &dir,
        &[
            "add",
            "--at",
            "2026-09-18T10:00:00Z",
            "--desc",
            "Southern sighting",
            "--source",
            "camera",
            "--lat",
            "-33.86",
            "--lon",
            "151.21",
        ],
    );
    assert!(
        ok_negative.status.success(),
        "space-separated negative latitude failed: {}",
        String::from_utf8_lossy(&ok_negative.stderr)
    );

    let ok_neg_lon = run_cli(
        &dir,
        &[
            "add",
            "--at",
            "2026-09-18T11:00:00Z",
            "--desc",
            "Western sighting",
            "--source",
            "camera",
            "--lon",
            "-80.5",
        ],
    );
    assert!(
        ok_neg_lon.status.success(),
        "space-separated negative longitude failed: {}",
        String::from_utf8_lossy(&ok_neg_lon.stderr)
    );

    let store = Store::load(&dir.path("timeline.json")).unwrap();
    assert_eq!(store.events.len(), 3);
    assert_eq!(store.events[1].lat, Some(-33.86));
    assert_eq!(store.events[2].lon, Some(-80.5));
}
