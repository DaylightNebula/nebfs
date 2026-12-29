//! Tests for the local backend on wasm in Node: `wasm-pack test --node -- --test node`
#![cfg(target_arch = "wasm32")]

use nebfs::{BackendCapabilities, CachedFile, File, NebFs, NodeFileBackend, VirtualFile, WriteMode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wasm_bindgen_test::wasm_bindgen_test;

/// Contents of this crate's manifest at compile time, to compare against reads through Node.
const MANIFEST: &str = include_str!("../Cargo.toml");

/// Creates an empty scratch directory for one test.
async fn scratch(name: &str) -> anyhow::Result<VirtualFile> {
    let dir: VirtualFile = format!("local://./target/node-tests/{name}").into();
    if dir.metadata().await.is_ok() {
        dir.delete().await?;
    }
    dir.mkdirs().await?;
    Ok(dir)
}

/// Path of `name` inside of `dir`.
fn child(dir: &VirtualFile, name: &str) -> VirtualFile {
    let mut file = dir.clone();
    file.append(nebfs::PathElement::Path(name.to_string()));
    file
}

#[wasm_bindgen_test]
async fn node_backend_is_registered_automatically() -> anyhow::Result<()> {
    NebFs::use_backend("local", |_: &NodeFileBackend| ())?;
    let capabilities = NebFs::use_backend_box("local", |backend| backend.capabilities().bits())?;
    assert_eq!(capabilities, BackendCapabilities::all().bits());
    Ok(())
}

#[wasm_bindgen_test]
async fn reads_real_files_by_relative_and_absolute_path() -> anyhow::Result<()> {
    let absolute = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    for path in ["Cargo.toml", "./Cargo.toml", "local://./src/../Cargo.toml", absolute] {
        let file: VirtualFile = path.into();
        assert_eq!(file.read_string(None).await?, MANIFEST, "{path}");
    }

    let metadata = VirtualFile::from("Cargo.toml").metadata().await?;
    assert!(metadata.is_file() && !metadata.is_dir());
    assert_eq!(metadata.size(), Some(MANIFEST.len()));
    assert!(metadata.last_modified().is_some_and(|time| time > std::time::UNIX_EPOCH));
    Ok(())
}

#[wasm_bindgen_test]
async fn empty_and_missing_paths_fail() {
    assert!(VirtualFile::from("").metadata().await.is_err());
    assert!(VirtualFile::from("").delete().await.is_err());

    let missing = VirtualFile::from("target/node-tests/missing.txt");
    assert!(missing.read(None).await.is_err());
    assert!(missing.delete().await.is_err());
}

#[wasm_bindgen_test]
async fn write_follows_write_mode() -> anyhow::Result<()> {
    let dir = scratch("write").await?;
    let file = child(&dir, "a #1?.txt");

    // without CREATE_IF_NOT_EXISTS missing files are an error
    assert!(file.write(b"x", WriteMode::empty()).await.is_err());
    assert!(file.write(b"x", WriteMode::APPEND).await.is_err());

    // create, append, then truncate
    file.write(b"hello", WriteMode::CREATE_IF_NOT_EXISTS).await?;
    file.write(b" world", WriteMode::APPEND).await?;
    assert_eq!(file.read_string(None).await?, "hello world");
    file.write(b"new", WriteMode::empty()).await?;
    assert_eq!(file.read_string(None).await?, "new");

    dir.delete().await
}

#[wasm_bindgen_test]
async fn range_reads_are_cut_short_at_the_end() -> anyhow::Result<()> {
    let dir = scratch("range").await?;
    let file = child(&dir, "data.bin");
    let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    file.write(&data, WriteMode::CREATE_IF_NOT_EXISTS).await?;

    // cover ranges inside one chunk, across chunks, and past the end of the file
    assert_eq!(file.read(Some((5..10).into())).await?, data[5..10]);
    assert_eq!(file.read(Some((10..150_000).into())).await?, data[10..150_000]);
    assert_eq!(file.read(Some((199_990..usize::MAX).into())).await?, data[199_990..]);
    assert!(file.read(Some((300_000..300_001).into())).await?.is_empty());
    assert!(file.read(Some((7..7).into())).await?.is_empty());

    dir.delete().await
}

#[wasm_bindgen_test]
async fn directories_can_be_listed_copied_moved_and_deleted() -> anyhow::Result<()> {
    let dir = scratch("dirs").await?;
    let source = child(&dir, "source");
    child(&source, "nested").mkdirs().await?;
    child(&child(&source, "nested"), "a.txt").write(b"a", WriteMode::CREATE_IF_NOT_EXISTS).await?;

    // copy keeps the source, move removes it
    let copied = child(&dir, "copied");
    let moved = child(&dir, "moved");
    source.copy(&copied).await?;
    source.mv(&moved).await?;
    assert!(source.metadata().await.is_err());

    // listed files can be used directly
    let mut listed = dir.list_dir().await?;
    listed.sort();
    assert_eq!(listed, [copied, moved]);
    for folder in listed {
        assert!(folder.metadata().await?.is_dir());
        assert_eq!(child(&child(&folder, "nested"), "a.txt").read_string(None).await?, "a");
    }

    dir.delete().await?;
    assert!(dir.metadata().await.is_err());
    Ok(())
}

#[wasm_bindgen_test]
async fn streams_round_trip() -> anyhow::Result<()> {
    let dir = scratch("streams").await?;
    let file = child(&dir, "data.bin");
    let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();

    // mix small and large writes, so both buffered and direct writes are used
    let mut writer = file.write_stream(WriteMode::CREATE_IF_NOT_EXISTS).await?;
    for chunk in data[..1_000].chunks(7) {
        writer.write_all(chunk).await?;
    }
    writer.write_all(&data[1_000..]).await?;
    writer.shutdown().await?;
    assert_eq!(file.read(None).await?, data);

    let mut read = Vec::new();
    file
        .read_stream()
        .await?
        .read_to_end(&mut read)
        .await?;
    assert_eq!(read, data);

    dir.delete().await
}

#[wasm_bindgen_test]
async fn cached_files_can_use_a_local_cache_folder() -> anyhow::Result<()> {
    let dir = scratch("cache").await?;
    let cached = CachedFile::new(dir.clone(), "Cargo.toml".into());
    assert_eq!(cached.read_string(None).await?, MANIFEST);
    assert_eq!(child(&dir, "Cargo.toml").read_string(None).await?, MANIFEST);

    dir.delete().await
}
