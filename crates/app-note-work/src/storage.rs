use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::schema::{NOTE_SCHEMA_VERSION, NoteDocument, WORK_SCHEMA_VERSION, WorkDocument};

const NOTE_MANIFEST_ENTRY: &str = "manifest.json";
const NOTE_PDF_ENTRY: &str = "document.pdf";
const WORK_MANIFEST_ENTRY: &str = "work.json";
const CRDT_SNAPSHOT_ENTRY: &str = "crdt.loro";
const ASSETS_PREFIX: &str = "assets/";

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid archive entry: {0}")]
    InvalidEntry(String),
}

pub type StorageResult<T> = Result<T, StorageError>;

pub struct LoadedNoteFile {
    pub doc: NoteDocument,
    pub embedded_pdf: Option<Vec<u8>>,
    pub crdt_snapshot: Option<Vec<u8>>,
}

pub struct LoadedWorkFile {
    pub doc: WorkDocument,
    pub assets: BTreeMap<String, Vec<u8>>,
    pub crdt_snapshot: Option<Vec<u8>>,
}

/// Saves a portable `.note` v2 archive (single ZIP file containing `manifest.json`,
/// optional `crdt.loro` binary CRDT snapshot, and optional embedded `document.pdf`)
/// using an atomic write-and-rename swap.
pub fn save_note_file(
    path: &Path,
    doc: &NoteDocument,
    embedded_pdf: Option<&[u8]>,
    crdt_snapshot: Option<&[u8]>,
) -> StorageResult<()> {
    let mut normalized = doc.clone();
    normalized.schema_version = NOTE_SCHEMA_VERSION;
    normalized.has_embedded_pdf = embedded_pdf.is_some();

    write_atomic_zip(path, |zip| {
        let json_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(NOTE_MANIFEST_ENTRY, json_opts)?;
        let json_bytes = serde_json::to_vec(&normalized)?;
        zip.write_all(&json_bytes)?;

        if let Some(crdt_bytes) = crdt_snapshot
            && !crdt_bytes.is_empty()
        {
            // Loro snapshots are already compressed; store verbatim for fast saves.
            let crdt_opts =
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file(CRDT_SNAPSHOT_ENTRY, crdt_opts)?;
            zip.write_all(crdt_bytes)?;
        }

        if let Some(pdf_bytes) = embedded_pdf {
            // PDFs are already compressed; store verbatim for instant saves and zero CPU overhead.
            let pdf_opts =
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file(NOTE_PDF_ENTRY, pdf_opts)?;
            zip.write_all(pdf_bytes)?;
        }
        Ok(())
    })
}

/// Loads the `NoteDocument` manifest, optional `crdt.loro` snapshot, and optional embedded PDF.
/// Fully backward-compatible with v1 `.note` files (which have numeric IDs and no `crdt.loro`).
pub fn load_note_file(path: &Path) -> StorageResult<LoadedNoteFile> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;

    let doc: NoteDocument = {
        let mut entry = archive.by_name(NOTE_MANIFEST_ENTRY)?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        serde_json::from_slice(&buf)?
    };

    let crdt_snapshot = read_optional_entry(&mut archive, CRDT_SNAPSHOT_ENTRY)?;
    let embedded_pdf = read_optional_entry(&mut archive, NOTE_PDF_ENTRY)?;

    Ok(LoadedNoteFile {
        doc,
        embedded_pdf,
        crdt_snapshot,
    })
}

/// Loads only `manifest.json` from a `.note` file without reading embedded PDF or CRDT bytes.
pub fn load_note_manifest_only(path: &Path) -> StorageResult<NoteDocument> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut entry = archive.by_name(NOTE_MANIFEST_ENTRY)?;
    let mut buf = Vec::new();
    entry.read_to_end(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

/// Saves a portable `.work` v2 archive containing `work.json`, optional `crdt.loro` CRDT snapshot,
/// and embedded media assets (photos / rendered `.note` snapshots) under `assets/`.
pub fn save_work_file(
    path: &Path,
    doc: &WorkDocument,
    assets: &BTreeMap<String, Vec<u8>>,
    crdt_snapshot: Option<&[u8]>,
) -> StorageResult<()> {
    let mut normalized = doc.clone();
    normalized.schema_version = WORK_SCHEMA_VERSION;

    write_atomic_zip(path, |zip| {
        let json_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(WORK_MANIFEST_ENTRY, json_opts)?;
        let json_bytes = serde_json::to_vec(&normalized)?;
        zip.write_all(&json_bytes)?;

        if let Some(crdt_bytes) = crdt_snapshot
            && !crdt_bytes.is_empty()
        {
            let crdt_opts =
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zip.start_file(CRDT_SNAPSHOT_ENTRY, crdt_opts)?;
            zip.write_all(crdt_bytes)?;
        }

        let asset_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, bytes) in assets {
            if !is_safe_asset_name(name) {
                return Err(StorageError::InvalidEntry(name.clone()));
            }
            zip.start_file(format!("{ASSETS_PREFIX}{name}"), asset_opts)?;
            zip.write_all(bytes)?;
        }
        Ok(())
    })
}

/// Loads a `.work` document, optional `crdt.loro` snapshot, and its embedded `assets/` map.
/// Fully backward-compatible with v1 `.work` files.
pub fn load_work_file(path: &Path) -> StorageResult<LoadedWorkFile> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;

    let doc: WorkDocument = {
        let mut entry = archive.by_name(WORK_MANIFEST_ENTRY)?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        serde_json::from_slice(&buf)?
    };

    let crdt_snapshot = read_optional_entry(&mut archive, CRDT_SNAPSHOT_ENTRY)?;

    let mut assets = BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if let Some(asset_name) = name.strip_prefix(ASSETS_PREFIX)
            && !asset_name.is_empty()
            && is_safe_asset_name(asset_name)
        {
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf)?;
            assets.insert(asset_name.to_string(), buf);
        }
    }

    Ok(LoadedWorkFile {
        doc,
        assets,
        crdt_snapshot,
    })
}

fn read_optional_entry(archive: &mut ZipArchive<File>, name: &str) -> StorageResult<Option<Vec<u8>>> {
    match archive.by_name(name) {
        Ok(mut entry) => {
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf)?;
            Ok(Some(buf))
        }
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(err) => Err(StorageError::Zip(err)),
    }
}

fn is_safe_asset_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
}

fn write_atomic_zip<F>(path: &Path, populate: F) -> StorageResult<()>
where
    F: FnOnce(&mut ZipWriter<File>) -> StorageResult<()>,
{
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let tmp_path = temp_path_for(path);
    let write_res = (|| -> StorageResult<()> {
        let file = File::create(&tmp_path)?;
        let mut zip = ZipWriter::new(file);
        populate(&mut zip)?;
        let file = zip.finish()?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    // On Windows `fs::rename` fails if destination exists; remove destination before swapping.
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(StorageError::Io(err));
    }
    Ok(())
}

fn temp_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".tmp");
    PathBuf::from(os)
}
