use quickfm_core::{SortSpec, list_directory_sync, sort_entries};
use std::fs::File;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn read_vm_rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

fn main() {
    let count: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(100_000);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root: PathBuf = std::env::temp_dir().join(format!("quickfm-bench-{count}-{nanos}"));
    std::fs::create_dir_all(&root).unwrap();

    let t_setup = Instant::now();
    for i in 0..count {
        let p = root.join(format!("file_{i:06}.txt"));
        let _ = File::create(p).unwrap();
    }
    println!(
        "Fixture: created {count} files in {:.1} ms",
        t_setup.elapsed().as_secs_f64() * 1000.0
    );

    // Warm pass + measured pass (simulates warm filesystem cache per master-plan budget)
    let _ = list_directory_sync(&root, true).unwrap();

    let t_scan = Instant::now();
    let mut listing = list_directory_sync(&root, true).unwrap();
    let scan_ms = t_scan.elapsed().as_secs_f64() * 1000.0;

    let t_sort = Instant::now();
    sort_entries(&mut listing.entries, SortSpec::default());
    let sort_ms = t_sort.elapsed().as_secs_f64() * 1000.0;

    let total_ms = scan_ms + sort_ms;
    let rss_mb = read_vm_rss_kb().map(|kb| kb as f64 / 1024.0).unwrap_or(0.0);

    println!("Entries loaded: {}", listing.entries.len());
    println!("Scan time:      {scan_ms:.2} ms");
    println!("Natural sort:   {sort_ms:.2} ms");
    println!("Total (scan+sort): {total_ms:.2} ms (budget: < 150 ms)");
    println!("Process VmRSS:  {rss_mb:.2} MB");

    let _ = std::fs::remove_dir_all(&root);
}
