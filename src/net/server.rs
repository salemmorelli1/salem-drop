use super::{Ticket, local, now, reader};
use crate::{
    model::{
        BUFFER, MAX_COUNT, MAX_FILE, MAX_SESSION, Receipt, id, leaf, validate_digest, validate_name,
    },
    store::{Store, copy_to_new, open_file},
};
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Request, State},
    http::{StatusCode as Status, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, put},
};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use std::{
    net::{SocketAddr, SocketAddrV4},
    path::{Path as FsPath, PathBuf},
    sync::Arc,
    time::Duration,
};
use subtle::ConstantTimeEq;
use tempfile::TempDir;
use tokio::{fs::File, net::TcpListener, sync::Mutex, task::JoinSet, time::timeout};
use tokio_rustls::TlsAcceptor;
use tokio_util::io::ReaderStream;

struct Budget {
    bytes: u64,
    count: usize,
}

struct Session {
    store: Store,
    authorization: String,
    offers: Vec<Receipt>,
    dir: TempDir,
    budget: Mutex<Budget>,
}

pub struct Server {
    listener: TcpListener,
    tls: TlsAcceptor,
    router: Router,
    ticket: Ticket,
    ticket_path: PathBuf,
    lifetime: Duration,
}

impl Server {
    pub async fn prepare(
        store: Store,
        bind: SocketAddrV4,
        seconds: u64,
        paths: &[PathBuf],
    ) -> Result<Self> {
        ensure!(
            local(*bind.ip()),
            "choose a private LAN IPv4 address or loopback, never a wildcard"
        );
        ensure!(
            (1..=3600).contains(&seconds),
            "session must last between 1 and 3600 seconds"
        );
        ensure!(paths.len() <= MAX_COUNT, "too many offers");
        let dir = tempfile::Builder::new()
            .prefix("session-")
            .tempdir_in(store.scratch())?;
        let mut total = 0;
        let mut offers = Vec::new();
        // Copy exactly the files selected at startup, even if their originals later change.
        for path in paths {
            let name = leaf(path)?;
            let (f, bytes) = open_file(path)?;
            total += bytes;
            ensure!(total <= MAX_SESSION, "offers exceed 4 GiB");
            let key = id();
            let sha256 = copy_to_new(f, &dir.path().join(&key), bytes, None).await?;
            offers.push(Receipt {
                id: key,
                name,
                bytes,
                sha256,
            });
        }

        let cert = rcgen::generate_simple_self_signed(vec![bind.ip().to_string()])?;
        let certificate = hex::encode(cert.cert.der().as_ref());
        let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
        let config = ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert.cert.der().clone()], key.into())?;
        let listener = TcpListener::bind(bind).await?;
        let SocketAddr::V4(address) = listener.local_addr()? else {
            anyhow::bail!("expected IPv4")
        };
        let ticket = Ticket {
            address,
            expires: now()? + seconds,
            certificate,
            token: format!("{}{}", id(), id()),
        };
        let ticket_path = dir.path().join("session.ticket");
        std::fs::write(&ticket_path, serde_json::to_vec(&ticket)?)?;
        let session = Arc::new(Session {
            store,
            authorization: format!("Bearer {}", ticket.token),
            offers,
            dir,
            budget: Mutex::new(Budget { bytes: 0, count: 0 }),
        });
        let router = Router::new()
            .route("/v1/offers", get(list))
            .route("/v1/offers/{id}", get(fetch))
            .route("/v1/inbox/{name}", put(upload))
            .fallback(|| async { Status::NOT_FOUND })
            .layer(middleware::from_fn_with_state(
                session.clone(),
                authenticate,
            ))
            .with_state(session);
        Ok(Self {
            listener,
            tls: TlsAcceptor::from(Arc::new(config)),
            router,
            ticket,
            ticket_path,
            lifetime: Duration::from_secs(seconds),
        })
    }
    pub fn ticket_path(&self) -> &FsPath {
        &self.ticket_path
    }
    pub fn ticket(&self) -> &Ticket {
        &self.ticket
    }

    pub async fn run(self, shutdown: impl Future<Output = ()>) -> Result<()> {
        let mut clients = JoinSet::new();
        tokio::pin!(shutdown);
        let timer = tokio::time::sleep(self.lifetime);
        tokio::pin!(timer);
        loop {
            tokio::select! {
                biased;
                _=&mut shutdown=>break,
                _=&mut timer=>break,
                Some(_)=clients.join_next(),if !clients.is_empty()=>{},
                next=self.listener.accept(), if clients.len()<8=>{
                    let (socket,remote)=next?;
                    if !matches!(remote,SocketAddr::V4(s) if local(*s.ip())) {continue;}
                    let acceptor=self.tls.clone();
                    let service=TowerToHyperService::new(self.router.clone());
                    clients.spawn(async move{
                        let Ok(Ok(stream))=timeout(Duration::from_secs(10),acceptor.accept(socket)).await else{return};
                        let mut http=hyper::server::conn::http1::Builder::new();
                        http.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(10))
                            .max_buf_size(32*1024).keep_alive(false);
                        let _=http.serve_connection(TokioIo::new(stream),service).await;
                    });
                }
            }
        }
        clients.shutdown().await;
        Ok(())
    }
}

async fn authenticate(State(s): State<Arc<Session>>, req: Request, next: Next) -> Response {
    let mut headers = req.headers().get_all(header::AUTHORIZATION).iter();
    let token = headers.next().map(|h| h.as_bytes()).unwrap_or_default();
    if headers.next().is_some() || !bool::from(s.authorization.as_bytes().ct_eq(token)) {
        return Status::UNAUTHORIZED.into_response();
    }
    let mut r = next.run(req).await;
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    r
}

async fn list(State(s): State<Arc<Session>>) -> Json<Vec<Receipt>> {
    Json(s.offers.clone())
}

async fn fetch(State(s): State<Arc<Session>>, Path(key): Path<String>) -> Result<Response, Status> {
    let r = s
        .offers
        .iter()
        .find(|r| r.id == key)
        .ok_or(Status::NOT_FOUND)?;
    let file = File::open(s.dir.path().join(&r.id))
        .await
        .map_err(|_| Status::INTERNAL_SERVER_ERROR)?;
    let stream = ReaderStream::with_capacity(file, BUFFER);
    Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_DISPOSITION, "attachment")
        .header(header::CONTENT_LENGTH, r.bytes)
        .header("x-content-type-options", "nosniff")
        .header("x-content-sha256", &r.sha256)
        .body(Body::from_stream(stream))
        .map_err(|_| Status::INTERNAL_SERVER_ERROR)
}

async fn upload(
    State(s): State<Arc<Session>>,
    Path(name): Path<String>,
    req: Request,
) -> Result<(Status, Json<Receipt>), Status> {
    validate_name(&name).map_err(|_| Status::BAD_REQUEST)?;
    let (parts, body) = req.into_parts();
    let h = &parts.headers;
    let bytes: u64 = h
        .get(header::CONTENT_LENGTH)
        .and_then(|x| x.to_str().ok()?.parse().ok())
        .ok_or(Status::LENGTH_REQUIRED)?;
    if bytes > MAX_FILE {
        return Err(Status::PAYLOAD_TOO_LARGE);
    }
    let digest = h
        .get("x-content-sha256")
        .and_then(|x| x.to_str().ok())
        .ok_or(Status::BAD_REQUEST)?;
    validate_digest(digest).map_err(|_| Status::BAD_REQUEST)?;
    // Charge attempts before I/O so many concurrent or failed sends cannot evade the limit.
    {
        let mut b = s.budget.lock().await;
        if b.count >= MAX_COUNT || b.bytes + bytes > MAX_SESSION {
            return Err(Status::TOO_MANY_REQUESTS);
        }
        b.count += 1;
        b.bytes += bytes;
    }
    let r = s
        .store
        .stage(&name, reader(body), bytes, Some(digest))
        .await
        .map_err(|_| Status::UNPROCESSABLE_ENTITY)?;
    eprintln!(
        "Queued {} ({} bytes). Use pending to review.",
        r.id, r.bytes
    );
    Ok((Status::CREATED, Json(r)))
}
