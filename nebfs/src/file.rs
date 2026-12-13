use std::{collections::LinkedList, range::Range, time::SystemTime};

use derive_more::Constructor;
use getset::{CopyGetters, Getters, MutGetters, Setters};

use crate::{BackendCapabilities, NebFs, VirtualReader, VirtualWriter, WriteMode};

#[derive(Debug, Clone, CopyGetters, Constructor)]
pub struct VirtualFileMetadata {
    #[getset(get_copy = "pub")]
    is_dir: bool,
    #[getset(get_copy = "pub")]
    is_file: bool,
    #[getset(get_copy = "pub")]
    size: Option<usize>,
    #[getset(get_copy = "pub")]
    last_modified: Option<SystemTime>
}

#[derive(Debug, Clone)]
pub enum VirtualFilePathElement {
    CurrentDirectory,
    ParentDirectory,
    Path(String)
}

/// The structure equivalent of a file path like "local://./../directory/file.txt"
/// or "s3:<bucket>://dir1/dir2/rome.png", if a path is provided that does not have
/// a backend string like "./dir1/dir2/file.json", the local file backend will be
/// assumed for backwards compatibility.
#[derive(Debug, Clone, Getters, MutGetters, Setters, Constructor)]
pub struct VirtualFile {
    #[getset(get = "pub", set = "pub")]
    backend: String,
    #[getset(get = "pub", get_mut = "pub")]
    backend_args: LinkedList<String>,
    #[getset(get = "pub", get_mut = "pub")]
    path_elements: LinkedList<VirtualFilePathElement>
}

impl VirtualFile {
    /// Append a path element to the end of this files path.  Adds to the end
    /// of the `path_elements` list.
    pub fn append(&mut self, element: VirtualFilePathElement) {
        self.path_elements.push_back(element);
    }

    /// Extend the path elements of this file with an iterator.  Adds to the
    /// end of the `path_elements` list.
    pub fn extend(&mut self, iter: impl Iterator<Item = VirtualFilePathElement>) {
        self.path_elements.extend(iter);
    }

    /// Returns the bitmask capabitilies of this files backend.
    pub fn backend_capabilities(&self) -> anyhow::Result<BackendCapabilities> {
        NebFs::use_backend_box(&self.backend, |backend| backend.capabilities())
    }

    /// Requests this files metadata.  Returns an error if the file does not exist or for any reason could
    /// not read the files metadata.
    ///
    /// Required capabilities: None
    pub async fn metadata(&self) -> anyhow::Result<VirtualFileMetadata> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.metadata(
                    &self.backend_args,
                    self
                ).await
            }
        ).await?
    }

    /// Reads the bytes of this file.  Returns an error if the file does not exist or for any reason the
    /// read could not complete.  When `range` is given, only the bytes from `range.start` up to
    /// `range.end` are returned, cut short if the file ends first.
    ///
    /// Required capabilities: Readable
    pub async fn read(
        &self,
        range: Option<Range<usize>>
    ) -> anyhow::Result<Vec<u8>> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.read(
                    &self.backend_args,
                    self,
                    range
                ).await
            }
        ).await?
    }

    /// Read the bytes of this file as a string.  Returns an error if the file does not exist or for any
    /// reason the read could not complete.  When `range` is given, only the bytes from `range.start`
    /// up to `range.end` are returned, cut short if the file ends first.
    ///
    /// Required capabilities: Readable
    pub async fn read_string(
        &self,
        range: Option<Range<usize>>
    ) -> anyhow::Result<String> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.read_string(
                    &self.backend_args,
                    self,
                    range
                ).await
            }
        ).await?
    }

    /// Write to this file.  Returns an error if for whatever reason, the write could not complete.
    /// Method for writing determined by the `WriteMode`.  Some write modes may not work on some
    /// backends.
    ///
    /// Required capabilities: Writable
    pub async fn write(
        &self,
        bytes: &[u8],
        write_mode: WriteMode
    ) -> anyhow::Result<()> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.write(
                    &self.backend_args,
                    self,
                    bytes,
                    write_mode
                ).await
            }
        ).await?
    }

    /// Write a string to this file.  Returns an error if for whatever reason, the write could not
    /// complete.  Method for writing determined by the `WriteMode`.  Some write modes may not
    /// work on some backends.
    ///
    /// Required capabilities: Writable
    pub async fn write_string(
        &self,
        string: &str,
        write_mode: WriteMode
    ) -> anyhow::Result<()> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.write_string(
                    &self.backend_args,
                    self,
                    string,
                    write_mode
                ).await
            }
        ).await?
    }

    /// Delete this file or folder.
    ///
    /// Required capabilities: Writable
    pub async fn delete(&self) -> anyhow::Result<()> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.delete(
                    &self.backend_args,
                    self
                ).await
            }
        ).await?
    }

    /// Create a directory recursively at the path of this file.
    ///
    /// Required capabilties: Writable
    pub async fn mkdirs(&self) -> anyhow::Result<()> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.mkdirs(
                    &self.backend_args,
                    self
                ).await
            }
        ).await?
    }

    /// Move this file or directory from its location to `to`.
    ///
    /// Required capabilities: Readable and Writable
    pub async fn mv(
        &self,
        to: &VirtualFile
    ) -> anyhow::Result<()> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.mv(
                    &self.backend_args,
                    self,
                    to
                ).await
            }
        ).await?
    }

    /// Copy this file or directory from its location to `to`.
    ///
    /// Required capabilities: Readable and Writable
    pub async fn copy(
        &self,
        to: &VirtualFile
    ) -> anyhow::Result<()> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.copy(
                    &self.backend_args,
                    self,
                    to
                ).await
            }
        ).await?
    }

    /// List all files in this directory.  Errors if this file does not exist or is a file or for
    /// any other reason the list_dir operation could not complete.
    ///
    /// Required capabilities: Indexable
    pub async fn list_dir(&self) -> anyhow::Result<Vec<VirtualFile>> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.list_dir(
                    &self.backend_args,
                    self
                ).await
            }
        ).await?
    }

    /// Opens a stream that reads the bytes of this file without loading it all into memory.  Returns
    /// an error if the file does not exist or could not be opened.
    ///
    /// Required capabilities: Readable and Streamable
    pub async fn read_stream(&self) -> anyhow::Result<VirtualReader> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.read_stream(
                    &self.backend_args,
                    self
                ).await
            }
        ).await?
    }

    /// Opens a stream that writes to this file following `write_mode`.  The write is only complete
    /// once the caller calls `shutdown().await` on the returned writer.
    ///
    /// Required capabilities: Writable and Streamable
    pub async fn write_stream(
        &self,
        write_mode: WriteMode
    ) -> anyhow::Result<VirtualWriter> {
        NebFs::use_backend_box_async(
            &self.backend,
            async |backend| {
                backend.write_stream(
                    &self.backend_args,
                    self,
                    write_mode
                ).await
            }
        ).await?
    }
}

impl From<&str> for VirtualFile {
    fn from(value: &str) -> Self {
        let (backend_str, path_str) = value.split_once("://")
            .unwrap_or_else(|| ("local", &value));

        // parse backend into its name and args
        let mut backend_tokens = backend_str.split(":")
            .into_iter();
        let backend_path_name = backend_tokens.next()
            .unwrap().to_string();
        let backend_args = backend_tokens
            .map(|a| a.to_string())
            .collect::<LinkedList<_>>();

        // convert path to path elements
        let path_elements = path_str.split(['\\', '/'])
            .into_iter()
            .map(|str| {
                match str {
                    ".." => VirtualFilePathElement::ParentDirectory,
                    "." => VirtualFilePathElement::CurrentDirectory,
                    x => VirtualFilePathElement::Path(x.to_string())
                }
            })
            .collect::<LinkedList<_>>();

        VirtualFile {
            backend: backend_path_name,
            backend_args,
            path_elements
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::VirtualFile;

    #[test]
    fn file_path_conv() {
        let str = "s3:my_bucket://.././dir1/dir2/file.txt";
        let file: VirtualFile = str.into();
        println!("File:\n {file:#?}")
    }
}
