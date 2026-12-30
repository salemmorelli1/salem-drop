use super::{Ticket, reader};
use crate::{
    model::{BUFFER, MAX_COUNT, Receipt, leaf, validate_id},
    store::{Store, deliver, open_file},
};
use anyhow::{Context, Result, ensure};
use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::{BodyExt, Limited};
use hyper_util::rt::TokioIo;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, ServerName},
};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::TlsConnector;
use tokio_util::io::ReaderStream;

pub struct Peer {
    ticket: Ticket,
    tls: TlsConnector,
}

async fn json<T: serde::de::DeserializeOwned>(body: Body) -> Result<T> {
    let buf = timeout(
        Duration::from_secs(30),
        Limited::new(body, 256 * 1024).collect(),
    )
    .await?
    .map_err(|_| anyhow::anyhow!("incomplete or oversized receipt"))?
    .to_bytes();
    Ok(serde_json::from_slice(&buf)?)
}

impl Peer {
    pub fn new(ticket: Ticket) -> Result<Self> {
        ticket.validate()?;
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from(hex::decode(&ticket.certificate)?))?;
        let cfg = ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_no_client_auth();
        Ok(Self {
            ticket,
            tls: TlsConnector::from(Arc::new(cfg)),
        })
    }
    async fn request(&self, mut request: Request<Body>, status: StatusCode) -> Result<Body> {
        self.ticket.validate()?;
        let addr = self.ticket.address;
        request
            .headers_mut()
            .insert(header::HOST, addr.to_string().parse()?);
        let mut bearer = header::HeaderValue::from_str(&format!("Bearer {}", self.ticket.token))?;
        bearer.set_sensitive(true);
        request.headers_mut().insert(header::AUTHORIZATION, bearer);
        let stream = timeout(Duration::from_secs(10), TcpStream::connect(addr)).await??;
        let host = ServerName::from(std::net::IpAddr::V4(*addr.ip()));
        let tls = timeout(Duration::from_secs(10), self.tls.connect(host, stream)).await??;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls)).await?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let response = timeout(Duration::from_secs(3600), sender.send_request(request)).await??;
        ensure!(
            response.status() == status,
            "peer returned {}",
            response.status()
        );
        Ok(Body::new(response.into_body()))
    }
    pub async fn list(&self) -> Result<Vec<Receipt>> {
        let req = Request::get("/v1/offers").body(Body::empty())?;
        let items: Vec<Receipt> = json(self.request(req, StatusCode::OK).await?).await?;
        ensure!(items.len() <= MAX_COUNT, "too many offers");
        for item in &items {
            item.validate()?;
        }
        Ok(items)
    }
    pub async fn pull(&self, store: &Store, id: &str) -> Result<PathBuf> {
        validate_id(id)?;
        let r = self
            .list()
            .await?
            .into_iter()
            .find(|r| r.id == id)
            .context("unknown offer")?;
        let req = Request::get(format!("/v1/offers/{id}")).body(Body::empty())?;
        let response = self.request(req, StatusCode::OK).await?;
        let (path, _) = deliver(
            &store.received(),
            &r.name,
            reader(response),
            r.bytes,
            Some(&r.sha256),
        )
        .await?;
        Ok(path)
    }
    pub async fn send(&self, file: &Path) -> Result<Receipt> {
        let name = leaf(file)?;
        let (mut src, size) = open_file(file)?;
        let mut hash = Sha256::new();
        let mut buf = vec![0u8; BUFFER];
        let mut total = 0u64;
        loop {
            let n = src.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            total += n as u64;
            ensure!(total <= size, "source grew while hashing");
            hash.update(&buf[..n]);
        }
        ensure!(total == size, "source shrank while hashing");
        let digest = hex::encode(hash.finalize());
        src.rewind().await?;
        let url = format!("/v1/inbox/{}", utf8_percent_encode(&name, NON_ALPHANUMERIC));
        let req = Request::put(url)
            .header(header::CONTENT_LENGTH, size)
            .header("x-content-sha256", &digest)
            .body(Body::from_stream(ReaderStream::with_capacity(
                src.take(size),
                BUFFER,
            )))?;
        let item: Receipt = json(self.request(req, StatusCode::CREATED).await?).await?;
        item.validate()?;
        ensure!(
            item.sha256 == digest && item.name == name && item.bytes == size,
            "unexpected receipt"
        );
        Ok(item)
    }
}
