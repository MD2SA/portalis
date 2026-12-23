use super::*;

fn version(major: u64, minor: u64, patch: u64) -> Version {
    Version {
        major,
        minor,
        patch,
    }
}

fn release_json(tag: &str, url: &str, draft: bool, prerelease: bool) -> String {
    format!(
        r#"{{"tag_name":"{tag}","html_url":"{url}","draft":{draft},"prerelease":{prerelease},"name":"Portalis"}}"#
    )
}

#[test]
fn versions_compare_numerically_by_component() {
    assert!(version(0, 10, 0) > version(0, 9, 9));
    assert!(version(1, 0, 0) > version(0, 99, 99));
    assert!(version(0, 13, 1) > version(0, 13, 0));
    assert_eq!(version(0, 13, 0), version(0, 13, 0));
    assert!(!(version(0, 13, 0) > version(0, 13, 0)));

    assert_eq!(Version::parse("0.13.0"), Some(version(0, 13, 0)));
    assert_eq!(Version::parse(" 1.2.3 "), Some(version(1, 2, 3)));
    assert_eq!(
        Version::parse_release_tag("v0.14.0"),
        Some(version(0, 14, 0))
    );
    assert_eq!(Version::parse_release_tag("v1.2"), None);
    assert_eq!(Version::parse_release_tag("0.14.0"), None);
    assert_eq!(Version::parse_release_tag("v0.14.0-beta"), None);
    assert_eq!(Version::parse("0.13.0.1"), None);
    assert_eq!(Version::parse(""), None);
}

#[test]
fn parses_a_stable_release_response() {
    let body = release_json(
        "v0.14.0",
        "https://github.com/MD2SA/portalis/releases/tag/v0.14.0",
        false,
        false,
    );
    let release = parse_release_json(&body).unwrap();
    assert_eq!(release.version, version(0, 14, 0));
    assert_eq!(
        release.url,
        "https://github.com/MD2SA/portalis/releases/tag/v0.14.0"
    );
    assert_eq!(
        evaluate_release(release.clone(), &version(0, 13, 0)),
        CheckResult::Available(release)
    );
}

#[test]
fn rejects_draft_prerelease_and_invalid_release_responses() {
    let url = "https://github.com/MD2SA/portalis/releases/tag/v0.14.0";
    assert!(parse_release_json(&release_json("v0.14.0", url, true, false)).is_err());
    assert!(parse_release_json(&release_json("v0.14.0", url, false, true)).is_err());
    assert!(parse_release_json(&release_json("0.14.0", url, false, false)).is_err());
    assert!(parse_release_json(&release_json(
        "v0.14.0",
        "https://example.com/releases/tag/v0.14.0",
        false,
        false
    ))
    .is_err());
    assert!(parse_release_json(&release_json(
        "v0.14.0",
        "https://github.com/MD2SA/portalis/releases/../evil",
        false,
        false
    ))
    .is_err());
    assert!(parse_release_json("not json").is_err());
    assert!(parse_release_json(r#"{"tag_name":"v0.14.0"}"#).is_err());
}

#[test]
fn older_or_equal_releases_are_up_to_date() {
    let release = ReleaseInfo {
        version: version(0, 13, 0),
        url: "https://github.com/MD2SA/portalis/releases/tag/v0.13.0".to_string(),
    };
    assert_eq!(
        evaluate_release(release.clone(), &version(0, 13, 0)),
        CheckResult::UpToDate {
            latest: version(0, 13, 0)
        }
    );
    assert_eq!(
        evaluate_release(release, &version(0, 14, 0)),
        CheckResult::UpToDate {
            latest: version(0, 13, 0)
        }
    );
}

#[test]
fn check_only_when_enabled_idle_and_a_day_has_passed() {
    let day = CHECK_INTERVAL_SECS;
    let now = 1_700_000_000_u64;
    assert!(should_check_now(true, None, now, false));
    assert!(!should_check_now(false, None, now, false));
    assert!(!should_check_now(true, None, now, true));
    assert!(!should_check_now(true, Some(now), now, false));
    assert!(!should_check_now(true, Some(now - day + 1), now, false));
    assert!(should_check_now(true, Some(now - day), now, false));
    assert!(should_check_now(true, Some(0), now, false));
    assert!(should_check_now(true, Some(now + 1), now, false));
    assert!(should_check_now(true, Some(now + day), now, false));
    assert!(should_check_now(true, Some(u64::MAX), now, false));
}

#[test]
fn future_saved_check_is_due_once_and_marking_an_attempt_stops_the_loop() {
    let now = 1_700_000_000_u64;
    let future = now + CHECK_INTERVAL_SECS * 365;
    let mut checker = Checker::new();
    assert!(checker.should_start(true, Some(future), now, false));
    checker.mark_attempt(now);
    assert!(!checker.should_start(true, Some(future), now, false));
    assert!(!checker.should_start(true, Some(future), now + 1, false));
    assert!(checker.should_start(true, Some(future), now + CHECK_INTERVAL_SECS, false));
}

#[test]
fn checker_keeps_the_last_successful_result() {
    let mut checker = Checker::new();
    checker.snapshot.result = Some(CheckResult::UpToDate {
        latest: version(0, 13, 0),
    });
    let snapshot = checker.snapshot();
    assert_eq!(
        snapshot.result,
        Some(CheckResult::UpToDate {
            latest: version(0, 13, 0)
        })
    );
    checker.mark_attempt(1_700_000_000);
    assert!(!checker.should_start(true, None, 1_700_000_001, false));
    assert!(checker.should_start(true, None, 1_700_000_000 + CHECK_INTERVAL_SECS, false));
}
