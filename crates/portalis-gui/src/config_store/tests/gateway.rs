use super::*;

#[test]
fn gateway_switch_needs_a_changed_named_gateway_on_the_same_connection() {
    let before = selection(Some("work"), "gw1.example.com");
    let after = selection(Some("work"), " https://gw2.example.com/ ");
    let switch = |previous: &GatewaySelection, next: &GatewaySelection, live, can| {
        gateway_to_switch_to(previous, next, live, can)
    };

    assert_eq!(
        switch(&before, &after, "gw1.example.com", true),
        Some("gw2.example.com".to_string())
    );
    assert_eq!(
        switch(&selection(Some("work"), ""), &after, "", true),
        Some("gw2.example.com".to_string())
    );

    assert_eq!(switch(&before, &after, "gw1.example.com", false), None);
    assert_eq!(switch(&before, &before, "gw1.example.com", true), None);
    assert_eq!(
        switch(
            &before,
            &selection(Some("work"), "GW1.example.com"),
            "",
            true
        ),
        None
    );
    assert_eq!(
        switch(
            &before,
            &selection(Some("work"), ""),
            "gw1.example.com",
            true
        ),
        None
    );
    assert_eq!(switch(&before, &after, "gw2.example.com", true), None);
    assert_eq!(
        switch(
            &before,
            &selection(Some("home"), "gw2.example.com"),
            "",
            true
        ),
        None
    );
}

#[test]
fn gateway_switch_ignores_portal_and_mode_changes() {
    for profile in [Some("work"), None] {
        let before = selection(profile, "gw1.example.com");
        let mut portal_changed = selection(profile, "gw2.example.com");
        portal_changed.portal = "other.example.com".to_string();
        let mut mode_changed = selection(profile, "gw2.example.com");
        mode_changed.mode = ConnectMode::Gateway;
        let same = selection(profile, "gw2.example.com");

        assert_eq!(
            gateway_to_switch_to(&before, &portal_changed, "", true),
            None
        );
        assert_eq!(gateway_to_switch_to(&before, &mode_changed, "", true), None);
        assert_eq!(
            gateway_to_switch_to(&before, &same, "", true),
            Some("gw2.example.com".to_string())
        );
    }
}

#[test]
fn saving_a_new_selected_gateway_changes_the_store_selection() {
    let (mut store, _) = store(profile_config());
    store.save_connection(&draft("vpn.example.com")).unwrap();
    let before = store.gateway_selection();
    store.save_connection(&draft("vpn.example.com")).unwrap();
    assert_eq!(store.gateway_selection(), before);

    let mut next = draft("vpn.example.com");
    next.options.selected_gateway = "gw2.example.com".to_string();
    store.save_connection(&next).unwrap();

    let after = store.gateway_selection();
    assert_eq!(
        gateway_to_switch_to(&before, &after, "gw1.example.com", true),
        Some("gw2.example.com".to_string())
    );
    assert_eq!(
        gateway_to_switch_to(&before, &after, "gw1.example.com", false),
        None
    );
}

#[test]
fn remember_gateways_writes_only_new_gateways() {
    let (mut store, backend) = store(profile_config());
    let gateways = vec![KnownGateway {
        name: "East".to_string(),
        address: "gw1.example.com".to_string(),
    }];
    assert_eq!(store.remember_gateways(&[]), Ok(false));
    assert_eq!(store.remember_gateways(&gateways), Ok(true));
    assert_eq!(store.remember_gateways(&gateways), Ok(false));
    assert_eq!(backend.saves(), 1);
    assert_eq!(store.known_gateways(), gateways);
}
