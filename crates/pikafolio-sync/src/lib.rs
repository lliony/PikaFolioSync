mod peer;
mod storage;
use anyhow::{Result, ensure};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    response::{
        Html, IntoResponse, Response,
        sse::{Event, Sse},
    },
    routing::{get, post, put},
};
use qrcode::{QrCode, render::svg};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use storage::{BLOCK, Batch, Entry};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_stream::StreamExt;
type Shared = Arc<Core>;
type Api<T> = std::result::Result<T, (StatusCode, String)>;
fn bad(_: impl std::fmt::Display) -> (StatusCode, String) {
    (
        StatusCode::BAD_REQUEST,
        "请求失败，请检查文件、空间和连接".into(),
    )
}
fn forbidden() -> (StatusCode, String) {
    (StatusCode::FORBIDDEN, "请重新配对".into())
}
fn id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
#[derive(Clone, Deserialize)]
pub struct Share {
    pub path: PathBuf,
    pub name: String,
    pub thumb: Option<PathBuf>,
}
struct Invite {
    secret: String,
    created: Instant,
}
impl Default for Invite {
    fn default() -> Self {
        Self {
            secret: id(),
            created: Instant::now(),
        }
    }
}
impl Invite {
    fn seconds(&self) -> u64 {
        120u64.saturating_sub(self.created.elapsed().as_secs())
    }
    fn qr(&self, address: &str) -> Result<String> {
        Ok(QrCode::new(format!("http://{address}/#{}", self.secret))?
            .render::<svg::Color>()
            .build())
    }
}
#[derive(Default)]
struct Pair {
    invite: Invite,
    token: String,
    name: String,
    code: String,
    approved: bool,
    upload: bool,
    download: bool,
    secure: bool,
}
struct Core {
    outgoing: Mutex<HashMap<Vec<u8>, Value>>,
    history: Mutex<Vec<String>>,
    tickets: Mutex<HashMap<String, (String, Instant)>>,
    target: Option<PathBuf>,
    db: PathBuf,
    shares: HashMap<String, Share>,
    pair: Mutex<Pair>,
    cert: Vec<u8>,
    tls: u16,
    batch: Arc<Mutex<Batch>>,
    peers: Mutex<HashMap<String, String>>,
    message: Mutex<String>,
    imported: Box<dyn Fn(Vec<PathBuf>) + Send + Sync>,
    progress: Mutex<(u64, u64)>,
}
impl Core {
    fn record(&self, message: String) {
        let now = chrono::Local::now().format("%H:%M:%S");
        let mut log = self.history.lock().unwrap();
        log.insert(0, format!("{now} · {message}"));
        log.truncate(30);
        drop(log);
        *self.message.lock().unwrap() = message;
    }
}
#[derive(Clone)]
struct Web {
    core: Shared,
    secure: bool,
}
impl Web {
    fn auth(&self, h: &HeaderMap, upload: bool) -> Api<()> {
        let p = self.core.pair.lock().unwrap();
        if p.approved
            && p.secure == self.secure
            && h.get("authorization")
                .is_some_and(|v| v == format!("Bearer {}", p.token).as_str())
            && if upload { p.upload } else { p.download }
        {
            Ok(())
        } else {
            Err(forbidden())
        }
    }
}
#[derive(Deserialize, Serialize)]
struct Request {
    name: String,
    secret: String,
}
async fn pair(State(w): State<Web>, Json(r): Json<Request>) -> Api<Json<Value>> {
    let c = w.core;
    let mut p = c.pair.lock().unwrap();
    if !p.token.is_empty()
        || (!w.secure && (r.secret != p.invite.secret || p.invite.seconds() == 0))
    {
        return Err(forbidden());
    }
    p.token = id();
    p.name = r
        .name
        .chars()
        .filter(|x| !x.is_control())
        .take(60)
        .collect();
    p.secure = w.secure;
    p.code = id()[..6].to_uppercase();
    Ok(Json(json!({"token":p.token,"code":p.code})))
}
async fn status(State(w): State<Web>, h: HeaderMap) -> Api<Json<Value>> {
    let p = w.core.pair.lock().unwrap();
    if p.token.is_empty()
        || p.secure != w.secure
        || !h
            .get("authorization")
            .is_some_and(|v| v == format!("Bearer {}", p.token).as_str())
    {
        return Err(forbidden());
    }
    Ok(Json(
        json!({"approved":p.approved,"upload":p.upload,"download":p.download}),
    ))
}
async fn work<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Api<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(bad)?
        .map_err(bad)
}
async fn create(
    State(w): State<Web>,
    h: HeaderMap,
    Json(entries): Json<Vec<Entry>>,
) -> Api<Json<Batch>> {
    w.auth(&h, true)?;
    let c = w.core;
    work(move || {
        let mut b = c.batch.lock().unwrap();
        *c.message.lock().unwrap() = "正在检查文件".into();
        *b = Batch::create(c.target.as_ref().unwrap(), &c.db, entries)?;
        *c.progress.lock().unwrap() = (
            b.files.iter().map(|s| s.offset).sum(),
            b.files.iter().map(|s| s.entry.size).sum(),
        );
        *c.message.lock().unwrap() = "等待传输".into();
        Ok(Json(b.clone()))
    })
    .await
}
async fn chunk(
    State(w): State<Web>,
    h: HeaderMap,
    Path((batch, file, i)): Path<(String, String, u64)>,
    data: Bytes,
) -> Api<Json<u64>> {
    w.auth(&h, true)?;
    let c = w.core;
    work(move || {
        let mut b = c.batch.lock().unwrap();
        ensure!(batch == b.id);
        let n = b.put(&file, i, &data)?;
        *c.message.lock().unwrap() = "正在接收".into();
        c.progress.lock().unwrap().0 = b.files.iter().map(|s| s.offset).sum();
        Ok(Json(n))
    })
    .await
}
async fn complete(
    State(w): State<Web>,
    h: HeaderMap,
    Path(batch): Path<String>,
) -> Api<Json<usize>> {
    w.auth(&h, true)?;
    let c = w.core;
    work(move || {
        let mut b = c.batch.lock().unwrap();
        ensure!(batch == b.id);
        let done = b.done;
        *c.message.lock().unwrap() = "正在校验".into();
        let paths = match b.finish() {
            Ok(paths) => paths,
            Err(e) => {
                c.record(e.to_string());
                return Err(e);
            }
        };
        if !done && !paths.is_empty() {
            (c.imported)(paths.clone())
        }
        if !done {
            c.record(format!("接收完成 · 新增 {} 个文件", paths.len()));
        }
        Ok(Json(paths.len()))
    })
    .await
}
async fn query(State(w): State<Web>, h: HeaderMap, Path(batch): Path<String>) -> Api<Json<Batch>> {
    w.auth(&h, true)?;
    work(move || {
        let b = w.core.batch.lock().unwrap();
        ensure!(batch == b.id);
        Ok(Json(b.clone()))
    })
    .await
}
async fn cancel(State(w): State<Web>, h: HeaderMap, Path(batch): Path<String>) -> Api<Json<bool>> {
    w.auth(&h, true)?;
    work(move || {
        let mut b = w.core.batch.lock().unwrap();
        ensure!(batch == b.id);
        *b = Batch::default();
        *w.core.progress.lock().unwrap() = (0, 0);
        Ok(Json(true))
    })
    .await
}
async fn listing(State(w): State<Web>, h: HeaderMap) -> Api<Json<Value>> {
    w.auth(&h, false)?;
    Ok(Json(Value::Array(
        w.core
            .shares
            .iter()
            .map(|(key, s)| json!({"id":key,"name":s.name,"thumb":s.thumb.is_some()}))
            .collect(),
    )))
}
async fn ticket(State(w): State<Web>, h: HeaderMap, Path(key): Path<String>) -> Api<Json<String>> {
    w.auth(&h, false)?;
    if !w.core.shares.contains_key(&key) {
        return Err(forbidden());
    }
    let mut tickets = w.core.tickets.lock().unwrap();
    tickets.retain(|_, (_, t)| t.elapsed().as_secs() < 60);
    if tickets.len() >= 32 {
        return Err(forbidden());
    }
    let tag = id();
    tickets.insert(tag.clone(), (key, Instant::now()));
    Ok(Json(tag))
}
async fn download(State(w): State<Web>, h: HeaderMap, Path(tag): Path<String>) -> Api<Response> {
    let (key, time) = w
        .core
        .tickets
        .lock()
        .unwrap()
        .remove(&tag)
        .ok_or_else(forbidden)?;
    if time.elapsed().as_secs() >= 60 {
        return Err(forbidden());
    }
    stream(w, h, key, "original".into()).await
}
async fn file(
    State(w): State<Web>,
    h: HeaderMap,
    Path((key, kind)): Path<(String, String)>,
) -> Api<Response> {
    w.auth(&h, false)?;
    stream(w, h, key, kind).await
}
async fn stream(w: Web, h: HeaderMap, key: String, kind: String) -> Api<Response> {
    let s = w.core.shares.get(&key).ok_or_else(forbidden)?;
    let path = match kind.as_str() {
        "thumb" => s.thumb.as_ref().ok_or_else(forbidden)?,
        "original" => &s.path,
        _ => return Err(forbidden()),
    };
    let mut f = tokio::fs::File::open(path).await.map_err(bad)?;
    let len = f.metadata().await.map_err(bad)?.len();
    let mut res = Response::builder()
        .header("accept-ranges", "bytes")
        .header("content-type", "application/octet-stream")
        .header(
            "content-disposition",
            format!(
                "attachment; filename*=UTF-8''{}",
                percent_encoding::utf8_percent_encode(
                    s.name.rsplit('/').next().unwrap(),
                    percent_encoding::NON_ALPHANUMERIC
                )
            ),
        );
    let mut count = len;
    if let Some(r) = h.get("range") {
        let err = || (StatusCode::RANGE_NOT_SATISFIABLE, "范围无效".into());
        let (a, b) = r
            .to_str()
            .ok()
            .and_then(|v| v.strip_prefix("bytes="))
            .and_then(|v| v.split_once('-'))
            .ok_or_else(err)?;
        let start = a.parse::<u64>().map_err(|_| err())?;
        let end = if b.is_empty() {
            len.saturating_sub(1)
        } else {
            b.parse::<u64>()
                .map_err(|_| err())?
                .min(len.saturating_sub(1))
        };
        if start > end || start >= len {
            return Err(err());
        }
        f.seek(std::io::SeekFrom::Start(start)).await.map_err(bad)?;
        count = end - start + 1;
        res = res
            .status(206)
            .header("content-range", format!("bytes {start}-{end}/{len}"));
    }
    res.header("content-length", count)
        .body(Body::from_stream(tokio_util::io::ReaderStream::new(
            f.take(count),
        )))
        .map_err(bad)
}
async fn events(State(w): State<Web>, h: HeaderMap) -> Api<Response> {
    w.auth(&h, true)?;
    Ok(Sse::new(
        tokio_stream::wrappers::IntervalStream::new(tokio::time::interval(Duration::from_secs(1)))
            .map(move |_| {
                Ok::<_, std::convert::Infallible>(
                    Event::default().data(json!(*w.core.progress.lock().unwrap()).to_string()),
                )
            }),
    )
    .into_response())
}
fn router(core: Shared, secure: bool) -> Router {
    let api = Router::new()
        .route("/pair", post(pair))
        .route("/status", get(status))
        .route("/transfers", post(create))
        .route("/transfers/{batch}", get(query).delete(cancel))
        .route("/transfers/{batch}/files/{file}/chunks/{i}", put(chunk))
        .route("/transfers/{batch}/complete", post(complete))
        .route("/shares/current", get(listing))
        .route("/shares/current/files/{key}/{kind}", get(file))
        .route("/shares/current/ticket/{key}", post(ticket))
        .route("/download/{tag}", get(download))
        .route("/events", get(events));
    Router::new()
        .nest("/api/v1", api)
        .route(
            "/",
            get(|| async { Html(include_str!("../web/index.html")) }),
        )
        .route(
            "/identity",
            get(|State(w): State<Web>| async move {
                Json(json!({"cert":w.core.cert,"port":w.core.tls}))
            }),
        )
        .layer(DefaultBodyLimit::max(BLOCK as usize))
        .layer(axum::middleware::map_response(
            |mut r: Response| async move {
                r.headers_mut()
                    .insert("cache-control", "no-store".parse().unwrap());
                r.headers_mut()
                    .insert("x-frame-options", "DENY".parse().unwrap());
                r
            },
        ))
        .with_state(Web { core, secure })
}
pub fn addresses() -> Vec<Ipv4Addr> {
    let mut ips = vec![];
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let std::net::IpAddr::V4(ip) = i.ip()
            && ip.is_private()
            && !ips.contains(&ip)
        {
            ips.push(ip)
        }
    }
    ips
}
pub struct Service {
    core: Shared,
    handles: [axum_server::Handle<std::net::SocketAddr>; 2],
    mdns: Option<mdns_sd::ServiceDaemon>,
    pub address: String,
    pub qr: String,
    pub fingerprint: String,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}
impl Drop for Service {
    fn drop(&mut self) {
        self.core.pair.lock().unwrap().approved = false;
        for h in &self.handles {
            h.shutdown()
        }
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort()
        }
        if let Some(d) = &self.mdns {
            let _ = d.shutdown();
        }
    }
}
impl Service {
    pub async fn start(
        ip: Ipv4Addr,
        target: Option<PathBuf>,
        db: PathBuf,
        shares: Vec<Share>,
        imported: impl Fn(Vec<PathBuf>) + Send + Sync + 'static,
    ) -> Result<Self> {
        ensure!(ip.is_private() || ip.is_loopback());
        let http = TcpListener::bind((ip, 0))?;
        let tls = TcpListener::bind((ip, 0))?;
        http.set_nonblocking(true)?;
        tls.set_nonblocking(true)?;
        let address = http.local_addr()?.to_string();
        let key = rcgen::generate_simple_self_signed(vec![ip.to_string()])?;
        let cert = key.cert.der().to_vec();
        let fingerprint = peer::fingerprint(&cert);
        let config = axum_server::tls_rustls::RustlsConfig::from_der(
            vec![cert.clone()],
            key.signing_key.serialize_der(),
        )
        .await?;
        let core = Arc::new(Core {
            outgoing: Default::default(),
            history: Default::default(),
            tickets: Default::default(),
            target,
            db,
            shares: shares.into_iter().map(|s| (id(), s)).collect(),
            pair: Default::default(),
            cert,
            tls: tls.local_addr()?.port(),
            batch: Default::default(),
            peers: Default::default(),
            message: Default::default(),
            progress: Default::default(),
            imported: Box::new(imported),
        });
        let qr = core.pair.lock().unwrap().invite.qr(&address)?;
        let handles = [axum_server::Handle::new(), axum_server::Handle::new()];
        let plain = axum_server::from_tcp(http)?.handle(handles[0].clone());
        let encrypted = axum_server::from_tcp_rustls(tls, config)?.handle(handles[1].clone());
        let a = router(core.clone(), false);
        let b = router(core.clone(), true);
        tokio::spawn(async move {
            let _ = plain.serve(a.into_make_service()).await;
        });
        tokio::spawn(async move {
            let _ = encrypted.serve(b.into_make_service()).await;
        });
        let mdns = peer::discover(&core, &address).ok();
        Ok(Self {
            core,
            handles,
            mdns,
            address,
            qr,
            fingerprint,
            tasks: Default::default(),
        })
    }
    pub fn refresh_qr(&mut self) -> Result<()> {
        let mut pair = self.core.pair.lock().unwrap();
        ensure!(pair.token.is_empty(), "已有设备申请连接");
        let invite = Invite::default();
        self.qr = invite.qr(&self.address)?;
        pair.invite = invite;
        Ok(())
    }
    pub fn approve(&self, code: &str, upload: bool, download: bool) -> Result<()> {
        let mut p = self.core.pair.lock().unwrap();
        ensure!(!p.token.is_empty() && code == p.code && !p.approved);
        p.upload = upload && self.core.target.is_some();
        p.download = download && !p.secure && !self.core.shares.is_empty();
        ensure!(p.upload || p.download, "无可授权内容");
        p.approved = true;
        Ok(())
    }
    pub fn status(&self) -> Value {
        let c = &self.core;
        let p = c.pair.lock().unwrap();
        let paths = c
            .batch
            .try_lock()
            .ok()
            .filter(|b| b.done)
            .map(|b| b.paths.clone());
        json!({"history":*c.history.lock().unwrap(),"name":p.name,"code":p.code,"secure":p.secure,"approved":p.approved,"seconds":p.invite.seconds(),"peers":*c.peers.lock().unwrap(),"message":*c.message.lock().unwrap(),"progress":*c.progress.lock().unwrap(),"paths":paths,"count":c.shares.len(),"receive":c.target.is_some()})
    }
}
#[cfg(test)]
mod tests;
