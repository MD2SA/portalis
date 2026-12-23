use super::*;

fn shift(target_top: f32, target_bottom: f32) -> Pixels {
    reveal_shift(px(100.0), px(300.0), px(target_top), px(target_bottom))
}

#[test]
fn visible_target_does_not_scroll() {
    assert_eq!(shift(150.0, 180.0), px(0.0));
    assert_eq!(shift(112.0, 288.0), px(0.0));
}

#[test]
fn hidden_target_scrolls_just_into_view() {
    assert_eq!(shift(400.0, 430.0), px(-142.0));
    assert_eq!(shift(20.0, 50.0), px(92.0));
}

#[test]
fn tall_target_shows_its_top() {
    assert_eq!(shift(250.0, 600.0), px(-138.0));
}
