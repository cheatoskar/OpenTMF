//! `http_*` of the host table (spec 6.9): exact host allow list from plugin.json, private addresses refused, the
//! process-wide budget of `tmf-net` (shared with OpenTMF's own TMX code), a pool of four workers. Every request gets
//! exactly one answer: a callback on the main thread at the end of the frame, on the network thread with
//! `CALLBACK_ANY_THREAD`, or the return of `http_request_sync`.

use crate::abi::*;
use crate::{cstring, host, lock, log_line, on_main, plugin_by_tag, plugin_of, str_of, Plugin, Status, PERM_NETWORK};
use std::collections::{HashSet, VecDeque};
use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tmf_net::url::Url;
use tmf_net::{budget, hop, Budget, Lane};

pub const HTTP_FOLLOW_REDIRECTS: u32 = 0x01;
pub const HTTP_CALLBACK_ANY_THREAD: u32 = 0x02;
pub const HTTP_LANE_MEDIA: u32 = 0x04;

pub const HTTP_ERR_NETWORK: i32 = -1;
pub const HTTP_ERR_TIMEOUT: i32 = -2;
pub const HTTP_ERR_TOO_LARGE: i32 = -4;
pub const HTTP_ERR_CANCELLED: i32 = -5;
pub const HTTP_ERR_NOT_ALLOWED: i32 = -6;
pub const HTTP_ERR_TLS: i32 = -7;

const WORKERS: usize = 4;
const MAX_OPEN_PER_PLUGIN: usize = 8;
const MAX_OPEN: usize = 16;
const BLOCKED_HEADERS: [&str; 6] = ["host", "content-length", "transfer-encoding", "connection", "cookie", "user-agent"];

type HttpFn = unsafe extern "C" fn(*mut c_void, *const OtmfHttpResponse);

#[derive(Clone)]
enum Reply {
    Callback { cb: Option<HttpFn>, user: usize, any_thread: bool },
    Sync(mpsc::Sender<Resp>),
}

/// What is needed to answer a request once, from wherever the answer comes.
#[derive(Clone)]
struct Meta {
    id: u64,
    tag: u64,
    /// On the TMX API lane, where a plugin has one request at a time.
    tmx_api: bool,
    reply: Reply,
    answered: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

struct Job {
    meta: Meta,
    owner: String,
    method: String,
    url: String,
    host: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    flags: u32,
    timeout: Duration,
    max_body: u64,
    max_redirects: u32,
    hosts: Arc<Vec<String>>,
    media: Arc<Vec<String>>,
    submitted: Instant,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Resp {
    pub id: u64,
    pub status: i32,
    pub final_url: String,
    pub redirects: u32,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub waited_ms: u32,
}

struct Net {
    queue: Mutex<VecDeque<Job>>,
    cv: Condvar,
    running: Mutex<Vec<Meta>>,
    main_done: Mutex<Vec<(Meta, Resp)>>,
    any_tx: Mutex<mpsc::Sender<(Meta, Resp)>>,
    next_id: AtomicU64,
    sync_live: Mutex<HashSet<usize>>,
}

fn net() -> &'static Net {
    static N: OnceLock<Net> = OnceLock::new();
    N.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(Meta, Resp)>();
        std::thread::Builder::new()
            .name("otmf-net-cb".into())
            .spawn(move || {
                for (m, r) in rx {
                    call_back(&m, &r);
                }
            })
            .expect("network callback thread");
        for i in 0..WORKERS {
            std::thread::Builder::new().name(format!("otmf-net-{i}")).spawn(worker).expect("network worker");
        }
        Net {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            running: Mutex::new(Vec::new()),
            main_done: Mutex::new(Vec::new()),
            any_tx: Mutex::new(tx),
            next_id: AtomicU64::new(1),
            sync_live: Mutex::new(HashSet::new()),
        }
    })
}

// ------------------------------------------------------------------------------------------------ answers --------

fn error(id: u64, url: &str, status: i32) -> Resp {
    Resp { id, status, final_url: url.to_string(), ..Default::default() }
}

/// Answers a request; only the first answer counts (a cancel can race the worker).
fn finish(m: &Meta, r: Resp) {
    if m.answered.swap(true, Ordering::AcqRel) {
        return;
    }
    match &m.reply {
        Reply::Sync(tx) => {
            let _ = tx.send(r);
        }
        Reply::Callback { cb: None, .. } => {}
        Reply::Callback { any_thread: true, .. } => {
            let _ = lock(&net().any_tx).send((m.clone(), r));
        }
        Reply::Callback { any_thread: false, .. } => lock(&net().main_done).push((m.clone(), r)),
    }
}

/// The response as the plugin sees it; `r` is the first field, so a pointer to it is a pointer to the whole.
#[repr(C)]
struct RespC {
    r: OtmfHttpResponse,
    _url: CString,
    _strings: Vec<CString>,
    _headers: Vec<OtmfHttpHeader>,
    _body: Vec<u8>,
}

fn resp_c(x: Resp) -> Box<RespC> {
    let url = cstring(&x.final_url);
    let mut strings = Vec::with_capacity(x.headers.len() * 2);
    let mut headers = Vec::with_capacity(x.headers.len());
    for (k, v) in &x.headers {
        let (k, v) = (cstring(k), cstring(v));
        headers.push(OtmfHttpHeader { name: k.as_ptr(), value: v.as_ptr() });
        strings.push(k);
        strings.push(v);
    }
    let r = OtmfHttpResponse {
        size: std::mem::size_of::<OtmfHttpResponse>() as u32,
        request_id: x.id,
        status: x.status,
        final_url: url.as_ptr(),
        redirects: x.redirects,
        headers: if headers.is_empty() { std::ptr::null() } else { headers.as_ptr() },
        header_count: headers.len() as u32,
        body: if x.body.is_empty() { std::ptr::null() } else { x.body.as_ptr() as *const c_void },
        body_len: x.body.len() as u32,
        waited_ms: x.waited_ms,
    };
    Box::new(RespC { r, _url: url, _strings: strings, _headers: headers, _body: x.body })
}

fn crashed_before(p: &Plugin) -> bool {
    matches!(p.status(), Status::Failed(w) if w.starts_with("stopped after an error") || w.starts_with("crashed"))
}

/// Calls the plugin's callback (guarded). Main-thread answers go only to running plugins; network-thread answers
/// also to paused or self-disabled ones, whose worker threads may wait for them (not to crashed ones).
fn call_back(m: &Meta, r: &Resp) {
    let Reply::Callback { cb: Some(cb), user, any_thread } = m.reply else { return };
    let Some(p) = crate::HOST.get().and_then(|_| plugin_by_tag(m.tag)) else { return };
    if if any_thread { crashed_before(p) } else { !p.is_running() } {
        return;
    }
    let c = resp_c(r.clone());
    // SAFETY: guarded call; the response lives across it.
    let ok = unsafe { crate::ffi::otmf_call_http(p.id_c.as_ptr(), cb, user as *mut c_void, &c.r) };
    if ok == 0 {
        log_line(LOG_ERROR, &p.m.id, "crashed in an HTTP callback");
        *lock(&p.disable_request) = Some("stopped after an error in an HTTP callback".into());
        p.running.store(false, Ordering::Release);
    }
}

/// Main thread, end of the frame: answers for requests without `CALLBACK_ANY_THREAD`.
pub(crate) fn deliver_main() {
    if NET_STARTED.get().is_none() {
        return;
    }
    let done: Vec<(Meta, Resp)> = std::mem::take(&mut *lock(&net().main_done));
    for (m, r) in done {
        call_back(&m, &r);
    }
}

static NET_STARTED: OnceLock<()> = OnceLock::new();

// ------------------------------------------------------------------------------------------------ worker ---------

fn lane_for(flags: u32, media: &[String], url: &Url) -> Lane {
    if flags & HTTP_LANE_MEDIA == 0 {
        return Lane::Api;
    }
    let hp = url.host_path().to_ascii_lowercase();
    if media.iter().any(|m| !m.is_empty() && hp.starts_with(&m.to_ascii_lowercase())) { Lane::Media } else { Lane::Api }
}

fn allowed(hosts: &[String], host: &str) -> bool {
    hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
}

static LOOPBACK_FOR_TESTS: AtomicBool = AtomicBool::new(false);

/// Tests only: lets `http://127.0.0.1:<port>` through when the plugin lists `127.0.0.1` (a local test server).
#[doc(hidden)]
pub fn allow_loopback_for_tests(on: bool) {
    LOOPBACK_FOR_TESTS.store(on, Ordering::Relaxed);
}

fn test_loopback(u: &Url) -> bool {
    LOOPBACK_FOR_TESTS.load(Ordering::Relaxed) && u.scheme == "http" && u.host == "127.0.0.1"
}

/// https on the default port to a public host name of the allow list.
fn url_ok(u: &Url, hosts: &[String]) -> bool {
    allowed(hosts, &u.host) && (test_loopback(u) || secure_public(u))
}

fn secure_public(u: &Url) -> bool {
    u.scheme == "https" && u.port.is_none_or(|p| p == 443) && tmf_net::url::is_public_host(&u.host)
}

/// Redirect-only targets a listed host may hand off to (host -> target suffix). Google's CSV export of
/// docs.google.com answers with a redirect to a changing doc-*.googleusercontent.com host, which an exact host list
/// cannot name. Targets are never reachable directly and may not redirect further except to listed hosts.
const REDIRECT_TARGETS: &[(&str, &str)] = &[("docs.google.com", ".googleusercontent.com")];

fn redirect_ok(from: &Url, to: &Url, hosts: &[String]) -> bool {
    url_ok(to, hosts)
        || (allowed(hosts, &from.host)
            && secure_public(to)
            && REDIRECT_TARGETS.iter().any(|(src, suffix)| {
                from.host.eq_ignore_ascii_case(src) && to.host.to_ascii_lowercase().ends_with(suffix) && to.host.len() > suffix.len()
            }))
}

fn worker() {
    let n = net();
    let mut q = lock(&n.queue);
    loop {
        let now = Instant::now();
        let mut next = now + Duration::from_millis(200);
        let mut picked = None;
        {
            let running = lock(&n.running);
            for (i, job) in q.iter().enumerate() {
                let mine = running.iter().filter(|m| m.tag == job.meta.tag).count();
                if mine >= MAX_OPEN_PER_PLUGIN || running.len() >= MAX_OPEN {
                    continue;
                }
                if job.meta.tmx_api && running.iter().any(|m| m.tmx_api && m.tag == job.meta.tag) {
                    continue;
                }
                let Some(u) = Url::parse(&job.url) else { continue };
                match Budget::global().try_acquire(&job.host, lane_for(job.flags, &job.media, &u), now) {
                    Ok(p) => {
                        picked = Some((i, p));
                        break;
                    }
                    Err(at) => next = next.min(at),
                }
            }
        }
        if let Some((i, permit)) = picked {
            let job = q.remove(i).expect("picked job");
            lock(&n.running).push(job.meta.clone());
            drop(q);
            let r = run(&job, permit);
            lock(&n.running).retain(|m| m.id != job.meta.id);
            log_result(&job, &r);
            finish(&job.meta, r);
            n.cv.notify_all();
            q = lock(&n.queue);
            continue;
        }
        let wait = next.saturating_duration_since(now).max(Duration::from_millis(5));
        q = n.cv.wait_timeout(q, wait).unwrap_or_else(|e| e.into_inner()).0;
    }
}

fn log_result(job: &Job, r: &Resp) {
    let what = if r.status >= 0 { format!("HTTP {}", r.status) } else { status_name(r.status).to_string() };
    log_line(
        LOG_DEBUG,
        &job.owner,
        &format!("http #{} {} {} -> {what}, {} bytes, waited {} ms{}", job.meta.id, job.method, job.url, r.body.len(), r.waited_ms,
            if r.redirects > 0 { format!(", {} redirects to {}", r.redirects, r.final_url) } else { String::new() }),
    );
}

fn status_name(s: i32) -> &'static str {
    match s {
        HTTP_ERR_TIMEOUT => "timeout",
        HTTP_ERR_TOO_LARGE => "too large",
        HTTP_ERR_CANCELLED => "cancelled",
        HTTP_ERR_NOT_ALLOWED => "not allowed",
        HTTP_ERR_TLS => "TLS error",
        _ => "network error",
    }
}

fn run(job: &Job, first: tmf_net::Permit<'static>) -> Resp {
    let start = Instant::now();
    let waited_ms = (start - job.submitted).as_millis().min(u32::MAX as u128) as u32;
    let deadline = start + job.timeout;
    let id = job.meta.id;
    let ua = format!("OpenTMF/{} ({})", host().cfg.host_version, job.owner);
    let mut permit = Some(first);
    let mut url = job.url.clone();
    let mut method = job.method.clone();
    let mut body = job.body.clone();
    let mut redirects = 0u32;
    let fail = |url: &str, status: i32, redirects: u32| Resp { redirects, waited_ms, ..error(id, url, status) };
    loop {
        if job.meta.cancelled.load(Ordering::Acquire) {
            return fail(&url, HTTP_ERR_CANCELLED, redirects);
        }
        let Some(u) = Url::parse(&url) else { return fail(&url, HTTP_ERR_NOT_ALLOWED, redirects) };
        match tmf_net::url::resolves_public(&u.host, u.port_or_default()) {
            _ if test_loopback(&u) => {}
            Ok(true) => {}
            Ok(false) => return fail(&url, HTTP_ERR_NOT_ALLOWED, redirects),
            Err(_) => return fail(&url, HTTP_ERR_NETWORK, redirects),
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return fail(&url, HTTP_ERR_TIMEOUT, redirects);
        }
        let lane = lane_for(job.flags, &job.media, &u);
        let res = hop::send(&hop::HopRequest {
            method: &method,
            url: &url,
            headers: &job.headers,
            body: &body,
            user_agent: &ua,
            timeout: left,
            max_body: job.max_body,
        });
        drop(permit.take());
        let h = match res {
            Ok(h) => h,
            Err(hop::HopError::Timeout) => return fail(&url, HTTP_ERR_TIMEOUT, redirects),
            Err(hop::HopError::TooLarge) => return fail(&url, HTTP_ERR_TOO_LARGE, redirects),
            Err(hop::HopError::Tls(_)) => return fail(&url, HTTP_ERR_TLS, redirects),
            Err(hop::HopError::Network(_)) => return fail(&url, HTTP_ERR_NETWORK, redirects),
        };
        if (h.status == 429 || h.status == 503)
            && let Some(ra) = h.header("retry-after")
        {
            let d = budget::retry_after(ra);
            Budget::global().pause(&u.host, lane, d);
            log_line(LOG_WARN, &job.owner, &format!("{} answered {} with Retry-After {ra}: lane paused {} s", u.host, h.status, d.as_secs()));
        }
        let follow = job.flags & HTTP_FOLLOW_REDIRECTS != 0 && matches!(h.status, 301 | 302 | 303 | 307 | 308) && redirects < job.max_redirects;
        if let (true, Some(loc)) = (follow, h.header("location")) {
            let Some(next) = u.join(loc) else { return fail(&url, HTTP_ERR_NETWORK, redirects) };
            let Some(nu) = Url::parse(&next).filter(|n| redirect_ok(&u, n, &job.hosts)) else {
                return fail(&next, HTTP_ERR_NOT_ALLOWED, redirects + 1);
            };
            if h.status == 303 || (matches!(h.status, 301 | 302) && method.eq_ignore_ascii_case("POST")) {
                method = "GET".into();
                body.clear();
            }
            redirects += 1;
            url = next;
            let cancelled = job.meta.cancelled.clone();
            match Budget::global().acquire(&nu.host, lane_for(job.flags, &job.media, &nu), Some(deadline), &move || cancelled.load(Ordering::Acquire)) {
                Some((p, _)) => permit = Some(p),
                None if job.meta.cancelled.load(Ordering::Acquire) => return fail(&url, HTTP_ERR_CANCELLED, redirects),
                None => return fail(&url, HTTP_ERR_TIMEOUT, redirects),
            }
            continue;
        }
        return Resp { id, status: i32::from(h.status), final_url: url, redirects, headers: h.headers, body: h.body, waited_ms };
    }
}

// ------------------------------------------------------------------------------------------------ requests -------

/// The player's switch per plugin: `profile.json` `plugins[].network` (missing = on).
fn network_on(p: &Plugin) -> bool {
    let prof = lock(&host().profile);
    prof.raw
        .get("plugins")
        .and_then(|v| v.as_array())
        .and_then(|a| a.iter().find(|e| e.get("id").and_then(|v| v.as_str()) == Some(p.m.id.as_str())))
        .and_then(|e| e.get("network"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

fn read_request(p: &'static Plugin, req: *const OtmfHttpRequest, reply: Reply) -> Result<Job, OtmfResult> {
    if req.is_null() {
        return Err(ERR_INVALID_ARG);
    }
    // SAFETY: the plugin's request; fields read only inside its `size` (size rule 1).
    let r = unsafe { &*req };
    use std::mem::{offset_of, size_of};
    let has = |off: usize, n: usize| crate::abi::has(r.size, off, n);
    let ptr = size_of::<*const c_char>();
    if !has(offset_of!(OtmfHttpRequest, url), ptr) {
        return Err(ERR_INVALID_ARG);
    }
    // SAFETY: NUL-terminated strings of the plugin.
    let method = unsafe { str_of(r.method) }.to_ascii_uppercase();
    let method = if method.is_empty() { "GET".to_string() } else { method };
    if !["GET", "POST", "PUT", "HEAD"].contains(&method.as_str()) {
        return Err(ERR_INVALID_ARG);
    }
    let url = unsafe { str_of(r.url) }.trim().to_string();
    let mut headers = Vec::new();
    if has(offset_of!(OtmfHttpRequest, header_count), 4) && !r.headers.is_null() {
        for i in 0..r.header_count.min(64) as usize {
            // SAFETY: `header_count` entries.
            let h = unsafe { &*r.headers.add(i) };
            let (k, v) = unsafe { (str_of(h.name), str_of(h.value)) };
            if k.is_empty() || k.contains([':', '\r', '\n']) || v.contains(['\r', '\n']) {
                return Err(ERR_INVALID_ARG);
            }
            if BLOCKED_HEADERS.contains(&k.to_ascii_lowercase().as_str()) {
                return Err(ERR_INVALID_ARG);
            }
            headers.push((k.to_string(), v.to_string()));
        }
    }
    let mut body = Vec::new();
    if has(offset_of!(OtmfHttpRequest, body_len), 4) && !r.body.is_null() && r.body_len > 0 {
        if r.body_len > 64 << 20 {
            return Err(ERR_INVALID_ARG);
        }
        // SAFETY: `body_len` bytes of the plugin.
        body = unsafe { std::slice::from_raw_parts(r.body as *const u8, r.body_len as usize) }.to_vec();
    }
    let get = |off: usize, v: u32| if has(off, 4) { v } else { 0 };
    let flags = get(offset_of!(OtmfHttpRequest, flags), r.flags);
    let timeout_ms = match get(offset_of!(OtmfHttpRequest, timeout_ms), r.timeout_ms) {
        0 => 15_000,
        t => t.min(120_000),
    };
    let max_body = match get(offset_of!(OtmfHttpRequest, max_body), r.max_body) {
        0 => 16 << 20,
        b => b.min(64 << 20),
    };
    let max_redirects = match get(offset_of!(OtmfHttpRequest, max_redirects), r.max_redirects) {
        0 => 5,
        n => n.min(10),
    };
    let reply = match reply {
        Reply::Callback { cb, user, .. } => Reply::Callback { cb, user, any_thread: flags & HTTP_CALLBACK_ANY_THREAD != 0 },
        s => s,
    };
    let parsed = Url::parse(&url);
    let tmx_api = parsed.as_ref().is_some_and(|u| budget::is_tmx(&u.host) && lane_for(flags, &p.m.net_media, u) == Lane::Api);
    let host = parsed.map(|u| u.host).unwrap_or_default();
    Ok(Job {
        meta: Meta {
            id: net().next_id.fetch_add(1, Ordering::Relaxed),
            tag: p.tag,
            tmx_api,
            reply,
            answered: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
        },
        owner: p.m.id.clone(),
        method,
        url,
        host,
        headers,
        body,
        flags,
        timeout: Duration::from_millis(u64::from(timeout_ms)),
        max_body: u64::from(max_body),
        max_redirects,
        hosts: Arc::new(p.m.net_hosts.clone()),
        media: Arc::new(p.m.net_media.clone()),
        submitted: Instant::now(),
    })
}

/// Queues a checked request; refusals that are answers (host not allowed, network off) are answered at once.
fn submit(p: &'static Plugin, job: Job) {
    let _ = NET_STARTED.set(());
    let refuse = match Url::parse(&job.url) {
        Some(u) if url_ok(&u, &job.hosts) && network_on(p) => None,
        _ => Some(HTTP_ERR_NOT_ALLOWED),
    };
    if let Some(s) = refuse {
        log_line(LOG_WARN, &p.m.id, &format!("http #{} {} {}: not allowed (plugin.json network.hosts, https only, or network switched off)", job.meta.id, job.method, job.url));
        finish(&job.meta, error(job.meta.id, &job.url, s));
        return;
    }
    let n = net();
    lock(&n.queue).push_back(job);
    n.cv.notify_all();
}

fn caller(h: Handle) -> Result<&'static Plugin, OtmfResult> {
    let p = plugin_of(h).ok_or(ERR_INVALID_ARG)?;
    if !p.has(PERM_NETWORK) {
        return Err(ERR_PERMISSION);
    }
    Ok(p)
}

pub(crate) unsafe fn http_request(h: Handle, req: *const OtmfHttpRequest, cb: OtmfHttpCallback, user: *mut c_void, out_id: *mut u64) -> OtmfResult {
    if !out_id.is_null() {
        unsafe { *out_id = 0 };
    }
    let p = match caller(h) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let job = match read_request(p, req, Reply::Callback { cb, user: user as usize, any_thread: false }) {
        Ok(j) => j,
        Err(e) => return e,
    };
    if !out_id.is_null() {
        unsafe { *out_id = job.meta.id };
    }
    submit(p, job);
    OK
}

pub(crate) unsafe fn http_request_sync(h: Handle, req: *const OtmfHttpRequest, out: *mut *mut OtmfHttpResponse) -> OtmfResult {
    if out.is_null() {
        return ERR_INVALID_ARG;
    }
    unsafe { *out = std::ptr::null_mut() };
    if on_main() {
        return ERR_WRONG_THREAD;
    }
    let p = match caller(h) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let (tx, rx) = mpsc::channel();
    let job = match read_request(p, req, Reply::Sync(tx)) {
        Ok(j) => j,
        Err(e) => return e,
    };
    let id = job.meta.id;
    submit(p, job);
    let r = rx.recv().unwrap_or_else(|_| error(id, "", HTTP_ERR_NETWORK));
    let b = Box::into_raw(resp_c(r));
    lock(&net().sync_live).insert(b as usize);
    unsafe { *out = b as *mut OtmfHttpResponse };
    OK
}

pub(crate) unsafe fn http_free_response(_h: Handle, r: *mut OtmfHttpResponse) {
    if r.is_null() || !lock(&net().sync_live).remove(&(r as usize)) {
        return;
    }
    // SAFETY: created by Box::into_raw in http_request_sync; `r` is its first field.
    drop(unsafe { Box::from_raw(r as *mut RespC) });
}

fn cancel_where(tag: u64, id: Option<u64>) {
    let Some(_) = NET_STARTED.get() else { return };
    let n = net();
    let queued: Vec<Job> = {
        let mut q = lock(&n.queue);
        let (gone, keep): (VecDeque<Job>, VecDeque<Job>) = std::mem::take(&mut *q).into_iter().partition(|j| j.meta.tag == tag && id.is_none_or(|i| i == j.meta.id));
        *q = keep;
        gone.into_iter().collect()
    };
    for j in queued {
        finish(&j.meta, error(j.meta.id, &j.url, HTTP_ERR_CANCELLED));
    }
    let running: Vec<Meta> = lock(&n.running).iter().filter(|m| m.tag == tag && id.is_none_or(|i| i == m.id)).cloned().collect();
    for m in running {
        m.cancelled.store(true, Ordering::Release);
        finish(&m, error(m.id, "", HTTP_ERR_CANCELLED));
    }
    n.cv.notify_all();
}

pub(crate) unsafe fn http_cancel(h: Handle, id: u64) {
    if let Some(p) = plugin_of(h) {
        cancel_where(p.tag, Some(id));
    }
}

pub(crate) unsafe fn http_cancel_all(h: Handle) {
    if let Some(p) = plugin_of(h) {
        cancel_where(p.tag, None);
    }
}

/// Switched off, failed or disabled itself: its open requests end with `CANCELLED` (spec 6.6).
pub(crate) fn cancel_plugin(tag: u64) {
    cancel_where(tag, None);
}

/// Requests not answered yet (tests). A cancelled request is answered, even while its worker still waits.
pub fn open_requests() -> usize {
    NET_STARTED.get().map_or(0, |_| lock(&net().queue).len() + lock(&net().running).iter().filter(|m| !m.answered.load(Ordering::Acquire)).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn google_export_may_redirect_to_googleusercontent_only() {
        let hosts = vec!["docs.google.com".to_string()];
        let from = u("https://docs.google.com/spreadsheets/d/x/export?format=csv");
        assert!(redirect_ok(&from, &u("https://doc-0s-1c-sheets.googleusercontent.com/export/x"), &hosts));
        assert!(!redirect_ok(&from, &u("http://doc-0s.googleusercontent.com/x"), &hosts));
        assert!(!redirect_ok(&from, &u("https://doc.googleusercontent.com:8443/x"), &hosts));
        assert!(!redirect_ok(&from, &u("https://googleusercontent.com/x"), &hosts));
        assert!(!redirect_ok(&from, &u("https://evilgoogleusercontent.com/x"), &hosts));
        assert!(!redirect_ok(&from, &u("https://example.com/x"), &hosts));
        assert!(!url_ok(&u("https://doc-0s.googleusercontent.com/x"), &hosts));
    }

    #[test]
    fn redirect_targets_need_the_source_host_in_the_plugin_list() {
        let hosts = vec!["tmnf.exchange".to_string()];
        let from = u("https://docs.google.com/x");
        assert!(!redirect_ok(&from, &u("https://doc-0s.googleusercontent.com/x"), &hosts));
        let hop = u("https://doc-0s.googleusercontent.com/x");
        let hosts = vec!["docs.google.com".to_string()];
        assert!(!redirect_ok(&hop, &u("https://doc-1s.googleusercontent.com/x"), &hosts));
        assert!(redirect_ok(&hop, &u("https://docs.google.com/x"), &hosts));
    }
}
