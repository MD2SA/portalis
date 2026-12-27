// GPUI maps "no preference" to light; the app wants the original dark look, so it reads the raw
// value itself.
use std::sync::mpsc::Sender;
use std::thread;

use futures_util::StreamExt;
use zbus::{Connection, OwnedVariant, Proxy, Variant};

use crate::components::theme::PortalScheme;

const NAMESPACE: &str = "org.freedesktop.appearance";
const KEY: &str = "color-scheme";

pub(crate) fn spawn(tx: Sender<PortalScheme>) {
    let _ = thread::Builder::new()
        .name("portalis-portal".to_string())
        .spawn(move || {
            if let Err(error) = zbus::block_on(watch(&tx)) {
                eprintln!("portalis: color-scheme portal unavailable: {error}");
            }
        });
}

async fn watch(tx: &Sender<PortalScheme>) -> zbus::Result<()> {
    let connection = Connection::session().await?;
    let proxy = Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )
    .await?;
    // Subscribe before the first read so a change in between is not lost.
    let mut changes = proxy.receive_signal("SettingChanged").await?;

    if let Some(value) = read_initial(&proxy).await {
        if tx.send(PortalScheme::from_portal(value)).is_err() {
            return Ok(());
        }
    }

    while let Some(message) = changes.next().await {
        let Ok((namespace, key, value)) = message
            .body()
            .deserialize::<(String, String, OwnedVariant)>()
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

// `ReadOne` (portal v2) returns the value directly; the older `Read` wraps it in an extra variant.
async fn read_initial(proxy: &Proxy<'_>) -> Option<u32> {
    if let Ok(value) = proxy
        .call::<_, _, OwnedVariant>("ReadOne", &(NAMESPACE, KEY))
        .await
    {
        if let Some(value) = as_u32(&value) {
            return Some(value);
        }
    }
    proxy
        .call::<_, _, OwnedVariant>("Read", &(NAMESPACE, KEY))
        .await
        .ok()
        .and_then(|value| as_u32(&value))
}

fn as_u32(value: &Variant<'_>) -> Option<u32> {
    match value {
        Variant::U32(value) => Some(*value),
        Variant::Variant(inner) => as_u32(inner),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwraps_direct_and_nested_variants() {
        assert_eq!(as_u32(&Variant::U32(1)), Some(1));
        let nested = Variant::Variant(Box::new(Variant::Variant(Box::new(Variant::U32(2)))));
        assert_eq!(as_u32(&nested), Some(2));
        assert_eq!(as_u32(&Variant::Str("dark".into())), None);
    }
}
