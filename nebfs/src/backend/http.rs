
use std::{future::Future, range::Range, time::{Duration, SystemTime}};
#[cfg(not(target_arch = "wasm32"))]
use std::{pin::Pin, task::{Context, Poll, ready}};

use anyhow::Context as _;
use async_trait::async_trait;
use getset::Getters;
pub use reqwest::*;
use reqwest::header::{CONTENT_LENGTH, LAST_MODIFIED, RANGE};
#[cfg(not(target_arch = "wasm32"))]
use tokio::io::{AsyncRead, ReadBuf};

use crate::{BackendCapabilities, Params, VirtualFile, VirtualFileBackend, FileMetadata, PathElement, Reader, Writer, WriteMode};

/// Read-only backend that fetches files over HTTP(S).
///
/// The backend's `path_name` is used as the URL scheme, so a backend created with `"https"`
/// turns `https://example.com/dir/file.txt` into a `GET https://example.com/dir/file.txt`.
///
/// Fields:
/// * client: Client used for every request, carrying the default headers given to `new`.
/// * path_name: Backend name in virtual paths, also used as the URL scheme.
#[derive(Getters, Debug, Clone)]
pub struct HttpBackend {
    #[getset(get = "pub")]
    client: reqwest::Client,
    #[getset(get = "pub")]
    path_name: &'static str
}

impl HttpBackend {
    /// Creates an HTTP backend that sends `headers` with every request.
    ///
    /// # Parameters
    /// * path_name: Backend name in virtual paths and the URL scheme, usually `"http"` or `"https"`.
    /// * headers: Default headers added to every request, for example `Authorization`.
    ///
    /// # Errors
    /// * The underlying `reqwest::Client` could not be built.
    pub fn new(path_name: &'static str, headers: reqwest::header::HeaderMap) -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .default_headers(headers)
            .build()?;
        Ok(Self { path_name, client })
    }

    /// Builds the URL `v_file` points to, resolving `.` and `..` elements without going above the host.
    fn resolve_url(&self, v_file: &VirtualFile) -> String {
        let mut segments: Vec<&str> = Vec::new();
        for elem in v_file.path_elements() {
            match elem {
                PathElement::CurrentDirectory => {},
                PathElement::ParentDirectory => {
                    if segments.len() > 1 {
                        segments.pop();
                    }
                },
                PathElement::Path(elem) => segments.push(elem)
            }
        }

        format!("{}://{}", self.path_name, segments.join("/"))
    }

    /// Sends a request with the given method to `url` and errors on a non-success status.
    async fn send(&self, method: Method, url: &str) -> anyhow::Result<Response> {
        self.client
            .request(method.clone(), url)
            .send()
            .await
            .with_context(|| format!("Failed to send {method} request to {url}"))?
            .error_for_status()
            .with_context(|| format!("{method} request to {url} failed"))
    }
}

#[async_trait]
impl VirtualFileBackend for HttpBackend {
    fn as_any(&self) ->  &dyn std::any::Any { self }
    fn path_name(&self) ->  &'static str { self.path_name }
    fn display_name(&self) ->  String { format!("Http: {}", self.path_name) }
    fn capabilities(&self) -> BackendCapabilities { BackendCapabilities::READABLE | BackendCapabilities::STREAMABLE }

    async fn metadata(
        &self,
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<FileMetadata> {
        assert_send(async move {
            let url = self.resolve_url(v_file);
            let response = self.send(Method::HEAD, &url).await?;

            // read the headers directly, `Response::content_length` reports 0 for HEAD responses
            let headers = response.headers();
            let size = headers
                .get(CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<usize>().ok());
            let last_modified = headers
                .get(LAST_MODIFIED)
                .and_then(|value| value.to_str().ok())
                .and_then(parse_http_date);

            // HTTP has no notion of directories, so anything that answers is treated as a file
            Ok(FileMetadata::new(false, true, size, last_modified))
        }).await
    }

    async fn read(
        &self,
        _params: &Params,
        v_file: &VirtualFile,
        range: Option<Range<usize>>
    ) -> anyhow::Result<Vec<u8>> {
        assert_send(async move {
            let url = self.resolve_url(v_file);

            // without a range the whole body is downloaded
            let Some(range) = range else {
                let body = self
                    .send(Method::GET, &url)
                    .await?
                    .bytes()
                    .await
                    .with_context(|| format!("Failed to read body of {url}"))?;
                return Ok(body.into());
            };
            anyhow::ensure!(
                range.start <= range.end,
                "Invalid range {}..{} when reading {url}",
                range.start,
                range.end
            );

            // an empty range can't be written as a Range header, and needs no request anyway
            if range.start == range.end {
                return Ok(Vec::new());
            }

            // request only the bytes in the range, the header's end is inclusive
            let response = self.client
                .get(&url)
                .header(RANGE, format!("bytes={}-{}", range.start, range.end - 1))
                .send()
                .await
                .with_context(|| format!("Failed to send GET request to {url}"))?;

            // a range starting past the end of the file reads nothing, like the local backend
            if response.status() == StatusCode::RANGE_NOT_SATISFIABLE {
                return Ok(Vec::new());
            }
            let response = response
                .error_for_status()
                .with_context(|| format!("GET request to {url} failed"))?;
            let partial = response.status() == StatusCode::PARTIAL_CONTENT;
            let body = response
                .bytes()
                .await
                .with_context(|| format!("Failed to read body of {url}"))?;

            // servers that ignore Range send the whole file, so cut the range out locally
            if partial {
                return Ok(body.into());
            }
            let start = range.start.min(body.len());
            let end = range.end.min(body.len());
            Ok(body[start..end].to_vec())
        }).await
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
        _params: &Params,
        v_file: &VirtualFile
    ) -> anyhow::Result<Reader> {
        assert_send(async move {
            let url = self.resolve_url(v_file);
            let response = self.send(Method::GET, &url).await?;

            Ok(body_reader(response))
        }).await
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

/// Native request futures are already `Send`, so they pass through unchanged.
#[cfg(not(target_arch = "wasm32"))]
fn assert_send<F: Future>(future: F) -> F { future }

/// Makes a fetch future `Send`.  Panics if it is polled or dropped on another thread.
#[cfg(target_arch = "wasm32")]
fn assert_send<F: Future>(future: F) -> send_wrapper::SendWrapper<F> {
    send_wrapper::SendWrapper::new(future)
}

/// Wraps a response body in a `Reader`.
#[cfg(not(target_arch = "wasm32"))]
fn body_reader(response: Response) -> Reader { Box::new(HttpBodyReader::new(response)) }

/// Wraps a response body in a `Reader`, backed by the browser's `ReadableStream`.
#[cfg(target_arch = "wasm32")]
fn body_reader(response: Response) -> Reader {
    use futures_util::TryStreamExt;

    let stream = response
        .bytes_stream()
        .map_err(std::io::Error::other);
    let stream = send_wrapper::SendWrapper::new(Box::pin(stream));
    Box::new(tokio_util::io::StreamReader::new(stream))
}

/// Future that fetches the next body chunk and hands the response back for the following one.
#[cfg(not(target_arch = "wasm32"))]
type ChunkFuture = Pin<Box<dyn Future<Output = (Response, reqwest::Result<Option<Vec<u8>>>)> + Send>>;

/// Adapts a `Response` body into an `AsyncRead`, downloading one chunk at a time.
///
/// Fields:
/// * response: The response, held while no chunk is being fetched; `None` once the body ends.
/// * pending: The chunk fetch in progress, which owns the response until it finishes.
/// * chunk: The most recently received chunk.
/// * offset: How many bytes of `chunk` have already been handed to the reader.
#[cfg(not(target_arch = "wasm32"))]
struct HttpBodyReader {
    response: Option<Response>,
    pending: Option<ChunkFuture>,
    chunk: Vec<u8>,
    offset: usize
}

#[cfg(not(target_arch = "wasm32"))]
impl HttpBodyReader {
    /// Wraps `response` so its body can be read as a stream.
    fn new(response: Response) -> Self {
        Self { response: Some(response), pending: None, chunk: Vec::new(), offset: 0 }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl AsyncRead for HttpBodyReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>
    ) -> Poll<std::io::Result<()>> {
        let this = &mut *self;
        loop {
            // hand out bytes left over from the current chunk first
            let remaining = &this.chunk[this.offset..];
            if !remaining.is_empty() {
                let len = remaining.len().min(buf.remaining());
                buf.put_slice(&remaining[..len]);
                this.offset += len;
                return Poll::Ready(Ok(()));
            }

            // start fetching the next chunk, or report end of stream once the body is done
            let pending = match &mut this.pending {
                Some(pending) => pending,
                None => {
                    let Some(mut response) = this.response.take()
                        else { return Poll::Ready(Ok(())) };
                    this.pending.insert(Box::pin(async move {
                        let chunk = response
                            .chunk()
                            .await
                            .map(|chunk| chunk.map(Vec::from));
                        (response, chunk)
                    }))
                }
            };

            // wait for the chunk, then loop around to copy it out
            let (response, chunk) = ready!(pending.as_mut().poll(cx));
            this.pending = None;
            match chunk {
                Ok(Some(chunk)) => {
                    this.response = Some(response);
                    this.chunk = chunk;
                    this.offset = 0;
                },
                Ok(None) => return Poll::Ready(Ok(())),
                Err(err) => return Poll::Ready(Err(std::io::Error::other(err)))
            }
        }
    }
}

/// Parses an HTTP date in the IMF-fixdate format, such as `Sun, 06 Nov 1994 08:49:37 GMT`.
/// Returns `None` for anything else, including the obsolete RFC 850 and asctime formats.
fn parse_http_date(value: &str) -> Option<SystemTime> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

    // split into weekday, day, month, year, time and zone
    let parts: Vec<&str> = value.split_whitespace().collect();
    let [_, day, month, year, time, "GMT"] = parts.as_slice()
        else { return None };
    let day: i64 = day.parse().ok()?;
    let month = MONTHS.iter().position(|name| name == month)? as i64 + 1;
    let year: i64 = year.parse().ok()?;

    // split the time into hours, minutes and seconds
    let mut time_parts = time
        .split(':')
        .map(|part| part.parse::<i64>().ok());
    let (Some(Some(hours)), Some(Some(minutes)), Some(Some(seconds)), None) =
        (time_parts.next(), time_parts.next(), time_parts.next(), time_parts.next())
        else { return None };

    // count days since the unix epoch using a March-based year, so leap days fall at the end
    let shifted_year = if month <= 2 { year - 1 } else { year };
    let era = shifted_year.div_euclid(400);
    let year_of_era = shifted_year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;

    let secs = days * 86_400 + hours * 3_600 + minutes * 60 + seconds;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(secs).ok()?))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::parse_http_date;
    use crate::{HttpBackend, VirtualFile};

    #[test]
    fn parse_http_date_test() {
        assert_eq!(
            parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(784_111_777))
        );
        assert_eq!(
            parse_http_date("Thu, 29 Feb 2024 00:00:00 GMT"),
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_709_164_800))
        );
        assert_eq!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"), None);
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 PST"), None);
        assert_eq!(parse_http_date("garbage"), None);
    }

    #[test]
    fn resolve_url_test() -> anyhow::Result<()> {
        let backend = HttpBackend::new("https", Default::default())?;
        let file: VirtualFile = "https://example.com:8080/a/./b/../c.txt".into();
        assert_eq!(backend.resolve_url(&file), "https://example.com:8080/a/c.txt");

        // `..` never climbs above the host
        let file: VirtualFile = "https://example.com/../c.txt".into();
        assert_eq!(backend.resolve_url(&file), "https://example.com/c.txt");
        Ok(())
    }
}
