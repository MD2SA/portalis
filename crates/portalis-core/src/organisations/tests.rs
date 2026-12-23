use super::*;
use crate::config::Config;

#[test]
fn every_entry_parses_and_has_a_valid_unique_address_and_https_source() {
    let organisations = all();
    assert_eq!(organisations.len(), 14);

    let mut addresses = std::collections::HashSet::new();
    for organisation in organisations {
        assert!(!organisation.name.trim().is_empty());
        assert!(!organisation.country.trim().is_empty());
        assert!(!organisation.address.trim().is_empty());
        assert_eq!(
            normalize_server(&organisation.address),
            organisation.address,
            "{} is not a bare host",
            organisation.name
        );
        assert!(
            !organisation.address.contains('/')
                && !organisation.address.contains(char::is_whitespace),
            "{} has a scheme, path or space",
            organisation.name
        );
        for label in organisation.address.split('.') {
            assert!(
                !label.is_empty(),
                "{} has an empty host label",
                organisation.name
            );
            assert!(
                !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-'),
                "{} has an invalid host label {label}",
                organisation.name
            );
        }
        assert!(
            addresses.insert(organisation.address.to_lowercase()),
            "duplicate address {}",
            organisation.address
        );

        assert!(
            organisation.source.starts_with("https://")
                && !organisation.source.contains(char::is_whitespace),
            "{} needs an https source",
            organisation.name
        );

        let mut config = Config::default();
        config
            .add_profile("org".to_string(), organisation.address.clone())
            .unwrap();
        let profile = config.ensure_profile();
        organisation.apply_to_profile(profile);
        config.set_mode(organisation.mode);
        config.connect_target(organisation.mode, None).unwrap();
    }
}

#[test]
fn search_matches_name_alias_country_and_address_without_case_or_accents() {
    let by_alias = |query: &str| -> Vec<&str> {
        search(query)
            .into_iter()
            .map(|organisation| organisation.address.as_str())
            .collect()
    };

    assert_eq!(
        by_alias(""),
        all()
            .iter()
            .map(|org| org.address.as_str())
            .collect::<Vec<_>>()
    );
    assert!(by_alias("UNIVERSITARIO").contains(&"vpn.iscte-iul.pt"));
    assert!(by_alias("universidade aberta").contains(&"vpn.uab.pt"));
    assert!(by_alias("uab").contains(&"vpn.uab.pt"));
    assert!(by_alias("UC3M").contains(&"myvpn.uc3m.es"));
    assert!(by_alias("ubu").contains(&"vpn.ubu.es"));
    assert_eq!(by_alias("portugal"), vec!["vpn.iscte-iul.pt", "vpn.uab.pt"]);
    assert!(by_alias("madrid").contains(&"myvpn.uc3m.es"));
    assert!(by_alias("pitt").contains(&"portal-palo.pitt.edu"));
    assert!(by_alias("Penn").contains(&"vpn.upenn.edu"));
    assert!(by_alias("uw-madison").contains(&"uwmadison.vpn.wisc.edu"));
    assert!(by_alias("uw madison").contains(&"uwmadison.vpn.wisc.edu"));
    assert!(by_alias("vpn.stonybrook.edu") == vec!["vpn.stonybrook.edu"]);
    assert!(by_alias("chico state").contains(&"vpn.csuchico.edu"));
    assert!(by_alias("not a real university").is_empty());
}

#[test]
fn applying_an_organisation_fills_the_matching_profile_fields_for_both_modes_and_sign_in_methods() {
    let by_address = |address: &str| {
        all()
            .iter()
            .find(|organisation| organisation.address == address)
            .unwrap()
    };

    let gateway = by_address("vpn.iscte-iul.pt");
    let mut profile = Profile::new("iscte");
    profile.portal = "stale.example.com".to_string();
    gateway.apply_to_profile(&mut profile);
    assert_eq!(profile.mode, ConnectMode::Gateway);
    assert_eq!(profile.gateway, "vpn.iscte-iul.pt");
    assert_eq!(profile.portal, "");
    assert_eq!(profile.options.auth_method, AuthMethod::Sso);

    let portal_sso = by_address("myvpn.uc3m.es");
    let mut profile = Profile::new("uc3m");
    profile.gateway = "stale.example.com".to_string();
    portal_sso.apply_to_profile(&mut profile);
    assert_eq!(profile.mode, ConnectMode::Portal);
    assert_eq!(profile.portal, "myvpn.uc3m.es");
    assert_eq!(profile.gateway, "");
    assert_eq!(profile.options.auth_method, AuthMethod::Sso);

    let portal_password = by_address("vpn.uab.pt");
    let mut profile = Profile::new("uab");
    portal_password.apply_to_profile(&mut profile);
    assert_eq!(profile.mode, ConnectMode::Portal);
    assert_eq!(profile.portal, "vpn.uab.pt");
    assert_eq!(profile.gateway, "");
    assert_eq!(profile.options.auth_method, AuthMethod::Password);
}
