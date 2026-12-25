//! NeTEx datasets: one or many XML files, plain, gzipped or in zips, read into
//! the tables that the GTFS reader produces.

mod records;
mod tables;
mod xml;

use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

use flate2::bufread::MultiGzDecoder;
use zip::ZipArchive;

use self::{records::Records, xml::is_utf16};
use crate::{
    feed::FeedData,
    gtfs::{load_error, ContentHash, LoadError, SharedFile},
};

const BUFFER: usize = 1 << 16;

/// The XML files of a NeTEx dataset, which refer to each other's objects.
pub struct Dataset {
    root: PathBuf,
    /// The files that hold them, sorted by path.
    files: Vec<DataFile>,
    documents: Vec<Document>,
    /// Number of files that are neither documents nor hold one.
    other_files: u32,
}

struct DataFile {
    path: PathBuf,
    /// A zip, or the only file of a dataset, stays open for the whole load. The
    /// files of a directory can be more than a process may have open.
    open: Option<SharedFile>,
}

struct Document {
    /// Index into `files`.
    file: usize,
    format: Format,
}

enum Format {
    Xml,
    Gzip,
    /// Name of the entry.
    Zip(String),
}

impl Dataset {
    /// Finds the XML files at `root`: a file, or a directory with subdirectories.
    /// What counts is the content, not the file name. `None` when there are
    /// none, as in a GTFS feed or when nothing is there.
    pub fn open(root: &Path) -> Result<Option<Dataset>, LoadError> {
        // GTFS, whatever else lies next to its tables.
        if root.join("stops.txt").is_file() {
            return Ok(None);
        }
        let mut paths = Vec::new();
        list_files(root, &mut paths)?;
        let mut dataset = Dataset {
            root: root.to_path_buf(),
            files: Vec::new(),
            documents: Vec::new(),
            other_files: 0,
        };
        for path in paths {
            let cannot_read = |e| load_error(format!("cannot read {}: {e}", path.display()));
            let file = File::open(&path)
                .map(SharedFile::new)
                .map_err(cannot_read)?;
            let mut start = Vec::new();
            file.clone()
                .take(64)
                .read_to_end(&mut start)
                .map_err(cannot_read)?;
            let text = start.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&start);
            let is_zip = start.starts_with(b"PK\x03\x04");
            let formats = if is_zip {
                let archive = open_zip(&path, file.clone())?;
                let mut names: Vec<&str> =
                    archive.file_names().filter(|n| !n.ends_with('/')).collect();
                let count = names.len();
                let is_gtfs = |n: &&str| n.rsplit('/').next() == Some("stops.txt");
                if names.iter().any(is_gtfs) {
                    names.clear();
                }
                // macOS adds a `__MACOSX/._a.xml` to `a.xml`, which is not XML.
                names.retain(|name| {
                    name.to_ascii_lowercase().ends_with(".xml") && !name.starts_with("__MACOSX/")
                });
                names.sort_unstable();
                dataset.other_files += (count - names.len()) as u32;
                let formats = names.iter().map(|name| Format::Zip(name.to_string()));
                formats.collect()
            } else if start.starts_with(b"\x1f\x8b") {
                vec![Format::Gzip]
            } else if text.trim_ascii_start().starts_with(b"<") || is_utf16(&start) {
                vec![Format::Xml]
            } else {
                dataset.other_files += 1;
                Vec::new()
            };
            if formats.is_empty() {
                continue;
            }
            let index = dataset.files.len();
            dataset
                .documents
                .extend(formats.into_iter().map(|format| Document {
                    file: index,
                    format,
                }));
            dataset.files.push(DataFile {
                open: (is_zip || path == root).then_some(file),
                path,
            });
        }
        Ok((!dataset.documents.is_empty()).then_some(dataset))
    }

    pub fn read(&self) -> Result<FeedData, LoadError> {
        std::thread::scope(|scope| {
            let version = scope.spawn(|| self.version());
            let (tables, shapes) = tables::link(self.records()?)?;
            let version = version
                .join()
                .unwrap_or_else(|_| Err(load_error("version of the dataset panicked")))?;
            Ok((tables, shapes, version))
        })
    }

    fn version(&self) -> Result<String, LoadError> {
        let mut hash = ContentHash::default();
        for file in &self.files {
            let path = Some(file.path.as_path()).filter(|path| *path != self.root);
            hash.add(path, file.open()?)
                .map_err(|e| load_error(format!("cannot read {}: {e}", file.path.display())))?;
        }
        Ok(hash.version())
    }

    /// Reads the files in parallel and merges them in order.
    fn records(&self) -> Result<Records, LoadError> {
        let next = AtomicUsize::new(0);
        let parts = Mutex::new(Vec::new());
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        std::thread::scope(|scope| {
            for _ in 0..threads.min(self.documents.len()) {
                scope.spawn(|| {
                    let mut archive = None;
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(document) = self.documents.get(index) else {
                            return;
                        };
                        let records = self.document(document, &mut archive);
                        let has_failed = records.is_err();
                        parts.lock().unwrap().push((index, records));
                        if has_failed {
                            next.store(self.documents.len(), Ordering::Relaxed);
                        }
                    }
                });
            }
        });
        let mut parts = parts.into_inner().unwrap();
        parts.sort_by_key(|(index, _)| *index);
        let mut merged = Records::default();
        for (_, records) in parts {
            merged.merge(records?);
        }
        if self.other_files > 0 {
            merged.skipped.insert("file: not XML", self.other_files);
        }
        Ok(merged)
    }

    /// `archive` is the zip that the calling thread opened last, with its index
    /// in `files`.
    fn document(
        &self,
        document: &Document,
        archive: &mut Option<(usize, Archive)>,
    ) -> Result<Records, LoadError> {
        let file = &self.files[document.file];
        let path = file.path.display();
        let in_file = |e: LoadError| load_error(format!("{path}: {}", e.0));
        match &document.format {
            Format::Xml => Records::read(buffered(file.open()?)).map_err(in_file),
            Format::Gzip => {
                let content = MultiGzDecoder::new(buffered(file.open()?));
                Records::read(buffered(content)).map_err(in_file)
            }
            Format::Zip(name) => {
                if archive.as_ref().map(|(index, _)| *index) != Some(document.file) {
                    *archive = Some((document.file, open_zip(&file.path, file.open()?)?));
                }
                let (_, archive) = archive.as_mut().unwrap();
                archive
                    .by_name(name)
                    .map_err(|e| load_error(format!("cannot open: {e}")))
                    .and_then(|entry| Records::read(buffered(entry)))
                    .map_err(|e| load_error(format!("{name}: {}", e.0)))
                    .map_err(in_file)
            }
        }
    }
}

impl DataFile {
    fn open(&self) -> Result<SharedFile, LoadError> {
        match &self.open {
            Some(file) => Ok(file.clone()),
            None => File::open(&self.path)
                .map(SharedFile::new)
                .map_err(|e| load_error(format!("cannot open {}: {e}", self.path.display()))),
        }
    }
}

type Archive = ZipArchive<BufReader<SharedFile>>;

fn open_zip(path: &Path, file: SharedFile) -> Result<Archive, LoadError> {
    ZipArchive::new(BufReader::with_capacity(BUFFER, file))
        .map_err(|e| load_error(format!("cannot open {}: {e}", path.display())))
}

fn list_files(path: &Path, files: &mut Vec<PathBuf>) -> Result<(), LoadError> {
    if path.is_file() {
        files.push(path.to_path_buf());
    } else if path.is_dir() {
        let mut entries = std::fs::read_dir(path)
            .and_then(|entries| {
                entries
                    .map(|e| e.map(|e| e.path()))
                    .collect::<Result<Vec<_>, _>>()
            })
            .map_err(|e| load_error(format!("cannot list {}: {e}", path.display())))?;
        entries.sort();
        for entry in &entries {
            list_files(entry, files)?;
        }
    }
    Ok(())
}

fn buffered(input: impl Read) -> impl BufRead {
    BufReader::with_capacity(BUFFER, input)
}
