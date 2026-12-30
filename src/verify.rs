use crate::{
    files::Exchange,
    net::{Peer, Server, Ticket},
    store::Store,
};
use anyhow::{Result, ensure};
use std::fs;
use tokio::sync::oneshot;

pub async fn self_test() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let host = Store::new(&tmp.path().join("host"))?;
    let guest = Store::new(&tmp.path().join("guest"))?;
    let original = tmp.path().join("Sample.txt");
    let data = b"SalemDrop / local self-test\n";
    fs::write(&original, data)?;
    let server = Server::prepare(
        host.clone(),
        "127.0.0.1:0".parse()?,
        60,
        std::slice::from_ref(&original),
    )
    .await?;
    let ticket_path = server.ticket_path().to_owned();
    let peer = Peer::new(Ticket::read(&ticket_path)?)?;
    let (stop, done) = oneshot::channel();
    let task = tokio::spawn(server.run(async {
        let _ = done.await;
    }));
    let enqueued = peer.send(&original).await?;
    ensure!(host.pending()? == std::slice::from_ref(&enqueued));
    ensure!(fs::read(host.accept(&enqueued.id).await?)? == data);
    println!("PASS  TLS upload and local approval");
    let offers = peer.list().await?;
    ensure!(offers.len() == 1 && offers[0].sha256 == enqueued.sha256);
    let fetched = peer.pull(&guest, &offers[0].id).await?;
    ensure!(fs::read(&fetched)? == data);
    println!("PASS  TLS download and SHA-256 verification");
    let _ = stop.send(());
    task.await??;
    ensure!(!ticket_path.exists());
    let shared = tmp.path().join("exchange");
    let bridge = Exchange::open(&host, &shared, true)?;
    let (out, checksum) = bridge.publish(&original).await?;
    ensure!(checksum == enqueued.sha256);
    fs::copy(out, shared.join("To PC/Sample.txt"))?;
    let copy = bridge.import(&host, "Sample.txt").await?;
    let accepted = host.accept(&copy.id).await?;
    ensure!(accepted.ends_with("Sample (1).txt") && fs::read(accepted)? == data);
    println!("PASS  Folder handoff, staging and duplicate protection");
    println!(
        "Local self-test complete. Real iPhone and SMB connectivity still need a device test."
    );
    Ok(())
}
