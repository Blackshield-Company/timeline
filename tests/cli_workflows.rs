mod support;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use support::TestDir;
use timeline::{parse_timestamp, render_markdown, Event, Store};

fn run_cli<I, S>(dir: &TestDir, args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    Command::new(env!("CARGO_BIN_EXE_timeline"))
        .args(args)
        .current_dir(dir.as_path())
        .output()
        .unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8(out.stderr.clone()).unwrap()
}

fn assert_success(out: &Output) {
    assert!(
        out.status.success(),
        "command failed: status={} stdout={} stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn ev(
    at: &str,
    description: &str,
    source: &str,
    subject: Option<&str>,
    location: Option<&str>,
) -> Event {
    Event {
        at: parse_timestamp(at).unwrap(),
        description: description.to_string(),
        source: source.to_string(),
        subject: subject.map(str::to_string),
        location: location.map(str::to_string),
        lat: None,
        lon: None,
    }
}

#[test]
fn cli_requires_initialized_store_and_creates_nothing_on_failure() {
    let dir = TestDir::new("cli-requires-store");
    fs::write(
        dir.path("input.csv"),
        "at,desc,source\n2026-09-18T09:00:00Z,Valid,src\n",
    )
    .unwrap();

    let commands: &[&[&str]] = &[
        &["show"],
        &["show", "--subject", "Alex"],
        &["conflicts"],
        &["export"],
        &["export", "--out", "out.md"],
        &[
            "add",
            "--at",
            "2026-09-18T09:00:00Z",
            "--desc",
            "Event",
            "--source",
            "log",
        ],
        &["import", "input.csv"],
    ];

    for args in commands {
        let out = run_cli(&dir, *args);
        assert!(!out.status.success(), "{args:?} unexpectedly succeeded");
        assert!(
            stderr(&out).contains("no timeline.json found"),
            "unexpected stderr for {args:?}: {}",
            stderr(&out)
        );
        assert!(
            !dir.path("timeline.json").exists(),
            "store created by {args:?}"
        );
    }
    assert!(!dir.path("out.md").exists());
}

#[test]
fn cli_init_creates_empty_store_and_refuses_to_overwrite() {
    let dir = TestDir::new("cli-init");

    let init = run_cli(&dir, ["init"]);
    assert_success(&init);
    assert_eq!(stdout(&init), "created timeline.json\n");
    assert_eq!(stderr(&init), "");
    assert!(Store::load(&dir.path("timeline.json"))
        .unwrap()
        .events
        .is_empty());

    let empty_show = run_cli(&dir, ["show"]);
    assert_success(&empty_show);
    assert_eq!(stdout(&empty_show), "(no events)\n");

    let add = run_cli(
        &dir,
        [
            "add",
            "--at",
            "2026-09-18",
            "--desc",
            "First",
            "--source",
            "log",
        ],
    );
    assert_success(&add);
    let store_path = dir.path("timeline.json");
    let before = fs::read(&store_path).unwrap();

    let second = run_cli(&dir, ["init"]);
    assert!(!second.status.success());
    assert_eq!(stdout(&second), "");
    assert!(stderr(&second).contains("timeline.json already exists"));
    assert_eq!(fs::read(&store_path).unwrap(), before);
    assert_eq!(Store::load(&store_path).unwrap().events.len(), 1);
}

#[test]
fn cli_add_normalizes_fields_and_show_sorts_and_filters_exactly() {
    let dir = TestDir::new("cli-add-show");
    assert_success(&run_cli(&dir, ["init"]));

    let first = run_cli(
        &dir,
        [
            "add",
            "--at",
            "2026-09-18T12:00:00+02:00",
            "--desc",
            "  Phone call  ",
            "--source",
            "  carrier logs  ",
            "--subject",
            "  Alex  ",
            "--location",
            "  Pier 9  ",
            "--lat",
            "45.0",
            "--lon",
            "-73.0",
        ],
    );
    assert_success(&first);
    assert_eq!(stdout(&first), "added event: Phone call\n");

    let second = run_cli(
        &dir,
        [
            "add",
            "--at",
            "2026-09-18",
            "--desc",
            "Early note",
            "--source",
            "diary",
        ],
    );
    assert_success(&second);

    let third = run_cli(
        &dir,
        [
            "add",
            "--at",
            "2026-09-18T05:00:00Z",
            "--desc",
            "Dawn sighting",
            "--source",
            "cam",
            "--subject",
            "Jordan",
        ],
    );
    assert_success(&third);

    let store = Store::load(&dir.path("timeline.json")).unwrap();
    assert_eq!(store.events.len(), 3);
    assert_eq!(
        store.events[0].at,
        parse_timestamp("2026-09-18T10:00:00Z").unwrap()
    );
    assert_eq!(store.events[0].subject.as_deref(), Some("Alex"));
    assert_eq!(store.events[0].location.as_deref(), Some("Pier 9"));
    assert_eq!(store.events[0].lat, Some(45.0));
    assert_eq!(store.events[0].lon, Some(-73.0));

    let show = run_cli(&dir, ["show"]);
    assert_success(&show);
    assert_eq!(
        stdout(&show),
        "2026-09-18T00:00:00+00:00 | Early note [source: diary]\n\
         2026-09-18T05:00:00+00:00 | Dawn sighting [source: cam] | subject: Jordan\n\
         2026-09-18T10:00:00+00:00 | Phone call [source: carrier logs] | subject: Alex | location: Pier 9\n"
    );

    let filtered = run_cli(&dir, ["show", "--subject", "Alex"]);
    assert_success(&filtered);
    assert_eq!(
        stdout(&filtered),
        "2026-09-18T10:00:00+00:00 | Phone call [source: carrier logs] | subject: Alex | location: Pier 9\n"
    );

    let no_match = run_cli(&dir, ["show", "--subject", "Nobody"]);
    assert_success(&no_match);
    assert_eq!(stdout(&no_match), "(no events)\n");
}

#[test]
fn cli_add_invalid_timestamp_or_missing_option_preserves_store() {
    let dir = TestDir::new("cli-add-errors");
    assert_success(&run_cli(&dir, ["init"]));
    assert_success(&run_cli(
        &dir,
        [
            "add",
            "--at",
            "2026-09-18T09:00:00Z",
            "--desc",
            "Baseline",
            "--source",
            "log",
        ],
    ));
    let path = dir.path("timeline.json");
    let before = fs::read(&path).unwrap();

    let bad_time = run_cli(
        &dir,
        [
            "add",
            "--at",
            "not-a-time",
            "--desc",
            "Event",
            "--source",
            "log",
        ],
    );
    assert!(!bad_time.status.success());
    assert!(
        stderr(&bad_time).contains("invalid --at value"),
        "{}",
        stderr(&bad_time)
    );

    let missing_source = run_cli(
        &dir,
        ["add", "--at", "2026-09-18T09:00:00Z", "--desc", "Event"],
    );
    assert!(!missing_source.status.success());
    assert!(stderr(&missing_source).contains("--source"));

    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn cli_import_appends_and_leaves_store_unchanged_on_failure() {
    let dir = TestDir::new("cli-import");
    assert_success(&run_cli(&dir, ["init"]));

    fs::write(
        dir.path("evidence batch.csv"),
        "at,desc,source,subject,location\n\
         2026-09-18T09:00:00Z,First import,csv,Alex,Pier\n\
         2026-09-18T10:00:00Z,Second import,csv,Alex,Quay\n",
    )
    .unwrap();
    let ok = run_cli(&dir, ["import", "evidence batch.csv"]);
    assert_success(&ok);
    assert_eq!(stdout(&ok), "imported 2 events from evidence batch.csv\n");
    let store_path = dir.path("timeline.json");
    assert_eq!(Store::load(&store_path).unwrap().events.len(), 2);
    let before = fs::read(&store_path).unwrap();

    fs::write(
        dir.path("broken batch.csv"),
        "at,desc,source\n\
         2026-09-18T11:00:00Z,Would be valid,csv\n\
         2026-09-18T12:00:00Z,   ,csv\n",
    )
    .unwrap();
    let failed = run_cli(&dir, ["import", "broken batch.csv"]);
    assert!(!failed.status.success());
    assert!(
        stderr(&failed).contains("CSV line 3"),
        "{}",
        stderr(&failed)
    );
    assert_eq!(stdout(&failed), "");
    assert_eq!(fs::read(&store_path).unwrap(), before);

    fs::write(dir.path("empty.csv"), "at,desc,source\n").unwrap();
    let empty = run_cli(&dir, ["import", "empty.csv"]);
    assert_success(&empty);
    assert_eq!(stdout(&empty), "imported 0 events from empty.csv\n");
    assert_eq!(Store::load(&store_path).unwrap().events.len(), 2);

    let missing = run_cli(&dir, ["import", "absent.csv"]);
    assert!(!missing.status.success());
    assert!(stderr(&missing).contains("failed to open CSV"));
    assert_eq!(fs::read(&store_path).unwrap(), before);
}

#[test]
fn cli_conflicts_formats_lines_and_applies_window_override() {
    let dir = TestDir::new("cli-conflicts-format");
    let events = vec![
        ev(
            "2026-09-18T09:00:00Z",
            "Sighting A",
            "s1",
            Some("Alex"),
            Some("Dockside"),
        ),
        ev(
            "2026-09-18T09:10:00Z",
            "Sighting B",
            "s2",
            Some("Alex"),
            Some("Ridgeline"),
        ),
        ev("2026-09-18T12:00:00Z", "Broken seal", "z-src", None, None),
        ev("2026-09-18T12:05:00Z", "Broken seal", "a-src", None, None),
    ];
    Store { events }.save(&dir.path("timeline.json")).unwrap();

    let default_out = run_cli(&dir, ["conflicts"]);
    assert_success(&default_out);
    let duplicate_line =
        "- DUPLICATE DESCRIPTION: \"Broken seal\" reported by different sources: a-src, z-src\n";
    assert_eq!(
        stdout(&default_out),
        format!(
            "2 conflict(s) detected:\n\
             - IMPOSSIBLE TRAVEL (medium): 'Alex' recorded at 'Dockside' (2026-09-18T09:00:00+00:00) then at 'Ridgeline' (2026-09-18T09:10:00+00:00) only 10 min apart (threshold: 30 min)\n\
             {duplicate_line}"
        )
    );

    let narrow = run_cli(&dir, ["conflicts", "--window-minutes", "5"]);
    assert_success(&narrow);
    assert_eq!(
        stdout(&narrow),
        format!("1 conflict(s) detected:\n{duplicate_line}")
    );

    Store::default().save(&dir.path("timeline.json")).unwrap();
    let quiet = run_cli(&dir, ["conflicts"]);
    assert_success(&quiet);
    assert_eq!(stdout(&quiet), "no conflicts detected\n");
}

#[test]
fn cli_conflicts_drive_estimate_text_and_speed_override() {
    let dir = TestDir::new("cli-conflicts-mph");
    let mut a = ev(
        "2026-09-18T09:00:00Z",
        "West",
        "s1",
        Some("Bob"),
        Some("Pier A"),
    );
    a.lat = Some(0.0);
    a.lon = Some(0.0);
    let mut b = ev(
        "2026-09-18T09:45:00Z",
        "East",
        "s2",
        Some("Bob"),
        Some("Pier B"),
    );
    b.lat = Some(0.0);
    b.lon = Some(1.0);

    let half_angle = (1.0_f64.to_radians()) / 2.0;
    let miles = 3958.8 * 2.0 * half_angle.sin().powi(2).sqrt().asin();
    let mph_for_60_minutes = miles;
    Store { events: vec![a, b] }
        .save(&dir.path("timeline.json"))
        .unwrap();

    let mph_arg = mph_for_60_minutes.to_string();
    let out = run_cli(&dir, ["conflicts", "--mph", mph_arg.as_str()]);
    assert_success(&out);
    assert_eq!(
        stdout(&out),
        format!(
            "1 conflict(s) detected:\n\
             - IMPOSSIBLE TRAVEL (medium): 'Bob' recorded at 'Pier A' (2026-09-18T09:00:00+00:00) then at 'Pier B' (2026-09-18T09:45:00+00:00) only 45 min apart (threshold: 30 min, drive estimate 60 min at {mph_for_60_minutes} mph)\n"
        )
    );

    let fast_mph = (mph_for_60_minutes * 2.0).to_string();
    let faster = run_cli(&dir, ["conflicts", "--mph", fast_mph.as_str()]);
    assert_success(&faster);
    assert_eq!(stdout(&faster), "no conflicts detected\n");

    let zero_mph = run_cli(&dir, ["conflicts", "--mph", "0"]);
    assert_success(&zero_mph);
    assert_eq!(stdout(&zero_mph), "no conflicts detected\n");

    let wider = run_cli(
        &dir,
        [
            "conflicts",
            "--mph",
            fast_mph.as_str(),
            "--window-minutes",
            "50",
        ],
    );
    assert_success(&wider);
    assert!(stdout(&wider).contains("1 conflict(s) detected:"));
    assert!(stdout(&wider).contains("(threshold: 50 min, drive estimate "));
}

#[test]
fn cli_export_matches_stdout_and_file_and_reports_write_errors() {
    let dir = TestDir::new("cli-export");
    let events = vec![
        ev(
            "2026-09-18T10:00:00Z",
            "Later",
            "log",
            Some("Alex"),
            Some("Pier"),
        ),
        ev("2026-09-18T08:00:00Z", "Earlier", "cam", None, None),
    ];
    let expected = render_markdown(&events, "Evidence Timeline");
    Store { events }.save(&dir.path("timeline.json")).unwrap();

    let to_stdout = run_cli(&dir, ["export"]);
    assert_success(&to_stdout);
    assert_eq!(stdout(&to_stdout), expected);
    assert_eq!(stderr(&to_stdout), "");

    let reports_dir = dir.path("reports");
    fs::create_dir(&reports_dir).unwrap();
    let relative_out = PathBuf::from("reports").join("case summary.md");
    let args = vec![
        OsString::from("export"),
        OsString::from("--out"),
        relative_out.as_os_str().to_owned(),
    ];
    let to_file = run_cli(&dir, &args);
    assert_success(&to_file);
    assert_eq!(
        stdout(&to_file),
        format!("exported markdown to {}\n", relative_out.display())
    );
    assert_eq!(
        fs::read_to_string(dir.path("reports").join("case summary.md")).unwrap(),
        expected
    );

    fs::write(dir.path("reports").join("case summary.md"), "stale").unwrap();
    assert_success(&run_cli(&dir, &args));
    assert_eq!(
        fs::read_to_string(dir.path("reports").join("case summary.md")).unwrap(),
        expected
    );

    let bad_relative = PathBuf::from("missing-dir").join("case.md");
    let bad_args = [
        OsStr::new("export"),
        OsStr::new("--out"),
        bad_relative.as_os_str(),
    ];
    let failed = run_cli(&dir, bad_args);
    assert!(!failed.status.success());
    assert_eq!(stdout(&failed), "");
    assert!(
        stderr(&failed).contains(&format!("failed to write {}", bad_relative.display())),
        "{}",
        stderr(&failed)
    );
    assert!(!dir.path("missing-dir").exists());

    Store::default().save(&dir.path("timeline.json")).unwrap();
    let empty = run_cli(&dir, ["export"]);
    assert_success(&empty);
    assert_eq!(stdout(&empty), "# Evidence Timeline\n\n");
}

#[test]
fn cli_corrupt_store_errors_preserve_file_and_block_commands() {
    let dir = TestDir::new("cli-corrupt-store");
    let store_path = dir.path("timeline.json");
    let corrupt = b"{\"events\": [broken\n";
    fs::write(&store_path, corrupt).unwrap();
    fs::write(
        dir.path("ok.csv"),
        "at,desc,source\n2026-09-18T09:00:00Z,Valid,src\n",
    )
    .unwrap();

    let commands: &[&[&str]] = &[
        &["show"],
        &["conflicts"],
        &["export"],
        &["export", "--out", "should-not-exist.md"],
        &[
            "add",
            "--at",
            "2026-09-18T09:00:00Z",
            "--desc",
            "Event",
            "--source",
            "log",
        ],
        &["import", "ok.csv"],
    ];
    for args in commands {
        let out = run_cli(&dir, *args);
        assert!(!out.status.success(), "{args:?} unexpectedly succeeded");
        assert!(
            stderr(&out).contains("failed to parse timeline.json"),
            "unexpected stderr for {args:?}: {}",
            stderr(&out)
        );
        assert_eq!(fs::read(&store_path).unwrap(), corrupt);
    }
    assert!(!dir.path("should-not-exist.md").exists());

    let init = run_cli(&dir, ["init"]);
    assert!(!init.status.success());
    assert!(stderr(&init).contains("timeline.json already exists"));
    assert_eq!(fs::read(&store_path).unwrap(), corrupt);
}
