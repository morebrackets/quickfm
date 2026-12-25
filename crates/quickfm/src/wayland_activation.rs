use iced::window;

/// Reads a Wayland startup activation token from the process environment
/// (`XDG_ACTIVATION_TOKEN` or `DESKTOP_STARTUP_ID`), if present.
pub fn env_activation_token() -> Option<String> {
    std::env::var("XDG_ACTIVATION_TOKEN")
        .ok()
        .or_else(|| std::env::var("DESKTOP_STARTUP_ID").ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Consumes an `xdg_activation_v1` startup token against an Iced window's live Wayland
/// surface, immediately ending GNOME/Mutter's startup busy cursor and raising the window.
#[cfg(target_os = "linux")]
pub fn activate_window_with_token(win: &dyn window::Window, token: &str) -> bool {
    use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};
    use wayland_backend::client::ObjectId;
    use wayland_backend::sys::client::Backend;
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::{wl_registry, wl_surface::WlSurface};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::{
        Event as ActivationEvent, XdgActivationV1,
    };

    struct ActivationState;

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ActivationState {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<XdgActivationV1, ()> for ActivationState {
        fn event(
            _: &mut Self,
            _: &XdgActivationV1,
            _: ActivationEvent,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    let Ok(dh) = win.display_handle() else {
        return false;
    };
    let Ok(wh) = win.window_handle() else {
        return false;
    };
    let (RawDisplayHandle::Wayland(w_disp), RawWindowHandle::Wayland(w_win)) =
        (dh.as_raw(), wh.as_raw())
    else {
        return false;
    };

    // SAFETY: `w_disp.display` and `w_win.surface` are live Wayland pointers owned by winit
    // for the duration of `window::run`. `from_foreign_display` uses guest mode with an
    // isolated `wl_event_queue` and never closes the display or destroys foreign proxies.
    let backend = unsafe { Backend::from_foreign_display(w_disp.display.as_ptr().cast()) };
    let conn = Connection::from_backend(backend);
    let Ok((globals, mut queue)) = registry_queue_init::<ActivationState>(&conn) else {
        return false;
    };
    let Ok(xdg_activation) = globals.bind::<XdgActivationV1, _, _>(&queue.handle(), 1..=1, ())
    else {
        return false;
    };
    let Ok(surf_id) =
        (unsafe { ObjectId::from_ptr(WlSurface::interface(), w_win.surface.as_ptr().cast()) })
    else {
        xdg_activation.destroy();
        let _ = conn.flush();
        return false;
    };
    let Ok(wl_surface) = WlSurface::from_id(&conn, surf_id) else {
        xdg_activation.destroy();
        let _ = conn.flush();
        return false;
    };

    xdg_activation.activate(token.to_string(), &wl_surface);
    xdg_activation.destroy();
    let _ = conn.flush();
    let _ = queue.roundtrip(&mut ActivationState);
    true
}

#[cfg(not(target_os = "linux"))]
pub fn activate_window_with_token(_win: &dyn window::Window, _token: &str) -> bool {
    false
}
