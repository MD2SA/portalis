use std::time::Duration;

use gpui::{Context, Task};

const DISMISS_AFTER: Duration = Duration::from_secs(6);

pub(crate) fn dismiss_later<V: 'static>(
    cx: &mut Context<V>,
    dismiss: impl FnOnce(&mut V) + 'static,
) -> Task<()> {
    cx.spawn(async move |view, cx| {
        cx.background_executor().timer(DISMISS_AFTER).await;
        let _ = view.update(cx, |view, cx| {
            dismiss(view);
            cx.notify();
        });
    })
}
