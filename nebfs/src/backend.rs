use std::{any::Any, collections::LinkedList, range::Range};

use async_trait::async_trait;
use bitflags::bitflags;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::{VirtualFile, FileMetadata};

pub mod http;
#[cfg(not(target_arch = "wasm32"))]
pub mod local;
#[cfg(target_arch = "wasm32")]
pub mod local_node;
#[cfg(any(target_arch = "wasm32", test))]
pub mod local_web;

pub use http::*;
#[cfg(not(target_arch = "wasm32"))]
pub use local::*;
#[cfg(target_arch = "wasm32")]
pub use local_node::*;
#[cfg(target_arch = "wasm32")]
pub use local_web::*;

pub type Params = LinkedList<String>;
pub type Reader = Box<dyn AsyncRead + Send + Unpin>;
pub type Writer = Box<dyn AsyncWrite + Send + Unpin>;

bitflags! {
    pub struct BackendCapabilities: u32 {
        const READABLE = 1;
        const WRITABLE = 2;
        const INDEXABLE = 4;
        const STREAMABLE = 8;
    }
}

bitflags! {
    pub struct WriteMode: u32 {
        const CREATE_IF_NOT_EXISTS = 1;
        const APPEND = 2;
    }
}

#[async_trait]
pub trait VirtualFileBackend: Send + Sync {
    /// Convert a reference to this backend into a `Any` reference.
    fn as_any(&self) -> &dyn Any;

    /// The name of this backend when used in path like "local" in "local://c/Users/you/alive.txt"
    fn path_name(&self) -> &'static str;

    /// The human readable display name of the backend.
    fn display_name(&self) -> String;

    /// Returns the bitmask capabitilies of this backend.
    fn capabilities(&self) -> BackendCapabilities;

    /// Requests a files metadata.  Returns an error if the file does not exist or for any reason could
    /// not read the files metadata.
    ///
    /// Required capabilities: None
    async fn metadata(&self, params: &Params, v_file: &VirtualFile) -> anyhow::Result<FileMetadata>;

    /// Reads the bytes of a file.  Returns an error if the file does not exist or for any reason the
    /// read could not complete.  When `range` is given, only the bytes from `range.start` up to
    /// `range.end` are returned, cut short if the file ends first.
    ///
    /// Required capabilities: Readable
    async fn read(&self, params: &Params, v_file: &VirtualFile, range: Option<Range<usize>>) -> anyhow::Result<Vec<u8>>;

    /// Read the bytes of a file as a string.  Returns an error if the file does not exist or for any
    /// reason the read could not complete.  When `range` is given, only the bytes from `range.start`
    /// up to `range.end` are returned, cut short if the file ends first.
    ///
    /// Required capabilities: Readable
    async fn read_string(&self, params: &Params, v_file: &VirtualFile, range: Option<Range<usize>>) -> anyhow::Result<String> {
        let read = self.read(params, v_file, range).await?;
        Ok(String::from_utf8(read)?)
    }

    /// Write to a file.  Returns an error if for whatever reason, the write could not complete.
    /// Method for writing determined by the `WriteMode`.  Some write modes may not work on some
    /// backends.
    ///
    /// Required capabilities: Writable
    async fn write(&self, params: &Params, v_file: &VirtualFile, bytes: &[u8], write_mode: WriteMode) -> anyhow::Result<()>;

    /// Write a string to a file.  Returns an error if for whatever reason, the write could not
    /// complete.  Method for writing determined by the `WriteMode`.  Some write modes may not
    /// work on some backends.
    ///
    /// Required capabilities: Writable
    async fn write_string(&self, params: &Params, v_file: &VirtualFile, string: &str, write_mode: WriteMode) -> anyhow::Result<()> {
        self.write(params, v_file, string.as_bytes(), write_mode).await
    }

    /// Delete a file or folder defined by `v_file`.
    ///
    /// Required capabilities: Writable
    async fn delete(&self, params: &Params, v_file: &VirtualFile) -> anyhow::Result<()>;

    /// Create a directory recursively at a specific path defined by `v_file`.
    ///
    /// Required capabilties: Writable
    async fn mkdirs(&self, params: &Params, v_file: &VirtualFile) -> anyhow::Result<()>;

    /// Move a file or directory from one location to another.
    ///
    /// Required capabilities: Readable and Writable
    async fn mv(&self, params: &Params, from: &VirtualFile, to: &VirtualFile) -> anyhow::Result<()>;

    /// Copy a file or directory from one location to another.
    ///
    /// Required capabilities: Readable and Writable
    async fn copy(&self, params: &Params, from: &VirtualFile, to: &VirtualFile) -> anyhow::Result<()>;

    /// List all files in a directory `v_file`.  Errors if `v_file` does not exist or is a file or for
    /// any other reason the list_dir operation could not complete.
    ///
    /// Required capabilities: Indexable
    async fn list_dir(&self, params: &Params, v_file: &VirtualFile) -> anyhow::Result<Vec<VirtualFile>>;

    /// Opens a stream that reads the bytes of a file without loading it all into memory.  Returns
    /// an error if the file does not exist or could not be opened.
    ///
    /// Required capabilities: Readable and Streamable
    async fn read_stream(&self, params: &Params, v_file: &VirtualFile) -> anyhow::Result<Reader>;

    /// Opens a stream that writes to a file following `write_mode`.  The write is only complete
    /// once the caller calls `shutdown().await` on the returned writer.
    ///
    /// Required capabilities: Writable and Streamable
    async fn write_stream(&self, params: &Params, v_file: &VirtualFile, write_mode: WriteMode) -> anyhow::Result<Writer>;
}
