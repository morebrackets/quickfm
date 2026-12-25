/// System appearance preferences read from `org.freedesktop.portal.Desktop`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PortalAppearance {
    pub prefer_dark: bool,
    pub accent_rgb: Option<(f32, f32, f32)>,
}

/// Queries `org.freedesktop.portal.Settings` for `color-scheme` and `accent-color`.
pub async fn query_portal_appearance() -> Option<PortalAppearance> {
    #[cfg(target_os = "linux")]
    {
        let conn = zbus::Connection::session().await.ok()?;
        let proxy = zbus::Proxy::new(
            &conn,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )
        .await
        .ok()?;

        // xdg-desktop-portal Settings.Read returns v (variant wrapping the value, e.g. variant(u32))
        let scheme_val: zbus::OwnedVariant = proxy
            .call("Read", &("org.freedesktop.appearance", "color-scheme"))
            .await
            .ok()?;
        let prefer_dark = extract_u32(&scheme_val).is_some_and(|v| v == 1);

        let accent_rgb = proxy
            .call::<_, _, zbus::OwnedVariant>(
                "Read",
                &("org.freedesktop.appearance", "accent-color"),
            )
            .await
            .ok()
            .and_then(|v| extract_rgb(&v));

        Some(PortalAppearance {
            prefer_dark,
            accent_rgb,
        })
    }

    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
fn extract_u32(v: &zbus::OwnedVariant) -> Option<u32> {
    if let Ok(n) = u32::try_from(v) {
        return Some(n);
    }
    if let Ok(inner) = v.downcast_ref::<zbus::Variant<'_>>() {
        return u32::try_from(inner).ok();
    }
    None
}

#[cfg(target_os = "linux")]
fn extract_rgb(v: &zbus::OwnedVariant) -> Option<(f32, f32, f32)> {
    let val: &zbus::Variant<'_> = v;
    if let Ok(inner) = val.downcast_ref::<zbus::Variant<'_>>()
        && let Ok((r, g, b)) = <(f64, f64, f64)>::try_from(inner)
    {
        return Some((r as f32, g as f32, b as f32));
    }
    <(f64, f64, f64)>::try_from(val)
        .ok()
        .map(|(r, g, b)| (r as f32, g as f32, b as f32))
}
