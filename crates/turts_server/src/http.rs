//! HTTP endpoints: advertisement, lockfile, package bytes.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;

use crate::boot::Booted;

const JSON: &str = "application/json";
const BYTES: &str = "application/octet-stream";

/// Bind the HTTP listener. A port 0 takes a free port: the caller reads it with `local_addr`. The error
/// text keeps the words `cannot bind the HTTP listener on`, which the host script reads.
pub fn bind_http(listen: SocketAddr) -> Result<std::net::TcpListener, String> {
    std::net::TcpListener::bind(listen)
        .map_err(|error| format!("cannot bind the HTTP listener on {listen}: {error}"))
}

/// Serve on a socket that `bind_http` made, on a new thread with its own tokio runtime. The socket is bound
/// before the call, so a connection made after the bind waits in the backlog until the thread accepts it.
pub fn serve_http(
    socket: std::net::TcpListener,
    booted: Arc<Booted>,
    static_dir: Option<PathBuf>,
) -> JoinHandle<()> {
    socket
        .set_nonblocking(true)
        .expect("the HTTP listener becomes non-blocking");
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("the tokio runtime starts");
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(socket)
                .expect("the HTTP listener joins the runtime");
            axum::serve(listener, router(booted, static_dir))
                .await
                .expect("the HTTP server runs");
        });
    })
}

fn router(booted: Arc<Booted>, static_dir: Option<PathBuf>) -> Router {
    let router = Router::new()
        .route("/advertisement.json", get(advertisement))
        .route("/lockfile.json", get(lockfile))
        .route("/packages/{name}", get(package))
        .with_state(booted);
    let router = match static_dir {
        Some(dir) => router.fallback_service(static_service(dir)),
        None => router,
    };
    router.layer(CorsLayer::permissive())
}

/// The folder `static_dir` as a service. A file whose real path (after the symbolic links)
/// is outside the folder is not served: a link in the folder must not give a file that the
/// operator did not put there (`inside`).
fn static_service(dir: PathBuf) -> Router {
    let root = Arc::new(dir.canonicalize().unwrap_or_else(|_| dir.clone()));
    Router::new()
        .fallback_service(ServeDir::new(dir).precompressed_br().precompressed_gzip())
        .layer(middleware::from_fn_with_state(root, keep_inside))
}

async fn keep_inside(State(root): State<Arc<PathBuf>>, request: Request, next: Next) -> Response {
    if inside(&root, request.uri().path()) {
        next.run(request).await
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

/// The text of a URL path with each `%XX` decoded, as the file service reads it.
fn percent_decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |byte: u8| char::from(byte).to_digit(16);
        if bytes[at] == b'%'
            && at + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[at + 1]), hex(bytes[at + 2]))
        {
            out.push((high * 16 + low) as u8);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether every file that the file service can read for `url_path` has its real path inside
/// `root` (the canonical path of the folder). The service can read the file, its `.br` and
/// `.gz` variants, and, for a folder, its `index.html` with the same variants. A path with a
/// `..` part is refused. A file that does not exist is allowed: the service answers 404.
fn inside(root: &std::path::Path, url_path: &str) -> bool {
    let mut target = root.to_path_buf();
    for part in percent_decode(url_path).split('/') {
        match part {
            "" | "." => {}
            ".." => return false,
            part => target.push(part),
        }
    }
    let mut candidates = vec![target.clone()];
    if target.is_dir() {
        candidates.push(target.join("index.html"));
    }
    candidates.into_iter().all(|file| {
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        ["", ".br", ".gz"].iter().all(|suffix| {
            let mut variant = file.clone();
            if let Some(name) = &name {
                variant.set_file_name(format!("{name}{suffix}"));
            }
            match variant.canonicalize() {
                Ok(real) => real.starts_with(root),
                Err(_) => true,
            }
        })
    })
}

async fn advertisement(State(booted): State<Arc<Booted>>) -> Response {
    ([(header::CONTENT_TYPE, JSON)], booted.advertisement.clone()).into_response()
}

async fn lockfile(State(booted): State<Arc<Booted>>) -> Response {
    ([(header::CONTENT_TYPE, JSON)], booted.lockfile.clone()).into_response()
}

async fn package(State(booted): State<Arc<Booted>>, Path(name): Path<String>) -> Response {
    if name == booted.package_file_name {
        (
            [(header::CONTENT_TYPE, BYTES)],
            booted.package_bytes.clone(),
        )
            .into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A folder with a file, a link to a file outside, a link to a folder outside, and a link to
    /// a file inside. The static service runs on a free port (a bind to port 0).
    fn serve(name: &str) -> (PathBuf, String) {
        let base = std::env::temp_dir().join(format!("turts_http_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (public, outside) = (base.join("public"), base.join("outside"));
        std::fs::create_dir_all(&public).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(public.join("ok.txt"), "inside").unwrap();
        std::fs::write(outside.join("secret.txt"), "SECRET").unwrap();
        symlink(outside.join("secret.txt"), public.join("link.txt")).unwrap();
        symlink(&outside, public.join("linkdir")).unwrap();
        symlink(public.join("ok.txt"), public.join("same.txt")).unwrap();
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        socket.set_nonblocking(true).unwrap();
        let address = socket.local_addr().unwrap();
        let router = static_service(public);
        std::thread::spawn(move || {
            tokio::runtime::Runtime::new()
                .unwrap()
                .block_on(async move {
                    let listener = tokio::net::TcpListener::from_std(socket).unwrap();
                    axum::serve(listener, router).await.unwrap();
                });
        });
        (base, format!("http://{address}"))
    }

    fn get(url: &str) -> (u16, String) {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let mut response = agent.get(url).call().unwrap();
        let status = response.status().as_u16();
        (
            status,
            response.body_mut().read_to_string().unwrap_or_default(),
        )
    }

    /// L1. A link in `static_dir` to a file outside the folder gives 404, for a file link and
    /// for a folder link, also with the path in percent form. A file inside, and a link that
    /// stays inside, are served. Red when the file service follows the link (the status is 200
    /// and the body is SECRET).
    #[test]
    fn l1_a_symbolic_link_out_of_the_folder_is_not_served() {
        let (base, url) = serve("links");
        assert_eq!(get(&format!("{url}/ok.txt")), (200, "inside".into()));
        assert_eq!(get(&format!("{url}/same.txt")), (200, "inside".into()));
        for path in [
            "link.txt",
            "linkdir/secret.txt",
            "%6Cink.txt",
            "linkdir%2Fsecret.txt",
        ] {
            let (status, body) = get(&format!("{url}/{path}"));
            assert_eq!(status, 404, "{path}: {body}");
            assert!(!body.contains("SECRET"), "{path}");
        }
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn l1_a_part_with_two_dots_is_refused_and_a_missing_file_is_a_404() {
        let root = std::env::temp_dir();
        assert!(!inside(&root, "/a/../b"));
        assert!(inside(&root, "/does-not-exist-anywhere"));
    }
}
