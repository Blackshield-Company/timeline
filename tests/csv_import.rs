mod support;

use chrono::{TimeZone, Utc};
use std::fs;
use support::TestDir;
use timeline::import_csv;

#[test]
fn csv_import_trims_fields_and_preserves_quoted_and_unicode_text() {
    let dir = TestDir::new("csv-quoted");
    let path = dir.path("quoted.csv");
    fs::write(
        &path,
        "at,desc,source,subject,location\n\
          2026-09-18T09:15:00+02:00 ,\"  Reported, \"\"north\"\" gate\nline two  \",  phone log  ,\"  Alex  \",   \n\
         2026-09-18,Short row,cam\n\
         2026-09-18T08:00:00Z,\"Café — étage 2\",témoin,Zoë,Südpier\n",
    )
    .unwrap();

    let events = import_csv(&path).unwrap();

    assert_eq!(events.len(), 3);
    assert_eq!(
        events[0].at,
        Utc.with_ymd_and_hms(2026, 9, 18, 7, 15, 0).unwrap()
    );
    assert_eq!(events[0].description, "Reported, \"north\" gate\nline two");
    assert_eq!(events[0].source, "phone log");
    assert_eq!(events[0].subject.as_deref(), Some("Alex"));
    assert_eq!(events[0].location, None);
    assert_eq!(events[0].lat, None);
    assert_eq!(events[0].lon, None);

    assert_eq!(events[1].subject, None);
    assert_eq!(events[1].location, None);
    assert_eq!(
        events[1].at,
        Utc.with_ymd_and_hms(2026, 9, 18, 0, 0, 0).unwrap()
    );

    assert_eq!(events[2].description, "Café — étage 2");
    assert_eq!(events[2].source, "témoin");
    assert_eq!(events[2].subject.as_deref(), Some("Zoë"));
    assert_eq!(events[2].location.as_deref(), Some("Südpier"));
}

#[test]
fn csv_import_accepts_blank_partial_and_boundary_coordinates() {
    let dir = TestDir::new("csv-partial-coords");
    let path = dir.path("coords.csv");
    fs::write(
        &path,
        "at,desc,source,subject,location,lat,lon\n\
         2026-09-18T09:00:00Z,Lat only,s,A,L, 45.25 ,   \n\
         2026-09-18T09:05:00Z,Lon only,s,A,L,, -73.5 \n\
         2026-09-18T09:10:00Z,Blank both,s,A,L, ,\n\
         2026-09-18T09:15:00Z,Southwest corner,s,A,L,-90,-180\n",
    )
    .unwrap();

    let events = import_csv(&path).unwrap();

    assert_eq!((events[0].lat, events[0].lon), (Some(45.25), None));
    assert_eq!((events[1].lat, events[1].lon), (None, Some(-73.5)));
    assert_eq!((events[2].lat, events[2].lon), (None, None));
    assert_eq!((events[3].lat, events[3].lon), (Some(-90.0), Some(-180.0)));
}

#[test]
fn csv_import_rejects_blank_required_columns_on_physical_line() {
    let dir = TestDir::new("csv-required-fields");
    let prefix = "at,desc,source,subject,location,lat,lon\n\
                  2026-09-18T08:00:00Z,\"Valid\nmultiline\",src,A,L,,\n";
    for (name, bad_row) in [
        ("blank-at.csv", "   ,Description,source,A,L,bad-lat,0\n"),
        ("blank-desc.csv", "2026-09-18T09:00:00Z,   ,source\n"),
        (
            "empty-source.csv",
            "2026-09-18T09:00:00Z,Description,,A,B\n",
        ),
        ("all-commas.csv", ",,,,,\n"),
        ("short-row.csv", "2026-09-18\n"),
    ] {
        let path = dir.path(name);
        fs::write(&path, format!("{prefix}{bad_row}")).unwrap();

        let err = import_csv(&path).unwrap_err();
        let msg = format!("{err:#}");

        assert!(
            msg.contains("CSV line 4: 'at', 'desc' and 'source' columns are required"),
            "unexpected error for {name}: {msg}"
        );
    }
}

#[test]
fn csv_import_invalid_timestamp_reports_physical_line_and_root_cause() {
    let dir = TestDir::new("csv-bad-at");
    let path = dir.path("bad-at.csv");
    fs::write(
        &path,
        "at,desc,source\n\
         2026-09-18T09:00:00Z,\"First, valid\",src\n\
         2026-09-18T09:05:00Z,\"Second\n\
         spans lines\",src\n\
         not-a-timestamp,Bad time,src\n",
    )
    .unwrap();

    let err = import_csv(&path).unwrap_err();
    let msg = format!("{err:#}");

    assert!(
        msg.contains("CSV line 5: invalid 'at' value"),
        "unexpected timestamp error: {msg}"
    );
    assert!(
        msg.contains("unrecognized timestamp 'not-a-timestamp'"),
        "missing root cause in: {msg}"
    );
}

#[test]
fn csv_import_coordinate_errors_identify_trimmed_value_field_and_line() {
    let dir = TestDir::new("csv-coord-messages");
    let prefix = "at,desc,source,subject,location,lat,lon\n\
                  2026-09-18T08:00:00Z,\"Valid\nmultiline\",src,A,L,,\n";
    for (name, row, fragment) in [
        (
            "high-lat.csv",
            "2026-09-18T09:00:00Z,S,src,A,L, 91.25 ,0\n",
            "CSV line 4: invalid 'lat' value '91.25'",
        ),
        (
            "low-lat.csv",
            "2026-09-18T09:00:00Z,S,src,A,L,-90.0001,0\n",
            "CSV line 4: invalid 'lat' value '-90.0001'",
        ),
        (
            "high-lon.csv",
            "2026-09-18T09:00:00Z,S,src,A,L,0, 180.0001 \n",
            "CSV line 4: invalid 'lon' value '180.0001'",
        ),
        (
            "neg-inf-lon.csv",
            "2026-09-18T09:00:00Z,S,src,A,L,0,-inf\n",
            "CSV line 4: invalid 'lon' value '-inf'",
        ),
    ] {
        let path = dir.path(name);
        fs::write(&path, format!("{prefix}{row}")).unwrap();

        let err = import_csv(&path).unwrap_err();
        let msg = format!("{err:#}");

        assert!(msg.contains(fragment), "expected {fragment:?} in {msg}");
    }
}

#[test]
fn csv_import_without_data_rows_returns_empty_vec() {
    let dir = TestDir::new("csv-empty-input");
    for (name, contents) in [
        ("empty-file.csv", ""),
        (
            "header-only.csv",
            "at,desc,source,subject,location,lat,lon\n",
        ),
        ("header-and-blanks.csv", "at,desc,source\n\n\n"),
    ] {
        let path = dir.path(name);
        fs::write(&path, contents).unwrap();
        assert_eq!(import_csv(&path).unwrap(), vec![], "failed for {name}");
    }
}

#[test]
fn csv_import_non_utf8_record_fails_with_parse_cause_and_preserves_file() {
    let dir = TestDir::new("csv-non-utf8");
    let path = dir.path("binary.csv");
    let mut bytes = b"at,desc,source\n2026-09-18T09:00:00Z,Valid row,src\n".to_vec();
    bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
    fs::write(&path, &bytes).unwrap();

    let err = import_csv(&path).unwrap_err();
    let msg = format!("{err:#}").to_lowercase();

    assert!(
        msg.contains("bad csv record at line"),
        "unexpected error: {msg}"
    );
    assert!(msg.contains("invalid utf-8"), "missing utf-8 cause: {msg}");
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn csv_import_missing_file_reports_open_failure_and_path() {
    let dir = TestDir::new("csv-missing-file");
    let path = dir.path("does-not-exist.csv");

    let err = import_csv(&path).unwrap_err();
    let msg = format!("{err:#}");

    assert!(
        msg.contains("failed to open CSV"),
        "unexpected error: {msg}"
    );
    assert!(msg.contains(&path.display().to_string()), "{msg}");
    assert!(!path.exists());
}
