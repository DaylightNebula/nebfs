use std::{collections::LinkedList, range::Range};

use async_trait::async_trait;

use crate::{BackendCapabilities, FileMetadata, HttpBackend, Params, PathElement, Reader, VirtualFile, VirtualFileBackend, WriteMode, Writer};

/// Read-only stand-in for the local backend in browsers, reading files from the origin of the page.
///
/// There is no disk in the browser, so absolute paths start at the root of the origin and relative
/// paths start at the directory of the page.  On `http://localhost:8080/game/`,
/// `local://./dir/file.txt` is fetched from `http://localhost:8080/game/dir/file.txt`, and
/// `local:///dir/file.txt` from `http://localhost:8080/dir/file.txt`.
///
/// Fields:
/// * http: Backend that performs the requests, using the scheme of the page.
/// * host: Host and optional port of the page, such as `localhost:8080`.
/// * base: Directory of the page that relative paths start at, already escaped for use in URLs.
pub struct WebFileBackend {
    http: HttpBackend,
    host: String,
    base: Vec<PathElement>
}

impl WebFileBackend {
    /// Creates a backend for the origin of the current page, or of the script in a web worker.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn new() -> anyhow::Result<Self> {
        let location = js_property(&js_sys::global(), "location")?;
        let read_string = |key: &str| js_property(&location, key)?
            .as_string()
            .ok_or_else(|| anyhow::anyhow!("Location property {key} is not a string"));

        Self::from_location(&read_string("protocol")?, &read_string("host")?, &read_string("pathname")?)
    }

    /// Creates a backend from a location's `protocol`, such as `https:`, `host` and `pathname`.
    ///
    /// The last part of `pathname` is dropped if it looks like a file, such as `index.html`.  Any
    /// other name counts as a directory, even without a trailing slash.
    fn from_location(protocol: &str, host: &str, pathname: &str) -> anyhow::Result<Self> {
        let scheme = match protocol {
            "http:" => "http",
            "https:" => "https",
            _ => anyhow::bail!("Local files can't be fetched from a page using {protocol}")
        };
        anyhow::ensure!(!host.is_empty(), "Page location has no host");

        // drop the file name of the page, keeping only its directory
        let directory = match pathname.rsplit_once('/') {
            Some((directory, name)) if name.contains('.') => directory,
            _ => pathname
        };
        let base = directory
            .split('/')
            .filter(|name| !name.is_empty())
            .map(|name| PathElement::Path(name.to_string()))
            .collect();

        Ok(Self { http: HttpBackend::new(scheme, Default::default())?, host: host.to_string(), base })
    }

    /// Rewrites a local path into the equivalent path on the page's origin.
    fn to_http(&self, v_file: &VirtualFile) -> VirtualFile {
        let mut elements = LinkedList::from([PathElement::Path(self.host.clone())]);

        // relative paths start at the directory of the page, absolute ones at the origin
        let first = v_file
            .path_elements()
            .front();
        let is_absolute = matches!(first, Some(PathElement::Path(name)) if name.is_empty() || name.starts_with('/'));
        if !is_absolute { elements.extend(self.base.iter().cloned()); }

        // add the path itself
        for elem in v_file.path_elements() {
            match elem {
                // skip empty elements, such as the one that marks an absolute path
                PathElement::Path(elem) if elem.is_empty() => {},

                // escape characters that are valid in file names but special in URLs
                PathElement::Path(elem) => {
                    let escaped = elem
                        .replace('%', "%25")
                        .replace('#', "%23")
                        .replace('?', "%3F");
                    elements.push_back(PathElement::Path(escaped));
                },

                // `.` and `..` are resolved by the http backend, which never climbs above the host
                elem => elements.push_back(elem.clone())
            }
        }

        VirtualFile::new(self.http.path_name().to_string(), LinkedList::new(), elements)
    }
}

/// Reads the property `key` of a JavaScript object.
#[cfg(target_arch = "wasm32")]
pub(crate) fn js_property(target: &js_sys::wasm_bindgen::JsValue, key: &str) -> anyhow::Result<js_sys::wasm_bindgen::JsValue> {
    js_sys::Reflect::get(target, &key.into())
        .map_err(|err| anyhow::anyhow!("Failed to read {key}: {err:?}"))
}

#[async_trait]
impl VirtualFileBackend for WebFileBackend {
    fn as_any(&self) -> &dyn std::any::Any { self }
    fn path_name(&self) -> &'static str { "local" }
    fn display_name(&self) -> String { "Local Files".to_string() }
    fn capabilities(&self) -> BackendCapabilities { self.http.capabilities() }

    async fn metadata(
        &self,
        params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<FileMetadata> {
        self.http.metadata(params, &self.to_http(v_file)).await
    }

    async fn read(
        &self,
        params: &Params,
        v_file: &VirtualFile,
        range: Option<Range<usize>>
    ) -> anyhow::Result<Vec<u8>> {
        self.http.read(params, &self.to_http(v_file), range).await
    }

    async fn write(
        &self,
        _params: &Params,
        _v_file: &VirtualFile,
        _bytes: &[u8],
        _write_mode: WriteMode
    ) -> anyhow::Result<()> {
        anyhow::bail!("Writing not supported by this backend")
    }

    async fn delete(
        &self,
        _params: &Params,
        _v_file: &VirtualFile
    ) -> anyhow::Result<()> {
        anyhow::bail!("Writing not supported by this backend")
    }

    async fn mkdirs(
        &self,
        _params: &Params,
        _v_file: &VirtualFile
    ) -> anyhow::Result<()> {
        anyhow::bail!("Writing not supported by this backend")
    }

    async fn mv(
        &self,
        _params: &Params,
        _from: &VirtualFile,
        _to: &VirtualFile
    ) -> anyhow::Result<()> {
        anyhow::bail!("Writing not supported by this backend")
    }

    async fn copy(
        &self,
        _params: &Params,
        _from: &VirtualFile,
        _to: &VirtualFile
    ) -> anyhow::Result<()> {
        anyhow::bail!("Writing not supported by this backend")
    }

    async fn list_dir(
        &self,
        _params: &Params,
        _v_file: &VirtualFile
    ) -> anyhow::Result<Vec<VirtualFile>> {
        anyhow::bail!("Indexing not supported by this backend")
    }

    async fn read_stream(
        &self,
        params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<Reader> {
        self.http.read_stream(params, &self.to_http(v_file)).await
    }

    async fn write_stream(
        &self,
        _params: &Params,
        _v_file: &VirtualFile,
        _write_mode: WriteMode
    ) -> anyhow::Result<Writer> {
        anyhow::bail!("Writing not supported by this backend")
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::{io::{BufRead, BufReader, Write}, net::TcpListener, thread};

    use super::WebFileBackend;
    use crate::{Params, VirtualFile, VirtualFileBackend};

    #[test]
    fn to_http_starts_at_the_origin_for_pages_at_the_root() -> anyhow::Result<()> {
        let backend = WebFileBackend::from_location("https:", "example.com:8080", "/")?;
        for path in ["local://dir/file.txt", "local:///dir/file.txt", "/dir/file.txt", "dir/file.txt"] {
            let expected: VirtualFile = "https://example.com:8080/dir/file.txt".into();
            assert_eq!(backend.to_http(&path.into()), expected, "{path}");
        }
        Ok(())
    }

    #[test]
    fn to_http_starts_relative_paths_at_the_page() -> anyhow::Result<()> {
        let cases = [
            ("/", "https://example.com/a.png"),
            ("/index.html", "https://example.com/a.png"),
            ("/game", "https://example.com/game/a.png"),
            ("/game/", "https://example.com/game/a.png"),
            ("/game/index.html", "https://example.com/game/a.png"),
            ("/v1.2/", "https://example.com/v1.2/a.png"),
            ("/my%20game/", "https://example.com/my%20game/a.png")
        ];
        for (pathname, expected) in cases {
            let backend = WebFileBackend::from_location("https:", "example.com", pathname)?;
            assert_eq!(backend.to_http(&"a.png".into()), expected.into(), "{pathname}");

            // absolute paths ignore where the page is
            let absolute: VirtualFile = "https://example.com/a.png".into();
            assert_eq!(backend.to_http(&"/a.png".into()), absolute, "{pathname}");
        }
        Ok(())
    }

    #[test]
    fn from_location_rejects_pages_without_an_http_origin() {
        assert!(WebFileBackend::from_location("file:", "", "/").is_err());
        assert!(WebFileBackend::from_location("blob:", "example.com", "/").is_err());
        assert!(WebFileBackend::from_location("http:", "", "/").is_err());
    }

    /// Reads files through a real server, checking the path that is actually requested.
    #[tokio::test]
    async fn read_requests_resolved_and_escaped_paths() -> anyhow::Result<()> {
        let cases = [
            ("local://./dir/file.txt", "/my%20game/dir/file.txt"),
            ("../file.txt", "/file.txt"),
            ("../../dir/../file.txt", "/file.txt"),
            ("/a #1?100%.txt", "/a%20%231%3F100%25.txt")
        ];
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let host = listener.local_addr()?.to_string();

        // answer each request with the path it asked for
        let server = thread::spawn(move || -> anyhow::Result<()> {
            for _ in 0..cases.len() {
                let (mut stream, _) = listener.accept()?;
                let mut lines = BufReader::new(stream.try_clone()?).lines();
                let request = lines.next().transpose()?.unwrap_or_default();
                while lines.next().transpose()?.is_some_and(|line| !line.is_empty()) {}

                let path = request.split(' ').nth(1).unwrap_or_default();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{path}", path.len())?;
            }
            Ok(())
        });

        let backend = WebFileBackend::from_location("http:", &host, "/my%20game/index.html")?;
        for (path, expected) in cases {
            let requested = backend
                .read_string(&Params::new(), &path.into(), None)
                .await?;
            assert_eq!(requested, expected, "{path}");
        }

        server
            .join()
            .map_err(|_| anyhow::anyhow!("Test server panicked"))?
    }
}
