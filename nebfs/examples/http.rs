//! Registers an HTTPS backend and walks through its read operations against a public page.
//!
//! Run with `cargo run --example http`.  This needs network access.  An HTTPS backend is
//! registered automatically, but this replaces it with one that sends a custom header.

use nebfs::{HttpBackend, NebFs, Params, VirtualFile, VirtualFileBackend, WriteMode};
use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use tokio::io::AsyncReadExt;

/// Page every operation is run against.
const URL: &str = "https://example.com/";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // replace the default https backend, its path name doubles as the URL scheme
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static("nebfs-example"));
    NebFs::register_backend(HttpBackend::new("https", headers)?)?;

    // borrow the registered backend to run the example
    NebFs::use_backend_async::<HttpBackend, _, _>("https", async |backend: &HttpBackend| {
        run(backend).await
    })
    .await??;

    Ok(())
}

/// Runs each HTTP operation in turn, printing what it did.
async fn run(backend: &HttpBackend) -> anyhow::Result<()> {
    let params = Params::new();
    let page: VirtualFile = URL.into();
    let capabilities: Vec<&str> = backend
        .capabilities()
        .iter_names()
        .map(|(name, _)| name)
        .collect();
    println!("Backend: {} {capabilities:?}", backend.display_name());

    // a HEAD request supplies the metadata, headers the server leaves out come back as None
    let metadata = backend
        .metadata(&params, &page)
        .await?;
    println!(
        "{URL}: file={} dir={} size={:?} modified={:?}",
        metadata.is_file(),
        metadata.is_dir(),
        metadata.size(),
        metadata.last_modified()
    );

    // download the whole page, then only its first 64 bytes using a Range request
    let whole = backend
        .read(&params, &page, None)
        .await?;
    println!("Whole page is {} bytes", whole.len());
    let start = backend
        .read(&params, &page, Some((0..64).into()))
        .await?;
    println!("Bytes 0..64: {:?}", String::from_utf8_lossy(&start));

    // stream the page in small reads instead of buffering it all at once
    let mut reader = backend
        .read_stream(&params, &page)
        .await?;
    let mut buf = [0u8; 256];
    let mut total = 0;
    let mut reads = 0;
    loop {
        let len = reader
            .read(&mut buf)
            .await?;
        if len == 0 {
            break;
        }
        total += len;
        reads += 1;
    }
    println!("Streamed {total} bytes in {reads} reads");

    // writing and indexing operations are not supported and return an error
    let other: VirtualFile = "https://example.com/copy.html".into();
    let unsupported = [
        ("write", backend.write(&params, &page, b"data", WriteMode::CREATE_IF_NOT_EXISTS).await.err()),
        ("delete", backend.delete(&params, &page).await.err()),
        ("mkdirs", backend.mkdirs(&params, &page).await.err()),
        ("mv", backend.mv(&params, &page, &other).await.err()),
        ("copy", backend.copy(&params, &page, &other).await.err()),
        ("list_dir", backend.list_dir(&params, &page).await.err()),
        ("write_stream", backend.write_stream(&params, &page, WriteMode::empty()).await.err())
    ];
    for (name, err) in unsupported {
        match err {
            Some(err) => println!("{name}: {err}"),
            None => println!("{name}: unexpectedly succeeded")
        }
    }

    Ok(())
}
