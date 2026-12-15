//! Follow `org.freedesktop.appearance color-scheme` through the Settings
//! portal on a background thread.
//!
//! GPUI also reads this key, but maps "no preference" to light; the app wants
//! the original dark look in that case, so it reads the raw value itself.

use std::sync::mpsc::Sender;
use std::thread;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

use crate::theme::PortalScheme;

const NAMESPACE: &str = "org.freedesktop.appearance";
const KEY: &str = "color-scheme";

/// Spawn the watcher. It sends the initial value (if any) and every change.
/// Without a session bus or portal it sends nothing and the app stays dark.
pub fn spawn(tx: Sender<PortalScheme>) {
    let _ = thread::Builder::new()
        .name("gp-gui-portal".to_string())
        .spawn(move || {
            if let Err(error) = watch(&tx) {
                eprintln!("gp-gui: color-scheme portal unavailable: {error}");
            }
        });
}

fn watch(tx: &Sender<PortalScheme>) -> zbus::Result<()> {
    let connection = Connection::session()?;
    let proxy = Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )?;
    // Subscribe before the first read so a change in between is not lost.
    let changes = proxy.receive_signal("SettingChanged")?;

    if let Some(value) = read_initial(&proxy) {
        if tx.send(PortalScheme::from_portal(value)).is_err() {
            return Ok(());
        }
    }

    for message in changes {
        let Ok((namespace, key, value)) =
            message.body().deserialize::<(String, String, OwnedValue)>()
        else {
            continue;
        };
        if namespace != NAMESPACE || key != KEY {
            continue;
        }
        if let Some(value) = as_u32(&value) {
            if tx.send(PortalScheme::from_portal(value)).is_err() {
                break;
            }
        }
    }
    Ok(())
}

/// `ReadOne` (portal v2) returns the value directly; the older `Read` wraps it
/// in an extra variant.
fn read_initial(proxy: &Proxy<'_>) -> Option<u32> {
    if let Ok(value) = proxy.call::<_, _, OwnedValue>("ReadOne", &(NAMESPACE, KEY)) {
        if let Some(value) = as_u32(&value) {
            return Some(value);
        }
    }
    proxy
        .call::<_, _, OwnedValue>("Read", &(NAMESPACE, KEY))
        .ok()
        .and_then(|value| as_u32(&value))
}

fn as_u32(value: &Value<'_>) -> Option<u32> {
    match value {
        Value::U32(value) => Some(*value),
        Value::Value(inner) => as_u32(inner),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwraps_direct_and_nested_variants() {
        assert_eq!(as_u32(&Value::U32(1)), Some(1));
        let nested = Value::Value(Box::new(Value::Value(Box::new(Value::U32(2)))));
        assert_eq!(as_u32(&nested), Some(2));
        assert_eq!(as_u32(&Value::Str("dark".into())), None);
    }
}
