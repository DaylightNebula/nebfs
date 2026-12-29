use anyhow::Context;
use lazy_static::lazy_static;
use mutual::DashMap;

pub mod backend;
pub mod file;

pub use backend::*;
pub use file::*;
#[cfg(not(target_arch = "wasm32"))]
use reqwest::header::HeaderMap;

lazy_static! {
    static ref backends: DashMap<&'static str, Box<dyn VirtualFileBackend>> = default_backends();
}

pub struct NebFs;
impl NebFs {
    pub fn register_backend<B: VirtualFileBackend + 'static>(backend: B) -> anyhow::Result<()> {
        if Self::has_backend(backend.path_name()) { anyhow::bail!("") }
        backends.insert(backend.path_name(), Box::new(backend));
        Ok(())
    }

    pub fn has_backend(backend: &str) -> bool {
        backends.contains_key(backend)
    }

    pub fn use_backend<B, F, O>(backend: &str, func: F) -> anyhow::Result<O>
        where B: VirtualFileBackend + 'static,
              F: FnOnce(&B) -> O
    {
        let backend = backends.get(backend)
            .context("Failed to find backend associated with given path name")?;
        let backend = backend.as_any().downcast_ref::<B>()
            .context("Backend path name given does not match generic B")?;
        let result = func(backend);
        Ok(result)
    }

    pub fn use_backend_box<F, O>(backend: &str, func: F) -> anyhow::Result<O>
        where F: FnOnce(&Box<dyn VirtualFileBackend>) -> O
    {
        let backend = backends.get(backend)
            .context("Failed to find backend associated with given path name")?;
        let result = func(&*backend);
        Ok(result)
    }

    pub async fn use_backend_async<B, F, O>(backend: &str, func: F) -> anyhow::Result<O>
        where B: VirtualFileBackend + 'static,
                F: AsyncFnOnce(&B) -> O
    {
        let backend = backends.get(backend)
            .context("Failed to find backend associated with given path name")?;
        let backend = backend.as_any().downcast_ref::<B>()
            .context("Backend path name given does not match generic B")?;
        let result = func(backend).await;
        Ok(result)
    }

    pub async fn use_backend_box_async<F, O>(backend: &str, func: F) -> anyhow::Result<O>
        where F: AsyncFnOnce(&Box<dyn VirtualFileBackend>) -> O
    {
        let backend = backends.get(backend)
            .context("Failed to find backend associated with given path name")?;
        let result = func(&*backend).await;
        Ok(result)
    }
}

/// Creates the backends that are registered automatically.
#[cfg(not(target_arch = "wasm32"))]
fn default_backends() -> DashMap<&'static str, Box<dyn VirtualFileBackend>> {
    let map = DashMap::<&'static str, Box<dyn VirtualFileBackend>>::default();

    if let Ok(local) = LocalFileBackend::new() {
        map.insert(local.path_name(), Box::new(local));
    }

    if let Ok(http) = HttpBackend::new("http", HeaderMap::default()) {
        map.insert("http", Box::new(http.clone()));
        map.insert("https", Box::new(http));
    }

    return map;
}

/// Starts with no backends, since the built-in ones aren't available on wasm32.
#[cfg(target_arch = "wasm32")]
fn default_backends() -> DashMap<&'static str, Box<dyn VirtualFileBackend>> {
    DashMap::default()
}
