use super::*;
use base64::Engine;
use std::path::Path;

/// Upper bound on files in one reviewed distribution directory.
const MAX_FILES: usize = 32;

/// Flat file names a reviewed browser distribution may contain, with their
/// media type and byte limit. Anything else rejects the whole directory.
/// Besides the four shell files these are the hand-converted brand SVGs and
/// content-addressed language catalogs; none can carry script authority.
pub fn asset_kind(name: &str) -> Option<(&'static str, u64)> {
    if name.is_empty()
        || name.len() > 96
        || name.starts_with('.')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return None;
    }
    match name {
        "index.html" => Some(("text/html; charset=utf-8", 40_000)),
        "sw.js" => Some(("application/javascript; charset=utf-8", 40_000)),
        "manifest.webmanifest" => Some(("application/manifest+json", 40_000)),
        _ if name.starts_with("app.") && name.ends_with(".js") => {
            Some(("application/javascript; charset=utf-8", 4 * 1024 * 1024))
        }
        _ if name.starts_with("rolvya-") && name.ends_with(".svg") => {
            Some(("image/svg+xml", 64 * 1024))
        }
        _ if is_locale(name) => Some(("application/json; charset=utf-8", 256 * 1024)),
        _ => None,
    }
}
/// `locale-<two lowercase letters>.<12 lowercase hex>.json`
fn is_locale(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("locale-")
        .and_then(|r| r.strip_suffix(".json"))
    else {
        return false;
    };
    let b = rest.as_bytes();
    b.len() == 15
        && b[..2].iter().all(u8::is_ascii_lowercase)
        && b[2] == b'.'
        && b[3..]
            .iter()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}
fn immutable(name: &str) -> bool {
    name.starts_with("/app.") || name.starts_with("/rolvya-") || name.starts_with("/locale-")
}

/// Controller-host build artifacts, not remote/user supplied HTML. Deploy only
/// distributions that pass the existing parsed-HTML/AST production artifact gate.
pub struct BrowserAssets {
    files: BTreeMap<String, (Vec<u8>, &'static str)>,
    csp: header::HeaderValue,
}
impl BrowserAssets {
    pub async fn load(directory: &Path) -> Result<Self, AuthError> {
        let mut entries = tokio::fs::read_dir(directory)
            .await
            .map_err(|_| AuthError::Unavailable)?;
        let mut files = BTreeMap::new();
        let mut app = None;
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|_| AuthError::Unavailable)?
        {
            let name = entry
                .file_name()
                .to_str()
                .ok_or(AuthError::InvalidInput)?
                .to_owned();
            let (kind, limit) = asset_kind(&name).ok_or(AuthError::InvalidInput)?;
            if name.starts_with("app.") {
                if app.is_some() {
                    return Err(AuthError::InvalidInput);
                }
                app = Some(name.clone());
            }
            if files.len() >= MAX_FILES {
                return Err(AuthError::InvalidInput);
            }
            let metadata = tokio::fs::symlink_metadata(entry.path())
                .await
                .map_err(|_| AuthError::Unavailable)?;
            if !metadata.is_file() || metadata.len() > limit {
                return Err(AuthError::InvalidInput);
            }
            let bytes = tokio::fs::read(entry.path())
                .await
                .map_err(|_| AuthError::Unavailable)?;
            if bytes.len() as u64 > limit {
                return Err(AuthError::InvalidInput);
            }
            files.insert(format!("/{name}"), (bytes, kind));
        }
        if !["/index.html", "/sw.js", "/manifest.webmanifest"]
            .iter()
            .all(|f| files.contains_key(*f))
        {
            return Err(AuthError::InvalidInput);
        }
        let app = app.ok_or(AuthError::InvalidInput)?;
        let html = std::str::from_utf8(&files.get("/index.html").ok_or(AuthError::InvalidInput)?.0)
            .map_err(|_| AuthError::InvalidInput)?;
        let csp = html
            .split_once("<meta http-equiv=\"Content-Security-Policy\" content=\"")
            .and_then(|(_, s)| s.split_once('"'))
            .ok_or(AuthError::InvalidInput)?
            .0
            .replace("&#39;", "'")
            .replace("&amp;", "&");
        let sri = base64::engine::general_purpose::STANDARD.encode(sha2::Sha384::digest(
            &files
                .get(&format!("/{app}"))
                .ok_or(AuthError::InvalidInput)?
                .0,
        ));
        if csp.contains("unsafe-")
            || !csp.contains("style-src-attr 'none'")
            || !csp.contains("connect-src 'self'")
            || !csp.contains("object-src 'none'")
            || !csp.contains("default-src 'none'")
            || !csp.contains("script-src 'self'")
            || !html.contains(&format!("integrity=\"sha384-{sri}\""))
            || !html.contains(&format!("src=\"/{app}\""))
        {
            return Err(AuthError::InvalidInput);
        }
        let csp = header::HeaderValue::from_str(&format!("{csp}; frame-ancestors 'none'"))
            .map_err(|_| AuthError::InvalidInput)?;
        Ok(Self { files, csp })
    }
    pub(super) fn response(&self, path: &str) -> Option<Response<Body>> {
        let name = if path == "/" { "/index.html" } else { path };
        let (bytes, mime) = self.files.get(name)?;
        let mut r = Response::new(Body::from(bytes.clone()));
        r.headers_mut()
            .insert(header::CONTENT_TYPE, header::HeaderValue::from_static(mime));
        r.headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, self.csp.clone());
        r.headers_mut().insert(
            header::X_CONTENT_TYPE_OPTIONS,
            header::HeaderValue::from_static("nosniff"),
        );
        r.headers_mut().insert(
            header::REFERRER_POLICY,
            header::HeaderValue::from_static("no-referrer"),
        );
        r.headers_mut().insert(
            header::X_FRAME_OPTIONS,
            header::HeaderValue::from_static("DENY"),
        );
        r.headers_mut().insert(
            "x-rolvya-static",
            header::HeaderValue::from_static("public-shell-v1"),
        );
        r.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static(if immutable(name) {
                "public, max-age=31536000, immutable"
            } else {
                "public, max-age=0, must-revalidate"
            }),
        );
        Some(r)
    }
}
