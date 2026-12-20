use super::*;

#[test]
fn content_cluster_keeps_its_fixed_size_and_sits_bottom_center() {
    assert_eq!(CONTENT_WIDTH, 268.0);
    assert_eq!(CONTENT_HEIGHT, 400.0);
    assert_eq!(content_left(300.0), ROOT_PADDING_X);
    assert_eq!(content_left(400.0), 66.0);
    assert_eq!(content_left(1500.0), (1500.0 - CONTENT_WIDTH) * 0.5);
    assert_eq!(cluster_top(420.0), ROOT_PADDING_Y);
    assert_eq!(cluster_top(850.0), 850.0 - ROOT_PADDING_Y - CONTENT_HEIGHT);
}

#[test]
fn notification_stays_attached_to_the_cluster() {
    assert_eq!(notification_top(420.0), 46.0);
    assert_eq!(
        notification_top(850.0),
        cluster_top(850.0) + HEADER_HEIGHT + 6.0
    );
}

#[test]
fn modal_width_fits_narrow_windows_and_caps_wide_ones() {
    assert_eq!(modal_width(300.0), 268.0);
    assert_eq!(modal_width(1500.0), MODAL_MAX_WIDTH);
    assert!(modal_width(300.0) <= 300.0 - MODAL_MARGIN * 2.0);
    assert_eq!(modal_max_height(420.0), 388.0);
    assert_eq!(modal_max_height(850.0), MODAL_MAX_HEIGHT);
}

#[test]
fn details_sheet_fits_within_margins_and_caps_on_large_windows() {
    assert_eq!(details_width(300.0), 268.0);
    assert_eq!(details_width(1500.0), DETAILS_MAX_WIDTH);
    assert_eq!(details_height(420.0), 388.0);
    assert_eq!(details_height(850.0), DETAILS_MAX_HEIGHT);
}

#[test]
fn profile_popover_stays_inside_the_content_cluster() {
    assert_eq!(profile_popover_width(), PROFILE_POPOVER_MAX_WIDTH);
    assert!(profile_popover_width() <= CONTENT_WIDTH);
}
