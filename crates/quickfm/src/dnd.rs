use iced::futures::{SinkExt, Stream};
use iced::stream;
use iced::window;
use quickfm_core::{
    ClipboardOp, ClipboardPayload, format_gnome_copied_files, format_uri_list, parse_uri_list,
};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use tokio::sync::mpsc;

/// MIME types offered when dragging files out of QuickFM.
pub const MIME_URI_LIST: &str = "text/uri-list";
pub const MIME_GNOME_COPIED_FILES: &str = "x-special/gnome-copied-files";

/// Events emitted by the native desktop drag-and-drop backend back to the Iced UI.
#[derive(Debug, Clone)]
pub enum NativeDndEvent {
    DragStarted,
    DragEnded,
    DragEntered {
        x: f32,
        y: f32,
    },
    DragMoved {
        x: f32,
        y: f32,
    },
    DragLeft,
    SelfDrop {
        x: f32,
        y: f32,
        paths: Vec<PathBuf>,
        copy: bool,
    },
    ExternalDrop {
        x: f32,
        y: f32,
        paths: Vec<PathBuf>,
    },
}

/// Encoded payloads offered for an outgoing file drag operation.
#[derive(Debug, Clone)]
pub struct DragPayloads {
    pub paths: Vec<PathBuf>,
    pub uri_list: Vec<u8>,
    pub gnome_copied_files: Vec<u8>,
}

impl DragPayloads {
    pub fn from_paths(paths: Vec<PathBuf>, copy_preferred: bool) -> Self {
        let uri_list = format_uri_list(&paths).into_bytes();
        let gnome_copied_files = format_gnome_copied_files(&ClipboardPayload {
            op: if copy_preferred {
                ClipboardOp::Copy
            } else {
                // Standard Freedesktop DnD payload uses `copy` for external targets;
                // move vs copy is negotiated via protocol actions (`DndAction`).
                ClipboardOp::Copy
            },
            paths: paths.clone(),
        })
        .into_bytes();
        Self {
            paths,
            uri_list,
            gnome_copied_files,
        }
    }

    pub fn bytes_for_mime(&self, mime: &str) -> Option<&[u8]> {
        match mime {
            MIME_URI_LIST => Some(&self.uri_list),
            MIME_GNOME_COPIED_FILES => Some(&self.gnome_copied_files),
            _ => None,
        }
    }
}

/// Returns true if every path in `paths` represents a local filesystem path suitable
/// for `file://` URI desktop drag-and-drop.
pub fn paths_are_local_files(paths: &[PathBuf]) -> bool {
    !paths.is_empty()
        && paths
            .iter()
            .all(|p| p.is_absolute() && !p.to_str().is_some_and(|s| s.contains("://")))
}

#[derive(Default)]
struct EventBridge {
    tx: Option<mpsc::UnboundedSender<NativeDndEvent>>,
}

static EVENT_BRIDGE: OnceLock<Mutex<EventBridge>> = OnceLock::new();

fn event_bridge() -> &'static Mutex<EventBridge> {
    EVENT_BRIDGE.get_or_init(|| Mutex::new(EventBridge::default()))
}

fn emit_event(ev: NativeDndEvent) {
    if let Ok(guard) = event_bridge().lock()
        && let Some(tx) = &guard.tx
    {
        let _ = tx.send(ev);
    }
}

/// Iced subscription stream receiving native desktop DnD lifecycle & drop events.
pub fn dnd_event_stream() -> impl Stream<Item = NativeDndEvent> {
    stream::channel(64, async |mut output| {
        let (tx, mut rx) = mpsc::unbounded_channel::<NativeDndEvent>();
        if let Ok(mut guard) = event_bridge().lock() {
            guard.tx = Some(tx);
        }
        while let Some(ev) = rx.recv().await {
            if output.send(ev).await.is_err() {
                break;
            }
        }
    })
}

/// Attaches the native desktop DnD backend (Wayland or X11) to a live Iced window.
#[cfg(target_os = "linux")]
pub fn attach_window(win: &dyn window::Window, scale_factor: f32) -> bool {
    linux::attach_window(win, scale_factor)
}

#[cfg(not(target_os = "linux"))]
pub fn attach_window(_win: &dyn window::Window, _scale_factor: f32) -> bool {
    false
}

/// Initiates a native OS drag-and-drop session carrying `paths` as `text/uri-list`
/// (and `x-special/gnome-copied-files`). Returns `true` if dispatched to a live backend.
#[cfg(target_os = "linux")]
pub fn start_file_drag(paths: Vec<PathBuf>, copy_preferred: bool) -> bool {
    if !paths_are_local_files(&paths) {
        return false;
    }
    linux::start_file_drag(paths, copy_preferred)
}

#[cfg(not(target_os = "linux"))]
pub fn start_file_drag(_paths: Vec<PathBuf>, _copy_preferred: bool) -> bool {
    false
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};

    enum BackendHandle {
        Wayland(wayland_dnd::WaylandDndHandle),
        X11(x11_dnd::X11DndHandle),
    }

    static BACKEND: OnceLock<Mutex<Option<BackendHandle>>> = OnceLock::new();

    fn backend_slot() -> &'static Mutex<Option<BackendHandle>> {
        BACKEND.get_or_init(|| Mutex::new(None))
    }

    pub fn attach_window(win: &dyn window::Window, scale_factor: f32) -> bool {
        let Ok(dh) = win.display_handle() else {
            return false;
        };
        let Ok(wh) = win.window_handle() else {
            return false;
        };

        let Ok(mut slot) = backend_slot().lock() else {
            return false;
        };

        match (dh.as_raw(), wh.as_raw()) {
            (RawDisplayHandle::Wayland(w_disp), RawWindowHandle::Wayland(w_win)) => {
                let display_ptr = w_disp.display.as_ptr() as usize;
                let surface_ptr = w_win.surface.as_ptr() as usize;
                if let Some(BackendHandle::Wayland(existing)) = slot.as_ref() {
                    existing.update_surface(surface_ptr);
                    return true;
                }
                if let Some(handle) = wayland_dnd::spawn(display_ptr, surface_ptr) {
                    *slot = Some(BackendHandle::Wayland(handle));
                    return true;
                }
                false
            }
            (RawDisplayHandle::Xlib(x_disp), RawWindowHandle::Xlib(x_win)) => {
                let display_ptr = x_disp.display.map(|p| p.as_ptr() as usize).unwrap_or(0);
                let window_id = x_win.window as u32;
                let scale = scale_factor.max(0.5);
                if let Some(BackendHandle::X11(existing)) = slot.as_ref() {
                    existing.update_window(display_ptr, window_id, scale);
                    return true;
                }
                if let Some(handle) = x11_dnd::spawn(display_ptr, window_id, scale) {
                    *slot = Some(BackendHandle::X11(handle));
                    return true;
                }
                false
            }
            (RawDisplayHandle::Xcb(_), RawWindowHandle::Xcb(x_win)) => {
                let window_id = x_win.window.get();
                let scale = scale_factor.max(0.5);
                if let Some(BackendHandle::X11(existing)) = slot.as_ref() {
                    existing.update_window(0, window_id, scale);
                    return true;
                }
                if let Some(handle) = x11_dnd::spawn(0, window_id, scale) {
                    *slot = Some(BackendHandle::X11(handle));
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    pub fn start_file_drag(paths: Vec<PathBuf>, copy_preferred: bool) -> bool {
        let Ok(slot) = backend_slot().lock() else {
            return false;
        };
        match slot.as_ref() {
            Some(BackendHandle::Wayland(wl)) => wl.start_drag(paths, copy_preferred),
            Some(BackendHandle::X11(x11)) => x11.start_drag(paths, copy_preferred),
            None => false,
        }
    }

    pub(super) mod wayland_dnd {
        use super::super::*;
        use rustix::event::{PollFd, PollFlags, poll};
        use rustix::fs::{MemfdFlags, memfd_create};
        use rustix::pipe::{PipeFlags, pipe_with};
        use std::collections::HashMap;
        use std::ffi::c_void;
        use std::fs::File;
        use std::io::{ErrorKind, Read, Write};
        use std::os::fd::{AsFd, OwnedFd};
        use std::sync::mpsc as std_mpsc;
        use wayland_backend::client::{ObjectId, WaylandError};
        use wayland_backend::sys::client::Backend;
        use wayland_client::globals::{GlobalListContents, registry_queue_init};
        use wayland_client::protocol::wl_buffer::{Event as BufferEvent, WlBuffer};
        use wayland_client::protocol::wl_compositor::{Event as CompositorEvent, WlCompositor};
        use wayland_client::protocol::wl_data_device::{
            self, Event as DataDeviceEvent, WlDataDevice,
        };
        use wayland_client::protocol::wl_data_device_manager::{
            DndAction, Event as DataDeviceManagerEvent, WlDataDeviceManager,
        };
        use wayland_client::protocol::wl_data_offer::{Event as DataOfferEvent, WlDataOffer};
        use wayland_client::protocol::wl_data_source::{Event as DataSourceEvent, WlDataSource};
        use wayland_client::protocol::wl_pointer::{ButtonState, Event as PointerEvent, WlPointer};
        use wayland_client::protocol::wl_registry::{Event as RegistryEvent, WlRegistry};
        use wayland_client::protocol::wl_seat::{Capability, Event as SeatEvent, WlSeat};
        use wayland_client::protocol::wl_shm::{Event as ShmEvent, Format, WlShm};
        use wayland_client::protocol::wl_shm_pool::{Event as ShmPoolEvent, WlShmPool};
        use wayland_client::protocol::wl_surface::{Event as SurfaceEvent, WlSurface};
        use wayland_client::{
            Connection, Dispatch, Proxy, QueueHandle, WEnum, event_created_child,
        };

        /// Linux `BTN_LEFT` input event code (`<linux/input-event-codes.h>`).
        const BTN_LEFT: u32 = 0x110;

        enum WorkerCmd {
            UpdateSurface(usize),
            StartDrag {
                paths: Vec<PathBuf>,
                copy_preferred: bool,
            },
            FinishExternalOffer(ObjectId),
        }

        pub struct WaylandDndHandle {
            cmd_tx: std_mpsc::Sender<WorkerCmd>,
            wake_wr: Mutex<OwnedFd>,
        }

        impl WaylandDndHandle {
            fn send_cmd(&self, cmd: WorkerCmd) -> bool {
                if self.cmd_tx.send(cmd).is_err() {
                    return false;
                }
                if let Ok(fd) = self.wake_wr.lock() {
                    let _ = rustix::io::write(&*fd, &[1u8]);
                }
                true
            }

            pub fn update_surface(&self, surface_ptr: usize) {
                let _ = self.send_cmd(WorkerCmd::UpdateSurface(surface_ptr));
            }

            pub fn start_drag(&self, paths: Vec<PathBuf>, copy_preferred: bool) -> bool {
                self.send_cmd(WorkerCmd::StartDrag {
                    paths,
                    copy_preferred,
                })
            }
        }

        #[derive(Clone)]
        struct WakeHandle {
            cmd_tx: std_mpsc::Sender<WorkerCmd>,
            wake_wr: std::sync::Arc<Mutex<OwnedFd>>,
        }

        impl WakeHandle {
            fn send(&self, cmd: WorkerCmd) {
                if self.cmd_tx.send(cmd).is_ok()
                    && let Ok(fd) = self.wake_wr.lock()
                {
                    let _ = rustix::io::write(&*fd, &[1u8]);
                }
            }
        }

        struct SeatEntry {
            seat: WlSeat,
            pointer: Option<WlPointer>,
            data_device: Option<WlDataDevice>,
            pointer_focus: Option<WlSurface>,
            left_pressed: bool,
            last_left_press: Option<LeftPressInfo>,
        }

        struct LeftPressInfo {
            serial: u32,
            surface: Option<WlSurface>,
        }

        struct DragIconResources {
            surface: WlSurface,
            buffer: WlBuffer,
            pool: WlShmPool,
            _memfd: File,
        }

        impl DragIconResources {
            fn destroy(self) {
                self.surface.destroy();
                self.buffer.destroy();
                self.pool.destroy();
            }
        }

        struct OutgoingDrag {
            source: WlDataSource,
            payloads: DragPayloads,
            icon: Option<DragIconResources>,
            drop_performed: bool,
            ended_emitted: bool,
        }

        struct OfferRecord {
            offer: WlDataOffer,
            mime_types: Vec<String>,
            selected_action: DndAction,
        }

        struct ActiveIncomingOffer {
            offer_id: ObjectId,
            x: f32,
            y: f32,
            accepted: bool,
            is_self_drag: bool,
        }

        struct WaylandDndState {
            compositor: Option<WlCompositor>,
            shm: Option<WlShm>,
            ddm: Option<WlDataDeviceManager>,
            origin_surface: Option<WlSurface>,
            seats: HashMap<ObjectId, SeatEntry>,
            last_active_seat: Option<ObjectId>,
            outgoing: HashMap<u64, OutgoingDrag>,
            next_source_id: u64,
            offers: HashMap<ObjectId, OfferRecord>,
            active_incoming: Option<ActiveIncomingOffer>,
            pending_finish_offers: HashMap<ObjectId, WlDataOffer>,
            wake_self: WakeHandle,
        }

        impl WaylandDndState {
            fn has_active_outgoing_drag(&self) -> bool {
                self.outgoing.values().any(|d| !d.drop_performed)
            }

            fn active_outgoing_paths(&self) -> Option<Vec<PathBuf>> {
                self.outgoing
                    .values()
                    .find(|d| !d.drop_performed)
                    .or_else(|| self.outgoing.values().next())
                    .map(|d| d.payloads.paths.clone())
            }

            fn ensure_data_device_for_seat(&mut self, seat_id: &ObjectId, qh: &QueueHandle<Self>) {
                let Some(ddm) = self.ddm.as_ref() else {
                    return;
                };
                if let Some(entry) = self.seats.get_mut(seat_id)
                    && entry.data_device.is_none()
                {
                    let dev = ddm.get_data_device(&entry.seat, qh, seat_id.clone());
                    entry.data_device = Some(dev);
                }
            }

            fn start_drag(
                &mut self,
                paths: Vec<PathBuf>,
                copy_preferred: bool,
                conn: &Connection,
                qh: &QueueHandle<Self>,
            ) {
                let Some(ddm) = self.ddm.clone() else {
                    emit_event(NativeDndEvent::DragEnded);
                    return;
                };

                // Find the seat that currently holds the active left-button press.
                let seat_id = self
                    .last_active_seat
                    .clone()
                    .filter(|id| {
                        self.seats
                            .get(id)
                            .is_some_and(|s| s.left_pressed && s.last_left_press.is_some())
                    })
                    .or_else(|| {
                        self.seats
                            .iter()
                            .find(|(_, s)| s.left_pressed && s.last_left_press.is_some())
                            .map(|(id, _)| id.clone())
                    });

                let Some(seat_id) = seat_id else {
                    emit_event(NativeDndEvent::DragEnded);
                    return;
                };

                self.ensure_data_device_for_seat(&seat_id, qh);

                let Some(seat_entry) = self.seats.get_mut(&seat_id) else {
                    emit_event(NativeDndEvent::DragEnded);
                    return;
                };

                let Some(data_device) = seat_entry.data_device.clone() else {
                    emit_event(NativeDndEvent::DragEnded);
                    return;
                };

                let Some(press) = seat_entry.last_left_press.as_ref() else {
                    emit_event(NativeDndEvent::DragEnded);
                    return;
                };

                let Some(origin) = press
                    .surface
                    .clone()
                    .or_else(|| self.origin_surface.clone())
                    .or_else(|| seat_entry.pointer_focus.clone())
                else {
                    emit_event(NativeDndEvent::DragEnded);
                    return;
                };

                let press_serial = press.serial;
                seat_entry.left_pressed = false;

                let source_id = self.next_source_id;
                self.next_source_id += 1;

                let source = ddm.create_data_source(qh, source_id);
                source.offer(MIME_URI_LIST.to_string());
                source.offer(MIME_GNOME_COPIED_FILES.to_string());
                if source.version() >= 3 {
                    let actions = if copy_preferred {
                        DndAction::Copy
                    } else {
                        DndAction::Copy | DndAction::Move
                    };
                    source.set_actions(actions);
                }

                let icon = self.create_drag_icon(paths.len(), qh);
                let icon_surface = icon.as_ref().map(|i| &i.surface);

                data_device.start_drag(Some(&source), &origin, icon_surface, press_serial);

                if let Some(ref ic) = icon {
                    if ic.surface.version() >= 3 {
                        ic.surface.set_buffer_scale(2);
                        ic.surface.attach(Some(&ic.buffer), 0, 0);
                        ic.surface
                            .damage(0, 0, DRAG_ICON_W as i32, DRAG_ICON_H as i32);
                    } else {
                        ic.surface.attach(Some(&ic.buffer), 0, 0);
                        ic.surface
                            .damage(0, 0, (DRAG_ICON_W * 2) as i32, (DRAG_ICON_H * 2) as i32);
                    }
                    ic.surface.commit();
                }

                let _ = conn.flush();

                let payloads = DragPayloads::from_paths(paths, copy_preferred);
                self.outgoing.insert(
                    source_id,
                    OutgoingDrag {
                        source,
                        payloads,
                        icon,
                        drop_performed: false,
                        ended_emitted: false,
                    },
                );
                emit_event(NativeDndEvent::DragStarted);
            }

            fn create_drag_icon(
                &self,
                item_count: usize,
                qh: &QueueHandle<Self>,
            ) -> Option<DragIconResources> {
                let compositor = self.compositor.as_ref()?;
                let shm = self.shm.as_ref()?;

                let px_w = DRAG_ICON_W * 2;
                let px_h = DRAG_ICON_H * 2;
                let stride = (px_w * 4) as i32;
                let pixels = render_drag_icon_argb8888(px_w, px_h, item_count);

                let memfd = memfd_create("quickfm-dnd-icon", MemfdFlags::CLOEXEC).ok()?;
                let mut file = File::from(memfd);
                file.write_all(&pixels).ok()?;
                file.flush().ok()?;

                let pool = shm.create_pool(file.as_fd(), pixels.len() as i32, qh, ());
                let buffer = pool.create_buffer(
                    0,
                    px_w as i32,
                    px_h as i32,
                    stride,
                    Format::Argb8888,
                    qh,
                    (),
                );
                let surface = compositor.create_surface(qh, ());

                Some(DragIconResources {
                    surface,
                    buffer,
                    pool,
                    _memfd: file,
                })
            }

            fn finish_outgoing(&mut self, source_id: u64) {
                if let Some(mut drag) = self.outgoing.remove(&source_id) {
                    if let Some(icon) = drag.icon.take() {
                        icon.destroy();
                    }
                    drag.source.destroy();
                    if !drag.ended_emitted {
                        emit_event(NativeDndEvent::DragEnded);
                    }
                }
            }
        }

        impl Dispatch<WlRegistry, GlobalListContents> for WaylandDndState {
            fn event(
                state: &mut Self,
                registry: &WlRegistry,
                event: RegistryEvent,
                _: &GlobalListContents,
                _: &Connection,
                qh: &QueueHandle<Self>,
            ) {
                if let RegistryEvent::Global {
                    name,
                    interface,
                    version,
                } = event
                    && interface == WlSeat::interface().name
                {
                    let seat = registry.bind::<WlSeat, _, _>(name, version.min(9), qh, ());
                    let seat_id = seat.id();
                    state.seats.insert(
                        seat_id.clone(),
                        SeatEntry {
                            seat,
                            pointer: None,
                            data_device: None,
                            pointer_focus: None,
                            left_pressed: false,
                            last_left_press: None,
                        },
                    );
                    state.ensure_data_device_for_seat(&seat_id, qh);
                }
            }
        }

        impl Dispatch<WlCompositor, ()> for WaylandDndState {
            fn event(
                _: &mut Self,
                _: &WlCompositor,
                _: CompositorEvent,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<WlShm, ()> for WaylandDndState {
            fn event(
                _: &mut Self,
                _: &WlShm,
                _: ShmEvent,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<WlShmPool, ()> for WaylandDndState {
            fn event(
                _: &mut Self,
                _: &WlShmPool,
                _: ShmPoolEvent,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<WlBuffer, ()> for WaylandDndState {
            fn event(
                _: &mut Self,
                _: &WlBuffer,
                _: BufferEvent,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<WlSurface, ()> for WaylandDndState {
            fn event(
                _: &mut Self,
                _: &WlSurface,
                _: SurfaceEvent,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<WlDataDeviceManager, ()> for WaylandDndState {
            fn event(
                _: &mut Self,
                _: &WlDataDeviceManager,
                _: DataDeviceManagerEvent,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<WlSeat, ()> for WaylandDndState {
            fn event(
                state: &mut Self,
                seat: &WlSeat,
                event: SeatEvent,
                _: &(),
                _: &Connection,
                qh: &QueueHandle<Self>,
            ) {
                if let SeatEvent::Capabilities { capabilities } = event {
                    let seat_id = seat.id();
                    let caps = match capabilities {
                        WEnum::Value(c) => c,
                        WEnum::Unknown(raw) => Capability::from_bits_truncate(raw),
                    };
                    if let Some(entry) = state.seats.get_mut(&seat_id) {
                        if caps.contains(Capability::Pointer) {
                            if entry.pointer.is_none() {
                                entry.pointer = Some(seat.get_pointer(qh, seat_id.clone()));
                            }
                        } else if let Some(ptr) = entry.pointer.take() {
                            if ptr.version() >= 3 {
                                ptr.release();
                            }
                            entry.pointer_focus = None;
                            entry.left_pressed = false;
                        }
                    }
                    state.ensure_data_device_for_seat(&seat_id, qh);
                }
            }
        }

        impl Dispatch<WlPointer, ObjectId> for WaylandDndState {
            fn event(
                state: &mut Self,
                _: &WlPointer,
                event: PointerEvent,
                seat_id: &ObjectId,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                let Some(entry) = state.seats.get_mut(seat_id) else {
                    return;
                };
                match event {
                    PointerEvent::Enter { surface, .. } => {
                        entry.pointer_focus = Some(surface);
                        state.last_active_seat = Some(seat_id.clone());
                    }
                    PointerEvent::Leave { .. } => {
                        entry.pointer_focus = None;
                    }
                    PointerEvent::Button {
                        serial,
                        button,
                        state: btn_state,
                        ..
                    } if button == BTN_LEFT => match btn_state {
                        WEnum::Value(ButtonState::Pressed) => {
                            entry.left_pressed = true;
                            entry.last_left_press = Some(LeftPressInfo {
                                serial,
                                surface: entry.pointer_focus.clone(),
                            });
                            state.last_active_seat = Some(seat_id.clone());
                        }
                        WEnum::Value(ButtonState::Released) => {
                            entry.left_pressed = false;
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
        }

        impl Dispatch<WlDataSource, u64> for WaylandDndState {
            fn event(
                state: &mut Self,
                _: &WlDataSource,
                event: DataSourceEvent,
                source_id: &u64,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    DataSourceEvent::Send { mime_type, fd } => {
                        let bytes = state
                            .outgoing
                            .get(source_id)
                            .and_then(|d| d.payloads.bytes_for_mime(&mime_type))
                            .map(|b| b.to_vec());
                        // Always write on a detached short-lived thread so slow readers or
                        // multi-thousand-file payloads never stall the Wayland dispatch loop.
                        let mut file = File::from(fd);
                        if let Some(payload) = bytes {
                            let _ = std::thread::Builder::new()
                                .name("quickfm-dnd-send".into())
                                .spawn(move || {
                                    let _ = file.write_all(&payload);
                                    let _ = file.flush();
                                });
                        }
                    }
                    DataSourceEvent::DndDropPerformed => {
                        if let Some(drag) = state.outgoing.get_mut(source_id) {
                            drag.drop_performed = true;
                            if !drag.ended_emitted {
                                drag.ended_emitted = true;
                                emit_event(NativeDndEvent::DragEnded);
                            }
                        }
                    }
                    DataSourceEvent::DndFinished | DataSourceEvent::Cancelled => {
                        state.finish_outgoing(*source_id);
                    }
                    _ => {}
                }
            }
        }

        impl Dispatch<WlDataOffer, ()> for WaylandDndState {
            fn event(
                state: &mut Self,
                offer: &WlDataOffer,
                event: DataOfferEvent,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                let id = offer.id();
                let Some(rec) = state.offers.get_mut(&id) else {
                    return;
                };
                match event {
                    DataOfferEvent::Offer { mime_type } => {
                        rec.mime_types.push(mime_type);
                    }
                    DataOfferEvent::Action { dnd_action } => {
                        rec.selected_action = match dnd_action {
                            WEnum::Value(a) => a,
                            WEnum::Unknown(raw) => DndAction::from_bits_truncate(raw),
                        };
                    }
                    _ => {}
                }
            }
        }

        impl Dispatch<WlDataDevice, ObjectId> for WaylandDndState {
            event_created_child!(WaylandDndState, WlDataDevice, [
                wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())
            ]);

            fn event(
                state: &mut Self,
                _: &WlDataDevice,
                event: DataDeviceEvent,
                _: &ObjectId,
                conn: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    DataDeviceEvent::DataOffer { id: offer } => {
                        let oid = offer.id();
                        state.offers.insert(
                            oid,
                            OfferRecord {
                                offer,
                                mime_types: Vec::new(),
                                selected_action: DndAction::Copy,
                            },
                        );
                    }
                    DataDeviceEvent::Enter {
                        serial,
                        surface,
                        x,
                        y,
                        id,
                    } => {
                        // Destroy any previous dangling incoming offer.
                        if let Some(prev) = state.active_incoming.take()
                            && let Some(rec) = state.offers.remove(&prev.offer_id)
                        {
                            rec.offer.destroy();
                        }

                        let Some(offer) = id else {
                            return;
                        };
                        let oid = offer.id();
                        let on_main_surface = state
                            .origin_surface
                            .as_ref()
                            .is_none_or(|orig| orig.id() == surface.id());
                        let is_self_drag = state.has_active_outgoing_drag();
                        let has_uri_list = state
                            .offers
                            .get(&oid)
                            .is_some_and(|r| r.mime_types.iter().any(|m| m == MIME_URI_LIST));

                        let accepted = on_main_surface && has_uri_list;
                        if accepted {
                            offer.accept(serial, Some(MIME_URI_LIST.to_string()));
                            if offer.version() >= 3 {
                                let preferred = if is_self_drag {
                                    DndAction::Move
                                } else {
                                    DndAction::Copy
                                };
                                offer.set_actions(DndAction::Copy | DndAction::Move, preferred);
                            }
                            emit_event(NativeDndEvent::DragEntered {
                                x: x as f32,
                                y: y as f32,
                            });
                        } else {
                            offer.accept(serial, None);
                            if offer.version() >= 3 {
                                offer.set_actions(DndAction::None, DndAction::None);
                            }
                        }

                        state.active_incoming = Some(ActiveIncomingOffer {
                            offer_id: oid,
                            x: x as f32,
                            y: y as f32,
                            accepted,
                            is_self_drag,
                        });
                        let _ = conn.flush();
                    }
                    DataDeviceEvent::Motion { x, y, .. } => {
                        if let Some(active) = state.active_incoming.as_mut() {
                            active.x = x as f32;
                            active.y = y as f32;
                            if active.accepted {
                                emit_event(NativeDndEvent::DragMoved {
                                    x: active.x,
                                    y: active.y,
                                });
                            }
                        }
                    }
                    DataDeviceEvent::Leave => {
                        if let Some(active) = state.active_incoming.take() {
                            if active.accepted {
                                emit_event(NativeDndEvent::DragLeft);
                            }
                            if let Some(rec) = state.offers.remove(&active.offer_id) {
                                rec.offer.destroy();
                            }
                        }
                    }
                    DataDeviceEvent::Drop => {
                        let Some(active) = state.active_incoming.take() else {
                            return;
                        };
                        let Some(rec) = state.offers.remove(&active.offer_id) else {
                            return;
                        };
                        if !active.accepted {
                            rec.offer.destroy();
                            return;
                        }

                        if active.is_self_drag
                            && let Some(paths) = state.active_outgoing_paths()
                        {
                            let copy = rec.selected_action == DndAction::Copy;
                            if rec.offer.version() >= 3 {
                                rec.offer.finish();
                            }
                            rec.offer.destroy();
                            let _ = conn.flush();
                            emit_event(NativeDndEvent::SelfDrop {
                                x: active.x,
                                y: active.y,
                                paths,
                                copy,
                            });
                            return;
                        }

                        // External drop (e.g., from Chrome/Nautilus/Dolphin into QuickFM on Wayland).
                        let Ok((read_fd, write_fd)) = pipe_with(PipeFlags::CLOEXEC) else {
                            rec.offer.destroy();
                            return;
                        };
                        rec.offer
                            .receive(MIME_URI_LIST.to_string(), write_fd.as_fd());
                        drop(write_fd);
                        let _ = conn.flush();

                        let offer_id = rec.offer.id();
                        state
                            .pending_finish_offers
                            .insert(offer_id.clone(), rec.offer);
                        let wake = state.wake_self.clone();
                        let drop_x = active.x;
                        let drop_y = active.y;

                        let _ = std::thread::Builder::new()
                            .name("quickfm-dnd-recv".into())
                            .spawn(move || {
                                let mut file = File::from(read_fd);
                                let mut buf = Vec::new();
                                let _ = file.read_to_end(&mut buf);
                                if let Ok(raw) = String::from_utf8(buf) {
                                    let paths = parse_uri_list(&raw);
                                    if !paths.is_empty() {
                                        emit_event(NativeDndEvent::ExternalDrop {
                                            x: drop_x,
                                            y: drop_y,
                                            paths,
                                        });
                                    }
                                }
                                wake.send(WorkerCmd::FinishExternalOffer(offer_id));
                            });
                    }
                    DataDeviceEvent::Selection { id: Some(offer) } => {
                        // Clipboard selections are owned by smithay-clipboard; destroy our
                        // duplicate offer proxy immediately so we never leak Wayland objects.
                        let oid = offer.id();
                        state.offers.remove(&oid);
                        offer.destroy();
                    }
                    _ => {}
                }
            }
        }

        pub fn spawn(display_ptr: usize, surface_ptr: usize) -> Option<WaylandDndHandle> {
            let (wake_rd, wake_wr) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).ok()?;
            let wake_wr_dup = rustix::io::fcntl_dupfd_cloexec(&wake_wr, 0).ok()?;
            let (cmd_tx, cmd_rx) = std_mpsc::channel();
            let wake_self = WakeHandle {
                cmd_tx: cmd_tx.clone(),
                wake_wr: std::sync::Arc::new(Mutex::new(wake_wr_dup)),
            };

            std::thread::Builder::new()
                .name("quickfm-wayland-dnd".into())
                .spawn(move || {
                    run_worker(display_ptr, surface_ptr, wake_rd, cmd_rx, wake_self);
                })
                .ok()?;

            Some(WaylandDndHandle {
                cmd_tx,
                wake_wr: Mutex::new(wake_wr),
            })
        }

        fn run_worker(
            display_ptr: usize,
            surface_ptr: usize,
            wake_rd: OwnedFd,
            cmd_rx: std_mpsc::Receiver<WorkerCmd>,
            wake_self: WakeHandle,
        ) {
            // SAFETY: `display_ptr` is the live `*mut wl_display` owned by winit for the
            // lifetime of the application window. `from_foreign_display` creates an isolated
            // guest `wl_event_queue` and never closes the display or destroys foreign proxies.
            let backend = unsafe { Backend::from_foreign_display(display_ptr as *mut _) };
            let conn = Connection::from_backend(backend);

            let Ok((globals, mut queue)) = registry_queue_init::<WaylandDndState>(&conn) else {
                return;
            };
            let qh = queue.handle();

            let compositor = globals.bind::<WlCompositor, _, _>(&qh, 1..=6, ()).ok();
            let shm = globals.bind::<WlShm, _, _>(&qh, 1..=1, ()).ok();
            let ddm = globals
                .bind::<WlDataDeviceManager, _, _>(&qh, 1..=3, ())
                .ok();
            if ddm.is_none() {
                return;
            }

            let origin_surface = foreign_surface_from_ptr(&conn, surface_ptr);

            let mut state = WaylandDndState {
                compositor,
                shm,
                ddm,
                origin_surface,
                seats: HashMap::new(),
                last_active_seat: None,
                outgoing: HashMap::new(),
                next_source_id: 1,
                offers: HashMap::new(),
                active_incoming: None,
                pending_finish_offers: HashMap::new(),
                wake_self,
            };

            // Bind all seats already present in the initial global list.
            let registry = globals.registry();
            globals.contents().with_list(|list| {
                for g in list {
                    if g.interface == WlSeat::interface().name {
                        let seat = registry.bind::<WlSeat, _, _>(g.name, g.version.min(9), &qh, ());
                        let seat_id = seat.id();
                        state.seats.insert(
                            seat_id.clone(),
                            SeatEntry {
                                seat,
                                pointer: None,
                                data_device: None,
                                pointer_focus: None,
                                left_pressed: false,
                                last_left_press: None,
                            },
                        );
                    }
                }
            });
            let seat_ids: Vec<ObjectId> = state.seats.keys().cloned().collect();
            for sid in seat_ids {
                state.ensure_data_device_for_seat(&sid, &qh);
            }

            // Roundtrip once so seat capabilities (`Capability::Pointer`) arrive immediately.
            if queue.roundtrip(&mut state).is_err() {
                return;
            }

            let mut drain_buf = [0u8; 64];
            loop {
                // 1. Dispatch any events already queued on our Wayland queue.
                if queue.dispatch_pending(&mut state).is_err() {
                    break;
                }

                // 2. Drain wakeup pipe and handle commands from the UI / receiver threads.
                loop {
                    match rustix::io::read(&wake_rd, &mut drain_buf) {
                        Ok(0) => break,
                        Ok(_) => continue,
                        Err(_) => break,
                    }
                }

                let mut disconnected = false;
                loop {
                    match cmd_rx.try_recv() {
                        Ok(WorkerCmd::UpdateSurface(ptr)) => {
                            state.origin_surface = foreign_surface_from_ptr(&conn, ptr);
                        }
                        Ok(WorkerCmd::StartDrag {
                            paths,
                            copy_preferred,
                        }) => {
                            // Make sure any just-received button press serial is dispatched first.
                            let _ = queue.dispatch_pending(&mut state);
                            state.start_drag(paths, copy_preferred, &conn, &qh);
                        }
                        Ok(WorkerCmd::FinishExternalOffer(oid)) => {
                            if let Some(offer) = state.pending_finish_offers.remove(&oid) {
                                if offer.version() >= 3 {
                                    offer.finish();
                                }
                                offer.destroy();
                            }
                        }
                        Err(std_mpsc::TryRecvError::Empty) => break,
                        Err(std_mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                if disconnected {
                    break;
                }

                // 3. Flush outgoing requests.
                match queue.flush() {
                    Ok(()) => {}
                    Err(WaylandError::Io(e))
                        if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                    Err(_) => break,
                }

                // 4. Prepare Wayland read guard safely (never holding it across unrelated blocking).
                let Some(guard) = queue.prepare_read() else {
                    // Pending events already waiting on our queue — dispatch immediately.
                    continue;
                };

                let wayland_readable = {
                    let conn_fd = guard.connection_fd();
                    let mut fds = [
                        PollFd::new(&conn_fd, PollFlags::IN),
                        PollFd::new(&wake_rd, PollFlags::IN),
                    ];
                    match poll(&mut fds, None) {
                        Ok(_) => fds[0]
                            .revents()
                            .intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR),
                        Err(_) => false,
                    }
                };

                if wayland_readable {
                    match guard.read() {
                        Ok(_) => {}
                        Err(WaylandError::Io(e))
                            if matches!(
                                e.kind(),
                                ErrorKind::WouldBlock | ErrorKind::Interrupted
                            ) => {}
                        Err(_) => break,
                    }
                } else {
                    // Cancel read guard immediately so winit's main thread is never blocked.
                    drop(guard);
                }
            }
        }

        fn foreign_surface_from_ptr(conn: &Connection, surface_ptr: usize) -> Option<WlSurface> {
            if surface_ptr == 0 {
                return None;
            }
            let ptr = surface_ptr as *mut c_void;
            // SAFETY: `surface_ptr` is a valid foreign `wl_surface` proxy owned by winit.
            let surf_id = unsafe { ObjectId::from_ptr(WlSurface::interface(), ptr.cast()) }.ok()?;
            WlSurface::from_id(conn, surf_id).ok()
        }

        const DRAG_ICON_W: usize = 44;
        const DRAG_ICON_H: usize = 48;

        /// Renders a crisp, premultiplied ARGB8888 file-drag badge (with a folded sheet icon
        /// and a multi-item stack/accent pill when dragging multiple files).
        pub(in crate::dnd) fn render_drag_icon_argb8888(
            w: usize,
            h: usize,
            item_count: usize,
        ) -> Vec<u8> {
            let mut buf = vec![0u8; w * h * 4];
            let wf = w as f32;
            let hf = h as f32;

            let mut blend_px = |x: usize, y: usize, r: u8, g: u8, b: u8, a: u8| {
                if x >= w || y >= h || a == 0 {
                    return;
                }
                let idx = (y * w + x) * 4;
                let sa = a as f32 / 255.0;
                let sr = (r as f32) * sa;
                let sg = (g as f32) * sa;
                let sb = (b as f32) * sa;

                let db = buf[idx] as f32;
                let dg = buf[idx + 1] as f32;
                let dr = buf[idx + 2] as f32;
                let da = buf[idx + 3] as f32 / 255.0;

                let out_a = sa + da * (1.0 - sa);
                let out_r = (sr + dr * (1.0 - sa)).min(255.0);
                let out_g = (sg + dg * (1.0 - sa)).min(255.0);
                let out_b = (sb + db * (1.0 - sa)).min(255.0);

                buf[idx] = out_b.round() as u8;
                buf[idx + 1] = out_g.round() as u8;
                buf[idx + 2] = out_r.round() as u8;
                buf[idx + 3] = (out_a * 255.0).min(255.0).round() as u8;
            };

            let fill_rounded_rect = |blend: &mut dyn FnMut(usize, usize, u8, u8, u8, u8),
                                     rx: f32,
                                     ry: f32,
                                     rw: f32,
                                     rh: f32,
                                     radius: f32,
                                     color: (u8, u8, u8, u8)| {
                let x0 = rx.floor().max(0.0) as usize;
                let y0 = ry.floor().max(0.0) as usize;
                let x1 = (rx + rw).ceil().min(wf) as usize;
                let y1 = (ry + rh).ceil().min(hf) as usize;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let px = x as f32 + 0.5;
                        let py = y as f32 + 0.5;
                        let cx = (px - (rx + rw * 0.5)).abs() - (rw * 0.5 - radius);
                        let cy = (py - (ry + rh * 0.5)).abs() - (rh * 0.5 - radius);
                        let dist = (cx.max(0.0).hypot(cy.max(0.0))) + cx.max(cy).min(0.0) - radius;
                        if dist < 0.75 {
                            let cov = (0.75 - dist).clamp(0.0, 1.0);
                            let a = (color.3 as f32 * cov).round() as u8;
                            blend(x, y, color.0, color.1, color.2, a);
                        }
                    }
                }
            };

            // Optional back sheet when dragging multiple items.
            if item_count > 1 {
                fill_rounded_rect(&mut blend_px, 16.0, 16.0, 56.0, 68.0, 10.0, (0, 0, 0, 48));
                fill_rounded_rect(
                    &mut blend_px,
                    14.0,
                    12.0,
                    56.0,
                    68.0,
                    10.0,
                    (226, 232, 240, 225),
                );
            }

            // Soft drop shadow + main document sheet.
            fill_rounded_rect(&mut blend_px, 8.0, 10.0, 56.0, 68.0, 10.0, (0, 0, 0, 64));
            fill_rounded_rect(
                &mut blend_px,
                6.0,
                6.0,
                56.0,
                68.0,
                10.0,
                (248, 250, 252, 240),
            );
            // Subtle accent top bar + document text lines.
            fill_rounded_rect(
                &mut blend_px,
                14.0,
                16.0,
                40.0,
                8.0,
                4.0,
                (59, 130, 246, 230),
            );
            fill_rounded_rect(
                &mut blend_px,
                14.0,
                32.0,
                36.0,
                5.0,
                2.5,
                (148, 163, 184, 210),
            );
            fill_rounded_rect(
                &mut blend_px,
                14.0,
                43.0,
                28.0,
                5.0,
                2.5,
                (148, 163, 184, 190),
            );
            fill_rounded_rect(
                &mut blend_px,
                14.0,
                54.0,
                32.0,
                5.0,
                2.5,
                (148, 163, 184, 175),
            );

            // Multi-item blue count dot badge in bottom-right corner.
            if item_count > 1 {
                fill_rounded_rect(
                    &mut blend_px,
                    48.0,
                    58.0,
                    32.0,
                    28.0,
                    14.0,
                    (37, 99, 235, 248),
                );
                draw_mini_count(&mut blend_px, 64, 72, item_count);
            }

            buf
        }

        fn draw_mini_count(
            blend: &mut dyn FnMut(usize, usize, u8, u8, u8, u8),
            cx: usize,
            cy: usize,
            count: usize,
        ) {
            let text = if count > 99 {
                "99+".to_string()
            } else {
                count.to_string()
            };
            let chars: Vec<char> = text.chars().collect();
            let scale = 2usize;
            let glyph_w = 3 * scale;
            let spacing = scale;
            let total_w = chars.len() * glyph_w + chars.len().saturating_sub(1) * spacing;
            let start_x = cx.saturating_sub(total_w / 2);
            let start_y = cy.saturating_sub((5 * scale) / 2);

            for (i, ch) in chars.iter().enumerate() {
                let bits = mini_glyph(*ch);
                let gx = start_x + i * (glyph_w + spacing);
                for (row, &mask) in bits.iter().enumerate() {
                    for col in 0..3 {
                        if (mask & (1 << (2 - col))) != 0 {
                            for dy in 0..scale {
                                for dx in 0..scale {
                                    blend(
                                        gx + col * scale + dx,
                                        start_y + row * scale + dy,
                                        255,
                                        255,
                                        255,
                                        255,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        fn mini_glyph(ch: char) -> [u8; 5] {
            match ch {
                '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
                '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
                '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
                '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
                '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
                '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
                '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
                '7' => [0b111, 0b001, 0b001, 0b010, 0b010],
                '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
                '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
                '+' => [0b000, 0b010, 0b111, 0b010, 0b000],
                _ => [0; 5],
            }
        }
    }

    mod x11_dnd {
        use super::super::*;
        use std::sync::mpsc as std_mpsc;
        use std::time::{Duration, Instant};
        use x11rb::CURRENT_TIME;
        use x11rb::connection::Connection;
        use x11rb::protocol::Event as XEvent;
        use x11rb::protocol::xproto::{
            Atom, AtomEnum, ClientMessageData, ClientMessageEvent, ConnectionExt, CreateWindowAux,
            EventMask, GrabMode, GrabStatus, PropMode, SelectionNotifyEvent, Window, WindowClass,
        };
        use x11rb::rust_connection::RustConnection;
        use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

        const XDND_VERSION: u32 = 5;

        enum X11Cmd {
            UpdateWindow {
                display_ptr: usize,
                window_id: u32,
                scale: f32,
            },
            StartDrag {
                paths: Vec<PathBuf>,
                copy_preferred: bool,
            },
        }

        pub struct X11DndHandle {
            tx: std_mpsc::Sender<X11Cmd>,
        }

        impl X11DndHandle {
            pub fn update_window(&self, display_ptr: usize, window_id: u32, scale: f32) {
                let _ = self.tx.send(X11Cmd::UpdateWindow {
                    display_ptr,
                    window_id,
                    scale,
                });
            }

            pub fn start_drag(&self, paths: Vec<PathBuf>, copy_preferred: bool) -> bool {
                self.tx
                    .send(X11Cmd::StartDrag {
                        paths,
                        copy_preferred,
                    })
                    .is_ok()
            }
        }

        struct XdndAtoms {
            xdnd_selection: Atom,
            xdnd_aware: Atom,
            xdnd_proxy: Atom,
            xdnd_enter: Atom,
            xdnd_position: Atom,
            xdnd_status: Atom,
            xdnd_leave: Atom,
            xdnd_drop: Atom,
            xdnd_finished: Atom,
            xdnd_type_list: Atom,
            xdnd_action_copy: Atom,
            text_uri_list: Atom,
            gnome_copied_files: Atom,
            targets: Atom,
        }

        impl XdndAtoms {
            fn intern(conn: &RustConnection) -> Option<Self> {
                let intern_one = |name: &[u8]| -> Option<Atom> {
                    conn.intern_atom(false, name)
                        .ok()?
                        .reply()
                        .ok()
                        .map(|r| r.atom)
                };
                Some(Self {
                    xdnd_selection: intern_one(b"XdndSelection")?,
                    xdnd_aware: intern_one(b"XdndAware")?,
                    xdnd_proxy: intern_one(b"XdndProxy")?,
                    xdnd_enter: intern_one(b"XdndEnter")?,
                    xdnd_position: intern_one(b"XdndPosition")?,
                    xdnd_status: intern_one(b"XdndStatus")?,
                    xdnd_leave: intern_one(b"XdndLeave")?,
                    xdnd_drop: intern_one(b"XdndDrop")?,
                    xdnd_finished: intern_one(b"XdndFinished")?,
                    xdnd_type_list: intern_one(b"XdndTypeList")?,
                    xdnd_action_copy: intern_one(b"XdndActionCopy")?,
                    text_uri_list: intern_one(MIME_URI_LIST.as_bytes())?,
                    gnome_copied_files: intern_one(MIME_GNOME_COPIED_FILES.as_bytes())?,
                    targets: intern_one(b"TARGETS")?,
                })
            }
        }

        pub fn spawn(display_ptr: usize, window_id: u32, scale: f32) -> Option<X11DndHandle> {
            let (tx, rx) = std_mpsc::channel();
            std::thread::Builder::new()
                .name("quickfm-x11-dnd".into())
                .spawn(move || {
                    run_worker(display_ptr, window_id, scale, rx);
                })
                .ok()?;
            Some(X11DndHandle { tx })
        }

        fn ungrab_winit_xlib_pointer(display_ptr: usize) {
            if display_ptr == 0 {
                return;
            }
            if let Ok(xlib) = x11_dl::xlib::Xlib::open() {
                unsafe {
                    let disp = display_ptr as *mut x11_dl::xlib::Display;
                    (xlib.XUngrabPointer)(disp, x11_dl::xlib::CurrentTime);
                    (xlib.XFlush)(disp);
                }
            }
        }

        fn run_worker(
            mut display_ptr: usize,
            mut quickfm_win: u32,
            mut scale: f32,
            rx: std_mpsc::Receiver<X11Cmd>,
        ) {
            let Ok((conn, screen_num)) = RustConnection::connect(None) else {
                return;
            };
            let root = conn.setup().roots[screen_num].root;
            let Some(atoms) = XdndAtoms::intern(&conn) else {
                return;
            };
            let Ok(dnd_win) = conn.generate_id() else {
                return;
            };
            if conn
                .create_window(
                    0,
                    dnd_win,
                    root,
                    -10,
                    -10,
                    1,
                    1,
                    0,
                    WindowClass::INPUT_ONLY,
                    0,
                    &CreateWindowAux::new()
                        .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
                )
                .is_err()
            {
                return;
            }
            let _ = conn.flush();

            while let Ok(cmd) = rx.recv() {
                match cmd {
                    X11Cmd::UpdateWindow {
                        display_ptr: dp,
                        window_id,
                        scale: sc,
                    } => {
                        display_ptr = dp;
                        quickfm_win = window_id;
                        scale = sc.max(0.5);
                    }
                    X11Cmd::StartDrag {
                        paths,
                        copy_preferred,
                    } => {
                        run_xdnd_drag(
                            &conn,
                            root,
                            dnd_win,
                            &atoms,
                            display_ptr,
                            quickfm_win,
                            scale,
                            paths,
                            copy_preferred,
                        );
                    }
                }
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn run_xdnd_drag(
            conn: &RustConnection,
            root: Window,
            dnd_win: Window,
            atoms: &XdndAtoms,
            winit_display_ptr: usize,
            quickfm_win: Window,
            scale: f32,
            paths: Vec<PathBuf>,
            copy_preferred: bool,
        ) {
            let payloads = DragPayloads::from_paths(paths.clone(), copy_preferred);

            // Publish XdndTypeList and claim XdndSelection ownership.
            let _ = conn.change_property32(
                PropMode::REPLACE,
                dnd_win,
                atoms.xdnd_type_list,
                AtomEnum::ATOM,
                &[atoms.text_uri_list, atoms.gnome_copied_files],
            );
            let _ = conn.set_selection_owner(dnd_win, atoms.xdnd_selection, CURRENT_TIME);

            // Release winit's implicit button grab on the X11 server so our dedicated
            // XDND connection can cleanly grab pointer motion + button release.
            ungrab_winit_xlib_pointer(winit_display_ptr);

            let grab = conn
                .grab_pointer(
                    false,
                    dnd_win,
                    EventMask::POINTER_MOTION | EventMask::BUTTON_RELEASE,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    x11rb::NONE,
                    x11rb::NONE,
                    CURRENT_TIME,
                )
                .ok()
                .and_then(|c| c.reply().ok());

            if grab.map(|g| g.status) != Some(GrabStatus::SUCCESS) {
                emit_event(NativeDndEvent::DragEnded);
                return;
            }

            let _ = conn.flush();
            emit_event(NativeDndEvent::DragStarted);

            let mut current_target: Option<(Window, Window, u32)> = None; // (target, proxy, version)
            let mut target_accepts = false;
            let mut over_self = false;
            let mut self_pos = (0.0f32, 0.0f32);
            let preferred_action = atoms.xdnd_action_copy;

            let mut dropped_external = false;
            let mut drop_done = false;

            while !drop_done {
                let Ok(ev) = conn.wait_for_event() else {
                    break;
                };
                match ev {
                    XEvent::MotionNotify(m) => {
                        let rx = m.root_x;
                        let ry = m.root_y;

                        let found = find_xdnd_target(conn, root, atoms, rx, ry);
                        let is_self = found.is_some_and(|(t, _, _)| t == quickfm_win);

                        if is_self {
                            if let Some((prev_t, prev_p, _)) = current_target.take() {
                                send_xdnd_leave(conn, atoms, dnd_win, prev_t, prev_p);
                                target_accepts = false;
                            }
                            if let Some(tr) = conn
                                .translate_coordinates(root, quickfm_win, rx, ry)
                                .ok()
                                .and_then(|c| c.reply().ok())
                            {
                                let lx = (tr.dst_x as f32) / scale;
                                let ly = (tr.dst_y as f32) / scale;
                                self_pos = (lx, ly);
                                if !over_self {
                                    over_self = true;
                                    emit_event(NativeDndEvent::DragEntered { x: lx, y: ly });
                                } else {
                                    emit_event(NativeDndEvent::DragMoved { x: lx, y: ly });
                                }
                            }
                        } else {
                            if over_self {
                                over_self = false;
                                emit_event(NativeDndEvent::DragLeft);
                            }

                            let changed =
                                current_target.map(|(t, _, _)| t) != found.map(|(t, _, _)| t);
                            if changed {
                                if let Some((prev_t, prev_p, _)) = current_target.take() {
                                    send_xdnd_leave(conn, atoms, dnd_win, prev_t, prev_p);
                                }
                                target_accepts = false;
                                if let Some((t, p, ver)) = found {
                                    send_xdnd_enter(conn, atoms, dnd_win, t, p, ver);
                                    current_target = Some((t, p, ver));
                                }
                            }

                            if let Some((t, p, _)) = current_target {
                                send_xdnd_position(
                                    conn,
                                    atoms,
                                    dnd_win,
                                    t,
                                    p,
                                    rx,
                                    ry,
                                    m.time,
                                    preferred_action,
                                );
                            }
                        }
                        let _ = conn.flush();
                    }
                    XEvent::ClientMessage(cm) => {
                        if cm.type_ == atoms.xdnd_status {
                            let d = cm.data.as_data32();
                            if current_target.is_some_and(|(t, _, _)| t == d[0]) {
                                target_accepts = (d[1] & 1) != 0;
                            }
                        }
                    }
                    XEvent::SelectionRequest(req) => {
                        handle_selection_request(conn, atoms, &payloads, req);
                    }
                    XEvent::ButtonRelease(br) => {
                        let _ = conn.ungrab_pointer(CURRENT_TIME);
                        let _ = conn.flush();

                        if over_self {
                            emit_event(NativeDndEvent::SelfDrop {
                                x: self_pos.0,
                                y: self_pos.1,
                                paths: paths.clone(),
                                copy: copy_preferred,
                            });
                            drop_done = true;
                        } else if let Some((t, p, _)) = current_target.take() {
                            if target_accepts {
                                send_xdnd_drop(conn, atoms, dnd_win, t, p, br.time);
                                let _ = conn.flush();
                                dropped_external = true;
                            } else {
                                send_xdnd_leave(conn, atoms, dnd_win, t, p);
                                let _ = conn.flush();
                            }
                            drop_done = true;
                        } else {
                            drop_done = true;
                        }
                    }
                    XEvent::SelectionClear(_) => {
                        let _ = conn.ungrab_pointer(CURRENT_TIME);
                        let _ = conn.flush();
                        drop_done = true;
                    }
                    _ => {}
                }
            }

            // Serve SelectionRequest events from the external drop target (e.g., Chrome)
            // until XdndFinished arrives or a short timeout expires.
            if dropped_external {
                let deadline = Instant::now() + Duration::from_secs(3);
                while Instant::now() < deadline {
                    match conn.poll_for_event() {
                        Ok(Some(XEvent::SelectionRequest(req))) => {
                            handle_selection_request(conn, atoms, &payloads, req);
                        }
                        Ok(Some(XEvent::ClientMessage(cm))) if cm.type_ == atoms.xdnd_finished => {
                            break;
                        }
                        Ok(Some(XEvent::SelectionClear(_))) => break,
                        Ok(Some(_)) => {}
                        Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                        Err(_) => break,
                    }
                }
            }

            emit_event(NativeDndEvent::DragEnded);
        }

        fn handle_selection_request(
            conn: &RustConnection,
            atoms: &XdndAtoms,
            payloads: &DragPayloads,
            req: x11rb::protocol::xproto::SelectionRequestEvent,
        ) {
            let prop = if req.property == x11rb::NONE {
                req.target
            } else {
                req.property
            };
            let mut reply_prop = x11rb::NONE;

            if req.target == atoms.targets {
                let supported = [atoms.targets, atoms.text_uri_list, atoms.gnome_copied_files];
                if conn
                    .change_property32(
                        PropMode::REPLACE,
                        req.requestor,
                        prop,
                        AtomEnum::ATOM,
                        &supported,
                    )
                    .is_ok()
                {
                    reply_prop = prop;
                }
            } else if req.target == atoms.text_uri_list {
                if conn
                    .change_property8(
                        PropMode::REPLACE,
                        req.requestor,
                        prop,
                        atoms.text_uri_list,
                        &payloads.uri_list,
                    )
                    .is_ok()
                {
                    reply_prop = prop;
                }
            } else if req.target == atoms.gnome_copied_files
                && conn
                    .change_property8(
                        PropMode::REPLACE,
                        req.requestor,
                        prop,
                        atoms.gnome_copied_files,
                        &payloads.gnome_copied_files,
                    )
                    .is_ok()
            {
                reply_prop = prop;
            }

            let notify = SelectionNotifyEvent {
                response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: req.time,
                requestor: req.requestor,
                selection: req.selection,
                target: req.target,
                property: reply_prop,
            };
            let _ = conn.send_event(false, req.requestor, EventMask::NO_EVENT, notify);
            let _ = conn.flush();
        }

        fn read_u32_prop(conn: &RustConnection, win: Window, prop: Atom) -> Option<u32> {
            let reply = conn
                .get_property(false, win, prop, AtomEnum::ANY, 0, 1)
                .ok()?
                .reply()
                .ok()?;
            reply.value32()?.next()
        }

        /// Walks down from `root` at `(root_x, root_y)` to find the target window
        /// advertising `XdndAware`, resolving `XdndProxy` if set.
        fn find_xdnd_target(
            conn: &RustConnection,
            root: Window,
            atoms: &XdndAtoms,
            root_x: i16,
            root_y: i16,
        ) -> Option<(Window, Window, u32)> {
            let mut cur = root;
            let mut best: Option<(Window, Window, u32)> = None;

            for _ in 0..32 {
                let tr = conn
                    .translate_coordinates(root, cur, root_x, root_y)
                    .ok()?
                    .reply()
                    .ok()?;
                let child = tr.child;
                if child == x11rb::NONE {
                    break;
                }
                cur = child;

                // Check XdndProxy first per XDND spec.
                if let Some(proxy) = read_u32_prop(conn, cur, atoms.xdnd_proxy)
                    && proxy != x11rb::NONE
                    && read_u32_prop(conn, proxy, atoms.xdnd_proxy) == Some(proxy)
                    && let Some(ver) = read_u32_prop(conn, proxy, atoms.xdnd_aware)
                    && ver > 0
                {
                    best = Some((cur, proxy, ver.min(XDND_VERSION)));
                    break;
                }

                if let Some(ver) = read_u32_prop(conn, cur, atoms.xdnd_aware)
                    && ver > 0
                {
                    best = Some((cur, cur, ver.min(XDND_VERSION)));
                    break;
                }
            }
            best
        }

        fn send_client_msg(
            conn: &RustConnection,
            send_to: Window,
            target_win: Window,
            msg_type: Atom,
            data: [u32; 5],
        ) {
            let ev = ClientMessageEvent {
                response_type: x11rb::protocol::xproto::CLIENT_MESSAGE_EVENT,
                format: 32,
                sequence: 0,
                window: target_win,
                type_: msg_type,
                data: ClientMessageData::from(data),
            };
            let _ = conn.send_event(false, send_to, EventMask::NO_EVENT, ev);
        }

        fn send_xdnd_enter(
            conn: &RustConnection,
            atoms: &XdndAtoms,
            source: Window,
            target: Window,
            proxy: Window,
            version: u32,
        ) {
            let flags = version << 24; // <= 3 MIME types fit inline without XdndTypeList flag.
            send_client_msg(
                conn,
                proxy,
                target,
                atoms.xdnd_enter,
                [
                    source,
                    flags,
                    atoms.text_uri_list,
                    atoms.gnome_copied_files,
                    0,
                ],
            );
        }

        #[allow(clippy::too_many_arguments)]
        fn send_xdnd_position(
            conn: &RustConnection,
            atoms: &XdndAtoms,
            source: Window,
            target: Window,
            proxy: Window,
            root_x: i16,
            root_y: i16,
            time: u32,
            action: Atom,
        ) {
            let xy = ((root_x as u16 as u32) << 16) | (root_y as u16 as u32);
            send_client_msg(
                conn,
                proxy,
                target,
                atoms.xdnd_position,
                [source, 0, xy, time, action],
            );
        }

        fn send_xdnd_leave(
            conn: &RustConnection,
            atoms: &XdndAtoms,
            source: Window,
            target: Window,
            proxy: Window,
        ) {
            send_client_msg(conn, proxy, target, atoms.xdnd_leave, [source, 0, 0, 0, 0]);
        }

        fn send_xdnd_drop(
            conn: &RustConnection,
            atoms: &XdndAtoms,
            source: Window,
            target: Window,
            proxy: Window,
            time: u32,
        ) {
            send_client_msg(
                conn,
                proxy,
                target,
                atoms.xdnd_drop,
                [source, 0, time, 0, 0],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_rfc2483_uri_list_and_gnome_payloads() {
        let paths = vec![
            PathBuf::from("/tmp/hello world.png"),
            PathBuf::from("/home/user/report #1.pdf"),
        ];
        let payloads = DragPayloads::from_paths(paths, false);

        let uri_list = std::str::from_utf8(payloads.bytes_for_mime(MIME_URI_LIST).unwrap())
            .expect("utf8 uri list");
        assert_eq!(
            uri_list,
            "file:///tmp/hello%20world.png\r\nfile:///home/user/report%20%231.pdf\r\n"
        );

        let gnome = std::str::from_utf8(payloads.bytes_for_mime(MIME_GNOME_COPIED_FILES).unwrap())
            .expect("utf8 gnome payload");
        assert_eq!(
            gnome,
            "copy\nfile:///tmp/hello%20world.png\nfile:///home/user/report%20%231.pdf"
        );

        assert!(payloads.bytes_for_mime("text/plain").is_none());
    }

    #[test]
    fn filters_out_virtual_uris_from_local_file_drag() {
        assert!(paths_are_local_files(&[PathBuf::from("/tmp/a.txt")]));
        assert!(!paths_are_local_files(&[]));
        assert!(!paths_are_local_files(&[PathBuf::from("trash:///item")]));
        assert!(!paths_are_local_files(&[PathBuf::from("sftp://host/file")]));
        assert!(!paths_are_local_files(&[PathBuf::from(
            "relative/path.txt"
        )]));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn drag_icon_produces_valid_premultiplied_argb8888() {
        for count in [1usize, 3, 120] {
            let pixels = linux::wayland_dnd::render_drag_icon_argb8888(88, 96, count);
            assert_eq!(pixels.len(), 88 * 96 * 4);
            let mut non_zero = 0usize;
            for px in pixels.as_chunks::<4>().0 {
                let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
                assert!(
                    b <= a && g <= a && r <= a,
                    "pixel not premultiplied: {px:?}"
                );
                if a > 0 {
                    non_zero += 1;
                }
            }
            assert!(non_zero > 500, "icon should render visible pixels");
        }
    }
}
