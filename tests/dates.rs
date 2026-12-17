//! Deadline parsing and repeat stepping against the legacy runtime's results in several time
//! zones, including the days around daylight-saving transitions.
mod common;
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use serde_json::{json, Value};
use tasktracker::domain::dates::{parse_due_in, parse_start_in};
use tasktracker::domain::repeat::{next_dates, parse_repeat};

fn golden() -> Value {
    common::read_json("test/characterization/golden/dates.json")
}

fn zones() -> Vec<(String, Tz)> {
    ["UTC", "America/New_York", "Europe/Kyiv", "Australia/Sydney"]
        .iter()
        .map(|z| (z.to_string(), z.parse().unwrap()))
        .collect()
}

#[test]
fn deadline_and_start_parsing_match_legacy_in_every_zone() {
    let g = golden();
    let mut checked = 0;
    for (name, tz) in zones() {
        for case in g[&name]["parsing"].as_array().unwrap() {
            let input = case["input"].as_str().unwrap();
            let due = parse_due_in(&tz, Some(&json!(input)))
                .map(|(d, t)| json!([d, t]))
                .map_err(|e| e.message);
            let want = &case["due"];
            match (&due, want.get("ok")) {
                (Ok(got), Some(ok)) => assert_eq!(got, ok, "{name}: parseDue({input:?})"),
                (Err(msg), None) => assert_eq!(
                    msg,
                    want["error"].as_str().unwrap(),
                    "{name}: parseDue({input:?})"
                ),
                (got, _) => panic!("{name}: parseDue({input:?}) -> {got:?}, legacy {want}"),
            }
            let start = parse_start_in(&tz, Some(&json!(input)))
                .map(|s| json!(s))
                .map_err(|e| e.message);
            let want = &case["start"];
            match (&start, want.get("ok")) {
                // Deliberate fix: the legacy runtime stored the text "NaN-NaN-NaN" for an unparsable
                // datetime that merely started with a valid date; it is rejected instead.
                (Err(_), Some(Value::String(s))) if s == "NaN-NaN-NaN" => {}
                (Ok(got), Some(ok)) => assert_eq!(got, ok, "{name}: parseStart({input:?})"),
                (Err(msg), None) => assert_eq!(
                    msg,
                    want["error"].as_str().unwrap(),
                    "{name}: parseStart({input:?})"
                ),
                (got, _) => panic!("{name}: parseStart({input:?}) -> {got:?}, legacy {want}"),
            }
            checked += 1;
        }
    }
    assert!(checked > 100);
}

#[test]
fn next_repeat_dates_match_legacy_across_dst_and_month_ends() {
    let g = golden();
    let mut checked = 0;
    for (name, tz) in zones() {
        for step in g[&name]["steps"].as_array().unwrap() {
            let i = &step["input"];
            let now: DateTime<Utc> = i["now"].as_str().unwrap().parse().unwrap();
            let (due, start) = next_dates(
                &tz,
                i["dueAt"].as_str(),
                i["dueHasTime"].as_bool().unwrap(),
                i["startAt"].as_str(),
                i["repeat"].as_str().unwrap(),
                now,
            );
            let want = &step["out"]["ok"];
            assert_eq!(
                (json!(due), json!(start)),
                (want["dueAt"].clone(), want["startAt"].clone()),
                "{name}: nextDates({i})"
            );
            checked += 1;
        }
    }
    assert!(checked > 6_000, "{checked}");
}

#[test]
fn repeat_names_and_aliases_match_legacy() {
    let g = golden();
    for case in g["UTC"]["aliases"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        let got = parse_repeat(Some(&json!(input)));
        let want = case["out"].as_str().map(String::from);
        assert_eq!(got, want, "parseRepeat({input:?})");
    }
}
