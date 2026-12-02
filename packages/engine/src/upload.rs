//! Preparing local paths for upload (directories become zip archives).

use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sendsafely::{FileSource, UploadSource};
use zip::write::SimpleFileOptions;

/// A file ready to upload. Holds any temporary archive alive until dropped.
pub struct PreparedUpload {
    /// The upload source.
    pub source: Arc<dyn UploadSource>,
    /// The original path.
    pub origin: PathBuf,
    /// Whether the path was a directory that was zipped.
    pub zipped: bool,
    _temp: Option<tempfile::TempDir>,
}

impl std::fmt::Debug for PreparedUpload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedUpload")
            .field("name", &self.source.name())
            .field("origin", &self.origin)
            .field("zipped", &self.zipped)
            .finish_non_exhaustive()
    }
}

/// Prepare a path: files are used as-is; directories are zipped into a
/// temporary `<name>.zip`.
///
/// # Errors
///
/// * [`io::Error`] if the path cannot be read or the archive written
pub fn prepare_upload(path: &Path) -> io::Result<PreparedUpload> {
    let meta = std::fs::metadata(path)?;
    if meta.is_file() {
        return Ok(PreparedUpload {
            source: Arc::new(FileSource::open(path)?),
            origin: path.to_path_buf(),
            zipped: false,
            _temp: None,
        });
    }
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a file or directory",
        ));
    }
    let name = path.file_name().map_or_else(
        || "archive".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    let temp = tempfile::tempdir()?;
    let archive = temp.path().join(format!("{name}.zip"));
    zip_directory(path, &archive)?;
    Ok(PreparedUpload {
        source: Arc::new(FileSource::open(&archive)?),
        origin: path.to_path_buf(),
        zipped: true,
        _temp: Some(temp),
    })
}

fn zip_directory(directory: &Path, archive: &Path) -> io::Result<()> {
    let mut writer = zip::ZipWriter::new(File::create(archive)?);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let root_name = directory
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut stack = vec![directory.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                continue; // never follow links out of the tree
            }
            let relative = path
                .strip_prefix(directory)
                .map_err(io::Error::other)?
                .to_string_lossy()
                .replace('\\', "/");
            let name = format!("{root_name}/{relative}");
            if file_type.is_dir() {
                writer
                    .add_directory(format!("{name}/"), options)
                    .map_err(io::Error::other)?;
                stack.push(path);
            } else if file_type.is_file() {
                writer.start_file(name, options).map_err(io::Error::other)?;
                let mut file = File::open(&path)?;
                io::copy(&mut file, &mut writer)?;
            }
        }
    }
    writer.finish().map_err(io::Error::other)?.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_are_zipped() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        std::fs::write(root.join("sub/b.txt"), b"world").unwrap();
        let prepared = prepare_upload(&root).unwrap();
        assert!(prepared.zipped);
        assert_eq!(prepared.source.name(), "project.zip");
        let bytes = prepared
            .source
            .read_at(0, usize::try_from(prepared.source.len()).unwrap())
            .unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec!["project/a.txt", "project/sub/", "project/sub/b.txt"]
        );
    }

    #[test]
    fn files_pass_through() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.bin");
        std::fs::write(&file, b"123").unwrap();
        let prepared = prepare_upload(&file).unwrap();
        assert!(!prepared.zipped);
        assert_eq!(prepared.source.len(), 3);
    }
}
