//! Low-level GTFS access: zip or directory source, CSV tables, field parsing.

use std::{
    fmt::{self, Write as _},
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Mutex,
};

use chrono::NaiveDate;
use sha2::{Digest, Sha256};

/// Error raised while loading a feed; the message names file and line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError(pub String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

pub fn load_error(message: impl Into<String>) -> LoadError {
    LoadError(message.into())
}

/// Where the GTFS tables come from: a `.zip` (production) or a directory of
/// `.txt` files (fixtures).
pub enum Source {
    Zip(Mutex<File>),
    Dir(PathBuf),
}

impl Source {
    pub fn open(path: &Path) -> Result<Source, LoadError> {
        if path.is_dir() {
            return Ok(Source::Dir(path.to_path_buf()));
        }
        let file = File::open(path).map_err(|e| {
            let hint = if e.kind() == std::io::ErrorKind::NotFound {
                ". Run scripts/fetch-data.sh to download the feeds into data/"
            } else {
                ""
            };
            load_error(format!("cannot read GTFS {}: {e}{hint}", path.display()))
        })?;
        Ok(Source::Zip(Mutex::new(file)))
    }

    /// First 12 hex chars of the SHA-256 of the zip; for a directory, of the
    /// sorted file names and contents.
    pub fn version(&self) -> Result<String, LoadError> {
        let mut hasher = Sha256::new();
        match self {
            Source::Zip(file) => {
                io::copy(&mut SharedFile::new(file), &mut hasher)
                    .map_err(|e| load_error(format!("cannot read GTFS zip: {e}")))?;
            }
            Source::Dir(dir) => {
                let mut names: Vec<PathBuf> = std::fs::read_dir(dir)
                    .map_err(|e| load_error(format!("cannot list {}: {e}", dir.display())))?
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|path| path.extension().is_some_and(|ext| ext == "txt"))
                    .collect();
                names.sort();
                for name in names {
                    let content = std::fs::read(&name)
                        .map_err(|e| load_error(format!("cannot read {}: {e}", name.display())))?;
                    hasher.update(name.file_name().unwrap_or_default().as_encoded_bytes());
                    hasher.update([0]);
                    hasher.update(&content);
                }
            }
        }
        let digest = hasher.finalize();
        Ok(digest.iter().take(6).fold(String::new(), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        }))
    }

    /// Runs `read` on the table's byte stream; `Ok(None)` when the file is absent.
    fn with_table<T>(
        &self,
        name: &str,
        read: impl FnOnce(&mut dyn Read) -> Result<T, LoadError>,
    ) -> Result<Option<T>, LoadError> {
        match self {
            Source::Dir(dir) => {
                let path = dir.join(name);
                if !path.exists() {
                    return Ok(None);
                }
                let mut file = File::open(&path)
                    .map_err(|e| load_error(format!("cannot open {}: {e}", path.display())))?;
                read(&mut file).map(Some)
            }
            Source::Zip(file) => {
                let mut archive = zip::ZipArchive::new(BufReader::new(SharedFile::new(file)))
                    .map_err(|e| load_error(format!("invalid GTFS zip: {e}")))?;
                let Some(index) = find_zip_entry(&archive, name) else {
                    return Ok(None);
                };
                let mut entry = archive
                    .by_index(index)
                    .map_err(|e| load_error(format!("cannot read {name} in zip: {e}")))?;
                read(&mut entry).map(Some)
            }
        }
    }
}

/// A reader with its own position in the zip, which stays open for the whole
/// load: a file that takes its path meanwhile does not mix with it.
struct SharedFile<'a> {
    file: &'a Mutex<File>,
    position: u64,
}

impl SharedFile<'_> {
    fn new(file: &Mutex<File>) -> SharedFile<'_> {
        SharedFile { file, position: 0 }
    }
}

impl Read for SharedFile<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut file = self.file.lock().expect("no reader panics");
        file.seek(SeekFrom::Start(self.position))?;
        let count = file.read(buffer)?;
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for SharedFile<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let mut file = self.file.lock().expect("no reader panics");
        file.seek(SeekFrom::Start(self.position))?;
        self.position = file.seek(to)?;
        Ok(self.position)
    }
}

/// Accepts the table at the zip root or inside a single top-level folder.
fn find_zip_entry<R: Read + Seek>(archive: &zip::ZipArchive<R>, name: &str) -> Option<usize> {
    let names: Vec<&str> = archive.file_names().collect();
    let found = names
        .iter()
        .find(|n| **n == name)
        .or_else(|| names.iter().find(|n| n.rsplit('/').next() == Some(name)))?;
    archive.index_for_name(found)
}

/// A CSV column to extract: header name and whether it must exist.
pub type Column = (&'static str, bool);

/// Streams `name`, calling `each` with the requested columns of every row
/// (absent optional columns read as `""`, values are trimmed). Returns
/// `false` when the file is absent; errors if a required column is missing.
pub fn read_csv<const N: usize>(
    source: &Source,
    name: &str,
    columns: [Column; N],
    mut each: impl FnMut(u64, [&str; N]) -> Result<(), LoadError>,
) -> Result<bool, LoadError> {
    let found = source.with_table(name, |input| {
        // The reader could trim whole records, but it copies each one to do so.
        let mut reader = csv::ReaderBuilder::new()
            .flexible(true)
            .trim(csv::Trim::Headers)
            .from_reader(input);
        let headers = reader
            .headers()
            .map_err(|e| load_error(format!("{name}: cannot read header: {e}")))?
            .clone();
        let mut indices = [None; N];
        for (slot, (column, is_required)) in indices.iter_mut().zip(columns) {
            *slot = headers
                .iter()
                .position(|h| h.trim_start_matches('\u{feff}') == column);
            if slot.is_none() && is_required {
                return Err(load_error(format!(
                    "{name}: missing required column {column}"
                )));
            }
        }
        let mut record = csv::StringRecord::new();
        let mut line = 1;
        loop {
            let has_record = reader
                .read_record(&mut record)
                .map_err(|e| load_error(format!("{name}: line {}: {e}", line + 1)))?;
            if !has_record {
                return Ok(());
            }
            line += 1;
            let values = indices.map(|index| index.and_then(|i| record.get(i)).unwrap_or("").trim());
            each(line, values).map_err(|e| load_error(format!("{name}: line {line}: {}", e.0)))?;
        }
    })?;
    Ok(found.is_some())
}

/// Parses a GTFS time `H:MM:SS` (hours may exceed 23) into seconds.
/// `Ok(None)` for an empty field.
pub fn parse_time(raw: &str) -> Result<Option<i32>, LoadError> {
    if raw.is_empty() {
        return Ok(None);
    }
    let invalid = || load_error(format!("invalid time {raw:?}"));
    let mut parts = raw.split(':');
    let (Some(h), Some(m), Some(s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid());
    };
    let h: i32 = h.parse().map_err(|_| invalid())?;
    let m: i32 = m.parse().map_err(|_| invalid())?;
    let s: i32 = s.parse().map_err(|_| invalid())?;
    if !(0..=999).contains(&h) || !(0..60).contains(&m) || !(0..60).contains(&s) {
        return Err(invalid());
    }
    Ok(Some(h * 3600 + m * 60 + s))
}

/// Parses a GTFS date `YYYYMMDD`.
pub fn parse_date(raw: &str) -> Result<NaiveDate, LoadError> {
    NaiveDate::parse_from_str(raw, "%Y%m%d")
        .map_err(|_| load_error(format!("invalid date {raw:?}")))
}

pub fn parse_f64(raw: &str, field: &str) -> Result<f64, LoadError> {
    raw.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| load_error(format!("invalid {field} {raw:?}")))
}

/// Empty string to `None`.
pub fn non_empty(raw: &str) -> Option<String> {
    (!raw.is_empty()).then(|| raw.to_string())
}

/// Normalises a GTFS colour (`RRGGBB`, optional `#`) to `#RRGGBB`.
pub fn parse_color(raw: &str) -> Option<String> {
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_uppercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_times_past_midnight() {
        assert_eq!(parse_time("05:30:00"), Ok(Some(19800)));
        assert_eq!(parse_time("5:30:00"), Ok(Some(19800)));
        assert_eq!(parse_time("29:19:00"), Ok(Some(105540)));
        assert_eq!(parse_time(""), Ok(None));
        assert!(parse_time("12:60:00").is_err());
        assert!(parse_time("12:00").is_err());
        assert!(parse_time("ab:00:00").is_err());
    }

    #[test]
    fn normalises_colors() {
        assert_eq!(parse_color("e31e24"), Some("#E31E24".into()));
        assert_eq!(parse_color("#FFFFFF"), Some("#FFFFFF".into()));
        assert_eq!(parse_color(""), None);
        assert_eq!(parse_color("FFF"), None);
        assert_eq!(parse_color("GGGGGG"), None);
    }

    #[test]
    fn parses_dates() {
        assert_eq!(
            parse_date("20261130"),
            Ok(NaiveDate::from_ymd_opt(2026, 11, 30).unwrap())
        );
        assert!(parse_date("2026-11-30").is_err());
    }
}
