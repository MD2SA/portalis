use super::*;
use crate::platform::linux::test_support::TempDir;

fn locator_with(path: &Path, env: EnvSnapshot) -> LinuxToolLocator {
    LinuxToolLocator::new(env, vec![path.to_path_buf()])
        .with_common_dirs(Vec::<PathBuf>::new())
        .with_globalprotect_extra_dirs(Vec::<PathBuf>::new())
}

#[test]
fn resolves_from_path_with_executable_check() {
    let dir = TempDir::new("tools-path");
    let fake = dir.write_script("gpclient", "exit 0");
    let locator = locator_with(dir.path(), EnvSnapshot::new());
    let resolved = locator
        .resolve(ToolId::Gpclient)
        .expect("gpclient resolved");
    assert_eq!(resolved.path, fake);
    assert_eq!(resolved.source, ToolSource::Path);
    assert!(locator.is_available(ToolId::Gpclient));
    assert_eq!(locator.locate(ToolId::Gpauth), None);
}

#[test]
fn path_takes_precedence_over_common_dirs() {
    let path_dir = TempDir::new("tools-path-dir");
    let common_dir = TempDir::new("tools-common-dir");
    let from_path = path_dir.write_script("gpauth", "exit 0");
    common_dir.write_script("gpauth", "exit 0");
    let locator = LinuxToolLocator::new(EnvSnapshot::new(), vec![path_dir.path().to_path_buf()])
        .with_common_dirs(vec![common_dir.path().to_path_buf()])
        .with_globalprotect_extra_dirs(Vec::<PathBuf>::new());
    let resolved = locator.resolve(ToolId::Gpauth).unwrap();
    assert_eq!(resolved.path, from_path);
    assert_eq!(resolved.source, ToolSource::Path);
}

#[test]
fn falls_back_to_common_dirs_and_dedups_candidates() {
    let path_dir = TempDir::new("tools-fallback-path");
    let common_dir = TempDir::new("tools-fallback-common");
    let fake = common_dir.write_script("sudo", "exit 0");
    let locator = LinuxToolLocator::new(EnvSnapshot::new(), vec![path_dir.path().to_path_buf()])
        .with_common_dirs(vec![
            path_dir.path().to_path_buf(),
            common_dir.path().to_path_buf(),
            common_dir.path().to_path_buf(),
        ])
        .with_globalprotect_extra_dirs(Vec::<PathBuf>::new());
    let resolved = locator.resolve(ToolId::Sudo).unwrap();
    assert_eq!(resolved.path, fake);
    assert_eq!(resolved.source, ToolSource::CommonDir);
    let candidates = locator.candidate_dirs(ToolId::Sudo);
    assert_eq!(candidates.len(), 2);
}

#[test]
fn globalprotect_searches_its_extra_directory() {
    let path_dir = TempDir::new("tools-portalis-path");
    let extra_dir = TempDir::new("tools-portalis-extra");
    let fake = extra_dir.write_script("globalprotect", "exit 0");
    let locator = LinuxToolLocator::new(EnvSnapshot::new(), vec![path_dir.path().to_path_buf()])
        .with_common_dirs(Vec::<PathBuf>::new())
        .with_globalprotect_extra_dirs(vec![extra_dir.path().to_path_buf()]);
    let resolved = locator.resolve(ToolId::Globalprotect).unwrap();
    assert_eq!(resolved.path, fake);
    assert_eq!(resolved.source, ToolSource::CommonDir);
    extra_dir.write_script("gpclient", "exit 0");
    assert!(matches!(
        locator.resolve(ToolId::Gpclient),
        Err(Unavailable {
            reason: UnavailableReason::NotFound { .. },
            ..
        })
    ));
}

#[test]
fn env_override_wins_over_path_and_is_validated() {
    let path_dir = TempDir::new("tools-override-path");
    let override_dir = TempDir::new("tools-override-dir");
    path_dir.write_script("gpclient", "exit 0");
    let override_bin = override_dir.write_script("custom-gpclient", "exit 0");
    let env = EnvSnapshot::new().with("PORTALIS_TOOL_GPCLIENT", override_bin.as_os_str());
    let locator = locator_with(path_dir.path(), env);
    let resolved = locator.resolve(ToolId::Gpclient).unwrap();
    assert_eq!(resolved.path, override_bin);
    assert_eq!(resolved.source, ToolSource::Override);
}

#[test]
fn invalid_overrides_are_typed_errors() {
    let path_dir = TempDir::new("tools-bad-override");
    let nonexec = path_dir.write_file("gpclient-noexec", b"#!/bin/sh\n", 0o644);
    let subdir = path_dir.mkdir("gpclient-dir");

    let cases = [
        ("PORTALIS_TOOL_GPCLIENT", ""),
        ("PORTALIS_TOOL_GPCLIENT", "relative/gpclient"),
        ("PORTALIS_TOOL_GPCLIENT", "/definitely/not/here/gpclient"),
    ];
    for (key, value) in cases {
        let locator = locator_with(path_dir.path(), EnvSnapshot::new().with(key, value));
        let error = locator.resolve(ToolId::Gpclient).unwrap_err();
        assert!(
            matches!(error.reason, UnavailableReason::InvalidOverride { .. }),
            "unexpected reason for {value:?}: {error:?}"
        );
    }

    let nonexec_locator = locator_with(
        path_dir.path(),
        EnvSnapshot::new().with("PORTALIS_TOOL_GPCLIENT", nonexec.as_os_str()),
    );
    assert!(matches!(
        nonexec_locator
            .resolve(ToolId::Gpclient)
            .unwrap_err()
            .reason,
        UnavailableReason::InvalidOverride { .. }
    ));

    let dir_locator = locator_with(
        path_dir.path(),
        EnvSnapshot::new().with("PORTALIS_TOOL_GPCLIENT", subdir.as_os_str()),
    );
    assert!(matches!(
        dir_locator.resolve(ToolId::Gpclient).unwrap_err().reason,
        UnavailableReason::InvalidOverride { .. }
    ));
}

#[test]
fn reports_not_executable_and_not_found_with_searched_dirs() {
    let dir = TempDir::new("tools-nonexec");
    let common = TempDir::new("tools-nonexec-common");
    dir.write_file("gpclient", b"#!/bin/sh\n", 0o644);
    let locator = LinuxToolLocator::new(EnvSnapshot::new(), vec![dir.path().to_path_buf()])
        .with_common_dirs(vec![common.path().to_path_buf()])
        .with_globalprotect_extra_dirs(Vec::<PathBuf>::new());
    let error = locator.resolve(ToolId::Gpclient).unwrap_err();
    match error.reason {
        UnavailableReason::NotExecutable { path, .. } => {
            assert_eq!(path, dir.join("gpclient"))
        }
        other => panic!("unexpected reason: {other:?}"),
    }

    let missing = locator.resolve(ToolId::Gpauth).unwrap_err();
    match missing.reason {
        UnavailableReason::NotFound { searched } => {
            assert_eq!(
                searched,
                vec![dir.path().to_path_buf(), common.path().to_path_buf()]
            );
        }
        other => panic!("unexpected reason: {other:?}"),
    }
}

#[test]
fn relative_path_entries_are_ignored_and_results_are_absolute() {
    let locator = LinuxToolLocator::new(EnvSnapshot::new(), vec![PathBuf::from("relative-bin")])
        .with_common_dirs(Vec::<PathBuf>::new())
        .with_globalprotect_extra_dirs(Vec::<PathBuf>::new());
    let error = locator.resolve(ToolId::Gpclient).unwrap_err();
    match error.reason {
        UnavailableReason::NotFound { searched } => assert!(searched.is_empty()),
        other => panic!("unexpected reason: {other:?}"),
    }
}

#[test]
fn caches_resolution_results() {
    let dir = TempDir::new("tools-cache");
    dir.write_script("sv", "exit 0");
    let locator = locator_with(dir.path(), EnvSnapshot::new());
    let first = locator.resolve(ToolId::Sv).unwrap();
    std::fs::remove_file(&first.path).unwrap();
    let second = locator.resolve(ToolId::Sv).unwrap();
    assert_eq!(first, second);
}

#[test]
fn missing_tool_display_lists_searched_dirs_and_env_var() {
    let dir = TempDir::new("tools-display");
    let locator = locator_with(dir.path(), EnvSnapshot::new());
    let missing = locator.resolve(ToolId::RcService).unwrap_err();
    let text = missing.to_string();
    assert!(text.contains("rc-service"));
    assert!(text.contains(&dir.path().display().to_string()));

    let invalid = locator_with(
        dir.path(),
        EnvSnapshot::new().with("PORTALIS_TOOL_RC_SERVICE", "relative"),
    )
    .resolve(ToolId::RcService)
    .unwrap_err();
    assert!(invalid.to_string().contains("PORTALIS_TOOL_RC_SERVICE"));
}

#[test]
fn from_env_uses_process_environment_without_mutating_it() {
    let locator = LinuxToolLocator::from_env();
    let _ = locator.resolve(ToolId::Globalprotect);
    let candidates = locator.candidate_dirs(ToolId::Ip);
    assert!(!candidates.is_empty());
}
