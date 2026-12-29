use anyhow::Context;
use lazy_static::lazy_static;
use mutual::DashMap;

pub mod backend;
pub mod file;

pub use backend::*;
pub use file::*;
use reqwest::header::HeaderMap;

lazy_static! {
    static ref backends: DashMap<&'static str, Box<dyn VirtualFileBackend>> = default_backends();
}

pub struct NebFs;
impl NebFs {
    /// Registers a backend under its `path_name`, replacing any backend already using that name.
    ///
    /// Replacing lets the automatically registered backends be reconfigured, for example to send
    /// custom headers over `https`.  Don't call this from inside a `use_backend` callback, since the
    /// backend in use is locked until the callback finishes.
    ///
    /// # Parameters
    /// * backend: Backend to register.
    ///
    /// # Errors
    /// * None currently, the `Result` is kept so registration can fail in the future.
    pub fn register_backend<B: VirtualFileBackend + 'static>(backend: B) -> anyhow::Result<()> {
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
fn default_backends() -> DashMap<&'static str, Box<dyn VirtualFileBackend>> {
    let map = DashMap::<&'static str, Box<dyn VirtualFileBackend>>::default();

    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(local) = LocalFileBackend::new() {
        map.insert(local.path_name(), Box::new(local));
    }

    // Node and browsers share a build target, so the runtime decides which local backend is used
    #[cfg(target_arch = "wasm32")]
    if let Ok(node) = NodeFileBackend::new() {
        map.insert(node.path_name(), Box::new(node));
    } else if let Ok(web) = WebFileBackend::new() {
        map.insert(web.path_name(), Box::new(web));
    }

    // each scheme needs its own backend, since path_name is used to build the URL
    for scheme in ["http", "https"] {
        if let Ok(http) = HttpBackend::new(scheme, HeaderMap::default()) {
            map.insert(scheme, Box::new(http));
        }
    }

    map
}

#[cfg(test)]
mod tests {
    use crate::{HttpBackend, NebFs, header::{HeaderMap, HeaderValue}};

    #[test]
    fn default_http_backends_use_their_own_scheme() -> anyhow::Result<()> {
        for scheme in ["http", "https"] {
            let path_name = NebFs::use_backend_box(scheme, |backend| backend.path_name())?;
            assert_eq!(path_name, scheme);
        }
        Ok(())
    }

    #[test]
    fn register_backend_replaces_existing() -> anyhow::Result<()> {
        // a unique name keeps this test from touching the default backends
        let name = "replace-test";
        NebFs::register_backend(HttpBackend::new(name, HeaderMap::new())?)?;

        // register the same name again, this time with a header to tell them apart
        let mut headers = HeaderMap::new();
        headers.insert("x-replaced", HeaderValue::from_static("yes"));
        NebFs::register_backend(HttpBackend::new(name, headers)?)?;

        let debug = NebFs::use_backend(name, |backend: &HttpBackend| format!("{backend:?}"))?;
        assert!(debug.contains("x-replaced"), "old backend still registered: {debug}");
        Ok(())
    }
}
