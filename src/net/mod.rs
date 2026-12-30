//! A local HTTPS session. Each run gets a new trust anchor and bearer token.
//! No system certificate, discovery service or firewall rule is installed.
mod client;
mod server;
pub use client::Peer;
pub use server::Server;

use crate::model::validate_digest;
use anyhow::{Result, ensure};
use axum::body::Body;
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::io::AsyncRead;
use tokio_util::io::StreamReader;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub address: SocketAddrV4,
    pub expires: u64,
    certificate: String,
    token: String,
}

pub fn local(ip: Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private()
}

pub fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

impl Ticket {
    pub fn read(path: &Path) -> Result<Self> {
        ensure!(
            std::fs::metadata(path)?.len() < 16384,
            "ticket is too large"
        );
        let t: Self = serde_json::from_slice(&std::fs::read(path)?)?;
        t.validate()?;
        Ok(t)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            local(*self.address.ip()) && self.address.port() != 0,
            "expected a private or loopback IPv4 address"
        );
        ensure!(now()? < self.expires, "ticket expired");
        validate_digest(&self.token)?;
        Ok(())
    }
}

fn reader(body: Body) -> impl AsyncRead + Unpin {
    StreamReader::new(body.into_data_stream().map_err(std::io::Error::other))
}
