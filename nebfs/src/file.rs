use std::{range::Range, time::SystemTime};

use async_trait::async_trait;
use derive_more::Constructor;
use getset::{CopyGetters};
use mutual::mapref::one::Ref;

use crate::{BackendCapabilities, VirtualFileBackend, Reader, Writer, WriteMode};

pub mod cached;
pub mod r#virtual;

pub use cached::*;
pub use r#virtual::*;

/// The general metadata of a file.  Defines if a file is a file or a
/// directory, the files size and when it was last modified.
#[derive(Debug, Clone, CopyGetters, Constructor)]
pub struct FileMetadata {
    #[getset(get_copy = "pub")]
    is_dir: bool,
    #[getset(get_copy = "pub")]
    is_file: bool,
    #[getset(get_copy = "pub")]
    size: Option<usize>,
    #[getset(get_copy = "pub")]
    last_modified: Option<SystemTime>
}

/// A single element in a files path.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum PathElement {
    CurrentDirectory,
    ParentDirectory,
    Path(String)
}

/// Common API for anything that can be used as a file, so code can be written once against `File`
/// and used with any file implementation such as `VirtualFile`.
#[async_trait]
pub trait File: Send + Sync + Sized {

    /// Get the parent folder of this file.
    fn parent(&self) -> anyhow::Result<Self>;

    /// Append a path element to the end of this files path.  Adds to the end
    /// of the `path_elements` list.
    fn append(&mut self, element: PathElement);

    /// Extend the path elements of this file with an iterator.  Adds to the
    /// end of the `path_elements` list.
    fn extend(&mut self, iter: impl Iterator<Item = PathElement>);

    /// Looks up the registered backend this file belongs to.
    fn backend_ref(&self) -> anyhow::Result<Ref<'static, &'static str, Box<dyn VirtualFileBackend>>>;

    /// Returns the bitmask capabitilies of this files backend.
    fn backend_capabilities(&self) -> anyhow::Result<BackendCapabilities>;

    /// Requests this files metadata.  Returns an error if the file does not exist or for any reason could
    /// not read the files metadata.
    ///
    /// Required capabilities: None
    async fn metadata(&self) -> anyhow::Result<FileMetadata>;

    /// Reads the bytes of this file.  Returns an error if the file does not exist or for any reason the
    /// read could not complete.  When `range` is given, only the bytes from `range.start` up to
    /// `range.end` are returned, cut short if the file ends first.
    ///
    /// Required capabilities: Readable
    async fn read(
        &self,
        range: Option<Range<usize>>
    ) -> anyhow::Result<Vec<u8>>;

    /// Read the bytes of this file as a string.  Returns an error if the file does not exist or for any
    /// reason the read could not complete.  When `range` is given, only the bytes from `range.start`
    /// up to `range.end` are returned, cut short if the file ends first.
    ///
    /// Required capabilities: Readable
    async fn read_string(
        &self,
        range: Option<Range<usize>>
    ) -> anyhow::Result<String> {
        let read = self.read(range).await?;
        Ok(String::from_utf8(read)?)
    }

    /// Write to this file.  Returns an error if for whatever reason, the write could not complete.
    /// Method for writing determined by the `WriteMode`.  Some write modes may not work on some
    /// backends.
    ///
    /// Required capabilities: Writable
    async fn write(
        &self,
        bytes: &[u8],
        write_mode: WriteMode
    ) -> anyhow::Result<()>;

    /// Write a string to this file.  Returns an error if for whatever reason, the write could not
    /// complete.  Method for writing determined by the `WriteMode`.  Some write modes may not
    /// work on some backends.
    ///
    /// Required capabilities: Writable
    async fn write_string(
        &self,
        string: &str,
        write_mode: WriteMode
    ) -> anyhow::Result<()> {
        self.write(string.as_bytes(), write_mode).await
    }

    /// Delete this file or folder.
    ///
    /// Required capabilities: Writable
    async fn delete(&self) -> anyhow::Result<()>;

    /// Create a directory recursively at the path of this file.
    ///
    /// Required capabilties: Writable
    async fn mkdirs(&self) -> anyhow::Result<()>;

    /// Move this file or directory from its location to `to`.
    ///
    /// Required capabilities: Readable and Writable
    async fn mv(
        &self,
        to: &Self
    ) -> anyhow::Result<()>;

    /// Copy this file or directory from its location to `to`.
    ///
    /// Required capabilities: Readable and Writable
    async fn copy(
        &self,
        to: &Self
    ) -> anyhow::Result<()>;

    /// List all files in this directory.  Errors if this file does not exist or is a file or for
    /// any other reason the list_dir operation could not complete.
    ///
    /// Required capabilities: Indexable
    async fn list_dir(&self) -> anyhow::Result<Vec<Self>>;

    /// Opens a stream that reads the bytes of this file without loading it all into memory.  Returns
    /// an error if the file does not exist or could not be opened.
    ///
    /// Required capabilities: Readable and Streamable
    async fn read_stream(&self) -> anyhow::Result<Reader>;

    /// Opens a stream that writes to this file following `write_mode`.  The write is only complete
    /// once the caller calls `shutdown().await` on the returned writer.
    ///
    /// Required capabilities: Writable and Streamable
    async fn write_stream(
        &self,
        write_mode: WriteMode
    ) -> anyhow::Result<Writer>;
}
