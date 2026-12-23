use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Current Unix time in whole seconds - the unit the fixer stamps snapshots,
/// ignore entries and corrupt-file suffixes with.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Write `bytes` to `path` through a temp file in the same folder, then rename
/// it over the target - the shape every JSON/INI store in this app uses.
///
/// The temp name is unique per write (leading dot, then the target name, the
/// process id and a process-wide counter). A fixed temp name lets two writers
/// of the same file share one path: they truncate each other's temp file, the
/// first rename publishes a mix of both payloads, and the other rename fails
/// with "not found", so a save reports failure while the file is corrupt. The
/// temp file is removed when the write or the rename fails.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = unique_temp_path(path);

    let written = fs::File::create(&temp)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()));

    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }

    #[cfg(windows)]
    {
        // On Windows (NTFS), `MoveFileExW(MOVEFILE_REPLACE_EXISTING)` transiently
        // fails with ERROR_ACCESS_DENIED (5) or ERROR_SHARING_VIOLATION (32) when
        // another thread or process has the target open for reading or is
        // renaming over it concurrently. Retry briefly before giving up, while
        // failing immediately on a genuine read-only target attribute.
        let readonly_target = fs::metadata(path)
            .map(|meta| meta.permissions().readonly())
            .unwrap_or(false);
        let mut last_error = None;
        for attempt in 0..24u32 {
            match fs::rename(&temp, path) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    let transient = !readonly_target
                        && matches!(error.raw_os_error(), Some(5) | Some(32));
                    if !transient || attempt == 23 {
                        last_error = Some(error);
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(
                        u64::from((attempt + 1).min(8)),
                    ));
                }
            }
        }
        let _ = fs::remove_file(&temp);
        return Err(last_error.unwrap_or_else(|| std::io::Error::other("rename failed")));
    }

    #[cfg(not(windows))]
    {
        if let Err(error) = fs::rename(&temp, path) {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }

        Ok(())
    }
}

/// A sibling of `path` no other writer can be using: `.<name>.<pid>-<seq>.tmp`.
/// The leading dot keeps it out of `*.json`/`*.ini` listing globs.
fn unique_temp_path(path: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);

    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| String::from("file"));
    let sequence = SEQ.fetch_add(1, Ordering::Relaxed);

    path.with_file_name(format!(".{name}.{}-{sequence}.tmp", std::process::id()))
}

/// Current UTC time as RFC 3339 (`2026-11-03T10:20:30Z`).
pub fn iso_utc_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);

    iso_from_unix(seconds)
}

/// Format Unix seconds as UTC without pulling in a date-time crate. The date
/// math is Howard Hinnant's `civil_from_days` algorithm, which is exact for the
/// whole range of `i64` days we can realistically store.
pub fn iso_from_unix(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);

    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;

    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;

    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;

    if month <= 2 {
        year += 1;
    }

    (year, month, day)
}

/// Inverse of [`iso_from_unix`]: parse an RFC 3339 UTC timestamp such as
/// `2026-11-03T10:20:30Z` (with optional fractional seconds) into Unix seconds.
pub fn parse_iso_utc(raw: &str) -> Option<u64> {
    let trimmed = raw.trim().strip_suffix('Z').or_else(|| raw.trim().strip_suffix('z'))?;
    let (date_part, time_part) = trimmed.split_once('T').or_else(|| trimmed.split_once('t'))?;
    let mut date_iter = date_part.split('-');
    let year: i64 = date_iter.next()?.parse().ok()?;
    let month: u32 = date_iter.next()?.parse().ok()?;
    let day: u32 = date_iter.next()?.parse().ok()?;
    if date_iter.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    let time_no_frac = time_part.split('.').next().unwrap_or(time_part);
    let mut time_iter = time_no_frac.split(':');
    let hour: u64 = time_iter.next()?.parse().ok()?;
    let minute: u64 = time_iter.next()?.parse().ok()?;
    let second: u64 = time_iter.next()?.parse().ok()?;
    if time_iter.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let days = days_from_civil(year, month, day);
    if days < 0 {
        return None;
    }
    Some((days as u64) * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = (year - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_utc_instants() {
        assert_eq!(iso_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_from_unix(1_700_000_000), "2023-11-14T22:13:20Z");
        // Leap day.
        assert_eq!(iso_from_unix(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn parses_known_utc_instants() {
        assert_eq!(parse_iso_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_utc("2023-11-14T22:13:20Z"), Some(1_700_000_000));
        assert_eq!(parse_iso_utc("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(
            parse_iso_utc("2024-02-29T00:00:00.500Z"),
            Some(1_709_164_800)
        );
        assert_eq!(parse_iso_utc("not-a-date"), None);
    }
}
