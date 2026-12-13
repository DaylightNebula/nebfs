use std::{collections::LinkedList, time::SystemTime};

use derive_more::Constructor;
use getset::{CopyGetters, Getters};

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
#[derive(Debug, Clone, Getters)]
pub struct VirtualFile {
    #[getset(get = "pub")]
    backend: String,
    #[getset(get = "pub")]
    backend_args: LinkedList<String>,
    #[getset(get = "pub")]
    path_elements: LinkedList<VirtualFilePathElement>
}

impl VirtualFile {
    pub fn new(backend: String, backend_args: LinkedList<String>, path_elements: LinkedList<VirtualFilePathElement>) -> Self {
        Self { backend, backend_args, path_elements }
    }

    pub fn append(&mut self, element: VirtualFilePathElement) {
        self.path_elements.push_back(element);
    }

    pub fn extend(&mut self, iter: impl Iterator<Item = VirtualFilePathElement>) {
        self.path_elements.extend(iter);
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
