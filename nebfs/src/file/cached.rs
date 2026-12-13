use std::range::Range;

use async_trait::async_trait;
use derive_more::Constructor;
use getset::{Getters, Setters};
use mutual::mapref::one::Ref;

use crate::{BackendCapabilities, File, FileMetadata, PathElement, VirtualFile, VirtualFileBackend, Reader, Writer, WriteMode};

/// A file that gets cached to a cache location from the parent file.  For example if the parent file is on http, but
/// the cache folder is local, the file will be saved to the cache folder for reads.
///
/// Beware, the cache_folder provided stays the same between clones, this is intentional so that you can do all your
/// normal operations on the parent file, and the cache folder will automatically carry over and resolve to the
/// correct path.
///
/// Does not support writing to files yet.
#[derive(Constructor, Getters, Setters, Clone, Debug)]
pub struct CachedFile {
    #[getset(get = "pub", set = "pub")]
    cache_folder: VirtualFile,
    #[getset(get = "pub", set = "pub")]
    parent_file: VirtualFile
}

impl CachedFile {
    /// Resolve the cached path of this file.  Made by taking the cache folder path than
    /// extending it by the path elements of the parent file
    pub fn resolve_cached(&self) -> VirtualFile {
        let mut file = self.cache_folder().clone();
        file.extend(self.parent_file().path_elements().iter().cloned());
        return file;
    }
}

#[async_trait]
impl File for CachedFile {

    fn parent(&self) -> anyhow::Result<Self> {
        Ok(Self {
            cache_folder: self.cache_folder().clone(),
            parent_file: self.parent_file.parent()?
        })
    }

    fn append(&mut self, element: PathElement) {
        self.parent_file.append(element);
    }

    fn extend(&mut self, iter: impl Iterator<Item = PathElement>) {
        self.parent_file.extend(iter);
    }

    fn backend_ref(&self) -> anyhow::Result<Ref<'static, &'static str, Box<dyn VirtualFileBackend>>> {
        self.parent_file.backend_ref()
    }

    fn backend_capabilities(&self) -> anyhow::Result<BackendCapabilities> {
        let mut caps = self.parent_file.backend_capabilities()?;
        caps &= !BackendCapabilities::WRITABLE;
        Ok(caps)
    }

    async fn metadata(&self) -> anyhow::Result<FileMetadata> {
        if let Ok(metadata) = self.resolve_cached().metadata().await {
            return Ok(metadata);
        }

        self.parent_file.metadata().await
    }

    async fn read(
        &self,
        range: Option<Range<usize>>
    ) -> anyhow::Result<Vec<u8>> {
        // resolve cached path, read from cache if it exists
        let cached = self.resolve_cached();
        if cached.metadata().await.is_ok() { return cached.read(range).await; }

        // create cache parent folder
        let cached_parent = cached.parent()?;
        cached_parent.mkdirs().await?;

        // read file from parent, write to cache, then return bytes
        let bytes = self.parent_file().read(range).await?;
        cached.write(&bytes, WriteMode::CREATE_IF_NOT_EXISTS).await?;

        Ok(bytes)
    }

    async fn write(
        &self,
        _bytes: &[u8],
        _write_mode: WriteMode
    ) -> anyhow::Result<()> {
        anyhow::bail!("Writing not supported in cached files")
    }

    async fn delete(&self) -> anyhow::Result<()> {
        anyhow::bail!("Writing not supported in cached files")
    }

    async fn mkdirs(&self) -> anyhow::Result<()> {
        anyhow::bail!("Writing not supported in cached files")
    }

    async fn mv(
        &self,
        _to: &Self
    ) -> anyhow::Result<()> {
        anyhow::bail!("Writing not supported in cached files")
    }

    async fn copy(
        &self,
        _to: &Self
    ) -> anyhow::Result<()> {
        anyhow::bail!("Writing not supported in cached files")
    }

    /// List all files in this directory.  Errors if this file does not exist or is a file or for
    /// any other reason the list_dir operation could not complete.
    ///
    /// Required capabilities: Indexable
    async fn list_dir(&self) -> anyhow::Result<Vec<Self>> {
        let vec = self.parent_file()
            .list_dir()
            .await?
            .into_iter()
            .map(|file| CachedFile { cache_folder: self.cache_folder().clone(), parent_file: file })
            .collect::<Vec<_>>();
        Ok(vec)
    }

    /// Opens a stream that reads the bytes of this file without loading it all into memory.  Returns
    /// an error if the file does not exist or could not be opened.
    ///
    /// Required capabilities: Readable and Streamable
    async fn read_stream(&self) -> anyhow::Result<Reader> {
        // resolve cached path, read from cache if it exists
        let cached = self.resolve_cached();
        if cached.metadata().await.is_ok() { return cached.read_stream().await; }

        // create cache parent folder
        let cached_parent = cached.parent()?;
        cached_parent.mkdirs().await?;

        // read file from parent, write to cache, then return bytes
        let bytes = self.parent_file().read(None).await?;
        cached.write(&bytes, WriteMode::CREATE_IF_NOT_EXISTS).await?;

        cached.read_stream().await
    }

    /// Opens a stream that writes to this file following `write_mode`.  The write is only complete
    /// once the caller calls `shutdown().await` on the returned writer.
    ///
    /// Required capabilities: Writable and Streamable
    async fn write_stream(
        &self,
        _write_mode: WriteMode
    ) -> anyhow::Result<Writer> {
        anyhow::bail!("Writing not supported in cached files")
    }
}
