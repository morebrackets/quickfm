use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    Home,
    Desktop,
    Documents,
    Downloads,
    Music,
    Pictures,
    Videos,
    Root,
    Volume,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
    pub kind: PlaceKind,
}

/// Standard user directories shown in the sidebar.
pub fn default_places() -> Vec<Place> {
    let mut places = Vec::new();

    if let Some(home) = dirs::home_dir() {
        places.push(Place {
            name: "Home".to_string(),
            path: home,
            kind: PlaceKind::Home,
        });
    }

    let candidates = [
        ("Desktop", dirs::desktop_dir(), PlaceKind::Desktop),
        ("Documents", dirs::document_dir(), PlaceKind::Documents),
        ("Downloads", dirs::download_dir(), PlaceKind::Downloads),
        ("Music", dirs::audio_dir(), PlaceKind::Music),
        ("Pictures", dirs::picture_dir(), PlaceKind::Pictures),
        ("Videos", dirs::video_dir(), PlaceKind::Videos),
    ];

    for (name, maybe_path, kind) in candidates {
        if let Some(path) = maybe_path
            && path.is_dir()
        {
            places.push(Place {
                name: name.to_string(),
                path,
                kind,
            });
        }
    }

    #[cfg(unix)]
    places.push(Place {
        name: "Filesystem".to_string(),
        path: PathBuf::from("/"),
        kind: PlaceKind::Root,
    });

    places
}

/// Returns mounted user-accessible volumes on Linux, or an empty list on other platforms for now.
pub fn mounted_volumes() -> Vec<Place> {
    #[cfg(target_os = "linux")]
    {
        match std::fs::read_to_string("/proc/mounts") {
            Ok(content) => parse_proc_mounts(&content),
            Err(_) => Vec::new(),
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// Parses Linux `/proc/mounts` lines into user-facing mounted volumes.
pub fn parse_proc_mounts(content: &str) -> Vec<Place> {
    const IGNORED_FS: &[&str] = &[
        "proc",
        "sysfs",
        "tmpfs",
        "devtmpfs",
        "devpts",
        "cgroup",
        "cgroup2",
        "pstore",
        "securityfs",
        "debugfs",
        "tracefs",
        "configfs",
        "fusectl",
        "mqueue",
        "hugetlbfs",
        "autofs",
        "efivarfs",
        "bpf",
        "overlay",
        "squashfs",
        "nsfs",
        "ramfs",
        "rpc_pipefs",
        "fuse.portal",
        "fuse.gvfsd-fuse",
    ];

    let mut volumes = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let (Some(device), Some(raw_mount), Some(fs_type)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };

        if IGNORED_FS.contains(&fs_type) {
            continue;
        }

        let mount = unescape_mount_path(raw_mount);
        if mount == "/"
            || mount.starts_with("/boot")
            || mount.starts_with("/snap")
            || mount.starts_with("/sys")
            || mount.starts_with("/proc")
            || mount.starts_with("/dev")
            || mount.starts_with("/var/lib")
        {
            continue;
        }

        let is_user_mount = mount.starts_with("/media/")
            || mount.starts_with("/run/media/")
            || mount.starts_with("/mnt/")
            || device.starts_with("/dev/");

        if !is_user_mount || !seen.insert(mount.clone()) {
            continue;
        }

        let path = PathBuf::from(&mount);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| mount.clone());

        volumes.push(Place {
            name,
            path,
            kind: PlaceKind::Volume,
        });
    }

    volumes
}

fn unescape_mount_path(raw: &str) -> String {
    raw.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_user_mounts_and_ignores_pseudo_fs() {
        let sample = "\
sysfs /sys sysfs rw,nosuid,nodev,noexec,relatime 0 0
/dev/nvme0n1p2 / ext4 rw,relatime 0 0
/dev/nvme0n1p1 /boot/efi vfat rw 0 0
/dev/sda1 /media/ninja/Backup\\040Drive exfat rw 0 0
/dev/sdb1 /mnt/data ext4 rw 0 0
/dev/loop0 /snap/core/123 squashfs ro 0 0
";

        let volumes = parse_proc_mounts(sample);
        assert_eq!(volumes.len(), 2);
        assert_eq!(volumes[0].name, "Backup Drive");
        assert_eq!(volumes[0].path, PathBuf::from("/media/ninja/Backup Drive"));
        assert_eq!(volumes[1].name, "data");
        assert_eq!(volumes[1].path, PathBuf::from("/mnt/data"));
    }
}
