# NebFS

Status: work in progress (0.1.0), the API may still change.

An async virtual file system for Rust (and other languages in the future).  Files are addressed with 
virtual paths like `local://./notes/todo.txt` or `https://example.com/data.json`, and every backend 
implements the same `VirtualFileBackend` trait, so local files and remote files are read, written, 
listed and streamed the same way.

## Building

The library lives in the [`nebfs/`](nebfs) crate.  It uses Rust 2024 and `std::range::Range`, so it
needs a recent stable toolchain.

```bash
cd nebfs
cargo build
cargo test
```

Runnable examples are in [`nebfs/examples/`](nebfs/examples):

```bash
cargo run --example local   # every local operation, inside a scratch directory
cargo run --example http    # read operations against https://example.com/ (needs network)
```

To use it from another project, add it as a git dependency:

```toml
[dependencies]
nebfs = { git = "https://github.com/DaylightNebula/nebfs", branch = "v2" }
```

## Virtual paths

A virtual path has the form `backend[:arg:arg...]://path`:

| Path | Backend | Resolves to |
|---|---|---|
| `local://./notes/todo.txt` | `local` | `notes/todo.txt` relative to the current directory |
| `local://../shared/a.txt` | `local` | `../shared/a.txt` relative to the current directory |
| `https://example.com/dir/file.txt` | `https` | `https://example.com/dir/file.txt` |
| `notes/todo.txt` | `local` | Paths without a backend fall back to `local` |

`.` and `..` elements are resolved by the backend.  Both `/` and `\` separate path elements.

## Backends

| Backend | Type | Registered automatically | Read | Write | List | Stream |
|---|---|:-:|:-:|:-:|:-:|:-:|
| Local disk (tokio) | `LocalFileBackend` | yes, as `local` | yes | yes | yes | read and write |
| HTTP(S) (reqwest) | `HttpBackend` | no | yes | no | no | read only |

Each backend reports what it supports through `capabilities()`, which returns `BackendCapabilities`
flags: `READABLE`, `WRITABLE`, `INDEXABLE` and `STREAMABLE`.  Operations a backend doesn't support
return an error such as `Writing not supported by this backend` or
`Indexing not supported by this backend`.

The `VirtualFileBackend` operations are:

| Method | Required capabilities | What it does |
|---|---|---|
| `metadata` | none | File or directory, size and last modified time |
| `read` | `READABLE` | Whole file, or only a byte range |
| `write` | `WRITABLE` | Whole file, controlled by `WriteMode` (`CREATE_IF_NOT_EXISTS`, `APPEND`) |
| `delete` | `WRITABLE` | A file, or a directory recursively |
| `create_dir` | `WRITABLE` | A directory and any missing parents |
| `mv` / `copy` | `READABLE`, `WRITABLE` | Files or whole directories |
| `list_dir` | `INDEXABLE` | Entries in a directory |
| `read_stream` | `READABLE`, `STREAMABLE` | `AsyncRead` over the file |
| `write_stream` | `WRITABLE`, `STREAMABLE` | `AsyncWrite` into the file, complete once `shutdown()` is awaited |

### HTTP backend notes

- The name an `HttpBackend` is registered under is also its URL scheme, so register it as `"https"`
  (or `"http"`).
- `metadata` uses a `HEAD` request.  Every URL that answers is reported as a file, and size and
  modified time are `None` when the server leaves out `Content-Length` or `Last-Modified`.
- Range reads send a `Range` header.  Servers that ignore it still work: the range is cut out of the
  full response.

## Examples

### Local files

The `local` backend is registered automatically.  Borrow it with `NebFs::use_backend_async`:

```rust
use nebfs::{LocalFileBackend, NebFs, Params, VirtualFile, VirtualFileBackend, WriteMode};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    NebFs::use_backend_async::<LocalFileBackend, _, _>("local", async |backend: &LocalFileBackend| {
        let params = Params::new();
        let file: VirtualFile = "local://./hello.txt".into();

        // write the file, creating it if needed, then read it back
        backend
            .write(&params, &file, b"Hello, nebfs!", WriteMode::CREATE_IF_NOT_EXISTS)
            .await?;
        let bytes = backend
            .read(&params, &file, None)
            .await?;
        println!("{}", String::from_utf8_lossy(&bytes));

        anyhow::Ok(())
    })
    .await??;

    Ok(())
}
```

### Range reads

Pass a range to `read` to get only part of a file.  A range that runs past the end of the file is
cut short instead of failing:

```rust
let first_five = backend
    .read(&params, &file, Some((0..5).into()))
    .await?;
```

### Streaming

Streams avoid loading large files into memory.  A write stream is only complete once `shutdown()`
has been awaited:

```rust
use tokio::io::{AsyncReadExt, AsyncWriteExt};

// write a file through a stream
let mut writer = backend
    .write_stream(&params, &file, WriteMode::CREATE_IF_NOT_EXISTS)
    .await?;
writer
    .write_all(b"streamed data")
    .await?;
writer
    .shutdown()
    .await?;

// read it back through a stream
let mut reader = backend
    .read_stream(&params, &file)
    .await?;
let mut contents = String::new();
reader
    .read_to_string(&mut contents)
    .await?;
```

### HTTP

Only the local backend is registered automatically.  Register an `HttpBackend` before using it,
optionally with headers sent on every request:

```rust
use nebfs::{HttpBackend, NebFs, Params, VirtualFile, VirtualFileBackend};
use nebfs::header::{HeaderMap, HeaderValue, USER_AGENT};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // register an https backend, its name doubles as the URL scheme
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static("my-app"));
    NebFs::register_backend(HttpBackend::new("https", headers)?)?;

    NebFs::use_backend_async::<HttpBackend, _, _>("https", async |backend: &HttpBackend| {
        let params = Params::new();
        let page: VirtualFile = "https://example.com/".into();

        let metadata = backend
            .metadata(&params, &page)
            .await?;
        let bytes = backend
            .read(&params, &page, None)
            .await?;
        println!("{} bytes, last modified {:?}", bytes.len(), metadata.last_modified());

        anyhow::Ok(())
    })
    .await??;

    Ok(())
}
```

### Implementing a custom backend

Implement `VirtualFileBackend` (see [`nebfs/src/backend.rs`](nebfs/src/backend.rs)) with
`#[async_trait]`, return the operations it supports from `capabilities()`, and register it with
`NebFs::register_backend`.  Operations the backend can't support should return an error rather than
panic.  [`nebfs/src/backend/http.rs`](nebfs/src/backend/http.rs) is a small read-only example.
