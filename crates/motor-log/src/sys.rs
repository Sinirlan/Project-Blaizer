//! The computer for the log's header (#637), also for the benchmark report (#559 phase 2). Only what helps with a bug:
//! OS, kernel, CPU model and cores, RAM. Never the host name, the users or the network.

use sysinfo::{CpuRefreshKind, System};

pub fn sysinfo_lines() -> Vec<String> {
    let os = System::long_os_version().or_else(|_| System::name()).unwrap_or_else(|_| std::env::consts::OS.into());
    let kernel = System::kernel_long_version().or_else(|_| System::kernel_version()).unwrap_or_else(|_| "?".into());
    let mut lines = vec![format!("os: {os} ({}, {})", std::env::consts::OS, System::cpu_arch()), format!("kernel: {kernel}")];
    let Ok(mut s) = System::new() else {
        lines.push("cpu, memory: not readable".into());
        return lines;
    };
    s.refresh_cpu_list(CpuRefreshKind::nothing());
    s.refresh_memory();
    let brand = s.cpus().first().map(|c| c.brand().trim().to_string()).filter(|b| !b.is_empty()).unwrap_or_else(|| "?".into());
    let physical = System::physical_core_count().map_or("?".into(), |n| n.to_string());
    lines.push(format!("cpu: {brand}, {physical} cores, {} threads", s.cpus().len()));
    lines.push(format!("memory: {:.1} GiB", s.total_memory() as f64 / (1u64 << 30) as f64));
    lines
}

/// `SystemTime` as `YYYY-MM-DD HH:MM:SS UTC` (the civil-from-days conversion, so the log needs no date crate).
pub fn utc(t: std::time::SystemTime) -> String {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // H. Hinnant, "chrono-Compatible Low-Level Date Algorithms", civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC", rem / 3600, rem / 60 % 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn utc_dates() {
        assert_eq!(utc(UNIX_EPOCH), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc(UNIX_EPOCH + Duration::from_secs(951_782_400)), "2000-02-29 00:00:00 UTC");
        assert_eq!(utc(UNIX_EPOCH + Duration::from_secs(1_795_418_136)), "2026-11-23 07:15:36 UTC");
    }

    #[test]
    fn lines_name_no_host() {
        let l = sysinfo_lines();
        assert!(l.len() >= 2 && l[0].starts_with("os: "));
        if let Ok(h) = System::host_name() {
            assert!(h.len() < 2 || l.iter().all(|x| !x.contains(&h)), "{l:?}");
        }
    }
}
