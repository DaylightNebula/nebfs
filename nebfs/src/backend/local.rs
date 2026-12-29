use std::{io::SeekFrom, path::{Path, PathBuf}, range::Range};

use anyhow::Context;
use async_trait::async_trait;
use tokio::{fs, io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt}};

use crate::{BackendCapabilities, File, FileMetadata, NebFs, Params, PathElement, Reader, VirtualFile, VirtualFileBackend, WriteMode, Writer};

pub struct LocalFileBackend {
    current_dir: PathBuf
}

impl LocalFileBackend {
    pub(crate) fn new() -> anyhow::Result<Self> {
        Ok(
            Self {
                current_dir: std::env::current_dir()?
            }
        )
    }

    pub fn resolve_path(&self, v_file: &VirtualFile) -> PathBuf {
        let mut elem_iter = v_file.path_elements().iter();
        let Some(first_elem) = elem_iter.next()
            else { return self.current_dir.clone() };

        let mut path = match first_elem {
            PathElement::CurrentDirectory =>
                self.current_dir.clone(),

            PathElement::ParentDirectory => {
                if let Some(parent) = self.current_dir.parent() { parent.into() }
                else { PathBuf::from(".") }
            },

            PathElement::Path(elem) if elem.is_empty() && v_file.path_elements().len() > 1 => {
                PathBuf::from("/")
            },

            PathElement::Path(elem) if cfg!(windows) && elem.ends_with(':') => {
                PathBuf::from(format!("{elem}\\"))
            },

            PathElement::Path(elem) => {
                PathBuf::from(elem)
            }
        };

        for elem in elem_iter {
            match elem {
                PathElement::CurrentDirectory => {},
                PathElement::ParentDirectory => {
                    if let Some(parent) = path.parent() {
                        path = parent.into();
                    }
                },
                PathElement::Path(elem) => {
                    path = path.join(elem);
                }
            }
        }

        return path;
    }

    async fn open_for_write(&self, path: &Path, write_mode: WriteMode) -> anyhow::Result<fs::File> {
        let append = write_mode.contains(WriteMode::APPEND);

        // translate the write mode flags into open options, append and truncate are exclusive
        let mut options = fs::OpenOptions::new();
        options
            .write(true)
            .append(append)
            .truncate(!append)
            .create(write_mode.contains(WriteMode::CREATE_IF_NOT_EXISTS));

        options
            .open(path)
            .await
            .with_context(|| format!("Failed to open {path:?} for writing"))
    }
}

#[async_trait]
impl VirtualFileBackend for LocalFileBackend {
    fn as_any(&self) ->  &dyn std::any::Any { self }
    fn path_name(&self) ->  &'static str { "local" }
    fn display_name(&self) ->  String { "Local Files".to_string() }
    fn capabilities(&self) -> BackendCapabilities { BackendCapabilities::all() }

    async fn metadata(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<FileMetadata> {
        let path = self.resolve_path(v_file);
        let metadata = tokio::fs::metadata(path).await?;
        let size = if metadata.is_file() { Some(metadata.len() as usize) } else { None };
        let last_modified = if metadata.is_file() { Some(metadata.modified()?) } else { None };

        Ok(FileMetadata::new(metadata.is_dir(), metadata.is_file(), size, last_modified))
    }

    async fn read(
        &self,
        _params: &Params,
        v_file: &VirtualFile,
        range: Option<Range<usize>>
    ) -> anyhow::Result<Vec<u8>> {
        let path = self.resolve_path(v_file);

        // without a range the whole file is read in one call
        let Some(range) = range else {
            return fs::read(&path)
                .await
                .with_context(|| format!("Failed to read {path:?}"));
        };

        // validate range
        anyhow::ensure!(
            range.start <= range.end,
            "Invalid range {}..{} when reading {path:?}",
            range.start,
            range.end
        );

        // seek to the start of the range
        let mut file = fs::File::open(&path)
            .await
            .with_context(|| format!("Failed to open {path:?} for reading"))?;
        file
            .seek(SeekFrom::Start(range.start as u64))
            .await
            .with_context(|| format!("Failed to seek to {} in {path:?}", range.start))?;

        // read until the end of the range, stopping early if the file ends first
        let mut content = Vec::new();
        file
            .take((range.end - range.start) as u64)
            .read_to_end(&mut content)
            .await
            .with_context(|| format!("Failed to read {path:?}"))?;

        Ok(content)
    }

    async fn write(
        &self,
        _params: &Params,
        v_file: &VirtualFile,
        bytes: &[u8],
        write_mode: WriteMode
    ) -> anyhow::Result<()> {
        let path = self.resolve_path(v_file);
        let mut file = self.open_for_write(&path, write_mode).await?;

        // write the bytes, then flush so tokio finishes the write before the file is dropped
        file
            .write_all(bytes)
            .await
            .with_context(|| format!("Failed to write to {path:?}"))?;
        file
            .flush()
            .await
            .with_context(|| format!("Failed to flush {path:?}"))?;

        Ok(())
    }

    async fn delete(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<()> {
        let path = self.resolve_path(v_file);
        let metadata = tokio::fs::metadata(&path).await?;

        if metadata.is_dir() {
            tokio::fs::remove_dir_all(&path).await?;
        } else if metadata.is_file() {
            tokio::fs::remove_file(&path).await?;
        } else {
            anyhow::bail!("Failed to delete VirtualFile given, does it exist?");
        }

        Ok(())
    }

    async fn mkdirs(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<()> {
        let path = self.resolve_path(v_file);
        fs::create_dir_all(&path)
            .await
            .with_context(|| format!("Failed to create directory {path:?}"))?;

        Ok(())
    }

    async fn mv(
        &self,
        _params: &Params,
        from: &VirtualFile,
        to: &VirtualFile
    ) -> anyhow::Result<()> {
        let from_path = self.resolve_path(from);
        let to_path = self.resolve_path(to);
        fs::rename(&from_path, &to_path)
            .await
            .with_context(|| format!("Failed to move {from_path:?} to {to_path:?}"))?;

        Ok(())
    }

    async fn copy(
        &self,
        _params: &Params,
        from: &VirtualFile,
        to: &VirtualFile
    ) -> anyhow::Result<()> {
        let from_path = self.resolve_path(from);
        let to_path = self.resolve_path(to);
        let metadata = fs::metadata(&from_path)
            .await
            .with_context(|| format!("Failed to read metadata of {from_path:?}"))?;

        // single files can be copied directly
        if metadata.is_file() {
            fs::copy(&from_path, &to_path)
                .await
                .with_context(|| format!("Failed to copy {from_path:?} to {to_path:?}"))?;
            return Ok(());
        }

        // copying a directory into itself would never finish
        anyhow::ensure!(
            !to_path.starts_with(&from_path),
            "Cannot copy directory {from_path:?} into itself at {to_path:?}"
        );

        // walk the directory tree, recreating each directory and copying each file
        let mut pending = vec![(from_path, to_path)];
        while let Some((src_dir, dst_dir)) = pending.pop() {
            fs::create_dir_all(&dst_dir)
                .await
                .with_context(|| format!("Failed to create directory {dst_dir:?}"))?;
            let mut entries = fs::read_dir(&src_dir)
                .await
                .with_context(|| format!("Failed to read directory {src_dir:?}"))?;

            while let Some(entry) = entries.next_entry().await? {
                let src = entry.path();
                let dst = dst_dir.join(entry.file_name());

                // queue subdirectories, copy files immediately
                if entry.file_type().await?.is_dir() {
                    pending.push((src, dst));
                } else {
                    fs::copy(&src, &dst)
                        .await
                        .with_context(|| format!("Failed to copy {src:?} to {dst:?}"))?;
                }
            }
        }

        Ok(())
    }

    async fn list_dir(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<Vec<VirtualFile>> {
        let path = self.resolve_path(v_file);

        let mut files = Vec::new();
        let mut iter = tokio::fs::read_dir(&path).await?;
        while let Some(file) = iter.next_entry().await? {
            let mut new_file = v_file.clone();
            let Ok(file_name) = file.file_name().into_string()
                else { anyhow::bail!("File name failed to convert to string") };
            new_file.append(PathElement::Path(file_name));
            files.push(new_file);
        }

        Ok(files)
    }

    async fn read_stream(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<Reader> {
        let path = self.resolve_path(v_file);
        let file = fs::File::open(&path)
            .await
            .with_context(|| format!("Failed to open {path:?} for reading"))?;

        Ok(Box::new(tokio::io::BufReader::new(file)))
    }

    async fn write_stream(
        &self,
        _params: &Params,
        v_file: &VirtualFile,
        write_mode: WriteMode
    ) -> anyhow::Result<Writer> {
        let path = self.resolve_path(v_file);
        let file = self.open_for_write(&path, write_mode).await?;

        Ok(Box::new(tokio::io::BufWriter::new(file)))
    }
}

impl Into<PathBuf> for &VirtualFile {
    fn into(self) -> PathBuf {
        NebFs::use_backend::<LocalFileBackend, _, _>("local", |backend| {
            backend.resolve_path(self)
        }).expect("Failed to find local file backend")
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::{LocalFileBackend, VirtualFile};

    #[test]
    fn resolve_path_test() -> anyhow::Result<()> {
        let backend = LocalFileBackend::new()?;
        let file: VirtualFile = "local://.././dir1/dir2/file.txt".into();
        let file2: VirtualFile = "local://c/dir1/dir2/file.txt".into();
        let path = backend.resolve_path(&file);
        let path2 = backend.resolve_path(&file2);
        println!("Path\n{path:?}\nPath2\n{path2:?}");
        Ok(())
    }

    #[test]
    fn resolve_path_keeps_absolute_paths_absolute() -> anyhow::Result<()> {
        let backend = LocalFileBackend::new()?;
        for path in ["/dir1/file.txt", "local:///dir1/file.txt", "/dir1/./dir2/../file.txt", "/../dir1/file.txt"] {
            assert_eq!(backend.resolve_path(&path.into()), Path::new("/dir1/file.txt"), "{path}");
        }
        Ok(())
    }

    #[test]
    fn resolve_path_keeps_relative_paths_relative() -> anyhow::Result<()> {
        let backend = LocalFileBackend::new()?;
        assert_eq!(backend.resolve_path(&"dir1/file.txt".into()), Path::new("dir1/file.txt"));
        assert_eq!(backend.resolve_path(&"./file.txt".into()), std::env::current_dir()?.join("file.txt"));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn resolve_path_keeps_drive_paths_absolute() -> anyhow::Result<()> {
        let backend = LocalFileBackend::new()?;
        assert_eq!(backend.resolve_path(&"C:\\dir1\\file.txt".into()), Path::new("C:\\dir1\\file.txt"));
        Ok(())
    }
}
