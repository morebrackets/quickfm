use iced::alignment::{Horizontal, Vertical};
use iced::widget::{container, image, stack, svg, text};
use iced::{Element, Length};
use quickfm_core::{AccessLevel, FileEntry};
use quickfm_linux::{IconResolver, MimeDatabase, ResolvedIcon};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

const MAX_THUMBNAILS_IN_RAM: usize = 256;

const NO_ACCESS_CHARM_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">
  <circle cx="12" cy="12" r="10.5" fill="#d93025" stroke="#ffffff" stroke-width="2.2"/>
  <line x1="7.4" y1="7.4" x2="16.6" y2="16.6" stroke="#ffffff" stroke-width="2.8" stroke-linecap="round"/>
  <line x1="16.6" y1="7.4" x2="7.4" y2="16.6" stroke="#ffffff" stroke-width="2.8" stroke-linecap="round"/>
</svg>"##;

const READ_ONLY_CHARM_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">
  <circle cx="12" cy="12" r="10.5" fill="#d98200" stroke="#ffffff" stroke-width="2.2"/>
  <path d="M8.6 11.2V9.2a3.4 3.4 0 0 1 6.8 0v2" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round"/>
  <rect x="7.2" y="11" width="9.6" height="7.2" rx="1.6" fill="#ffffff"/>
</svg>"##;

const SYMLINK_CHARM_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">
  <circle cx="12" cy="12" r="10.5" fill="#2563eb" stroke="#ffffff" stroke-width="2.2"/>
  <path d="M9 15l6-6M10 9h5v5" fill="none" stroke="#ffffff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

const BROKEN_SYMLINK_CHARM_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">
  <circle cx="12" cy="12" r="10.5" fill="#dc2626" stroke="#ffffff" stroke-width="2.2"/>
  <path d="M8 16l3-3m2-2l3-3M11 8h5v5" fill="none" stroke="#ffffff" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##;

const NETWORK_FOLDER_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">
  <path d="M2.5 6.5A2 2 0 0 1 4.5 4.5h4.3l1.9 2h8.8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2z" fill="#8e7cf6"/>
  <path d="M2.5 8.5h19v9a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2z" fill="#a292ff"/>
  <path d="M8.8 14.8a2.2 2.2 0 0 1 .4-4.3 2.9 2.9 0 0 1 5.6.3 2 2 0 0 1 .4 4z" fill="none" stroke="#31246e" stroke-width="1.4" stroke-linejoin="round"/>
  <line x1="12" y1="14.8" x2="12" y2="17.2" stroke="#31246e" stroke-width="1.4"/>
  <line x1="9" y1="17.2" x2="15" y2="17.2" stroke="#31246e" stroke-width="1.4" stroke-linecap="round"/>
</svg>"##;

/// Renders a crisp purple network-share folder icon for NFS/SMB/SSHFS mounts.
pub fn render_network_folder_icon<'a, Message: 'a>(size_px: f32) -> Element<'a, Message> {
    static HANDLE: OnceLock<svg::Handle> = OnceLock::new();
    let handle = HANDLE
        .get_or_init(|| svg::Handle::from_memory(NETWORK_FOLDER_SVG))
        .clone();
    svg::Svg::new(handle)
        .width(Length::Fixed(size_px))
        .height(Length::Fixed(size_px))
        .into()
}

fn access_charm_handle(access: AccessLevel) -> Option<svg::Handle> {
    static NO_ACCESS: OnceLock<svg::Handle> = OnceLock::new();
    static READ_ONLY: OnceLock<svg::Handle> = OnceLock::new();
    match access {
        AccessLevel::Full => None,
        AccessLevel::NoAccess => Some(
            NO_ACCESS
                .get_or_init(|| svg::Handle::from_memory(NO_ACCESS_CHARM_SVG))
                .clone(),
        ),
        AccessLevel::ReadOnly => Some(
            READ_ONLY
                .get_or_init(|| svg::Handle::from_memory(READ_ONLY_CHARM_SVG))
                .clone(),
        ),
    }
}

fn symlink_charm_handle(broken: bool) -> svg::Handle {
    static SYMLINK: OnceLock<svg::Handle> = OnceLock::new();
    static BROKEN: OnceLock<svg::Handle> = OnceLock::new();
    if broken {
        BROKEN
            .get_or_init(|| svg::Handle::from_memory(BROKEN_SYMLINK_CHARM_SVG))
            .clone()
    } else {
        SYMLINK
            .get_or_init(|| svg::Handle::from_memory(SYMLINK_CHARM_SVG))
            .clone()
    }
}

#[derive(Debug, Clone)]
pub enum CachedIcon {
    Svg(svg::Handle),
    Raster(image::Handle),
}

#[derive(Debug, Clone, Default)]
struct DualSizeIcon {
    small_24: Option<Option<CachedIcon>>,
    large_48: Option<Option<CachedIcon>>,
}

/// Manages system Freedesktop icons, fast MIME lookup caches, and bounded in-memory thumbnails.
pub struct AssetCache {
    mime_db: MimeDatabase,
    resolver: IconResolver,
    /// Maps lowercased extension (or special filename when extensionless) -> MIME string.
    ext_mime_cache: HashMap<String, String>,
    /// Keyed by MIME string so rendering lookups take `&str` with zero heap allocation.
    icon_handles: HashMap<String, DualSizeIcon>,
    thumbnails: HashMap<PathBuf, image::Handle>,
    thumbnail_order: Vec<PathBuf>,
    pub thumbnails_in_flight: HashSet<PathBuf>,
    pub thumbnails_failed: HashSet<PathBuf>,
}

impl Default for AssetCache {
    fn default() -> Self {
        Self::new()
    }
}

impl AssetCache {
    pub fn new() -> Self {
        Self {
            mime_db: MimeDatabase::new(),
            resolver: IconResolver::new(),
            ext_mime_cache: HashMap::new(),
            icon_handles: HashMap::new(),
            thumbnails: HashMap::new(),
            thumbnail_order: Vec::new(),
            thumbnails_in_flight: HashSet::new(),
            thumbnails_failed: HashSet::new(),
        }
    }

    pub fn guess_mime(&self, entry: &FileEntry) -> String {
        if let Some(m) = &entry.mime_type {
            return m.clone();
        }
        if entry.is_directory() {
            return "inode/directory".to_string();
        }
        if let Some(ext) = entry.path.extension().and_then(|e| e.to_str()) {
            let key = ext.to_ascii_lowercase();
            if let Some(cached) = self.ext_mime_cache.get(&key) {
                return cached.clone();
            }
        }
        self.mime_db.guess_mime(&entry.path, false)
    }

    /// Cached MIME lookup that avoids repeated XDG glob scans for files sharing an extension.
    pub fn guess_mime_cached(&mut self, entry: &FileEntry) -> String {
        if let Some(m) = &entry.mime_type {
            return m.clone();
        }
        if entry.is_directory() {
            return "inode/directory".to_string();
        }
        if let Some(ext) = entry.path.extension().and_then(|e| e.to_str()) {
            let key = ext.to_ascii_lowercase();
            if let Some(cached) = self.ext_mime_cache.get(&key) {
                return cached.clone();
            }
            let mime = self.mime_db.guess_mime(&entry.path, false);
            if self.ext_mime_cache.len() >= 1024 {
                self.ext_mime_cache.clear();
            }
            self.ext_mime_cache.insert(key, mime.clone());
            return mime;
        }
        self.mime_db.guess_mime(&entry.path, false)
    }

    pub fn ensure_icon_for_mime(&mut self, mime: &str, is_dir: bool, size: u16) {
        let bucket_large = size >= 40;
        let already = self.icon_handles.get(mime).is_some_and(|slot| {
            if bucket_large {
                slot.large_48.is_some()
            } else {
                slot.small_24.is_some()
            }
        });
        if already {
            return;
        }
        if self.icon_handles.len() >= 384 {
            self.icon_handles.clear();
        }
        let candidates = self.mime_db.icon_candidates(mime, is_dir);
        let req_size = if bucket_large { 48 } else { 24 };
        let resolved = self
            .resolver
            .resolve_any(&candidates, req_size)
            .map(|r| match r {
                ResolvedIcon::Svg(p) => CachedIcon::Svg(svg::Handle::from_path(p)),
                ResolvedIcon::Raster(p) => CachedIcon::Raster(image::Handle::from_path(p)),
            });
        let slot = self.icon_handles.entry(mime.to_string()).or_default();
        if bucket_large {
            slot.large_48 = Some(resolved);
        } else {
            slot.small_24 = Some(resolved);
        }
    }

    pub fn icon_for_mime(&self, mime: &str, size: u16) -> Option<&CachedIcon> {
        let slot = self.icon_handles.get(mime)?;
        if size >= 40 {
            slot.large_48.as_ref().and_then(|opt| opt.as_ref())
        } else {
            slot.small_24.as_ref().and_then(|opt| opt.as_ref())
        }
    }

    pub fn icon_for_entry(&self, entry: &FileEntry, size: u16) -> Option<&CachedIcon> {
        if entry.is_directory() {
            return self.icon_for_mime("inode/directory", size);
        }
        if let Some(m) = &entry.mime_type {
            return self.icon_for_mime(m, size);
        }
        if let Some(ext) = entry.path.extension().and_then(|e| e.to_str()) {
            let key = ext.to_ascii_lowercase();
            if let Some(mime) = self.ext_mime_cache.get(&key) {
                return self.icon_for_mime(mime, size);
            }
        }
        let mime = self.mime_db.guess_mime(&entry.path, false);
        self.icon_for_mime(&mime, size)
    }

    pub fn thumbnail_for(&self, path: &std::path::Path) -> Option<&image::Handle> {
        self.thumbnails.get(path)
    }

    pub fn insert_thumbnail(&mut self, path: PathBuf, png_bytes: Vec<u8>) {
        self.thumbnails_in_flight.remove(&path);
        if self.thumbnails.len() >= MAX_THUMBNAILS_IN_RAM
            && let Some(oldest) = self.thumbnail_order.first().cloned()
        {
            self.thumbnail_order.remove(0);
            self.thumbnails.remove(&oldest);
        }
        self.thumbnail_order.push(path.clone());
        self.thumbnails
            .insert(path, image::Handle::from_bytes(png_bytes));
    }

    pub fn mark_thumbnail_failed(&mut self, path: PathBuf) {
        self.thumbnails_in_flight.remove(&path);
        if self.thumbnails_failed.len() > 2048 {
            self.thumbnails_failed.clear();
        }
        self.thumbnails_failed.insert(path);
    }

    pub fn needs_thumbnail(&self, path: &std::path::Path) -> bool {
        !self.thumbnails.contains_key(path)
            && !self.thumbnails_in_flight.contains(path)
            && !self.thumbnails_failed.contains(path)
    }
}

/// Overlays symlink and/or permission charms in the corners of an icon or thumbnail
/// without adding extra widget wrappers for normal non-symlink writable files.
pub fn with_entry_charms<'a, Message: 'a>(
    base: Element<'a, Message>,
    access: AccessLevel,
    is_symlink: bool,
    broken_symlink: bool,
    box_px: f32,
) -> Element<'a, Message> {
    let access_handle = access_charm_handle(access);
    if !is_symlink && access_handle.is_none() {
        return base;
    }

    let charm_px = (box_px * 0.52).clamp(10.0, 20.0);
    let mut layers = stack![base]
        .width(Length::Fixed(box_px))
        .height(Length::Fixed(box_px));

    if is_symlink {
        let sym_badge = container(
            svg::Svg::new(symlink_charm_handle(broken_symlink))
                .width(Length::Fixed(charm_px))
                .height(Length::Fixed(charm_px)),
        )
        .width(Length::Fixed(box_px))
        .height(Length::Fixed(box_px))
        .align_x(Horizontal::Left)
        .align_y(Vertical::Bottom);
        layers = layers.push(sym_badge);
    }

    if let Some(handle) = access_handle {
        let badge = container(
            svg::Svg::new(handle)
                .width(Length::Fixed(charm_px))
                .height(Length::Fixed(charm_px)),
        )
        .width(Length::Fixed(box_px))
        .height(Length::Fixed(box_px))
        .align_x(Horizontal::Right)
        .align_y(Vertical::Bottom);
        layers = layers.push(badge);
    }

    layers.into()
}

/// Renders either a resolved Freedesktop SVG/PNG icon or a crisp text badge fallback,
/// overlaid with symlink/permission charms and optional dimming for hidden entries.
/// Uses pre-cached `mime` when available so `view()` performs zero MIME glob matching.
pub fn render_entry_icon_dimmed<'a, Message: 'a>(
    assets: &'a AssetCache,
    entry: &'a FileEntry,
    cached_mime: Option<&str>,
    size_px: f32,
    dimmed: bool,
) -> Element<'a, Message> {
    let bucket = if size_px >= 40.0 { 48 } else { 24 };
    let icon = match cached_mime {
        Some(m) => assets.icon_for_mime(m, bucket),
        None => assets.icon_for_entry(entry, bucket),
    };
    let opacity = if dimmed { 0.56_f32 } else { 1.0_f32 };

    let base: Element<'a, Message> = if let Some(icon) = icon {
        match icon {
            CachedIcon::Svg(handle) => svg::Svg::new(handle.clone())
                .width(Length::Fixed(size_px))
                .height(Length::Fixed(size_px))
                .opacity(opacity)
                .into(),
            CachedIcon::Raster(handle) => image::Image::new(handle.clone())
                .width(Length::Fixed(size_px))
                .height(Length::Fixed(size_px))
                .opacity(opacity)
                .into(),
        }
    } else {
        let badge = if entry.is_directory() {
            if entry.is_symlink { "[D@]" } else { "[D]" }
        } else if entry.is_symlink {
            "[L]"
        } else {
            "[F]"
        };

        text(badge)
            .size((size_px * 0.65).clamp(11.0, 22.0))
            .width(Length::Fixed(size_px.max(26.0)))
            .into()
    };

    let broken = entry.is_symlink
        && entry.symlink_target.is_some()
        && !entry.is_dir_target
        && entry.kind == quickfm_core::EntryKind::Symlink
        && entry.size == 0
        && entry.mode.is_none();

    with_entry_charms(base, entry.access, entry.is_symlink, broken, size_px)
}

pub fn render_entry_icon<'a, Message: 'a>(
    assets: &'a AssetCache,
    entry: &'a FileEntry,
    cached_mime: Option<&str>,
    size_px: f32,
) -> Element<'a, Message> {
    render_entry_icon_dimmed(assets, entry, cached_mime, size_px, false)
}
