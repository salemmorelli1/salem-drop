use anyhow::Result;
use salem_drop::{
    files::Exchange,
    model::{MAX_FILE, validate_digest, validate_id, validate_name},
    net::local,
    store::Store,
};
use std::fs;
use tempfile::tempdir;

#[test]
fn windows_names_and_controls() {
    for name in [
        "",
        ".",
        "..",
        "../123.jpg",
        "a\\b.pdf",
        "C:img.mov",
        "con.jpg",
        "con .jpg",
        "COm1.photos.jpg",
        "LPT².pdf",
        "AUX.pdf",
        "x:y.txt",
        "bad*.png",
        "report.pdf.lnk",
        "x\n.txt",
        "p\u{202e}exe.jpg",
        " abc.jpg",
        "private.png.",
        ".hidden.gif",
        "-v.pdf",
        "image.png ",
    ] {
        assert!(validate_name(name).is_err(), "{name:?}");
    }
    for name in [
        "hike 01.HEIC",
        "✓.PDF",
        "photo.2026.MOV",
        "image (1).JPG",
        "Résumé.docx",
    ] {
        assert!(validate_name(name).is_ok(), "{name:?}");
    }
    assert!(validate_name(&format!("{}.jpg", "a".repeat(181))).is_err());
}

#[test]
fn keys_and_hashes_are_canonical() {
    assert!(validate_id(&"d".repeat(32)).is_ok());
    assert!(validate_id(&"d".repeat(31)).is_err());
    assert!(validate_id(&"/".repeat(32)).is_err());
    assert!(validate_digest(&"0".repeat(64)).is_ok());
    assert!(validate_digest(&"x".repeat(64)).is_err());
}

#[test]
fn no_public_or_wildcard_listeners() {
    for ip in ["127.0.0.1", "172.16.0.3", "192.168.0.1", "10.0.0.1"] {
        assert!(local(ip.parse().unwrap()));
    }
    for ip in [
        "0.0.0.0",
        "172.32.0.1",
        "224.0.0.1",
        "8.8.8.8",
        "169.254.2.1",
    ] {
        assert!(!local(ip.parse().unwrap()));
    }
}

#[tokio::test]
async fn interruption_and_bad_hash_leave_no_pending_item() -> Result<()> {
    let tmp = tempdir()?;
    let s = Store::new(tmp.path())?;
    let data = b"abc".as_slice();
    for length in [2, 4, MAX_FILE + 1] {
        assert!(s.stage("x.pdf", data, length, None).await.is_err());
    }
    assert!(
        s.stage("x.pdf", data, 3, Some(&"0".repeat(64)))
            .await
            .is_err()
    );
    assert!(s.stage("../escape.pdf", data, 3, None).await.is_err());
    assert_eq!(fs::read_dir(s.queue())?.count(), 0);
    assert_eq!(fs::read_dir(s.received())?.count(), 0);
    Ok(())
}

#[tokio::test]
async fn cancellation_cleans_the_staging_directory() -> Result<()> {
    let tmp = tempdir()?;
    let s = Store::new(tmp.path())?;
    let (reader, _writer) = tokio::io::duplex(64);
    let result = tokio::time::timeout(
        std::time::Duration::from_millis(100),
        s.stage("cancel.mp4", reader, 64, None),
    )
    .await;
    assert!(result.is_err());
    assert_eq!(fs::read_dir(s.queue())?.count(), 0);
    Ok(())
}

#[tokio::test]
async fn restart_and_local_decision() -> Result<()> {
    let tmp = tempdir()?;
    let s = Store::new(tmp.path())?;
    let r = s.stage("hike.heic", b"abc".as_slice(), 3, None).await?;
    assert_eq!(
        r.sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    drop(s);
    let s = Store::new(tmp.path())?;
    assert_eq!(s.pending()?, std::slice::from_ref(&r));
    assert!(!s.received().join(&r.name).exists());
    fs::write(s.received().join(&r.name), b"old")?;
    let path = s.accept(&r.id).await?;
    assert_eq!(fs::read(s.received().join(&r.name))?, b"old");
    assert!(path.ends_with("hike (1).heic"));
    assert_eq!(fs::read(path)?, b"abc");
    assert!(s.accept(&r.id).await.is_err());
    assert!(s.reject("../").is_err());
    Ok(())
}

#[tokio::test]
async fn silent_disk_change_is_detected() -> Result<()> {
    let tmp = tempdir()?;
    let s = Store::new(tmp.path())?;
    let r = s.stage("clip.mov", b"abc".as_slice(), 3, None).await?;
    fs::write(s.queue().join(&r.id).join("payload"), b"xyz")?;
    assert!(s.accept(&r.id).await.is_err());
    assert_eq!(fs::read_dir(s.received())?.count(), 0);
    s.reject(&r.id)?;
    assert!(s.pending()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn exchange_stays_separate_and_retains_originals() -> Result<()> {
    let tmp = tempdir()?;
    let s = Store::new(&tmp.path().join("private"))?;
    assert!(Exchange::open(&s, tmp.path(), true).is_err());
    assert!(Exchange::open(&s, s.root(), true).is_err());
    let path = tmp.path().join("phone");
    let ex = Exchange::open(&s, &path, true)?;
    fs::write(path.join("To PC/photo.jpg"), b"photo")?;
    fs::write(path.join("To PC/photo.jpg.part"), b"unfinished")?;
    assert_eq!(ex.names()?, vec!["photo.jpg"]);
    assert!(ex.import(&s, "../photo.jpg").await.is_err());
    let r = ex.import(&s, "photo.jpg").await?;
    s.reject(&r.id)?;
    assert_eq!(fs::read(path.join("To PC/photo.jpg"))?, b"photo");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn file_and_folder_links_are_refused() -> Result<()> {
    use std::os::unix::fs::symlink;
    let tmp = tempdir()?;
    let s = Store::new(&tmp.path().join("private"))?;
    let dir = tmp.path().join("exchange");
    let ex = Exchange::open(&s, &dir, true)?;
    let private = tmp.path().join("secret.txt");
    fs::write(&private, b"private")?;
    symlink(&private, dir.join("To PC/link.txt"))?;
    assert!(ex.import(&s, "link.txt").await.is_err());
    fs::remove_dir(dir.join("From PC"))?;
    symlink(s.root(), dir.join("From PC"))?;
    assert!(ex.publish(&private).await.is_err());
    Ok(())
}

#[tokio::test]
async fn loopback_transfer() -> Result<()> {
    salem_drop::verify::self_test().await
}
