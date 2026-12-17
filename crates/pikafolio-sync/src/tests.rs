use super::*;
use reqwest::Client;
use std::fs;
fn entry(name: &str, data: &[u8]) -> Entry {
    Entry {
        name: name.into(),
        size: data.len() as u64,
        hash: format!("{:x}", Sha256::digest(data)),
    }
}
#[test]
fn recovery() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let db = root.join("sync.db");
    for bad in [
        "../a.jpg",
        "/a.jpg",
        "a.exe",
        "C:/a.jpg",
        "sub/../a.jpg",
        "a\\b.jpg",
        "NUL.jpg",
    ] {
        assert!(Batch::create(root, &db, vec![entry(bad, b"x")]).is_err())
    }
    let mut data = vec![2; BLOCK as usize + 7];
    data[..3].copy_from_slice(&[255, 216, 255]);
    let entries = vec![entry("album/test.jpg", &data)];
    let mut b = Batch::create(root, &db, entries.clone()).unwrap();
    let f = b.files[0].id.clone();
    assert!(b.put(&f, 1, &[2; 7]).is_err());
    b.put(&f, 0, &data[..BLOCK as usize]).unwrap();
    assert!(b.finish().is_err());
    let mut b = Batch::create(root, &db, entries.clone()).unwrap();
    assert_eq!(b.files[0].offset, BLOCK);
    b.put(&b.files[0].id.clone(), 1, &[1; 7]).unwrap();
    assert!(b.finish().is_err());
    let mut b = Batch::create(root, &db, entries.clone()).unwrap();
    for (i, chunk) in data.chunks(BLOCK as usize).enumerate() {
        b.put(&b.files[0].id.clone(), i as u64, chunk).unwrap();
    }
    let p = b.finish().unwrap();
    assert_eq!(fs::read(&p[0]).unwrap(), data);
    assert!(Batch::create(root, &db, entries).unwrap().files[0].skip);
    let mut b = Batch::create(
        root,
        &db,
        vec![
            entry("album/test.jpg", b"\xff\xd8\xffhello"),
            entry("album/test.mov", b"0000ftyp"),
        ],
    )
    .unwrap();
    for (i, d) in [b"\xff\xd8\xffhello", b"0000ftyp"].iter().enumerate() {
        b.put(&b.files[i].id.clone(), 0, *d).unwrap();
    }
    let paths = b.finish().unwrap();
    assert_eq!(paths[0].file_stem(), paths[1].file_stem());
    assert_ne!(paths[0], p[0]);
    assert_eq!(fs::read(&p[0]).unwrap(), data);
}
async fn service(root: &std::path::Path) -> Service {
    let path = root.join("photo.jpg");
    fs::write(&path, b"\xff\xd8\xffabc").unwrap();
    Service::start(
        Ipv4Addr::LOCALHOST,
        Some(root.into()),
        root.join("sync.db"),
        vec![Share {
            name: "photo.jpg".into(),
            path,
            thumb: None,
        }],
        |_| {},
    )
    .await
    .unwrap()
}
#[tokio::test]
async fn renew_expired_qr() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = service(dir.path()).await;
    let old_qr = s.qr.clone();
    let old = {
        let mut p = s.core.pair.lock().unwrap();
        p.invite.created -= std::time::Duration::from_secs(121);
        p.invite.secret.clone()
    };
    let api = format!("http://{}/api/v1/pair", s.address);
    let c = Client::builder().no_proxy().build().unwrap();
    let pair = |secret: &str| {
        c.post(&api)
            .json(&json!({"name":"phone","secret":secret}))
            .send()
    };
    assert_eq!(s.status()["seconds"], 0);
    assert_eq!(pair(&old).await.unwrap().status(), 403);
    s.refresh_qr().unwrap();
    assert_ne!(old_qr, s.qr);
    assert!(s.status()["seconds"].as_u64().unwrap() > 0);
    assert_eq!(s.status()["count"], 1);
    assert_eq!(pair(&old).await.unwrap().status(), 403);
    let fresh = s.core.pair.lock().unwrap().invite.secret.clone();
    assert!(pair(&fresh).await.unwrap().status().is_success());
    assert!(s.refresh_qr().is_err());
}
#[tokio::test]
async fn phone() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let api = format!("http://{}/api/v1", s.address);
    let c = Client::builder().no_proxy().build().unwrap();
    let pair = || {
        c.post(format!("{api}/pair"))
            .json(&json!({"name":"phone","secret":s.core.pair.lock().unwrap().invite.secret}))
            .send()
    };
    let r: Value = pair().await.unwrap().json().await.unwrap();
    assert_eq!(pair().await.unwrap().status(), 403);
    let token = r["token"].as_str().unwrap();
    let list = || {
        c.get(format!("{api}/shares/current"))
            .bearer_auth(token)
            .send()
    };
    assert_eq!(list().await.unwrap().status(), 403);
    s.approve(r["code"].as_str().unwrap(), false, true).unwrap();
    let items: Value = list().await.unwrap().json().await.unwrap();
    let url = format!(
        "{api}/shares/current/files/{}/original",
        items[0]["id"].as_str().unwrap()
    );
    let res = c
        .get(url)
        .header("range", "bytes=3-5")
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 206);
    assert_eq!(res.text().await.unwrap(), "abc");
    assert_eq!(
        c.post(format!("{api}/transfers"))
            .bearer_auth(token)
            .json(&vec![entry("test.jpg", b"a")])
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
}
#[tokio::test]
async fn desktop() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let sender = service(a.path()).await;
    let receiver = service(b.path()).await;
    sender
        .send(receiver.address.clone(), receiver.fingerprint.clone())
        .unwrap();
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let state = receiver.status();
        if state["secure"] == true && state["approved"] == false {
            receiver
                .approve(state["code"].as_str().unwrap(), true, false)
                .unwrap()
        }
        if sender.status()["message"]
            .as_str()
            .unwrap()
            .contains("发送完成")
        {
            assert_eq!(
                fs::read(receiver.status()["paths"][0].as_str().unwrap()).unwrap(),
                b"\xff\xd8\xffabc"
            );
            return;
        }
    }
    panic!("{}", sender.status())
}

#[tokio::test]
#[ignore = "需要 2 GB 可用磁盘"]
async fn large_transfer() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let mut shares = vec![];
    for i in 0..1000 {
        let name = format!("test-{i}.jpg");
        let path = a.path().join(&name);
        fs::write(
            &path,
            [&[0xff, 0xd8, 0xff, 0xe0][..], i.to_string().as_bytes()].concat(),
        )
        .unwrap();
        if i == 0 {
            fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_len(2 << 30)
                .unwrap()
        }
        shares.push(Share {
            path,
            name,
            thumb: None,
        });
    }
    let sender = Service::start(
        Ipv4Addr::LOCALHOST,
        None,
        a.path().join("db"),
        shares,
        |_| {},
    )
    .await
    .unwrap();
    let receiver = service(b.path()).await;
    sender
        .send(receiver.address.clone(), receiver.fingerprint.clone())
        .unwrap();
    for _ in 0..3000 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let s = receiver.status();
        if s["secure"] == true && s["approved"] == false {
            receiver
                .approve(s["code"].as_str().unwrap(), true, false)
                .unwrap()
        }
        let message = sender.status()["message"].to_string();
        assert!(!message.contains("失败"), "{message}");
        if message.contains("发送完成") {
            let paths = s["paths"].as_array().unwrap();
            assert_eq!(paths.len(), 1000);
            for path in paths {
                let p = std::path::Path::new(path.as_str().unwrap());
                assert_eq!(
                    storage::digest(&a.path().join(p.file_name().unwrap())).unwrap(),
                    storage::digest(p).unwrap()
                );
            }
            return;
        }
    }
    panic!("传输超时")
}

#[tokio::test]
#[ignore = "本机浏览器集成测试"]
async fn mobile_browser() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let url = format!(
        "http://{}/#{}",
        s.address,
        s.core.pair.lock().unwrap().invite.secret
    );
    let mut child =
        tokio::process::Command::new(std::env::var("PYTHON").unwrap_or("python3".into()))
            .arg("../../scripts/browser.py")
            .env("TEST_URL", url)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
    for _ in 0..300 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let state = s.status();
        if state["approved"] == false && state["code"] != "" {
            s.approve(state["code"].as_str().unwrap(), true, true)
                .unwrap();
        }
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            return;
        }
    }
    panic!("浏览器测试超时")
}

#[test]
fn rejects_wrong_header_and_directory_link() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("sync.db");
    let mut b = Batch::create(dir.path(), &db, vec![entry("x.jpg", b"plain text")]).unwrap();
    b.put(&b.files[0].id.clone(), 0, b"plain text").unwrap();
    assert!(b.finish().is_err());
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("快传收件箱").join(day))
            .unwrap();
        let mut b = Batch::create(dir.path(), &db, vec![entry("x.jpg", b"\xff\xd8\xff")]).unwrap();
        b.put(&b.files[0].id.clone(), 0, b"\xff\xd8\xff").unwrap();
        assert!(b.finish().is_err());
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }
}
