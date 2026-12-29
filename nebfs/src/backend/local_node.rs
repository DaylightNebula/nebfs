use std::{future::Future, io::{Cursor, Error as IoError}, pin::Pin, range::Range, task::{Context, Poll, ready}, time::{Duration, SystemTime}};

use anyhow::Context as _;
use async_trait::async_trait;
use futures_util::stream;
use js_sys::{Array, Object, Promise, Reflect, Uint8Array};
use send_wrapper::SendWrapper;
use tokio::io::{AsyncWrite, BufWriter};
use tokio_util::io::StreamReader;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};

use super::local_web::js_property;
use crate::{BackendCapabilities, FileMetadata, Params, PathElement, Reader, VirtualFile, VirtualFileBackend, WriteMode, Writer};

/// Most bytes requested from Node in a single read.
const CHUNK_SIZE: usize = 64 * 1024;

// These are only called on objects looked up at runtime.  Importing the modules by name instead
// would stop the wasm build from loading in browsers.
#[wasm_bindgen]
extern "C" {
    /// Node's `fs/promises` module.
    type NodeFs;

    #[wasm_bindgen(method)]
    fn stat(this: &NodeFs, path: &str) -> Promise;
    #[wasm_bindgen(method, js_name = readFile)]
    fn read_file(this: &NodeFs, path: &str) -> Promise;
    #[wasm_bindgen(method)]
    fn open(this: &NodeFs, path: &str, flags: u32) -> Promise;
    #[wasm_bindgen(method)]
    fn rm(this: &NodeFs, path: &str, options: &Object) -> Promise;
    #[wasm_bindgen(method)]
    fn mkdir(this: &NodeFs, path: &str, options: &Object) -> Promise;
    #[wasm_bindgen(method)]
    fn rename(this: &NodeFs, from: &str, to: &str) -> Promise;
    #[wasm_bindgen(method)]
    fn cp(this: &NodeFs, from: &str, to: &str, options: &Object) -> Promise;
    #[wasm_bindgen(method)]
    fn readdir(this: &NodeFs, path: &str) -> Promise;
    #[wasm_bindgen(method, getter)]
    fn constants(this: &NodeFs) -> OpenFlags;

    /// Platform specific flags for `NodeFs::open`.
    type OpenFlags;

    #[wasm_bindgen(method, getter, js_name = O_RDONLY)]
    fn read_only(this: &OpenFlags) -> u32;
    #[wasm_bindgen(method, getter, js_name = O_WRONLY)]
    fn write_only(this: &OpenFlags) -> u32;
    #[wasm_bindgen(method, getter, js_name = O_CREAT)]
    fn create(this: &OpenFlags) -> u32;
    #[wasm_bindgen(method, getter, js_name = O_APPEND)]
    fn append(this: &OpenFlags) -> u32;
    #[wasm_bindgen(method, getter, js_name = O_TRUNC)]
    fn truncate(this: &OpenFlags) -> u32;

    /// Node's `path` module.
    type NodePath;

    #[wasm_bindgen(method, catch)]
    fn resolve(this: &NodePath, path: &str) -> Result<String, JsValue>;

    /// Result of `NodeFs::stat`.
    type Stats;

    #[wasm_bindgen(method, js_name = isDirectory)]
    fn is_directory(this: &Stats) -> bool;
    #[wasm_bindgen(method, js_name = isFile)]
    fn is_file(this: &Stats) -> bool;
    #[wasm_bindgen(method, getter)]
    fn size(this: &Stats) -> f64;
    #[wasm_bindgen(method, getter, js_name = mtimeMs)]
    fn modified_ms(this: &Stats) -> f64;

    /// Open file returned by `NodeFs::open`.
    type FileHandle;

    #[wasm_bindgen(method)]
    fn read(this: &FileHandle, buffer: &Uint8Array, offset: u32, length: u32, position: JsValue) -> Promise;
    #[wasm_bindgen(method, js_name = writeFile)]
    fn write_all(this: &FileHandle, bytes: &Uint8Array) -> Promise;
    #[wasm_bindgen(method)]
    fn close(this: &FileHandle) -> Promise;

    /// Result of `FileHandle::read`.
    type ReadResult;

    #[wasm_bindgen(method, getter, js_name = bytesRead)]
    fn bytes_read(this: &ReadResult) -> u32;
}

/// Local backend for wasm running in Node, using the real file system through `fs/promises`.
///
/// Relative paths start at the working directory of the Node process.
///
/// Fields:
/// * fs: Node's `fs/promises` module.
/// * path: Node's `path` module, which follows the path rules of the operating system.
pub struct NodeFileBackend {
    fs: SendWrapper<NodeFs>,
    path: SendWrapper<NodePath>
}

impl NodeFileBackend {
    /// Creates the backend, or returns an error when not running in Node.
    pub(crate) fn new() -> anyhow::Result<Self> {
        let fs = node_builtin("node:fs/promises")
            .context("Node's file system is not available in this runtime")?;
        let path = node_builtin("node:path")
            .context("Node's path module is not available in this runtime")?;

        Ok(Self {
            fs: SendWrapper::new(fs.unchecked_into()),
            path: SendWrapper::new(path.unchecked_into())
        })
    }

    /// Resolves `v_file` to an absolute path, following `.` and `..` elements.
    fn resolve_path(&self, v_file: &VirtualFile) -> anyhow::Result<String> {
        let elements: Vec<&str> = v_file
            .path_elements()
            .iter()
            .map(|elem| match elem {
                PathElement::CurrentDirectory => ".",
                PathElement::ParentDirectory => "..",
                PathElement::Path(elem) => elem.as_str()
            })
            .collect();

        // an empty path is invalid natively too, and must not turn into the working directory
        anyhow::ensure!(elements != [""], "Path is empty");

        // a drive on its own needs a slash, otherwise Windows uses that drive's working directory
        let mut path = elements.join("/");
        if elements.len() == 1 && path.ends_with(':') {
            path.push('/');
        }

        self.path
            .resolve(&path)
            .map_err(js_error)
            .with_context(|| format!("Failed to resolve {path:?}"))
    }

    /// Opens the file at `path` with the given open flags.
    async fn open(&self, path: &str, flags: u32) -> anyhow::Result<NodeFile> {
        let handle = wait(self.fs.open(path, flags))
            .await
            .with_context(|| format!("Failed to open {path:?}"))?;
        Ok(NodeFile { handle })
    }

    /// Opens the file at `path` for writing, following `write_mode`.
    async fn open_for_write(&self, path: &str, write_mode: WriteMode) -> anyhow::Result<NodeFile> {
        let constants = self.fs.constants();
        let mut flags = constants.write_only();

        // append and truncate are exclusive
        flags |= if write_mode.contains(WriteMode::APPEND) { constants.append() } else { constants.truncate() };
        if write_mode.contains(WriteMode::CREATE_IF_NOT_EXISTS) {
            flags |= constants.create();
        }

        self.open(path, flags).await
    }
}

#[async_trait]
impl VirtualFileBackend for NodeFileBackend {
    fn as_any(&self) -> &dyn std::any::Any { self }
    fn path_name(&self) -> &'static str { "local" }
    fn display_name(&self) -> String { "Local Files".to_string() }
    fn capabilities(&self) -> BackendCapabilities { BackendCapabilities::all() }

    async fn metadata(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<FileMetadata> {
        SendWrapper::new(async move {
            let path = self.resolve_path(v_file)?;
            let stats: Stats = wait(self.fs.stat(&path))
                .await
                .with_context(|| format!("Failed to read metadata of {path:?}"))?;

            // only files report a size and modified time, like the native backend
            let is_file = stats.is_file();
            let size = is_file.then(|| stats.size() as usize);
            let last_modified = Duration::try_from_secs_f64(stats.modified_ms() / 1000.0)
                .ok()
                .filter(|_| is_file)
                .map(|since_epoch| SystemTime::UNIX_EPOCH + since_epoch);

            Ok(FileMetadata::new(stats.is_directory(), is_file, size, last_modified))
        }).await
    }

    async fn read(
        &self,
        _params: &Params,
        v_file: &VirtualFile,
        range: Option<Range<usize>>
    ) -> anyhow::Result<Vec<u8>> {
        SendWrapper::new(async move {
            let path = self.resolve_path(v_file)?;

            // without a range the whole file is read in one call
            let Some(range) = range else {
                let bytes: Uint8Array = wait(self.fs.read_file(&path))
                    .await
                    .with_context(|| format!("Failed to read {path:?}"))?;
                return Ok(bytes.to_vec());
            };
            anyhow::ensure!(
                range.start <= range.end,
                "Invalid range {}..{} when reading {path:?}",
                range.start,
                range.end
            );

            // read until the end of the range, stopping early if the file ends first
            let file = self.open(&path, self.fs.constants().read_only()).await?;
            let mut content = Vec::new();
            let mut position = range.start;
            while position < range.end {
                let chunk = file
                    .read_chunk(CHUNK_SIZE.min(range.end - position), Some(position))
                    .await
                    .with_context(|| format!("Failed to read {path:?}"))?;
                if chunk.is_empty() { break; }
                position += chunk.len();
                content.extend(chunk);
            }

            Ok(content)
        }).await
    }

    async fn write(
        &self,
        _params: &Params,
        v_file: &VirtualFile,
        bytes: &[u8],
        write_mode: WriteMode
    ) -> anyhow::Result<()> {
        SendWrapper::new(async move {
            let path = self.resolve_path(v_file)?;
            let file = self.open_for_write(&path, write_mode).await?;
            wait::<JsValue>(file.handle.write_all(&Uint8Array::from(bytes)))
                .await
                .with_context(|| format!("Failed to write to {path:?}"))?;

            Ok(())
        }).await
    }

    async fn delete(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<()> {
        SendWrapper::new(async move {
            let path = self.resolve_path(v_file)?;
            wait::<JsValue>(self.fs.rm(&path, &options(&["recursive"])?))
                .await
                .with_context(|| format!("Failed to delete {path:?}"))?;

            Ok(())
        }).await
    }

    async fn mkdirs(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<()> {
        SendWrapper::new(async move {
            let path = self.resolve_path(v_file)?;
            wait::<JsValue>(self.fs.mkdir(&path, &options(&["recursive"])?))
                .await
                .with_context(|| format!("Failed to create directory {path:?}"))?;

            Ok(())
        }).await
    }

    async fn mv(
        &self,
        _params: &Params,
        from: &VirtualFile,
        to: &VirtualFile
    ) -> anyhow::Result<()> {
        SendWrapper::new(async move {
            let from_path = self.resolve_path(from)?;
            let to_path = self.resolve_path(to)?;
            wait::<JsValue>(self.fs.rename(&from_path, &to_path))
                .await
                .with_context(|| format!("Failed to move {from_path:?} to {to_path:?}"))?;

            Ok(())
        }).await
    }

    async fn copy(
        &self,
        _params: &Params,
        from: &VirtualFile,
        to: &VirtualFile
    ) -> anyhow::Result<()> {
        SendWrapper::new(async move {
            let from_path = self.resolve_path(from)?;
            let to_path = self.resolve_path(to)?;

            // dereference copies the contents of symlinks, like the native backend
            wait::<JsValue>(self.fs.cp(&from_path, &to_path, &options(&["recursive", "dereference"])?))
                .await
                .with_context(|| format!("Failed to copy {from_path:?} to {to_path:?}"))?;

            Ok(())
        }).await
    }

    async fn list_dir(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<Vec<VirtualFile>> {
        SendWrapper::new(async move {
            let path = self.resolve_path(v_file)?;
            let names: Array = wait(self.fs.readdir(&path))
                .await
                .with_context(|| format!("Failed to read directory {path:?}"))?;

            // each entry is the directory's path with the file name added
            names
                .iter()
                .map(|name| {
                    let name = name
                        .as_string()
                        .context("File name failed to convert to string")?;
                    let mut file = v_file.clone();
                    file
                        .path_elements_mut()
                        .push_back(PathElement::Path(name));
                    Ok(file)
                })
                .collect()
        }).await
    }

    async fn read_stream(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<Reader> {
        SendWrapper::new(async move {
            let path = self.resolve_path(v_file)?;
            let file = self.open(&path, self.fs.constants().read_only()).await?;

            // read one chunk at a time, an empty chunk marks the end of the file
            let chunks = stream::try_unfold(file, |file| async move {
                let chunk = file
                    .read_chunk(CHUNK_SIZE, None)
                    .await
                    .map_err(IoError::other)?;
                Ok::<_, IoError>((!chunk.is_empty()).then(|| (Cursor::new(chunk), file)))
            });

            Ok(Box::new(StreamReader::new(SendWrapper::new(Box::pin(chunks)))) as Reader)
        }).await
    }

    async fn write_stream(
        &self,
        _params: &Params,
        v_file: &VirtualFile,
        write_mode: WriteMode
    ) -> anyhow::Result<Writer> {
        SendWrapper::new(async move {
            let path = self.resolve_path(v_file)?;
            let file = self.open_for_write(&path, write_mode).await?;
            let writer = NodeFileWriter { file: SendWrapper::new(file), pending: None };

            Ok(Box::new(BufWriter::new(writer)) as Writer)
        }).await
    }
}

/// Open file that is closed when dropped.
///
/// Fields:
/// * handle: Node's handle to the open file.
struct NodeFile {
    handle: FileHandle
}

impl NodeFile {
    /// Reads up to `len` bytes, from `position` or from where the last read ended.  Returns an
    /// empty chunk at the end of the file.
    async fn read_chunk(&self, len: usize, position: Option<usize>) -> anyhow::Result<Vec<u8>> {
        let len = len as u32;
        let position = position.map_or(JsValue::NULL, |position| JsValue::from_f64(position as f64));
        let buffer = Uint8Array::new_with_length(len);
        let result: ReadResult = wait(self.handle.read(&buffer, 0, len, position)).await?;

        Ok(buffer.subarray(0, result.bytes_read()).to_vec())
    }
}

impl Drop for NodeFile {
    fn drop(&mut self) {
        // drop can't wait or return an error, so close in the background and ignore failures
        let closing = JsFuture::from(self.handle.close());
        spawn_local(async move { let _ = closing.await; });
    }
}

/// Adapts a `NodeFile` into an `AsyncWrite`, running one write at a time.
///
/// Fields:
/// * file: File being written to.
/// * pending: The write in progress, if any.
struct NodeFileWriter {
    file: SendWrapper<NodeFile>,
    pending: Option<SendWrapper<JsFuture>>
}

impl AsyncWrite for NodeFileWriter {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        // finish the previous write first, which also reports its error
        ready!(self.as_mut().poll_flush(cx))?;

        // the bytes are copied into JS memory, so `buf` doesn't need to outlive this call
        let write = self.file.handle.write_all(&Uint8Array::from(buf));
        self.pending = Some(SendWrapper::new(JsFuture::from(write)));
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let Some(pending) = &mut self.pending
            else { return Poll::Ready(Ok(())) };
        let result = ready!(Pin::new(&mut **pending).poll(cx));
        self.pending = None;

        Poll::Ready(result
            .map(|_| ())
            .map_err(|err| IoError::other(js_error(err))))
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.poll_flush(cx)
    }
}

/// Looks up one of Node's built-in modules, returning `None` in other runtimes.
fn node_builtin(name: &str) -> Option<JsValue> {
    let process = js_property(&js_sys::global(), "process").ok()?;
    let get_builtin = js_property(&process, "getBuiltinModule").ok()?;
    if !get_builtin.is_function() { return None; }

    get_builtin
        .unchecked_into::<js_sys::Function>()
        .call1(&process, &name.into())
        .ok()
        .filter(JsValue::is_object)
}

/// Waits for a promise from Node and treats its value as a `T`, without checking its type.
async fn wait<T: JsCast>(promise: Promise) -> anyhow::Result<T> {
    JsFuture::from(promise)
        .await
        .map(JsCast::unchecked_into)
        .map_err(js_error)
}

/// Converts a JavaScript error, keeping only its message since JS values can't leave their thread.
fn js_error(err: JsValue) -> anyhow::Error {
    let message = js_property(&err, "message")
        .ok()
        .and_then(|message| message.as_string())
        .unwrap_or_else(|| format!("{err:?}"));
    anyhow::anyhow!(message)
}

/// Builds an options object with each of `names` set to `true`.
fn options(names: &[&str]) -> anyhow::Result<Object> {
    let options = Object::new();
    for name in names {
        Reflect::set(&options, &(*name).into(), &JsValue::TRUE).map_err(js_error)?;
    }
    Ok(options)
}
