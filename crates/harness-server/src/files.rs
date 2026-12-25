//! The phone client's files. They are read into memory at start, so a request only ever picks
//! from that list: no path from the network reaches the disk.
use axum::{
    body::Bytes,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use std::{collections::HashMap, path::Path};

const MAX_TOTAL: usize = 64 * 1024 * 1024;

struct File {
    kind: &'static str,
    bytes: Bytes,
    tag: String,
}

#[derive(Default)]
pub struct Files(HashMap<String, File>);

fn kind(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, end)| end.to_ascii_lowercase()).as_deref() {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("webmanifest") => "application/manifest+json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("wasm") => "application/wasm",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

impl Files {
    /// Reads the folder. Hidden files, source maps and links are left out.
    pub fn load(root: &Path) -> Result<Self, String> {
        let mut files = Self::default();
        if root.is_dir() {
            files.add(root, "", &mut 0)?;
        }
        Ok(files)
    }

    fn add(&mut self, dir: &Path, prefix: &str, total: &mut usize) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("{}: {e}", dir.display());
        for entry in std::fs::read_dir(dir).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let Ok(name) = entry.file_name().into_string() else { continue };
            let what = entry.file_type().map_err(failed)?;
            if name.starts_with('.') || name.ends_with(".map") || what.is_symlink() {
                continue;
            }
            let path = format!("{prefix}/{name}");
            if what.is_dir() {
                self.add(&entry.path(), &path, total)?;
                continue;
            }
            let bytes = std::fs::read(entry.path()).map_err(failed)?;
            *total += bytes.len();
            if *total > MAX_TOTAL {
                return Err(format!("Thư mục web lớn hơn {} MB.", MAX_TOTAL >> 20));
            }
            let tag = format!("\"{}\"", &crate::accounts::hash_bytes(&bytes)[..32]);
            self.0.insert(path, File { kind: kind(&name), bytes: bytes.into(), tag });
        }
        Ok(())
    }

    pub fn has_client(&self) -> bool {
        self.0.contains_key("/index.html")
    }

    pub fn serve(&self, path: &str, headers: &HeaderMap) -> Response {
        let page = path.rsplit('/').next().is_none_or(|last| !last.contains('.'));
        // Any other address of the client is one of its own screens.
        let Some((name, file)) = self.0.get_key_value(path).or_else(|| page.then(|| self.0.get_key_value("/index.html")).flatten()) else {
            let text = if self.has_client() { "Not found." } else { "The web client is not installed next to this server." };
            return (StatusCode::NOT_FOUND, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response();
        };
        // Files under /assets/ carry a hash in their name; the rest is asked for again each time.
        let cache = if name.starts_with("/assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
        let same = headers.get(header::IF_NONE_MATCH).is_some_and(|v| v.to_str().is_ok_and(|v| v.split(',').any(|t| t.trim().trim_start_matches("W/") == file.tag)));
        let mut response = if same { StatusCode::NOT_MODIFIED.into_response() } else { ([(header::CONTENT_TYPE, file.kind)], file.bytes.clone()).into_response() };
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
        response.headers_mut().insert(header::ETAG, HeaderValue::from_str(&file.tag).expect("ASCII"));
        response
    }
}
