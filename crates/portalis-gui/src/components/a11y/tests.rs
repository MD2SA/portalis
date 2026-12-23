use gpui::{Keystroke, Modifiers};

use super::*;

#[test]
fn tab_detection_covers_shift_and_ignores_modified_keys() {
    assert_eq!(
        tab_direction(&Keystroke::parse("tab").unwrap()),
        Some(false)
    );
    assert_eq!(
        tab_direction(&Keystroke::parse("shift-tab").unwrap()),
        Some(true)
    );
    for source in ["ctrl-tab", "alt-tab", "cmd-tab", "enter"] {
        assert_eq!(tab_direction(&Keystroke::parse(source).unwrap()), None);
    }
}

#[test]
fn arrow_direction_maps_horizontal_and_vertical_keys() {
    assert_eq!(arrow_direction("right"), Some(true));
    assert_eq!(arrow_direction("down"), Some(true));
    assert_eq!(arrow_direction("left"), Some(false));
    assert_eq!(arrow_direction("up"), Some(false));
    assert_eq!(arrow_direction("enter"), None);
}

#[test]
fn adjacent_index_stops_at_group_edges() {
    assert_eq!(adjacent_index(3, 0, true), Some(1));
    assert_eq!(adjacent_index(3, 1, true), Some(2));
    assert_eq!(adjacent_index(3, 2, true), None);
    assert_eq!(adjacent_index(3, 2, false), Some(1));
    assert_eq!(adjacent_index(3, 0, false), None);
    assert_eq!(adjacent_index(0, 0, true), None);
}

#[test]
fn cycle_index_wraps_from_outside_and_both_ends() {
    assert_eq!(cycle_index(Some(0), 3, false), Some(1));
    assert_eq!(cycle_index(Some(2), 3, false), Some(0));
    assert_eq!(cycle_index(Some(0), 3, true), Some(2));
    assert_eq!(cycle_index(Some(1), 3, true), Some(0));
    assert_eq!(cycle_index(None, 3, false), Some(0));
    assert_eq!(cycle_index(None, 3, true), Some(2));
    assert_eq!(cycle_index(None, 0, false), None);
}

#[test]
fn focus_ring_shadow_is_inset_without_layout_change() {
    let style = focus_ring_style(StyleRefinement::default());
    let shadows = style.box_shadow.as_deref().unwrap_or(&[]);
    assert_eq!(shadows.len(), 1);
    assert!(shadows[0].inset);
    assert!(shadows[0].spread_radius > px(0.0));
    assert_eq!(shadows[0].offset.x, px(0.0));
    assert_eq!(shadows[0].offset.y, px(0.0));
}

#[test]
fn default_modifiers_are_unmodified() {
    assert_eq!(Modifiers::default().number_of_modifiers(), 0);
}
