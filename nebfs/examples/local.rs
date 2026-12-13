//! Walks through every operation of the local file backend inside a scratch directory.
//!
//! Run with `cargo run --example local`.  The scratch directory `nebfs-local-example` is created in
//! the current working directory and removed again at the end.

use nebfs::{LocalFileBackend, NebFs, Params, VirtualFile, VirtualFileBackend, VirtualFilePathElement, WriteMode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Scratch directory all example files are written into, relative to the current directory.
const ROOT: &str = "local://./nebfs-local-example";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // the local backend is registered automatically, so it can be used straight away
    NebFs::use_backend_async::<LocalFileBackend, _, _>("local", async |backend: &LocalFileBackend| {
        run(backend).await
    })
    .await??;

    Ok(())
}

/// Runs each local operation in turn, printing what it did.
async fn run(backend: &LocalFileBackend) -> anyhow::Result<()> {
    let params = Params::new();
    let root = file(ROOT);
    let hello = file(&format!("{ROOT}/hello.txt"));
    let capabilities: Vec<&str> = backend
        .capabilities()
        .iter_names()
        .map(|(name, _)| name)
        .collect();
    println!("Backend: {} {capabilities:?}", backend.display_name());

    // create the scratch directory along with a nested one
    backend
        .create_dir(&params, &file(&format!("{ROOT}/nested")))
        .await?;

    // write a new file, then append a second line to it
    backend
        .write(&params, &hello, b"Hello, nebfs!\n", WriteMode::CREATE_IF_NOT_EXISTS)
        .await?;
    backend
        .write(&params, &hello, b"Second line.\n", WriteMode::APPEND)
        .await?;

    // inspect the file's metadata
    let metadata = backend
        .metadata(&params, &hello)
        .await?;
    println!(
        "hello.txt: file={} dir={} size={:?} modified={:?}",
        metadata.is_file(),
        metadata.is_dir(),
        metadata.size(),
        metadata.last_modified()
    );

    // read the whole file, then only its first five bytes
    let whole = backend
        .read(&params, &hello, None)
        .await?;
    println!("Whole file:\n{}", String::from_utf8_lossy(&whole));
    let start = backend
        .read(&params, &hello, Some((0..5).into()))
        .await?;
    println!("Bytes 0..5: {:?}", String::from_utf8_lossy(&start));

    // copy the file, then move the copy into the nested directory
    let copy = file(&format!("{ROOT}/copy.txt"));
    let moved = file(&format!("{ROOT}/nested/moved.txt"));
    backend
        .copy(&params, &hello, &copy)
        .await?;
    backend
        .mv(&params, &copy, &moved)
        .await?;

    // write a file through a stream, the write only completes on shutdown
    let streamed = file(&format!("{ROOT}/streamed.txt"));
    let mut writer = backend
        .write_stream(&params, &streamed, WriteMode::CREATE_IF_NOT_EXISTS)
        .await?;
    for line in 1..=3 {
        writer
            .write_all(format!("Streamed line {line}\n").as_bytes())
            .await?;
    }
    writer
        .shutdown()
        .await?;

    // read the streamed file back through a stream
    let mut reader = backend
        .read_stream(&params, &streamed)
        .await?;
    let mut contents = String::new();
    reader
        .read_to_string(&mut contents)
        .await?;
    println!("Streamed file:\n{contents}");

    // list the scratch directory and the nested one
    for dir in [&root, &file(&format!("{ROOT}/nested"))] {
        let names: Vec<String> = backend
            .list_dir(&params, dir)
            .await?
            .iter()
            .map(file_name)
            .collect();
        println!("Listing {}: {names:?}", file_name(dir));
    }

    // remove the scratch directory and everything in it
    backend
        .delete(&params, &root)
        .await?;
    println!("Scratch directory exists after delete: {}", backend.metadata(&params, &root).await.is_ok());

    Ok(())
}

/// Parses a virtual path string into a `VirtualFile`.
fn file(path: &str) -> VirtualFile {
    path.into()
}

/// Returns the last path element of `v_file`, or an empty string if it has none.
fn file_name(v_file: &VirtualFile) -> String {
    match v_file.path_elements().back() {
        Some(VirtualFilePathElement::Path(name)) => name.clone(),
        _ => String::new()
    }
}
