use std::sync::OnceLock;

use anyhow::{Context, anyhow};
use mutual::{RelaxedMutex, SharedData};
use wasm_bindgen::prelude::*;

use crate::{
    BinaryFuture, BoolFuture, EmptyFuture, FileList, FileListFuture, FileSystem, FileSystemRef,
    TextFuture
};

static NODE_FILE_SYSTEM: OnceLock<RelaxedMutex<Box<dyn FileSystem>>> = OnceLock::new();

/// Returns a handle to the shared [`NodeFileSystem`].
///
/// The backend is created on first use and shared by every handle after that, so handles are cheap
/// to open.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen)]
pub fn node_file_system() -> FileSystemRef {
    let mutex = NODE_FILE_SYSTEM
        .get_or_init(|| RelaxedMutex::new(Box::new(NodeFileSystem)));
    return FileSystemRef::new(mutex.lock_ref());
}

/// [`FileSystem`] backed by Node's `node:fs/promises`, for wasm builds
/// running under Node rather than a browser. Read, write, rename, directory
/// creation, directory listing and existence checks are supported; writes
/// create missing parent directories. Streaming is not supported.
pub struct NodeFileSystem;

#[wasm_bindgen(module = "node:fs/promises")]
extern "C" {
    #[wasm_bindgen(js_name = readFile, catch)]
    async fn read_file(path: &str) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = readFile, catch)]
    async fn read_file_with_encoding(path: &str, encoding: &str) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = writeFile, catch)]
    async fn write_file(path: &str, data: &JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = mkdir, catch)]
    async fn mkdir(path: &str, options: &JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = readdir, catch)]
    async fn readdir(path: &str, options: &JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = stat, catch)]
    async fn stat(path: &str) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = rename, catch)]
    async fn rename_path(from: &str, to: &str) -> Result<JsValue, JsValue>;
}

#[wasm_bindgen]
extern "C" {
    /// A `fs.Dirent` returned by `readdir` with `withFileTypes: true`.
    type Dirent;

    #[wasm_bindgen(method, getter)]
    fn name(this: &Dirent) -> String;

    #[wasm_bindgen(method, js_name = isDirectory)]
    fn is_directory(this: &Dirent) -> bool;
}

impl FileSystem for NodeFileSystem {
    fn read_bytes(&self, path: String) -> BinaryFuture {
        Box::pin(async move {
            let buffer = read_file(&path).await.map_err(js_err)?;
            Ok(js_sys::Uint8Array::new(&buffer).to_vec())
        })
    }

    fn read_text(&self, path: String) -> TextFuture {
        Box::pin(async move {
            let text = read_file_with_encoding(&path, "utf8").await.map_err(js_err)?;
            text.as_string().context("file text was not a string")
        })
    }

    fn write_bytes(&self, path: String, bytes: Vec<u8>) -> EmptyFuture {
        Box::pin(async move {
            create_parents(&path).await?;
            let data = js_sys::Uint8Array::from(bytes.as_slice());
            write_file(&path, &data).await.map_err(js_err)?;
            Ok(())
        })
    }

    fn write_text(&self, path: String, text: String) -> EmptyFuture {
        Box::pin(async move {
            create_parents(&path).await?;
            write_file(&path, &JsValue::from_str(&text))
                .await
                .map_err(js_err)?;
            Ok(())
        })
    }

    fn rename(&self, from: String, to: String) -> EmptyFuture {
        Box::pin(async move {
            rename_path(&from, &to)
                .await
                .map_err(js_err)
                .with_context(|| format!("renaming {from} to {to}"))?;
            Ok(())
        })
    }

    fn create_dir_all(&self, path: String) -> EmptyFuture {
        Box::pin(async move {
            mkdir(&path, &recursive_options()?)
                .await
                .map_err(js_err)
                .with_context(|| format!("creating directory {path}"))?;
            Ok(())
        })
    }

    fn list_dir(&self, path: String) -> FileListFuture {
        Box::pin(async move {
            // read the entries with their types so directories can be told apart
            let options = js_sys::Object::new();
            js_sys::Reflect::set(&options, &"withFileTypes".into(), &JsValue::TRUE)
                .map_err(js_err)?;
            let entries = readdir(&path, &options)
                .await
                .map_err(js_err)
                .with_context(|| format!("listing directory {path}"))?;

            // split the entries into directories and everything else
            let mut list = FileList { directories: Vec::new(), files: Vec::new() };
            for entry in js_sys::Array::from(&entries).iter() {
                let entry: Dirent = entry.unchecked_into();
                if entry.is_directory() {
                    list.directories.push(entry.name());
                } else {
                    list.files.push(entry.name());
                }
            }
            Ok(list)
        })
    }

    fn exists(&self, path: String) -> BoolFuture {
        Box::pin(async move {
            match stat(&path).await {
                Ok(_) => Ok(true),
                Err(err) if error_code(&err).as_deref() == Some("ENOENT") => Ok(false),
                Err(err) => Err(js_err(err)).with_context(|| format!("checking {path}"))
            }
        })
    }
}

/// Creates the parent directories of `path`, if it has any.
async fn create_parents(path: &str) -> anyhow::Result<()> {
    let Some(parent) = path.rsplit_once('/').map(|(parent, _)| parent) else {
        return Ok(());
    };
    if parent.is_empty() {
        return Ok(());
    }

    mkdir(parent, &recursive_options()?).await.map_err(js_err)?;
    Ok(())
}

/// Builds the `{ recursive: true }` options object `mkdir` takes.
fn recursive_options() -> anyhow::Result<JsValue> {
    let options = js_sys::Object::new();
    js_sys::Reflect::set(&options, &"recursive".into(), &JsValue::TRUE).map_err(js_err)?;
    Ok(options.into())
}

/// Reads the `code` property (e.g. `ENOENT`) off a Node error, if it has one.
fn error_code(err: &JsValue) -> Option<String> {
    js_sys::Reflect::get(err, &"code".into())
        .ok()
        .and_then(|code| code.as_string())
}

/// Converts a thrown JS value into an [`anyhow::Error`].
fn js_err(value: JsValue) -> anyhow::Error {
    anyhow!("{:?}", value)
}
