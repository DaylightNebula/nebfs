use std::{collections::LinkedList, range::Range};

use anyhow::Context;
use async_trait::async_trait;
use derive_more::Constructor;
use getset::{Getters, MutGetters, Setters};
use mutual::mapref::one::Ref;

use crate::{BackendCapabilities, File, NebFs, VirtualFileBackend, FileMetadata, PathElement, Reader, Writer, WriteMode};

/// The structure equivalent of a file path like "local://./../directory/file.txt"
/// or "s3:<bucket>://dir1/dir2/rome.png", if a path is provided that does not have
/// a backend string like "./dir1/dir2/file.json", the local file backend will be
/// assumed for backwards compatibility.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord, Getters, MutGetters, Setters, Constructor)]
pub struct VirtualFile {
    #[getset(get = "pub", set = "pub")]
    backend: String,
    #[getset(get = "pub", get_mut = "pub")]
    backend_args: LinkedList<String>,
    #[getset(get = "pub", get_mut = "pub")]
    path_elements: LinkedList<PathElement>
}

#[async_trait]
impl File for VirtualFile {
    fn parent(&self) -> anyhow::Result<Self> {
        let mut elements = self.path_elements().clone();
        elements.pop_back();
        Ok(Self::new(self.backend().clone(), self.backend_args().clone(), elements))
    }

    fn append(&mut self, element: PathElement) {
        self.path_elements.push_back(element);
    }

    fn extend(&mut self, iter: impl Iterator<Item = PathElement>) {
        self.path_elements.extend(iter);
    }

    fn backend_ref(&self) -> anyhow::Result<Ref<'static, &'static str, Box<dyn VirtualFileBackend>>> {
        crate::backends
            .get(self.backend.as_str())
            .context("Failed to find backend associated with given path name")
    }

    fn backend_capabilities(&self) -> anyhow::Result<BackendCapabilities> {
        NebFs::use_backend_box(&self.backend, |backend| backend.capabilities())
    }

    async fn metadata(&self) -> anyhow::Result<FileMetadata> {
        self
            .backend_ref()?
            .metadata(&self.backend_args, self)
            .await
    }

    async fn read(
        &self,
        range: Option<Range<usize>>
    ) -> anyhow::Result<Vec<u8>> {
        self
            .backend_ref()?
            .read(&self.backend_args, self, range)
            .await
    }

    async fn read_string(
        &self,
        range: Option<Range<usize>>
    ) -> anyhow::Result<String> {
        self
            .backend_ref()?
            .read_string(&self.backend_args, self, range)
            .await
    }

    async fn write(
        &self,
        bytes: &[u8],
        write_mode: WriteMode
    ) -> anyhow::Result<()> {
        self
            .backend_ref()?
            .write(&self.backend_args, self, bytes, write_mode)
            .await
    }

    async fn write_string(
        &self,
        string: &str,
        write_mode: WriteMode
    ) -> anyhow::Result<()> {
        self
            .backend_ref()?
            .write_string(&self.backend_args, self, string, write_mode)
            .await
    }

    async fn delete(&self) -> anyhow::Result<()> {
        self
            .backend_ref()?
            .delete(&self.backend_args, self)
            .await
    }

    async fn mkdirs(&self) -> anyhow::Result<()> {
        self
            .backend_ref()?
            .mkdirs(&self.backend_args, self)
            .await
    }

    async fn mv(
        &self,
        to: &Self
    ) -> anyhow::Result<()> {
        self
            .backend_ref()?
            .mv(&self.backend_args, self, to)
            .await
    }

    async fn copy(
        &self,
        to: &Self
    ) -> anyhow::Result<()> {
        self
            .backend_ref()?
            .copy(&self.backend_args, self, to)
            .await
    }

    async fn list_dir(&self) -> anyhow::Result<Vec<Self>> {
        self
            .backend_ref()?
            .list_dir(&self.backend_args, self)
            .await
    }

    async fn read_stream(&self) -> anyhow::Result<Reader> {
        self
            .backend_ref()?
            .read_stream(&self.backend_args, self)
            .await
    }

    async fn write_stream(
        &self,
        write_mode: WriteMode
    ) -> anyhow::Result<Writer> {
        self
            .backend_ref()?
            .write_stream(&self.backend_args, self, write_mode)
            .await
    }
}

impl From<&str> for VirtualFile {
    fn from(value: &str) -> Self {
        convert_str_to_virtual_file(value)
    }
}

impl From<String> for VirtualFile {
    fn from(value: String) -> Self {
        convert_str_to_virtual_file(&value)
    }
}

fn convert_str_to_virtual_file(value: &str) -> VirtualFile {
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
                ".." => PathElement::ParentDirectory,
                "." => PathElement::CurrentDirectory,
                x => PathElement::Path(x.to_string())
            }
        })
        .collect::<LinkedList<_>>();

    VirtualFile {
        backend: backend_path_name,
        backend_args,
        path_elements
    }
}
