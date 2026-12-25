use std::path::{Path, PathBuf};

/// Represents a mounted or mountable block or network volume discovered via UDisks2,
/// `/etc/fstab`, and `/proc/mounts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeDevice {
    pub object_path: String,
    pub drive_path: Option<String>,
    pub label: String,
    pub device: String,
    pub mount_point: Option<PathBuf>,
    /// Configured mount point from `/etc/fstab` (used to mount unmounted network/user shares).
    pub fstab_target: Option<PathBuf>,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub removable: bool,
    pub ejectable: bool,
    pub is_network: bool,
}

impl VolumeDevice {
    pub fn used_fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        let used = self.total_bytes.saturating_sub(self.available_bytes);
        (used as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
    }
}

/// Returns `(total_bytes, available_bytes)` for a mounted filesystem path using `statvfs`.
pub fn filesystem_space(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        let stat = rustix::fs::statvfs(path).ok()?;
        let frag = stat.f_frsize;
        let total = stat.f_blocks.saturating_mul(frag);
        let avail = stat.f_bavail.saturating_mul(frag);
        Some((total, avail))
    }

    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Discovers storage & network volumes via `/etc/fstab`, `/proc/mounts`, and UDisks2 over
/// the system D-Bus, falling back cleanly to `/proc/mounts` when UDisks2 is unavailable.
pub async fn list_volumes() -> Vec<VolumeDevice> {
    let mut combined = list_network_and_fstab_volumes_sync();
    let mut seen_mounts: std::collections::HashSet<PathBuf> = combined
        .iter()
        .filter_map(|v| v.mount_point.clone().or_else(|| v.fstab_target.clone()))
        .collect();

    #[cfg(target_os = "linux")]
    let local_vols = match list_udisks2_volumes().await {
        Ok(vols) if !vols.is_empty() => vols,
        _ => fallback_mounted_volumes(),
    };
    #[cfg(not(target_os = "linux"))]
    let local_vols = fallback_mounted_volumes();

    for vol in local_vols {
        if let Some(ref mp) = vol.mount_point
            && !seen_mounts.insert(mp.clone())
        {
            continue;
        }
        combined.push(vol);
    }

    combined
}

/// Synchronously discovers configured & active network/fstab shares (NFS, CIFS/SMB, SSHFS,
/// WebDAV, `x-gvfs-show`) from `/etc/fstab` and `/proc/mounts`.
pub fn list_network_and_fstab_volumes_sync() -> Vec<VolumeDevice> {
    #[cfg(target_os = "linux")]
    {
        let fstab = std::fs::read_to_string("/etc/fstab").unwrap_or_default();
        let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
        discover_network_and_fstab_volumes(&fstab, &mounts)
    }

    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

fn is_network_fs_type(fs_type: &str) -> bool {
    matches!(
        fs_type.to_ascii_lowercase().as_str(),
        "nfs"
            | "nfs4"
            | "cifs"
            | "smb3"
            | "smbfs"
            | "sshfs"
            | "fuse.sshfs"
            | "davfs"
            | "fuse.davfs"
            | "fuse.rclone"
            | "glusterfs"
            | "ceph"
            | "9p"
    )
}

fn unescape_mount_field(raw: &str) -> String {
    raw.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

fn extract_gvfs_name(options: &str) -> Option<String> {
    for opt in options.split(',') {
        if let Some(val) = opt.strip_prefix("x-gvfs-name=") {
            let decoded = val.replace("%20", " ");
            if !decoded.trim().is_empty() {
                return Some(decoded);
            }
        }
    }
    None
}

fn has_hide_option(options: &str) -> bool {
    options
        .split(',')
        .any(|o| o == "x-gvfs-hide" || o == "x-gdu.hide")
}

/// Parses `/etc/fstab` and `/proc/mounts` to discover both mounted and unmounted user network
/// shares (matching Freedesktop / GIO sidebar behavior for NFS, CIFS/SMB, SSHFS, and `x-gvfs-show`).
pub fn discover_network_and_fstab_volumes(
    fstab_text: &str,
    proc_mounts_text: &str,
) -> Vec<VolumeDevice> {
    use std::collections::HashMap;

    let mut by_mount: HashMap<PathBuf, VolumeDevice> = HashMap::new();
    let mut order: Vec<PathBuf> = Vec::new();

    // 1. Parse /etc/fstab first so configured user shares (including unmounted ones like hp3nfs)
    // preserve their natural fstab ordering and any x-gvfs-name labels.
    for raw_line in fstab_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(spec), Some(raw_mp), Some(fs_type)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let options = parts.next().unwrap_or("");
        if has_hide_option(options) {
            continue;
        }
        let is_net = is_network_fs_type(fs_type);
        let explicit_show = options.split(',').any(|o| o == "x-gvfs-show");
        if !is_net && !explicit_show {
            continue;
        }

        let mp = PathBuf::from(unescape_mount_field(raw_mp));
        let label = extract_gvfs_name(options).unwrap_or_else(|| {
            mp.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| spec.to_string())
        });

        if !by_mount.contains_key(&mp) {
            order.push(mp.clone());
        }
        by_mount.insert(
            mp.clone(),
            VolumeDevice {
                object_path: String::new(),
                drive_path: None,
                label,
                device: spec.to_string(),
                mount_point: None,
                fstab_target: Some(mp),
                total_bytes: 0,
                available_bytes: 0,
                removable: false,
                ejectable: false,
                is_network: is_net,
            },
        );
    }

    // 2. Overlay active mounts from /proc/mounts (marks fstab entries as mounted AND discovers
    // active network/NFS sub-mounts such as NFSv4 referrals like /home/ninja/hp1nfs/www).
    for raw_line in proc_mounts_text.lines() {
        let mut parts = raw_line.split_whitespace();
        let (Some(spec), Some(raw_mp), Some(fs_type)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let options = parts.next().unwrap_or("");
        if has_hide_option(options) || !is_network_fs_type(fs_type) {
            continue;
        }

        let mp = PathBuf::from(unescape_mount_field(raw_mp));
        if let Some(existing) = by_mount.get_mut(&mp) {
            existing.mount_point = Some(mp);
            existing.is_network = true;
        } else {
            let label = mp
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| spec.to_string());
            order.push(mp.clone());
            by_mount.insert(
                mp.clone(),
                VolumeDevice {
                    object_path: String::new(),
                    drive_path: None,
                    label,
                    device: spec.to_string(),
                    mount_point: Some(mp.clone()),
                    fstab_target: Some(mp),
                    total_bytes: 0,
                    available_bytes: 0,
                    removable: false,
                    ejectable: false,
                    is_network: true,
                },
            );
        }
    }

    order
        .into_iter()
        .filter_map(|mp| by_mount.remove(&mp))
        .collect()
}

fn fallback_mounted_volumes() -> Vec<VolumeDevice> {
    quickfm_core::mounted_volumes()
        .into_iter()
        .map(|p| {
            let (total, avail) = filesystem_space(&p.path).unwrap_or((0, 0));
            VolumeDevice {
                object_path: String::new(),
                drive_path: None,
                label: p.name,
                device: String::new(),
                mount_point: Some(p.path),
                fstab_target: None,
                total_bytes: total,
                available_bytes: avail,
                removable: false,
                ejectable: false,
                is_network: false,
            }
        })
        .collect()
}

#[cfg(target_os = "linux")]
async fn list_udisks2_volumes() -> Result<Vec<VolumeDevice>, String> {
    let client = udisks2::Client::new().await.map_err(|e| e.to_string())?;
    let managed = client
        .object_manager()
        .get_managed_objects()
        .await
        .map_err(|e| e.to_string())?;

    let mut volumes = Vec::new();
    for obj_path in managed.keys() {
        let obj = client
            .object(obj_path.clone())
            .expect("infallible object path");
        let Ok(fs_proxy) = obj.filesystem().await else {
            continue;
        };
        let Ok(block_proxy) = obj.block().await else {
            continue;
        };

        if block_proxy.hint_ignore().await.unwrap_or(false) {
            continue;
        }

        let raw_dev = block_proxy.device().await.unwrap_or_default();
        let dev_str =
            String::from_utf8_lossy(raw_dev.split(|&b| b == 0).next().unwrap_or(&raw_dev))
                .into_owned();
        let id_type = block_proxy.id_type().await.unwrap_or_default();

        let mount_points = fs_proxy.mount_points().await.unwrap_or_default();
        let mount_point: Option<PathBuf> = mount_points.first().and_then(|raw| {
            let trimmed = raw.split(|&b| b == 0).next().unwrap_or(raw);
            let s = String::from_utf8_lossy(trimmed).into_owned();
            (!s.is_empty()).then(|| PathBuf::from(s))
        });

        if should_ignore_volume(&dev_str, &id_type, mount_point.as_deref()) {
            continue;
        }

        let drive_obj_path = block_proxy.drive().await.ok();
        let (removable, ejectable, drive_path) = if let Some(dp) = drive_obj_path {
            let dp_str = dp.as_str().to_string();
            if dp_str != "/"
                && let Ok(drive_obj) = client.object(dp)
                && let Ok(drive) = drive_obj.drive().await
            {
                (
                    drive.removable().await.unwrap_or(false),
                    drive.ejectable().await.unwrap_or(false),
                    Some(dp_str),
                )
            } else {
                (false, false, None)
            }
        } else {
            (false, false, None)
        };

        let id_label = block_proxy.id_label().await.unwrap_or_default();
        let label = if !id_label.trim().is_empty() {
            id_label
        } else if let Some(ref mp) = mount_point {
            mp.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| dev_str.clone())
        } else {
            dev_str.rsplit('/').next().unwrap_or("Volume").to_string()
        };

        let block_size = block_proxy.size().await.unwrap_or(0);
        let (total_bytes, available_bytes) = mount_point
            .as_deref()
            .and_then(filesystem_space)
            .unwrap_or((block_size, 0));

        volumes.push(VolumeDevice {
            object_path: obj_path.as_str().to_string(),
            drive_path,
            label,
            device: dev_str,
            mount_point,
            fstab_target: None,
            total_bytes,
            available_bytes,
            removable,
            ejectable,
            is_network: false,
        });
    }

    volumes.sort_by_key(|v| v.label.to_lowercase());
    Ok(volumes)
}

/// Mounts a UDisks2 filesystem object (by D-Bus object path) or an `/etc/fstab` target path
/// (e.g. an NFS/SMB share with `user` mount permission), returning the mounted path.
pub async fn mount_volume(target: String) -> Result<PathBuf, String> {
    #[cfg(target_os = "linux")]
    {
        if target.starts_with("/org/freedesktop/UDisks2/") {
            let client = udisks2::Client::new().await.map_err(|e| e.to_string())?;
            let obj = client.object(target).map_err(|e| e.to_string())?;
            let fs = obj.filesystem().await.map_err(|e| e.to_string())?;
            let mp = fs
                .mount(udisks2::standard_options(false))
                .await
                .map_err(|e| e.to_string())?;
            return Ok(PathBuf::from(mp));
        }

        let output = tokio::process::Command::new("mount")
            .arg(&target)
            .output()
            .await
            .map_err(|e| format!("Failed to invoke mount: {e}"))?;
        if output.status.success() {
            return Ok(PathBuf::from(target));
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("Could not mount {target}")
        } else {
            stderr
        })
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = target;
        Err("Volume mounting is only available on Linux".into())
    }
}

/// Unmounts a UDisks2 filesystem object (by D-Bus object path) or an active mount path (e.g. NFS).
pub async fn unmount_volume(target: String) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if target.starts_with("/org/freedesktop/UDisks2/") {
            let client = udisks2::Client::new().await.map_err(|e| e.to_string())?;
            let obj = client.object(target).map_err(|e| e.to_string())?;
            let fs = obj.filesystem().await.map_err(|e| e.to_string())?;
            return fs
                .unmount(udisks2::standard_options(false))
                .await
                .map_err(|e| e.to_string());
        }

        let output = tokio::process::Command::new("umount")
            .arg(&target)
            .output()
            .await
            .map_err(|e| format!("Failed to invoke umount: {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        // Fallback to `gio mount -u` for user GVfs/autofs mounts when `umount` needs privileges.
        if let Ok(gio_out) = tokio::process::Command::new("gio")
            .args(["mount", "-u", &target])
            .output()
            .await
            && gio_out.status.success()
        {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("Could not unmount {target}")
        } else {
            stderr
        })
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = target;
        Err("Volume unmounting is only available on Linux".into())
    }
}

/// Safely unmounts and ejects a removable UDisks2 drive.
pub async fn eject_drive(fs_object_path: String, drive_object_path: String) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let client = udisks2::Client::new().await.map_err(|e| e.to_string())?;
        if let Ok(fs_obj) = client.object(fs_object_path)
            && let Ok(fs) = fs_obj.filesystem().await
        {
            let _ = fs.unmount(udisks2::standard_options(false)).await;
        }
        let drive_obj = client
            .object(drive_object_path)
            .map_err(|e| e.to_string())?;
        let drive = drive_obj.drive().await.map_err(|e| e.to_string())?;
        drive
            .eject(udisks2::standard_options(false))
            .await
            .map_err(|e| e.to_string())
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = (fs_object_path, drive_object_path);
        Err("UDisks2 eject is only available on Linux".into())
    }
}

/// Returns true if a block device / mount point represents virtual, Snap, or OS-internal
/// storage that should not clutter the user-facing sidebar Devices list.
pub fn should_ignore_volume(device: &str, fs_type: &str, mount_point: Option<&Path>) -> bool {
    if device.starts_with("/dev/loop")
        || device.starts_with("/dev/zram")
        || device.starts_with("/dev/ram")
    {
        return true;
    }

    if matches!(
        fs_type.to_ascii_lowercase().as_str(),
        "squashfs" | "swap" | "linux_raid_member" | "lvm2_member"
    ) {
        return true;
    }

    if let Some(mp) = mount_point {
        let s = mp.to_string_lossy();
        if s == "/"
            || s == "/home"
            || s == "/boot"
            || s.starts_with("/boot/")
            || s == "/efi"
            || s.starts_with("/efi/")
            || s == "/snap"
            || s.starts_with("/snap/")
            || s == "/var"
            || s.starts_with("/var/")
            || s == "/sys"
            || s.starts_with("/sys/")
            || s == "/proc"
            || s.starts_with("/proc/")
            || s == "/dev"
            || s.starts_with("/dev/")
            || s == "/tmp"
            || s == "/usr"
            || s.starts_with("/usr/")
            || s == "/etc"
            || s.starts_with("/run/snapd")
            || s.starts_with("/run/credentials")
        {
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_filesystem_space_for_temp_dir() {
        let tmp = std::env::temp_dir();
        if let Some((total, avail)) = filesystem_space(&tmp) {
            assert!(total > 0);
            assert!(avail <= total);
        }
    }

    #[test]
    fn filters_snap_loops_and_system_mounts_while_keeping_real_drives() {
        assert!(should_ignore_volume(
            "/dev/loop12",
            "squashfs",
            Some(Path::new("/snap/core24/2307"))
        ));
        assert!(should_ignore_volume(
            "/dev/loop0",
            "ext4",
            Some(Path::new("/mnt/loop"))
        ));
        assert!(should_ignore_volume(
            "/dev/nvme1n1p3",
            "ext4",
            Some(Path::new("/home"))
        ));
        assert!(should_ignore_volume(
            "/dev/nvme1n1p2",
            "vfat",
            Some(Path::new("/boot/efi"))
        ));
        assert!(!should_ignore_volume(
            "/dev/sda1",
            "ext4",
            Some(Path::new("/4tb"))
        ));
        assert!(!should_ignore_volume(
            "/dev/nvme0n1p4",
            "ext4",
            Some(Path::new("/100gb"))
        ));
        assert!(!should_ignore_volume(
            "/dev/sda2",
            "ntfs3",
            Some(Path::new("/run/media/ninja/NTFS-share"))
        ));
    }

    #[test]
    fn discovers_mounted_and_unmounted_nfs_shares_from_fstab_and_proc_mounts() {
        let fstab = "\
10.7.0.1:/ /home/ninja/hp1nfs nfs4 defaults,_netdev,user,noauto,x-systemd.automount 0 0
10.10.8.100:/ /home/ninja/hp3nfs nfs4 defaults,_netdev,user,noauto 0 0
10.88.0.1:/ /home/ninja/web2027nfs nfs4 defaults,_netdev,user,noauto 0 0
";
        let proc_mounts = "\
systemd-1 /home/ninja/hp1nfs autofs rw,relatime 0 0
10.7.0.1:/ /home/ninja/hp1nfs nfs4 rw,relatime 0 0
10.88.0.1:/ /home/ninja/web2027nfs nfs4 rw,relatime 0 0
10.7.0.1:/www /home/ninja/hp1nfs/www nfs4 rw,relatime 0 0
";
        let vols = discover_network_and_fstab_volumes(fstab, proc_mounts);
        let labels: Vec<&str> = vols.iter().map(|v| v.label.as_str()).collect();
        assert_eq!(labels, vec!["hp1nfs", "hp3nfs", "web2027nfs", "www"]);
        assert!(vols[0].mount_point.is_some()); // hp1nfs mounted
        assert!(vols[1].mount_point.is_none()); // hp3nfs unmounted
        assert_eq!(
            vols[1].fstab_target.as_deref(),
            Some(Path::new("/home/ninja/hp3nfs"))
        );
        assert!(vols[2].mount_point.is_some()); // web2027nfs mounted
        assert!(vols[3].mount_point.is_some()); // www submount
    }
}
