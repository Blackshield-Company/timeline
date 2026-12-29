use timeline::{
    detect_conflicts, detect_conflicts_at, parse_timestamp, render_markdown, Confidence, Conflict,
    Event, DEFAULT_MPH,
};

fn ev(at: &str, desc: &str, source: &str, subject: Option<&str>, location: Option<&str>) -> Event {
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
fn flat_window_threshold_is_strict_and_nonpositive_windows_disable_it() {
    let a = ev("2026-09-18T09:00:00Z", "A", "s1", Some("S"), Some("One"));
    let exact = ev("2026-09-18T09:30:00Z", "B", "s2", Some("S"), Some("Two"));
    assert!(detect_conflicts(&[a.clone(), exact], 30).is_empty());

    let inside = ev("2026-09-18T09:29:59Z", "B", "s2", Some("S"), Some("Two"));
    assert_eq!(
        detect_conflicts(&[a.clone(), inside.clone()], 30),
        vec![Conflict::ImpossibleTravel {
            subject: "S".to_string(),
            first: a.clone(),
            second: inside,
            gap_minutes: 29,
            required_minutes: None,
            confidence: Confidence::Medium,
        }]
    );

    let later = ev("2026-09-18T09:05:00Z", "B", "s2", Some("S"), Some("Two"));
    assert!(detect_conflicts(&[a.clone(), later.clone()], 0).is_empty());
    assert!(detect_conflicts(&[a.clone(), later.clone()], -10).is_empty());

    let same_instant = a.clone();
    assert!(detect_conflicts(&[a.clone(), same_instant], 0).is_empty());

    let seconds_later = ev("2026-09-18T09:00:30Z", "B", "s2", Some("S"), Some("Two"));
    let conflicts = detect_conflicts(&[a, seconds_later], 1);
    assert_eq!(conflicts.len(), 1);
    assert!(matches!(
        &conflicts[0],
        Conflict::ImpossibleTravel {
            gap_minutes: 0,
            confidence: Confidence::Medium,
            ..
        }
    ));
}

#[test]
fn travel_matching_trims_subject_and_location_and_ignores_unknown_place() {
    let first = ev(
        "2026-09-18T09:00:00Z",
        "First",
        "s1",
        Some("  Alex  "),
        Some("  Dockside "),
    );
    let same_place = ev(
        "2026-09-18T09:05:00Z",
        "Second",
        "s2",
        Some("Alex"),
        Some("dockside  "),
    );
    assert!(detect_conflicts(&[first.clone(), same_place], 30).is_empty());

    let other_place = ev(
        "2026-09-18T09:05:00Z",
        "Second",
        "s2",
        Some("Alex"),
        Some(" Ridgeline "),
    );
    assert_eq!(
        detect_conflicts(&[first.clone(), other_place.clone()], 30),
        vec![Conflict::ImpossibleTravel {
            subject: "Alex".to_string(),
            first: first.clone(),
            second: other_place,
            gap_minutes: 5,
            required_minutes: None,
            confidence: Confidence::Medium,
        }]
    );

    let no_location = ev("2026-09-18T09:05:00Z", "Third", "s3", Some("Alex"), None);
    assert!(detect_conflicts(&[first, no_location], 30).is_empty());
}

fn equator_sightings(gap_seconds: i64) -> (Event, Event, f64) {
    let first = ev(
        "2026-09-18T09:00:00Z",
        "West",
        "s1",
        Some("Alex"),
        Some("West buoy"),
    );
    let mut first = first;
    first.lat = Some(0.0);
    first.lon = Some(0.0);
    let mut second = ev(
        "2026-09-18T09:00:00Z",
        "East",
        "s2",
        Some("Alex"),
        Some("East buoy"),
    );
    second.at = first.at + chrono::Duration::seconds(gap_seconds);
    second.lat = Some(0.0);
    second.lon = Some(1.0);

    let half_angle = (1.0_f64.to_radians()) / 2.0;
    let miles = 3958.8 * 2.0 * half_angle.sin().powi(2).sqrt().asin();
    let mph_for_120_minutes = miles / (120.0 / 60.0);
    (first, second, mph_for_120_minutes)
}

#[test]
fn drive_estimates_and_confidence_follow_minute_boundaries_and_speed() {
    let mph = equator_sightings(0).2;

    for (gap_minutes, expected_confidence) in [
        (59, Some(Confidence::High)),
        (60, Some(Confidence::Medium)),
        (119, Some(Confidence::Medium)),
        (120, None),
    ] {
        let (a, b, _) = equator_sightings(gap_minutes * 60);
        let conflicts = detect_conflicts_at(&[a.clone(), b.clone()], 30, mph);
        if let Some(confidence) = expected_confidence {
            assert_eq!(
                conflicts,
                vec![Conflict::ImpossibleTravel {
                    subject: "Alex".to_string(),
                    first: a,
                    second: b,
                    gap_minutes,
                    required_minutes: Some(120),
                    confidence,
                }],
                "unexpected conflict at {gap_minutes} minute gap"
            );
        } else {
            assert!(
                conflicts.is_empty(),
                "a 120-minute gap fits a 120-minute drive: {conflicts:?}"
            );
        }
    }

    let (a, b, _) = equator_sightings(60 * 60);
    assert!(detect_conflicts_at(&[a, b], 30, 1_000_000.0).is_empty());
}

#[test]
fn travel_does_not_flag_gap_that_fits_fractional_drive_estimate() {
    let miles = equator_sightings(0).2 * 2.0;
    let mph = miles / (60.25 / 60.0);
    let (a, b, _) = equator_sightings(60 * 60 + 30);

    let conflicts = detect_conflicts_at(&[a, b], 0, mph);

    assert!(
        conflicts.is_empty(),
        "60.5 minutes fits a 60.25-minute drive: {conflicts:?}"
    );
}

#[test]
fn travel_confidence_uses_fractional_elapsed_minutes() {
    let miles = equator_sightings(0).2 * 2.0;
    let mph = miles / (121.0 / 60.0);
    let (a, b, _) = equator_sightings(60 * 60 + 30);

    let conflicts = detect_conflicts_at(&[a, b], 0, mph);

    assert!(matches!(
        &conflicts[..],
        [Conflict::ImpossibleTravel {
            required_minutes: Some(121),
            confidence: Confidence::Medium,
            ..
        }]
    ));
}

#[test]
fn partial_coordinates_and_nonpositive_speeds_keep_window_without_drive_estimate() {
    let (a, b, _) = equator_sightings(10 * 60);

    for (label, first_missing, second_missing) in [
        ("missing first lon", Some("lon"), None),
        ("missing first lat", Some("lat"), None),
        ("missing second lat", None, Some("lat")),
        ("missing second lon", None, Some("lon")),
    ] {
        let mut first = a.clone();
        let mut second = b.clone();
        if first_missing == Some("lat") {
            first.lat = None;
        } else if first_missing == Some("lon") {
            first.lon = None;
        }
        if second_missing == Some("lat") {
            second.lat = None;
        } else if second_missing == Some("lon") {
            second.lon = None;
        }

        let conflicts = detect_conflicts_at(&[first, second], 30, 45.0);
        assert_eq!(conflicts.len(), 1, "{label}");
        assert!(matches!(
            &conflicts[0],
            Conflict::ImpossibleTravel {
                required_minutes: None,
                confidence: Confidence::Medium,
                ..
            }
        ));
    }

    for mph in [0.0, -45.0, f64::NEG_INFINITY] {
        let conflicts = detect_conflicts_at(&[a.clone(), b.clone()], 30, mph);
        assert_eq!(conflicts.len(), 1, "window should apply at mph={mph}");
        assert!(matches!(
            &conflicts[0],
            Conflict::ImpossibleTravel {
                required_minutes: None,
                confidence: Confidence::Medium,
                ..
            }
        ));
    }

    assert_eq!(
        detect_conflicts(&[a.clone(), b.clone()], 30),
        detect_conflicts_at(&[a, b], 30, DEFAULT_MPH)
    );
}

#[test]
fn travel_pairs_are_chronological_even_for_unsorted_input() {
    let t0 = ev("2026-09-18T09:00:00Z", "P0", "s", Some("S"), Some("L0"));
    let t1 = ev("2026-09-18T09:05:00Z", "P1", "s", Some("S"), Some("L1"));
    let t2 = ev("2026-09-18T09:10:00Z", "P2", "s", Some("S"), Some("L2"));
    let input = vec![t2.clone(), t0.clone(), t1.clone()];

    let pair = |first: &Event, second: &Event, gap_minutes| Conflict::ImpossibleTravel {
        subject: "S".to_string(),
        first: first.clone(),
        second: second.clone(),
        gap_minutes,
        required_minutes: None,
        confidence: Confidence::Medium,
    };
    assert_eq!(
        detect_conflicts(&input, 30),
        vec![pair(&t0, &t1, 5), pair(&t0, &t2, 10), pair(&t1, &t2, 5),]
    );
}

#[test]
fn duplicate_descriptions_dedupe_sort_sources_and_ignore_blank_or_case_variants() {
    let events = vec![
        ev(
            "2026-09-18T09:00:00Z",
            "  Broken window  ",
            " src-b ",
            None,
            None,
        ),
        ev("2026-09-18T09:05:00Z", "Broken window", "src-a", None, None),
        ev("2026-09-18T09:10:00Z", "Broken window", "src-b", None, None),
        ev("2026-09-18T09:15:00Z", "Broken window", "src-c", None, None),
        ev("2026-09-18T09:20:00Z", "Same source", "log", None, None),
        ev("2026-09-18T09:25:00Z", " Same source ", " log ", None, None),
        ev("2026-09-18T09:30:00Z", "   ", "s1", None, None),
        ev("2026-09-18T09:35:00Z", "", "s2", None, None),
        ev("2026-09-18T09:40:00Z", "Forced Door", "s1", None, None),
        ev("2026-09-18T09:45:00Z", "forced door", "s2", None, None),
    ];

    assert_eq!(
        detect_conflicts(&events, 30),
        vec![Conflict::DuplicateDescription {
            description: "Broken window".to_string(),
            sources: vec![
                "src-a".to_string(),
                "src-b".to_string(),
                "src-c".to_string()
            ],
        }]
    );
}

#[test]
fn combined_conflicts_are_canonical_across_input_permutations_and_non_mutating() {
    let a1 = ev(
        "2026-09-18T11:00:00Z",
        "Amy one",
        "s",
        Some("Amy"),
        Some("A1"),
    );
    let a2 = ev(
        "2026-09-18T11:05:00Z",
        "Amy two",
        "s",
        Some("Amy"),
        Some("A2"),
    );
    let z1 = ev(
        "2026-09-18T10:00:00Z",
        "Zed one",
        "s",
        Some("Zed"),
        Some("Z1"),
    );
    let z2 = ev(
        "2026-09-18T10:05:00Z",
        "Zed two",
        "s",
        Some("Zed"),
        Some("Z2"),
    );
    let alpha1 = ev("2026-09-18T13:00:00Z", "Alpha dup", "d2", None, None);
    let alpha2 = ev("2026-09-18T13:01:00Z", "Alpha dup", "d1", None, None);
    let beta1 = ev("2026-09-18T12:00:00Z", "Beta dup", "s2", None, None);
    let beta2 = ev("2026-09-18T12:01:00Z", "Beta dup", "s1", None, None);

    let events = vec![
        beta2,
        z2.clone(),
        alpha1,
        a2.clone(),
        beta1,
        a1.clone(),
        alpha2,
        z1.clone(),
    ];
    let snapshot = events.clone();
    let mut reversed = events.clone();
    reversed.reverse();

    let expected = vec![
        Conflict::ImpossibleTravel {
            subject: "Amy".to_string(),
            first: a1,
            second: a2,
            gap_minutes: 5,
            required_minutes: None,
            confidence: Confidence::Medium,
        },
        Conflict::ImpossibleTravel {
            subject: "Zed".to_string(),
            first: z1,
            second: z2,
            gap_minutes: 5,
            required_minutes: None,
            confidence: Confidence::Medium,
        },
        Conflict::DuplicateDescription {
            description: "Alpha dup".to_string(),
            sources: vec!["d1".to_string(), "d2".to_string()],
        },
        Conflict::DuplicateDescription {
            description: "Beta dup".to_string(),
            sources: vec!["s1".to_string(), "s2".to_string()],
        },
    ];

    assert_eq!(detect_conflicts(&events, 30), expected);
    assert_eq!(detect_conflicts(&reversed, 30), expected);
    assert_eq!(events, snapshot);
}

#[test]
fn markdown_renders_exact_sorted_output_for_optional_field_combinations() {
    let events = vec![
        ev(
            "2026-09-18T15:00:00+03:00",
            "Neither tag",
            "witness",
            None,
            None,
        ),
        ev(
            "2026-09-18T08:00:00Z",
            "Both tags",
            "cam",
            Some("Alex"),
            Some("Pier"),
        ),
        ev(
            "2026-09-18T10:00:00Z",
            "Only location",
            "radio",
            None,
            Some("Quay"),
        ),
        ev(
            "2026-09-18T09:00:00Z",
            "Only subject",
            "log",
            Some("Jordan"),
            None,
        ),
    ];
    let original_order: Vec<&str> = events.iter().map(|e| e.description.as_str()).collect();

    let expected = "# Case Brief 7\n\n\
- **2026-09-18T08:00:00+00:00** — Both tags *(source: cam)* — subject: `Alex` — location: `Pier`\n\
- **2026-09-18T09:00:00+00:00** — Only subject *(source: log)* — subject: `Jordan`\n\
- **2026-09-18T10:00:00+00:00** — Only location *(source: radio)* — location: `Quay`\n\
- **2026-09-18T12:00:00+00:00** — Neither tag *(source: witness)*\n";

    assert_eq!(render_markdown(&events, "Case Brief 7"), expected);
    assert_eq!(
        events
            .iter()
            .map(|e| e.description.as_str())
            .collect::<Vec<_>>(),
        original_order
    );
    assert_eq!(render_markdown(&[], "Empty Case"), "# Empty Case\n\n");
}
