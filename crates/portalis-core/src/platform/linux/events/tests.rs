use super::*;

#[test]
fn parses_logind_sleep_and_resume() {
    assert_eq!(
        parse_signal(
            "/org/freedesktop/login1: org.freedesktop.login1.Manager.PrepareForSleep (true,)"
        ),
        Some(SystemEvent::Suspending)
    );
    assert_eq!(
        parse_signal(
            "/org/freedesktop/login1: org.freedesktop.login1.Manager.PrepareForSleep (false,)"
        ),
        Some(SystemEvent::Resumed)
    );
    assert_eq!(
        parse_signal("Monitoring signals on object /org/freedesktop/login1"),
        None
    );
}

#[test]
fn watch_starts_network_monitor_and_stops_cleanly() {
    let events = LinuxSystemEvents::new();
    let sink: SystemEventSink = Arc::new(|_| {});
    let watch = events
        .watch(sink)
        .expect("uplink monitor should start without gdbus");
    assert!(watch.sources.contains(&SOURCE_NETWORK));
    drop(watch);
}
