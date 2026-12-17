use super::*;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::net::SocketAddrV4;
pub fn fingerprint(cert: &[u8]) -> String {
    format!("{:x}", Sha256::digest(cert))[..12].to_uppercase()
}
pub fn discover(core: &Shared, address: &str) -> Result<ServiceDaemon> {
    let addr: SocketAddrV4 = address.parse()?;
    let d = ServiceDaemon::new()?;
    let ty = "_pikafolio._tcp.local.";
    let name = format!("Pika-{}", &id()[..6]);
    let info = ServiceInfo::new(
        ty,
        &name,
        &format!("{name}.local."),
        addr.ip().to_string(),
        addr.port(),
        None,
    )?;
    let own = info.get_fullname().to_owned();
    let rx = d.browse(ty)?;
    d.register(info)?;
    let weak = Arc::downgrade(core);
    std::thread::spawn(move || {
        while let Ok(event) = rx.recv() {
            let Some(c) = weak.upgrade() else { break };
            let mut peers = c.peers.lock().unwrap();
            match event {
                ServiceEvent::ServiceResolved(i) if i.get_fullname() != own => {
                    if let Some(ip) = i.get_addresses_v4().into_iter().find(|a| a.is_private()) {
                        peers.insert(
                            i.get_fullname().to_owned(),
                            format!("{ip}:{}", i.get_port()),
                        );
                    }
                }
                ServiceEvent::ServiceRemoved(_, name) => {
                    peers.remove(&name);
                }
                _ => {}
            }
        }
    });
    Ok(d)
}
use reqwest::Client;
use tokio::task::JoinSet;
fn client() -> reqwest::ClientBuilder {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(180))
}
impl Service {
    pub fn send(&self, address: String, pin: String) -> Result<()> {
        let address: SocketAddrV4 = address.parse()?;
        ensure!(
            address.ip().is_private() || address.ip().is_loopback(),
            "请输入局域网地址"
        );
        ensure!(!self.core.shares.is_empty(), "请先选择照片");
        let c = self.core.clone();
        let mut tasks = self.tasks.lock().unwrap();
        tasks.retain(|h| !h.is_finished());
        ensure!(tasks.is_empty(), "已有发送任务");
        *c.message.lock().unwrap() = "正在连接".into();
        tasks.push(tokio::spawn(async move {
            let result = send(c.clone(), address, pin).await;
            c.record(match result {
                Ok(n) => format!("发送完成 · 对方新增 {n} 个文件"),
                Err(e) => format!("发送失败 · {e}"),
            });
        }));
        Ok(())
    }
}
async fn send(c: Shared, address: SocketAddrV4, pin: String) -> Result<usize> {
    #[derive(Deserialize)]
    struct Identity {
        cert: Vec<u8>,
        port: u16,
    }
    let mut response = client()
        .build()?
        .get(format!("http://{address}/identity"))
        .send()
        .await?
        .error_for_status()?;
    let mut buf = vec![];
    while let Some(chunk) = response.chunk().await? {
        ensure!(buf.len() + chunk.len() < 32768);
        buf.extend_from_slice(&chunk)
    }
    let identity: Identity = serde_json::from_slice(&buf)?;
    ensure!(
        fingerprint(&identity.cert) == pin.trim().to_uppercase(),
        "接收方指纹不匹配"
    );
    let client = client()
        .tls_certs_only([reqwest::Certificate::from_der(&identity.cert)?])
        .build()?;
    let api = format!("https://{}:{}/api/v1", address.ip(), identity.port);
    // 只在接收端证书完全相同时复用本次配对，断线后可重新发清单续传。
    let existing = c.outgoing.lock().unwrap().get(&identity.cert).cloned();
    let r = if let Some(pair) = existing {
        pair
    } else {
        let pair: Value = client
            .post(format!("{api}/pair"))
            .json(&Request {
                name: "PikaFolio 电脑".into(),
                secret: String::new(),
            })
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        c.outgoing
            .lock()
            .unwrap()
            .insert(identity.cert, pair.clone());
        pair
    };
    let token = r["token"].as_str().unwrap_or_default();
    *c.message.lock().unwrap() = format!("请在接收端核对 {} 并允许接收", r["code"]);
    let start = Instant::now();
    loop {
        ensure!(start.elapsed().as_secs() < 120, "等待确认超时");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let status: Value = client
            .get(format!("{api}/status"))
            .bearer_auth(token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if status["upload"] == true {
            break;
        }
    }
    *c.message.lock().unwrap() = "计算文件摘要".into();
    let shares: Vec<_> = c.shares.values().cloned().collect();
    let entries = tokio::task::spawn_blocking(move || {
        shares
            .into_iter()
            .map(|s| {
                Ok((
                    Entry {
                        name: s.name,
                        size: s.path.metadata()?.len(),
                        hash: storage::digest(&s.path)?,
                    },
                    s.path,
                ))
            })
            .collect::<Result<Vec<_>>>()
    })
    .await??;
    #[derive(Deserialize)]
    struct Plan {
        id: String,
        files: Vec<Offset>,
    }
    #[derive(Deserialize)]
    struct Offset {
        id: String,
        offset: u64,
    }
    let plan: Plan = client
        .post(format!("{api}/transfers"))
        .bearer_auth(token)
        .json(&entries.iter().map(|e| &e.0).collect::<Vec<_>>())
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    ensure!(plan.files.len() == entries.len());
    let url = format!("{api}/transfers/{}", plan.id);
    *c.progress.lock().unwrap() = (
        plan.files.iter().map(|e| e.offset).sum(),
        entries.iter().map(|e| e.0.size).sum(),
    );
    *c.message.lock().unwrap() = "正在发送".into();
    let mut pool = JoinSet::new();
    for ((entry, path), slot) in entries.into_iter().zip(plan.files) {
        if slot.offset == entry.size {
            continue;
        }
        if pool.len() >= 4 {
            pool.join_next().await.unwrap()??;
        }
        let (c, client, token, url) = (c.clone(), client.clone(), token.to_string(), url.clone());
        pool.spawn(async move {
            let mut f = tokio::fs::File::open(path).await?;
            let mut pos = slot.offset;
            f.seek(std::io::SeekFrom::Start(pos)).await?;
            while pos < entry.size {
                let mut data = vec![0; (entry.size - pos).min(BLOCK) as usize];
                f.read_exact(&mut data).await?;
                let bytes = Bytes::from(data);
                for attempt in 0..=3 {
                    let r = client
                        .put(format!("{url}/files/{}/chunks/{}", slot.id, pos / BLOCK))
                        .bearer_auth(&token)
                        .body(bytes.clone())
                        .send()
                        .await
                        .and_then(|r| r.error_for_status());
                    if r.is_ok() {
                        break;
                    }
                    if attempt == 3 {
                        r?;
                    }
                    tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
                }
                pos += bytes.len() as u64;
                c.progress.lock().unwrap().0 += bytes.len() as u64;
            }
            Ok::<_, anyhow::Error>(())
        });
    }
    while let Some(r) = pool.join_next().await {
        r??
    }
    Ok(client
        .post(format!("{url}/complete"))
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}
