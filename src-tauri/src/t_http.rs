//! Loopback HTTP transport for original images and Range-capable video playback.
use once_cell::sync::OnceCell;
use std::io::{self, SeekFrom};
use tauri::Manager;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpStream;

static ORIGINAL_MEDIA_BASE_URL: OnceCell<String> = OnceCell::new();

/// Decode `%XX` escapes into a UTF-8 string. Used instead of the Linux-only
/// `percent-encoding` dependency so the loopback media server builds on every
/// desktop target.
fn percent_decode_utf8(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = *bytes.get(index + 1)?;
            let low = *bytes.get(index + 2)?;
            let value = (hex_value(high)? << 4) | hex_value(low)?;
            output.push(value);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
fn percent_encode_non_alphanumeric(input: &str) -> String {
    use std::fmt::Write as _;
    let mut output = String::with_capacity(input.len() * 3);
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() {
            output.push(byte as char);
        } else {
            let _ = write!(output, "%{byte:02X}");
        }
    }
    output
}


pub fn init_original_media_server(app: &tauri::AppHandle) -> io::Result<()> {
    let runtime = tauri::async_runtime::handle();
    let _runtime = runtime.inner().enter();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let route = format!("/media/{}/", uuid::Uuid::new_v4().simple());
    let scope = app.asset_protocol_scope();
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let _ = ORIGINAL_MEDIA_BASE_URL.set(format!("http://{addr}{route}"));
    #[cfg(target_os = "linux")]
    init_video_http_server();

    tauri::async_runtime::spawn(async move {
        let route: std::sync::Arc<str> = route.into();
        while let Ok((stream, _)) = listener.accept().await {
            let scope = scope.clone();
            let route = route.clone();
            tokio::spawn(async move {
                let _ = handle_connection(stream, &route, move |path| scope.is_allowed(path)).await;
            });
        }
    });
    Ok(())
}

#[tauri::command]
pub fn original_media_base_url() -> Result<&'static str, String> {
    ORIGINAL_MEDIA_BASE_URL
        .get()
        .map(String::as_str)
        .ok_or_else(|| "Original media server not initialized".to_string())
}

#[cfg(target_os="linux")]
pub fn make_private_video_stream_url(ticket:&str)->Result<String,String> {Ok(format!("{}/private-video?ticket={ticket}",video_http_base_url()?))}

fn parse_http_range(range_header: &str, file_size: u64) -> Option<(u64, u64)> {
    if file_size == 0 {
        return None;
    }
    let range = range_header
        .strip_prefix("bytes=")?
        .split(',')
        .next()?
        .trim();
    let (start_str, end_str) = range.split_once('-')?;

    if start_str.is_empty() {
        let suffix_len = end_str.parse::<u64>().ok()?;
        if suffix_len == 0 {
            return None;
        }
        let start = file_size.saturating_sub(suffix_len);
        let end = file_size.saturating_sub(1);
        return Some((start, end));
    }

    let start = start_str.parse::<u64>().ok()?;
    if start >= file_size {
        return None;
    }

    let end = if end_str.is_empty() {
        file_size.saturating_sub(1)
    } else {
        end_str
            .parse::<u64>()
            .ok()?
            .min(file_size.saturating_sub(1))
    };

    if start > end {
        return None;
    }

    Some((start, end))
}

async fn write_headers(
    stream: &mut TcpStream,
    status: &str,
    headers: &[(&str, String)],
) -> io::Result<()> {
    let mut response = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: sandbox; default-src 'none'\r\nX-Content-Type-Options: nosniff\r\n"
    );
    for (name, value) in headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("\r\n");
    stream.write_all(response.as_bytes()).await
}

async fn reject(stream: &mut TcpStream, status: &str) -> io::Result<()> {
    write_headers(stream, status, &[("Content-Length", "0".into())]).await
}

async fn read_request(stream: &mut TcpStream) -> io::Result<Option<String>> {
    let mut request = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    while request.len() < 16 * 1024 {
        let count = stream.read(&mut chunk).await?;
        if count == 0 {
            return Ok(None);
        }
        request.extend_from_slice(&chunk[..count]);
        if request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
            return Ok(String::from_utf8(request).ok());
        }
    }
    Ok(None)
}

async fn handle_connection(
    mut stream: TcpStream,
    route: &str,
    is_allowed: impl FnOnce(&std::path::Path) -> bool + Send + 'static,
) -> io::Result<()> {
    let Ok(Ok(Some(request))) =
        tokio::time::timeout(std::time::Duration::from_secs(5), read_request(&mut stream)).await
    else {
        return Ok(());
    };
    let mut lines = request.split("\r\n");
    let mut parts = lines.next().unwrap_or_default().split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts
        .next()
        .unwrap_or_default()
        .split('?')
        .next()
        .unwrap_or_default();
    let Some(encoded) = target.strip_prefix(route) else {
        return reject(&mut stream, "404 Not Found").await;
    };
    let origin = lines
        .clone()
        .take_while(|line| !line.is_empty())
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("origin").then(|| value.trim())
        });
    let mut cors = vec![("Vary", "Origin".into())];
    if let Some(origin) = origin {
        // WKWebView can serialize a custom-scheme origin as opaque.
        // Every request still requires the per-process route token.
        let trusted = matches!(
            origin,
            "tauri://localhost" | "http://tauri.localhost" | "https://tauri.localhost" | "null"
        ) || (cfg!(debug_assertions) && origin == "http://localhost:3580");
        if !trusted {
            return reject(&mut stream, "403 Forbidden").await;
        }
        cors.push(("Access-Control-Allow-Origin", origin.into()));
    }
    if method == "OPTIONS" {
        cors.extend([
            ("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS".into()),
            ("Access-Control-Allow-Headers", "Range".into()),
            ("Content-Length", "0".into()),
        ]);
        return write_headers(&mut stream, "204 No Content", &cors).await;
    }
    if method != "GET" && method != "HEAD" {
        return reject(&mut stream, "405 Method Not Allowed").await;
    }
    let Some(path) = percent_decode_utf8(encoded) else {
        return reject(&mut stream, "400 Bad Request").await;
    };
    let Ok(path) = tauri::path::SafePathBuf::new(std::path::PathBuf::from(path.as_str())) else {
        return reject(&mut stream, "403 Forbidden").await;
    };
    let opened = tokio::task::spawn_blocking(move || {
        let path = path.as_ref();
        if !path.is_absolute() || !is_allowed(path) {
            return Err("403 Forbidden");
        }
        let metadata = std::fs::metadata(path).map_err(|_| "404 Not Found")?;
        if !metadata.is_file() || crate::t_utils::is_cloud_only(&metadata) {
            return Err("403 Forbidden");
        }
        let file = std::fs::File::open(path).map_err(|_| "404 Not Found")?;
        Ok((
            tokio::fs::File::from_std(file),
            path.to_string_lossy().into_owned(),
        ))
    })
    .await;
    let (mut file, path) = match opened {
        Ok(Ok(opened)) => opened,
        Ok(Err(status)) => return reject(&mut stream, status).await,
        Err(_) => return reject(&mut stream, "500 Internal Server Error").await,
    };
    let file_size = file.metadata().await?.len();
    let range = lines.take_while(|line| !line.is_empty()).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("range").then(|| value.trim())
    });
    let mut headers = cors;
    headers.extend([
        (
            "Access-Control-Expose-Headers",
            "Content-Range, Accept-Ranges".into(),
        ),
        ("Accept-Ranges", "bytes".into()),
        ("Cache-Control", "no-store".into()),
    ]);
    let (status, offset, length) = if let Some(range) = range {
        let Some((start, end)) = parse_http_range(range, file_size) else {
            headers.push(("Content-Range", format!("bytes */{file_size}")));
            headers.push(("Content-Length", "0".into()));
            return write_headers(&mut stream, "416 Range Not Satisfiable", &headers).await;
        };
        headers.push(("Content-Range", format!("bytes {start}-{end}/{file_size}")));
        ("206 Partial Content", start, end - start + 1)
    } else {
        ("200 OK", 0, file_size)
    };

    let content_type = match std::path::Path::new(&path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "jxl" => "image/jxl".into(),
        "mp4" | "m4v" => "video/mp4".into(),
        "mov" => "video/quicktime".into(),
        "webm" => "video/webm".into(),
        "ogv" => "video/ogg".into(),
        _ => {
            let mut prefix = Vec::with_capacity(8192);
            (&mut file).take(8192).read_to_end(&mut prefix).await?;
            tauri_utils::mime_type::MimeType::parse(&prefix, &path)
        }
    };
    headers.push(("Content-Type", content_type));
    headers.push(("Content-Length", length.to_string()));
    if method != "HEAD" {
        file.seek(SeekFrom::Start(offset)).await?;
    }
    write_headers(&mut stream, status, &headers).await?;
    if method != "HEAD" && length > 0 {
        let capacity = length.min(128 * 1024) as usize;
        let mut body = tokio::io::BufReader::with_capacity(capacity, file.take(length));
        tokio::io::copy_buf(&mut body, &mut stream).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn streams_full_files_and_ranges_only_with_the_route_and_scope() {
        let path = std::env::temp_dir().join(format!("Lap {} # 示例.mp4", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"0123456789").unwrap();
        let encoded = percent_encode_non_alphanumeric(path.to_str().unwrap());
        let target = format!("/media/test/{encoded}?v=1");

        async fn request(
            target: &str,
            method: &str,
            range: &str,
            permitted: Option<std::path::PathBuf>,
        ) -> (String, Vec<u8>) {
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let mut client = TcpStream::connect(listener.local_addr().unwrap())
                .await
                .unwrap();
            let (server, _) = listener.accept().await.unwrap();
            let serve = tokio::spawn(handle_connection(server, "/media/test/", move |path| {
                permitted.as_deref() == Some(path)
            }));
            client
                .write_all(format!("{method} {target} HTTP/1.1\r\n").as_bytes())
                .await
                .unwrap();
            client
                .write_all(format!("Host: localhost\r\n{range}\r\n").as_bytes())
                .await
                .unwrap();
            let mut response = Vec::new();
            client.read_to_end(&mut response).await.unwrap();
            serve.await.unwrap().unwrap();
            let separator = response
                .windows(4)
                .position(|chunk| chunk == b"\r\n\r\n")
                .unwrap();
            (
                String::from_utf8(response[..separator].to_vec()).unwrap(),
                response[separator + 4..].to_vec(),
            )
        }

        let (headers, body) = request(&target, "GET", "", Some(path.clone())).await;
        assert!(headers.starts_with("HTTP/1.1 200"));
        assert!(headers.contains("Content-Type: video/mp4"));
        assert_eq!(body, b"0123456789");

        let (headers, body) =
            request(&target, "GET", "Range: bytes=2-4\r\n", Some(path.clone())).await;
        assert!(headers.starts_with("HTTP/1.1 206"));
        assert!(headers.contains("Content-Range: bytes 2-4/10"));
        assert_eq!(body, b"234");

        let (headers, body) =
            request(&target, "HEAD", "Range: bytes=-2\r\n", Some(path.clone())).await;
        assert!(headers.starts_with("HTTP/1.1 206"));
        assert!(headers.contains("Content-Range: bytes 8-9/10"));
        assert!(body.is_empty());

        let (headers, _) =
            request(&target, "GET", "Range: bytes=10-\r\n", Some(path.clone())).await;
        assert!(headers.starts_with("HTTP/1.1 416"));

        let (headers, _) = request(&target, "GET", "", None).await;
        assert!(headers.starts_with("HTTP/1.1 403"));
        let (headers, _) = request("/media/incorrect/file", "GET", "", Some(path.clone())).await;
        assert!(headers.starts_with("HTTP/1.1 404"));

        let (headers, body) =
            request(&target, "OPTIONS", "Origin: tauri://localhost\r\n", None).await;
        assert!(headers.starts_with("HTTP/1.1 204"));
        assert!(headers.contains("Access-Control-Allow-Origin: tauri://localhost"));
        assert!(body.is_empty());

        let (headers, _) = request(
            &target,
            "GET",
            "Origin: https://example.com\r\n",
            Some(path.clone()),
        )
        .await;
        assert!(headers.starts_with("HTTP/1.1 403"));

        let (headers, body) = request(&target, "HEAD", "", Some(path.clone())).await;
        assert!(headers.contains("Content-Length: 10"));
        assert!(body.is_empty());

        let (headers, _) = request(
            "/media/test/relative.mp4",
            "GET",
            "",
            Some("relative.mp4".into()),
        )
        .await;
        assert!(headers.starts_with("HTTP/1.1 403"));

        // Original JXL bytes must be served without a JPEG preview conversion.
        let jxl_path = path.with_extension("jxl");
        let jxl_bytes = b"\xff\x0aJXL test payload";
        std::fs::write(&jxl_path, jxl_bytes).unwrap();
        let jxl_encoded = percent_encode_non_alphanumeric(jxl_path.to_str().unwrap());
        let jxl_target = format!("/media/test/{jxl_encoded}?v=1");
        let (headers, body) = request(&jxl_target, "GET", "", Some(jxl_path.clone())).await;
        assert!(headers.starts_with("HTTP/1.1 200"));
        assert!(headers.contains("Content-Type: image/jxl"));
        assert_eq!(body, jxl_bytes);
        std::fs::remove_file(jxl_path).unwrap();

        std::fs::write(&path, b"").unwrap();
        let (headers, body) = request(&target, "GET", "", Some(path.clone())).await;
        assert!(headers.contains("Content-Length: 0"));
        assert!(body.is_empty());
        let (headers, _) = request(&target, "GET", "Range: bytes=0-\r\n", Some(path.clone())).await;
        assert!(headers.starts_with("HTTP/1.1 416"));

        let image_path = path.with_extension("png");
        let image = b"\x89PNG\r\n\x1a\n";
        std::fs::write(&image_path, image).unwrap();
        let encoded = percent_encode_non_alphanumeric(image_path.to_str().unwrap());
        let (headers, body) = request(
            &format!("/media/test/{encoded}"),
            "GET",
            "",
            Some(image_path.clone()),
        )
        .await;
        assert!(headers.contains("Content-Type: image/png"));
        assert_eq!(body, image);

        std::fs::remove_file(image_path).unwrap();
        std::fs::remove_file(path).unwrap();
    }
}

// Linux: a dedicated loopback video server because WebKitGTK cannot seek the
// asset protocol reliably. It serves both public (granted per library scope)
// and private (ticketed) playback without exposing original paths.
#[cfg(target_os = "linux")]
static VIDEO_HTTP_BASE_URL: OnceCell<String> = OnceCell::new();

#[cfg(target_os = "linux")]
pub fn init_video_http_server() {
    if VIDEO_HTTP_BASE_URL.get().is_some() {
        return;
    }

    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    tauri::async_runtime::spawn(async move {
        let listener = match tokio::net::TcpListener::bind(("127.0.0.1", 0)).await {
            Ok(listener) => listener,
            Err(_) => {
                let _ = tx.send(None);
                return;
            }
        };

        let base_url = match listener.local_addr() {
            Ok(addr) => format!("http://127.0.0.1:{}", addr.port()),
            Err(_) => {
                let _ = tx.send(None);
                return;
            }
        };
        let _ = tx.send(Some(base_url));

        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            tauri::async_runtime::spawn(async move {
                let _ = handle_video_http_connection(stream).await;
            });
        }
    });

    if let Ok(Some(base_url)) = rx.recv() {
        let _ = VIDEO_HTTP_BASE_URL.set(base_url);
    }
}

#[cfg(target_os = "linux")]
fn video_http_base_url() -> Result<&'static str, String> {
    VIDEO_HTTP_BASE_URL
        .get()
        .map(|s| s.as_str())
        .ok_or_else(|| "video HTTP server not initialized".to_string())
}

#[cfg(target_os="linux")]
#[derive(Clone)]
struct PublicVideoGrant {path:String, source:String, library:String, file_id:Option<i64>}
#[cfg(target_os="linux")]
static PUBLIC_VIDEO_GRANTS:std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String,PublicVideoGrant>>>=std::sync::LazyLock::new(||std::sync::Mutex::new(std::collections::HashMap::new()));
#[cfg(target_os="linux")]
pub fn make_video_stream_url(file_path:&str,source_path:&str,library:&str)->Result<String,String> {
    use rusqlite::OptionalExtension;
    let path=std::path::Path::new(source_path);
    if crate::t_media_lifecycle::is_recovery_path(path) {return Err("Use the private viewer".into());}
    let file_id=crate::t_cmds::with_current_library(library,|| {
        let conn=crate::t_sqlite::open_conn()?;
        let id:Option<i64>=conn.query_row("SELECT a.id FROM afiles a JOIN afolders f ON f.id=a.folder_id WHERE f.path=?1 AND a.name=?2",rusqlite::params![path.parent().map(|v|v.to_string_lossy().into_owned()),path.file_name().map(|v|v.to_string_lossy().into_owned())],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
        if let Some(id)=id {if crate::t_media_lifecycle::is_private_file(id)? {return Err("Use the private viewer".into());}}
        Ok(id)
    })?;
    let token=uuid::Uuid::new_v4().simple().to_string();let mut grants=PUBLIC_VIDEO_GRANTS.lock().map_err(|_|"Video grants unavailable")?;
    if grants.len()>=512 {grants.clear();}
    grants.insert(token.clone(),PublicVideoGrant{path:file_path.into(),source:source_path.into(),library:library.into(),file_id});
    Ok(format!("{}/video?ticket={token}",video_http_base_url()?))
}

#[cfg(target_os = "linux")]
fn video_content_type(file_path: &str) -> &'static str {
    match std::path::Path::new(file_path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        _ => "application/octet-stream",
    }
}

#[cfg(target_os = "linux")]
async fn write_http_headers(
    stream: &mut tokio::net::TcpStream,
    status: &str,
    headers: &[(&str, String)],
) -> std::io::Result<()> {
    let mut response = format!("HTTP/1.1 {}\r\n", status);
    for (name, value) in headers {
        response.push_str(name);
        response.push_str(": ");
        response.push_str(value);
        response.push_str("\r\n");
    }
    response.push_str("\r\n");
    stream.write_all(response.as_bytes()).await?;
    Ok(())
}

#[cfg(target_os = "linux")]
async fn handle_video_http_connection(mut stream: tokio::net::TcpStream) -> std::io::Result<()> {
    let mut buf = vec![0u8; 16 * 1024];
    let n = stream.read(&mut buf).await?;
    if n == 0 {
        return Ok(());
    }
    let request = String::from_utf8_lossy(&buf[..n]);
    let mut lines = request.split("\r\n");
    let Some(request_line) = lines.next() else {
        return Ok(());
    };
    let mut request_parts = request_line.split_whitespace();
    let method = request_parts.next().unwrap_or("");
    let target = request_parts.next().unwrap_or("");

    if method == "OPTIONS" {
        return write_http_headers(
            &mut stream,
            "204 No Content",
            &[
                ("Access-Control-Allow-Origin", "*".to_string()),
                (
                    "Access-Control-Allow-Methods",
                    "GET, HEAD, OPTIONS".to_string(),
                ),
                (
                    "Access-Control-Allow-Headers",
                    "Range, Content-Type".to_string(),
                ),
                ("Content-Length", "0".to_string()),
            ],
        )
        .await;
    }

    if method != "GET" && method != "HEAD" {
        return write_http_headers(
            &mut stream,
            "405 Method Not Allowed",
            &[("Content-Length", "0".to_string())],
        )
        .await;
    }

    if let Some(ticket) = target.strip_prefix("/private-video?ticket=") {
        let ticket=ticket.to_string();
        let range=lines.clone().find_map(|line|{let (name,value)=line.split_once(':')?;name.eq_ignore_ascii_case("range").then(||value.trim().to_string())});
        let request_method=method.to_string();
        let response=tauri::async_runtime::spawn_blocking(move||crate::t_private_lock::http_video_response(&ticket,&request_method,range.as_deref())).await.map_err(std::io::Error::other)?;
        let status=format!("{} {}",response.status().as_u16(),response.status().canonical_reason().unwrap_or(""));
        let headers:Vec<(&str,String)>=response.headers().iter().filter_map(|(k,v)|Some((k.as_str(),v.to_str().ok()?.to_string()))).collect();
        write_http_headers(&mut stream,&status,&headers).await?;stream.write_all(response.body()).await?;return Ok(());
    }
    let Some(ticket) = target.strip_prefix("/video?ticket=") else {
        return write_http_headers(&mut stream,"404 Not Found",&[("Content-Length","0".to_string())]).await;
    };
    let grant=PUBLIC_VIDEO_GRANTS.lock().ok().and_then(|g|g.get(ticket).cloned());
    let Some(grant)=grant else {return write_http_headers(&mut stream,"403 Forbidden",&[("Content-Length","0".into())]).await;};
    let check=tauri::async_runtime::spawn_blocking(move|| {
        crate::t_cmds::with_current_library(&grant.library,|| {
            if let Some(id)=grant.file_id {if crate::t_media_lifecycle::is_private_file(id)? {return Err("Use the private viewer".into());}}
            if !std::path::Path::new(&grant.source).is_file() {return Err("Source unavailable".into());}
            Ok(grant.path.clone())
        })
    }).await;
    let file_path=match check {Ok(Ok(path))=>path,_=>return write_http_headers(&mut stream,"403 Forbidden",&[("Content-Length","0".into())]).await};
    let Ok(metadata) = tokio::fs::metadata(&file_path).await else {
        return write_http_headers(
            &mut stream,
            "404 Not Found",
            &[("Content-Length", "0".to_string())],
        )
        .await;
    };
    let file_size = metadata.len();
    let content_type = video_content_type(&file_path).to_string();
    let range_header = lines.find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("range") {
            Some(value.trim().to_string())
        } else {
            None
        }
    });

    let Ok(mut file) = tokio::fs::File::open(&file_path).await else {
        return write_http_headers(
            &mut stream,
            "404 Not Found",
            &[("Content-Length", "0".to_string())],
        )
        .await;
    };

    if let Some(range_header) = range_header {
        let Some((start, end)) = parse_http_range(&range_header, file_size) else {
            return write_http_headers(
                &mut stream,
                "416 Range Not Satisfiable",
                &[
                    ("Access-Control-Allow-Origin", "*".to_string()),
                    ("Accept-Ranges", "bytes".to_string()),
                    ("Content-Range", format!("bytes */{}", file_size)),
                    ("Content-Length", "0".to_string()),
                ],
            )
            .await;
        };

        let chunk_len = end - start + 1;
        write_http_headers(
            &mut stream,
            "206 Partial Content",
            &[
                ("Content-Type", content_type),
                ("Access-Control-Allow-Origin", "*".to_string()),
                ("Accept-Ranges", "bytes".to_string()),
                (
                    "Content-Range",
                    format!("bytes {}-{}/{}", start, end, file_size),
                ),
                ("Content-Length", chunk_len.to_string()),
                ("Cache-Control", "no-store".to_string()),
                ("Connection", "close".to_string()),
            ],
        )
        .await?;

        if method != "HEAD" {
            file.seek(std::io::SeekFrom::Start(start)).await?;
            let mut reader = file.take(chunk_len);
            tokio::io::copy(&mut reader, &mut stream).await?;
        }
        return Ok(());
    }

    write_http_headers(
        &mut stream,
        "200 OK",
        &[
            ("Content-Type", content_type),
            ("Access-Control-Allow-Origin", "*".to_string()),
            ("Accept-Ranges", "bytes".to_string()),
            ("Content-Length", file_size.to_string()),
            ("Cache-Control", "no-store".to_string()),
            ("Connection", "close".to_string()),
        ],
    )
    .await?;

    if method != "HEAD" {
        tokio::io::copy(&mut file, &mut stream).await?;
    }

    Ok(())
}
