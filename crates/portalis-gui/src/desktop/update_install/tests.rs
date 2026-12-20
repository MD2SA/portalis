use std::fs;
use std::path::Path;

use super::plan::{classify_path, InstallPlan, Method, PathKind};
use super::*;

fn version(major: u64, minor: u64, patch: u64) -> Version {
    Version {
        major,
        minor,
        patch,
    }
}

#[test]
fn install_methods_map_to_release_assets_and_urls() {
    let current = version(0, 3, 1);
    assert_eq!(
        InstallPlan::new(Method::Deb, current).asset,
        "portalis_0.3.1-1_amd64.deb"
    );
    assert_eq!(
        InstallPlan::new(Method::RpmDnf, current).asset,
        "portalis-0.3.1-1.x86_64.rpm"
    );
    assert_eq!(
        InstallPlan::new(Method::RpmZypper, current).asset,
        "portalis-0.3.1-1.x86_64.rpm"
    );
    assert_eq!(
        InstallPlan::new(Method::Pacman, current).asset,
        "portalis-0.3.1-1-x86_64.pkg.tar.zst"
    );
    assert_eq!(
        InstallPlan::new(Method::TarballSystem, current).asset,
        "portalis-0.3.1-x86_64-linux-gnu.tar.gz"
    );
    assert_eq!(
        InstallPlan::new(Method::TarballUser, current).asset,
        "portalis-0.3.1-x86_64-linux-gnu.tar.gz"
    );

    let plan = InstallPlan::new(Method::Deb, current);
    assert_eq!(
        plan.checksums_url,
        "https://github.com/MD2SA/portalis/releases/download/v0.3.1/SHA256SUMS"
    );
    assert_eq!(
        plan.asset_url,
        "https://github.com/MD2SA/portalis/releases/download/v0.3.1/portalis_0.3.1-1_amd64.deb"
    );
}

#[test]
fn classifies_supported_and_unsupported_install_locations() {
    let home = Path::new("/home/alice");
    let xdg_bin = Path::new("/data/bin");
    assert_eq!(
        classify_path(Path::new("/usr/bin/portalis"), Some(home), None),
        PathKind::Packaged
    );
    assert_eq!(
        classify_path(Path::new("/bin/portalis"), None, None),
        PathKind::Packaged
    );
    assert_eq!(
        classify_path(Path::new("/usr/local/bin/portalis"), None, None),
        PathKind::TarballSystem
    );
    assert_eq!(
        classify_path(
            Path::new("/home/alice/.local/bin/portalis"),
            Some(home),
            None
        ),
        PathKind::TarballUser
    );
    assert_eq!(
        classify_path(Path::new("/data/bin/portalis"), Some(home), Some(xdg_bin)),
        PathKind::TarballUser
    );
    assert_eq!(
        classify_path(
            Path::new("/home/alice/project/target/release/portalis"),
            Some(home),
            None
        ),
        PathKind::Other
    );
    assert_eq!(
        classify_path(Path::new("/usr/bin/other"), None, None),
        PathKind::Other
    );
    assert_eq!(
        classify_path(Path::new("/usr/local/bin/other"), None, None),
        PathKind::Other
    );
}

#[test]
fn checksum_parsing_selects_one_asset_and_rejects_bad_files() {
    let hash = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
    let text = format!("{hash}  portalis_0.3.1-1_amd64.deb\n{hash}  other.tar.gz\n");
    assert_eq!(
        parse_checksums(&text, "portalis_0.3.1-1_amd64.deb").unwrap(),
        hash.to_ascii_lowercase()
    );
    assert!(parse_checksums(&text, "missing.deb").is_err());

    let duplicate = format!("{hash}  a.deb\n{hash}  a.deb\n");
    assert!(parse_checksums(&duplicate, "a.deb").is_err());
    assert!(parse_checksums("not a checksum file", "a.deb").is_err());
    assert!(parse_checksums(&format!("{}  a.deb\n", &hash[..63]), "a.deb").is_err());
    assert!(parse_checksums(&format!("{hash}  ../a.deb\n"), "../a.deb").is_err());
}

#[test]
fn sha256_matches_standard_test_vector() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("abc");
    fs::write(&path, b"abc").unwrap();
    assert_eq!(
        file_sha256(&path).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn verify_sha256_accepts_matching_file_and_rejects_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let asset = "portalis_test.deb";
    let asset_path = dir.path().join(asset);
    let checksums_path = dir.path().join("SHA256SUMS");
    fs::write(&asset_path, b"abc").unwrap();
    let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    fs::write(&checksums_path, format!("{good}  {asset}\n")).unwrap();
    assert!(verify_sha256(&checksums_path, asset, &asset_path).is_ok());

    let bad = "0".repeat(64);
    fs::write(&checksums_path, format!("{bad}  {asset}\n")).unwrap();
    assert!(verify_sha256(&checksums_path, asset, &asset_path).is_err());
}
