pub(crate) const HOME_WIDTH: f32 = 300.0;
pub(crate) const HOME_HEIGHT: f32 = 420.0;
pub(crate) const HOME_MIN_WIDTH: f32 = HOME_WIDTH;
pub(crate) const HOME_MIN_HEIGHT: f32 = HOME_HEIGHT;

pub(super) const ROOT_PADDING_X: f32 = 16.0;
pub(super) const ROOT_PADDING_Y: f32 = 10.0;
pub(super) const CONTENT_WIDTH: f32 = HOME_WIDTH - ROOT_PADDING_X * 2.0;
pub(super) const CONTENT_HEIGHT: f32 = HOME_HEIGHT - ROOT_PADDING_Y * 2.0;
pub(super) const HEADER_HEIGHT: f32 = 30.0;
pub(super) const FOOTER_HEIGHT: f32 = 20.0;
pub(super) const FOOTER_GAP: f32 = 4.0;
pub(super) const BODY_PADDING_TOP: f32 = 8.0;
pub(super) const FOOTER_PROFILE_MAX_WIDTH: f32 = 100.0;

pub(super) const MODAL_MARGIN: f32 = 16.0;
pub(super) const MODAL_MAX_WIDTH: f32 = 320.0;
pub(super) const MODAL_MAX_HEIGHT: f32 = 520.0;

pub(super) const DETAILS_MARGIN: f32 = 16.0;
pub(super) const DETAILS_MAX_WIDTH: f32 = 420.0;
pub(super) const DETAILS_MAX_HEIGHT: f32 = 620.0;

pub(super) const PROFILE_POPOVER_BOTTOM: f32 = ROOT_PADDING_Y + FOOTER_HEIGHT + FOOTER_GAP;
pub(super) const PROFILE_POPOVER_MAX_WIDTH: f32 = 240.0;
pub(super) const PROFILE_LIST_MAX_HEIGHT: f32 = 190.0;

pub(super) fn content_left(window_width: f32) -> f32 {
    ((window_width - CONTENT_WIDTH) * 0.5).max(ROOT_PADDING_X)
}

pub(super) fn cluster_top(window_height: f32) -> f32 {
    (window_height - ROOT_PADDING_Y - CONTENT_HEIGHT).max(ROOT_PADDING_Y)
}

pub(super) fn notification_top(window_height: f32) -> f32 {
    cluster_top(window_height) + HEADER_HEIGHT + 6.0
}

pub(super) fn modal_width(window_width: f32) -> f32 {
    (window_width - MODAL_MARGIN * 2.0).clamp(0.0, MODAL_MAX_WIDTH)
}

pub(super) fn modal_max_height(window_height: f32) -> f32 {
    (window_height - MODAL_MARGIN * 2.0).clamp(0.0, MODAL_MAX_HEIGHT)
}

pub(super) fn details_width(window_width: f32) -> f32 {
    (window_width - DETAILS_MARGIN * 2.0).clamp(0.0, DETAILS_MAX_WIDTH)
}

pub(super) fn details_height(window_height: f32) -> f32 {
    (window_height - DETAILS_MARGIN * 2.0).clamp(0.0, DETAILS_MAX_HEIGHT)
}

pub(super) fn profile_popover_width() -> f32 {
    PROFILE_POPOVER_MAX_WIDTH.min(CONTENT_WIDTH)
}

#[cfg(test)]
mod tests;
