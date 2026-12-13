use std::{io::SeekFrom, os::windows::fs::MetadataExt, path::{Path, PathBuf}, range::Range};

use anyhow::Context;
use async_trait::async_trait;
use tokio::{fs, io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt}};

use crate::{BackendCapabilities, Params, VirtualFile, VirtualFileBackend, VirtualFileMetadata, VirtualFilePathElement, VirtualReader, VirtualWriter, WriteMode};

pub struct LocalFileBackend {
    current_dir: PathBuf
}

impl LocalFileBackend {
    pub fn new() -> anyhow::Result<Self> {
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
            VirtualFilePathElement::CurrentDirectory => self.current_dir.clone(),
            VirtualFilePathElement::ParentDirectory => {
                if let Some(parent) = self.current_dir.parent() { parent.into() }
                else { PathBuf::from(".") }
            },
            VirtualFilePathElement::Path(elem) => {
                PathBuf::from(elem)
            }
        };

        for elem in elem_iter {
            match elem {
                VirtualFilePathElement::CurrentDirectory => {},
                VirtualFilePathElement::ParentDirectory => {
                    if let Some(parent) = path.parent() {
                        path = parent.into();
                    }
                },
                VirtualFilePathElement::Path(elem) => {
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
    ) -> anyhow::Result<VirtualFileMetadata> {
        let path = self.resolve_path(v_file);
        let metadata = tokio::fs::metadata(path).await?;
        let size = if metadata.is_file() { Some(metadata.file_size() as usize) } else { None };
        let last_modified = if metadata.is_file() { Some(metadata.modified()?) } else { None };

        Ok(VirtualFileMetadata::new(metadata.is_dir(), metadata.is_file(), size, last_modified))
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

    async fn create_dir(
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
            new_file.append(VirtualFilePathElement::Path(file_name));
            files.push(new_file);
        }

        Ok(files)
    }

    async fn read_stream(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<VirtualReader> {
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
    ) -> anyhow::Result<VirtualWriter> {
        let path = self.resolve_path(v_file);
        let file = self.open_for_write(&path, write_mode).await?;

        Ok(Box::new(tokio::io::BufWriter::new(file)))
    }
}

#[cfg(test)]
mod tests {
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
}
