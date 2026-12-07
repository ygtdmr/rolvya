use super::*;
use base64::Engine;
use std::path::Path;

/// Upper bound on files in one reviewed distribution directory.
const MAX_FILES: usize = 128;

/// Flat file names a reviewed browser distribution may contain, with their
/// media type and byte limit. Anything else rejects the whole directory.
/// ADR 0051: one entry script and one stylesheet (both SRI-pinned in the
/// HTML), lazy route chunks, self-hosted fonts, the hand-converted brand SVGs
/// and content-addressed language catalogs.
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
            Some(("application/javascript; charset=utf-8", 1024 * 1024))
        }
        _ if name.starts_with("chunk-") && name.ends_with(".js") => {
            Some(("application/javascript; charset=utf-8", 1024 * 1024))
        }
        _ if name.starts_with("app.") && name.ends_with(".css") => {
            Some(("text/css; charset=utf-8", 512 * 1024))
        }
        _ if name.starts_with("font-") && name.ends_with(".woff2") => {
            Some(("font/woff2", 256 * 1024))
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
    ["/app.", "/chunk-", "/font-", "/rolvya-", "/locale-"]
        .iter()
        .any(|p| name.starts_with(p))
}
/// A client-side route the browser router owns (ADR 0051): served as the
/// shell. Never an API path, a file name, a traversal or an encoded path.
pub(super) fn shell_route(path: &str) -> bool {
    path.len() <= 256
        && path.starts_with('/')
        && path != "/api"
        && !path.starts_with("/api/")
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/_-".contains(&c))
        && path[1..].split('/').all(|segment| !segment.is_empty())
}
/// A panel route may carry its view state in a short query (`?task=…`, `?tab=plan`),
/// so a reload or a shared link opens the same view. Only the shell takes one:
/// files, health probes and the API never do. The server ignores the query; the
/// panel validates it.
pub(super) fn shell_query(path: &str, query: &str) -> bool {
    (path == "/" || shell_route(path))
        && !path.starts_with("/health/")
        && !query.is_empty()
        && query.len() <= 512
        && query
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"=&_-.~%".contains(&c))
}
/// Records the single entry script and the single stylesheet, whatever order
/// the directory lists them in; a second file of either kind is refused.
pub(super) fn record_bundle(
    name: &str,
    app: &mut Option<String>,
    stylesheet: &mut Option<String>,
) -> Result<(), AuthError> {
    if !name.starts_with("app.") {
        return Ok(());
    }
    let slot = if name.ends_with(".css") {
        stylesheet
    } else {
        app
    };
    if slot.is_some() {
        return Err(AuthError::InvalidInput);
    }
    *slot = Some(name.to_owned());
    Ok(())
}
fn sri(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(sha2::Sha384::digest(bytes))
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
        let mut stylesheet = None;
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
            record_bundle(&name, &mut app, &mut stylesheet)?;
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
        let stylesheet = stylesheet.ok_or(AuthError::InvalidInput)?;
        let html = std::str::from_utf8(&files.get("/index.html").ok_or(AuthError::InvalidInput)?.0)
            .map_err(|_| AuthError::InvalidInput)?;
        let csp = html
            .split_once("<meta http-equiv=\"Content-Security-Policy\" content=\"")
            .and_then(|(_, s)| s.split_once('"'))
            .ok_or(AuthError::InvalidInput)?
            .0
            .replace("&#39;", "'")
            .replace("&amp;", "&");
        let pinned = |name: &str| -> Result<String, AuthError> {
            Ok(sri(&files
                .get(&format!("/{name}"))
                .ok_or(AuthError::InvalidInput)?
                .0))
        };
        let (app_sri, css_sri) = (pinned(&app)?, pinned(&stylesheet)?);
        if csp.contains("unsafe-")
            || !csp.contains("style-src-attr 'none'")
            || !csp.contains("connect-src 'self'")
            || !csp.contains("object-src 'none'")
            || !csp.contains("default-src 'none'")
            || !csp.contains("script-src 'self'")
            || !csp.contains("style-src 'self'")
            || !csp.contains("font-src 'self'")
            || !html.contains(&format!("src=\"/{app}\""))
            || !html.contains(&format!("integrity=\"sha384-{app_sri}\""))
            || !html.contains(&format!("href=\"/{stylesheet}\""))
            || !html.contains(&format!("integrity=\"sha384-{css_sri}\""))
        {
            return Err(AuthError::InvalidInput);
        }
        let csp = header::HeaderValue::from_str(&format!("{csp}; frame-ancestors 'none'"))
            .map_err(|_| AuthError::InvalidInput)?;
        Ok(Self { files, csp })
    }
    pub(super) fn response(&self, path: &str) -> Option<Response<Body>> {
        let name = match self.files.get_key_value(path) {
            Some((name, _)) if path != "/" => name.as_str(),
            _ if path == "/" || shell_route(path) => "/index.html",
            _ => return None,
        };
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

/// Test-only minimal valid distribution: shell files, one entry script and one
/// stylesheet, each referenced with SRI under the given policy.
#[cfg(test)]
pub(crate) fn fixture_shell(csp: &str, css_integrity: bool) -> Vec<(&'static str, Vec<u8>)> {
    let sri = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(sha2::Sha384::digest(b));
    let (app, css) = (b"void 0;".as_slice(), b"a{color:red}".as_slice());
    let css_sri = if css_integrity {
        sri(css)
    } else {
        sri(b"other")
    };
    let html = format!(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"{}\"><link rel=\"stylesheet\" href=\"/app.abcdefgh.css\" integrity=\"sha384-{css_sri}\"><script type=\"module\" src=\"/app.abcdefgh.js\" integrity=\"sha384-{}\"></script>",
        csp.replace('\'', "&#39;"),
        sri(app)
    );
    vec![
        ("index.html", html.into_bytes()),
        ("app.abcdefgh.js", app.to_vec()),
        ("app.abcdefgh.css", css.to_vec()),
        ("sw.js", b"void 0;".to_vec()),
        ("manifest.webmanifest", b"{}".to_vec()),
    ]
}
