//! 서버: 포트 열기, 연결 받기, 요청 읽기, 검사, 핸들러 부르기, 응답 쓰기, 종료.

use std::any::Any;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::checks::{API_PREFIX, check_host, check_origin, check_token};
use crate::config::{LogFn, LogKind, PortChoice, ServerConfig};
use crate::request::{
    Method, Request, body_length, find_head_end, human_size, known_method, parse_head,
};
use crate::response::{Reject, Response};
use crate::token::random_token;

/// 응답을 보낸 뒤 상대가 연결을 닫기를 기다리는 동안, 아무것도 오지 않아도 참는 시간.
const LINGER_IDLE: Duration = Duration::from_secs(2);

/// 종료할 때 accept에서 기다리는 스레드를 깨우려고 자기 자신에게 연결하는 방법.
#[derive(Clone, Copy)]
struct WakePolicy {
    /// 연결 한 번에 기다리는 시간.
    connect_timeout: Duration,
    /// 종료를 요청한 스레드가 직접 해 보는 횟수.
    attempts: u32,
    /// 그래도 안 되면 뒤에서 다시 해 보는 간격과 횟수.
    retry_pause: Duration,
    retry_limit: u32,
}

/// 실제로 쓰는 값. 직접 시도는 길어야 1.5초, 뒤에서 하는 재시도는 10분 넘게 이어진다.
const WAKE_POLICY: WakePolicy = WakePolicy {
    connect_timeout: Duration::from_millis(500),
    attempts: 3,
    retry_pause: Duration::from_millis(250),
    retry_limit: 2400,
};

/// 이 크기까지의 본문은 머리 부분과 한 번에 써서 작은 조각 두 개로 나가지 않게 한다.
const SMALL_BODY: usize = 16 * 1024;

/// 소켓에서 한 번에 읽는 크기.
const HEAD_CHUNK: usize = 4 * 1024;
const BODY_CHUNK: usize = 64 * 1024;

/// 본문을 받을 자리는 처음에 이만큼까지만 잡는다. 그 뒤로는 실제로 받은 만큼 두 배씩 늘린다.
/// 그래서 선언한 길이(Content-Length)가 커도 메모리는 실제로 온 바이트에 비례해서만 쓴다.
const BODY_FIRST_RESERVE: usize = 1024 * 1024;

/// 세션 토큰 검사를 받지 않는 경로(`/api/` 밖)의 POST가 실을 수 있는 본문의 최대 크기.
const MAX_OPEN_BODY: usize = 64 * 1024;

/// 본문 전체 시한을 정할 때 기대하는 가장 느린 전송률(바이트/초).
/// 시한 = 읽기 시간 제한 + 본문 길이 ÷ 이 값. 256 MiB라면 30초 + 약 68분이다.
const MIN_BODY_RATE: u64 = 64 * 1024;

/// accept가 이만큼 연달아 실패하면 서버를 멈추고 오류를 돌려준다.
const MAX_ACCEPT_FAILURES: u32 = 100;

/// 요청을 받아 응답을 만드는 쪽. 확인 exe와 본 프로그램이 각자 구현한다.
///
/// 여러 연결 스레드에서 동시에 불리므로 `Send + Sync`여야 한다. 바뀌는 상태는 `Mutex` 등으로 감싼다.
///
/// 핸들러에는 서버의 검사를 통과한 요청만 온다. 곧 Host가 이 PC이고, POST면 Origin이 이 서버이며,
/// 경로가 `/api/`로 시작하면 세션 토큰이 맞는 요청이다. 핸들러 안에서 panic이 나면 서버가 잡아
/// 500으로 답하고 계속 돈다(실행 파일을 `panic = "abort"`로 빌드하지 않았을 때).
///
/// 함수나 클로저도 그대로 핸들러가 된다. [`handler_fn`] 참고.
///
/// 서버는 [`Handler::handle_owned`]에 요청을 소유권째 넘긴다. 기본 구현은 [`Handler::handle`]에
/// 빌려주기만 한다. 큰 올리기의 본문을 복사하지 않고 가져가 보관하려면 `handle_owned`를 구현해서
/// `request.body`를 그대로 옮긴다(`std::mem::take(&mut request.body)` 등).
///
/// ```
/// use std::sync::Mutex;
/// use pg_httpd::{Handler, Request, Response};
///
/// struct Keep(Mutex<Vec<Vec<u8>>>);
///
/// impl Handler for Keep {
///     fn handle(&self, request: &Request) -> Response {
///         // 직접 부를 때(시험 등)를 위해 남겨 둔다. 이때는 복사한다.
///         self.handle_owned(request.clone())
///     }
///     fn handle_owned(&self, mut request: Request) -> Response {
///         let body = std::mem::take(&mut request.body); // 복사 없이 옮긴다
///         let length = body.len();
///         self.0.lock().unwrap().push(body);
///         Response::text(200, format!("{length}"))
///     }
/// }
/// ```
pub trait Handler: Send + Sync {
    /// 요청 하나를 처리한다. HEAD 요청에는 GET과 같은 응답을 돌려주면 된다(본문은 서버가 뺀다).
    fn handle(&self, request: &Request) -> Response;

    /// 요청 하나를 소유권째 받아 처리한다. 서버는 이 함수를 부른다.
    ///
    /// 기본 구현은 `self.handle(&request)`다. 본문을 복사 없이 가져가려면 이 함수를 구현한다.
    /// 처리가 끝나면 요청(남은 본문 포함)은 버려지므로, 큰 본문의 메모리는 응답을 쓰기 전에 돌아간다.
    fn handle_owned(&self, request: Request) -> Response {
        self.handle(&request)
    }
}

impl<F> Handler for F
where
    F: Fn(&Request) -> Response + Send + Sync,
{
    fn handle(&self, request: &Request) -> Response {
        self(request)
    }
}

/// 함수나 클로저를 [`Server::serve`]에 넘길 수 있는 핸들러로 감싼다.
///
/// ```
/// use pg_httpd::{handler_fn, Handler, Method, Request, Response};
/// let handler = handler_fn(|request: &Request| Response::text(200, request.path.clone()));
/// let response = handler.handle(&Request::new(Method::Get, "/hello").unwrap());
/// assert_eq!(response.body(), b"/hello");
/// ```
pub fn handler_fn<F>(function: F) -> Arc<dyn Handler>
where
    F: Fn(&Request) -> Response + Send + Sync + 'static,
{
    Arc::new(function)
}

/// 살아 있는 연결 하나. 연결 스레드와 서버의 연결 목록이 함께 쥔다.
struct Conn {
    stream: TcpStream,
    /// 참이면 요청을 처리하고 있지 않은 상태다(아직 요청이 한 바이트도 오지 않았거나, 응답을 다
    /// 보내고 상대가 닫기를 기다리는 중). 종료할 때 이런 연결은 기다려 주지 않는다.
    idle: AtomicBool,
}

struct State {
    shutdown: bool,
    next_id: u64,
    conns: Vec<(u64, Arc<Conn>)>,
}

/// 서버, 연결 스레드, 종료 손잡이가 함께 보는 상태.
struct Shared {
    addr: SocketAddr,
    state: Mutex<State>,
    /// 연결 수가 줄었거나 종료가 요청되었을 때 알린다.
    changed: Condvar,
    /// `State::shutdown`과 같은 값. 잠그지 않고 읽으려고 둔다.
    shutdown: AtomicBool,
    /// 듣는 소켓이 아직 열려 있는가.
    listening: AtomicBool,
    /// serve를 깨우는 연결을 뒤에서 다시 시도하는 스레드가 돌고 있는가.
    waking: AtomicBool,
    /// 로그 콜백(설정에서 받은 것).
    log: Option<LogFn>,
}

impl Shared {
    fn log(&self, kind: LogKind, message: &str) {
        if let Some(callback) = &self.log {
            // 로그 콜백이 panic해도 서버는 계속 돈다.
            let _ = panic::catch_unwind(AssertUnwindSafe(|| callback(kind, message)));
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // 잠근 채로 panic하는 코드는 없지만, 그런 일이 있어도 서버가 멈추지 않게 그대로 이어 쓴다.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }

    fn mark_shutdown(&self) {
        let mut state = self.lock();
        state.shutdown = true;
        self.shutdown.store(true, Ordering::SeqCst);
        drop(state);
        self.changed.notify_all();
    }

    /// accept에서 잠든 `serve`를 깨우려고 자기 자신에게 연결한다.
    ///
    /// 듣는 소켓이 이미 닫혔으면(serve가 끝났으면) 깨울 것이 없으므로 그대로 `Ok`다.
    fn wake(&self, connect_timeout: Duration) -> io::Result<()> {
        if !self.listening.load(Ordering::SeqCst) {
            return Ok(());
        }
        TcpStream::connect_timeout(&self.addr, connect_timeout).map(drop)
    }
}

/// 서버를 멈추게 하는 손잡이. 복제해서 다른 스레드나 핸들러에 넘겨 둔다.
///
/// ```no_run
/// # use pg_httpd::{Server, ServerConfig, Response, handler_fn, Request};
/// let server = Server::bind(ServerConfig::default())?;
/// let shutdown = server.shutdown_handle();
/// let handler = handler_fn(move |request: &Request| {
///     if request.path == "/api/quit" {
///         shutdown.request(); // 이 응답까지 보낸 뒤 serve가 돌아온다
///     }
///     Response::empty(204)
/// });
/// server.serve(handler)?;
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Clone)]
pub struct ShutdownHandle {
    shared: Arc<Shared>,
}

impl ShutdownHandle {
    /// 종료를 요청한다. 여러 번 불러도 되고, 핸들러 안에서 불러도 된다.
    ///
    /// 기다리지 않고 돌아온다(`serve`를 깨우는 연결이 실패하는 드문 경우에도 2초를 넘기지 않으며,
    /// 그때는 연결이 될 때까지 뒤에서 다시 시도한다).
    /// 그 뒤 [`Server::serve`]는 새 연결을 받지 않고, 핸들러를 새로 부르지도 않는다.
    /// 이미 처리 중인 요청(종료를 부른 그 요청 포함)은 응답을 다 보낼 때까지
    /// [`ServerConfig::shutdown_grace`]만큼 기다려 준 뒤 `serve`가 돌아온다.
    pub fn request(&self) {
        self.request_with(WAKE_POLICY);
    }

    fn request_with(&self, policy: WakePolicy) {
        let shared = &self.shared;
        shared.mark_shutdown();
        // serve는 accept에서 잠들어 기다린다(바쁘게 돌며 확인하지 않는다). 자기 자신에게 연결해서 깨운다.
        let mut last_error = None;
        for _ in 0..policy.attempts {
            match shared.wake(policy.connect_timeout) {
                Ok(()) => return,
                Err(error) => last_error = Some(error),
            }
        }

        // 여기까지 오는 일은 드물다. 예: 이 PC에서 짧은 시간에 연결을 아주 많이 열고 닫아, 새 연결에 쓸
        // 포트가 잠깐 바닥났을 때(Windows 오류 10048). 그대로 두면 serve가 accept에서 깨어나지 못해
        // 프로그램이 끝나지 않으므로, 연결이 될 때까지 뒤에서 다시 해 본다.
        if shared.waking.swap(true, Ordering::SeqCst) {
            // 먼저 온 종료 요청이 이미 뒤에서 다시 시도하고 있다.
            return;
        }
        let why = last_error.map_or_else(String::new, |error| error.to_string());
        shared.log(
            LogKind::Error,
            &format!("종료를 알리는 연결에 실패했습니다({why}). 될 때까지 뒤에서 다시 시도합니다."),
        );
        let retry = Arc::clone(shared);
        let spawned = thread::Builder::new()
            .name("pg_httpd-wake".to_string())
            .spawn(move || {
                let mut woke = false;
                for _ in 0..policy.retry_limit {
                    thread::sleep(policy.retry_pause);
                    if retry.wake(policy.connect_timeout).is_ok() {
                        woke = true;
                        break;
                    }
                }
                if !woke {
                    retry.log(
                        LogKind::Error,
                        "종료를 알리는 연결이 끝내 되지 않았습니다. 다음 연결이 들어올 때 종료합니다.",
                    );
                }
                retry.waking.store(false, Ordering::SeqCst);
            });
        if let Err(error) = spawned {
            shared.waking.store(false, Ordering::SeqCst);
            shared.log(
                LogKind::Error,
                &format!(
                    "다시 시도할 스레드를 만들지 못했습니다({error}). 다음 연결이 들어올 때 종료합니다."
                ),
            );
        }
    }

    /// 종료가 요청되었는가.
    pub fn is_requested(&self) -> bool {
        self.shared.is_shutdown()
    }
}

impl fmt::Debug for ShutdownHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShutdownHandle")
            .field("addr", &self.shared.addr)
            .field("requested", &self.is_requested())
            .finish()
    }
}

/// 듣는 소켓. 닫힐 때 "더는 듣지 않는다"고 표시해 둔다.
struct Listener {
    socket: TcpListener,
    shared: Arc<Shared>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.shared.listening.store(false, Ordering::SeqCst);
    }
}

/// `127.0.0.1`에만 묶이는 작은 HTTP 서버.
///
/// 다른 주소로 묶는 방법은 없다. 이 PC 밖에서는 접속할 수 없다.
pub struct Server {
    listener: Listener,
    config: ServerConfig,
    token: String,
    shared: Arc<Shared>,
}

impl Server {
    /// `127.0.0.1`에 포트를 열고 세션 토큰을 만든다. 아직 연결을 받지는 않는다.
    ///
    /// 설정값이 잘못되었으면 `InvalidInput` 오류를, 포트를 하나도 열 수 없으면 운영체제 오류를 돌려준다.
    pub fn bind(config: ServerConfig) -> io::Result<Server> {
        config.validate()?;
        let socket = bind_loopback(&config.port)?;
        let addr = socket.local_addr()?;
        if !addr.ip().is_loopback() {
            // 위에서 127.0.0.1로만 묶으므로 일어날 수 없다. 그래도 한 번 더 확인한다.
            return Err(io::Error::other(
                "서버가 127.0.0.1이 아닌 주소에 묶였습니다.",
            ));
        }
        let shared = Arc::new(Shared {
            addr,
            state: Mutex::new(State {
                shutdown: false,
                next_id: 0,
                conns: Vec::new(),
            }),
            changed: Condvar::new(),
            shutdown: AtomicBool::new(false),
            listening: AtomicBool::new(true),
            waking: AtomicBool::new(false),
            log: config.log.clone(),
        });
        Ok(Server {
            listener: Listener {
                socket,
                shared: Arc::clone(&shared),
            },
            config,
            token: random_token(),
            shared,
        })
    }

    /// 서버 주소(`127.0.0.1:포트`).
    pub fn addr(&self) -> SocketAddr {
        self.shared.addr
    }

    /// 열린 포트 번호.
    pub fn port(&self) -> u16 {
        self.shared.addr.port()
    }

    /// 브라우저로 열 주소. 예: `http://127.0.0.1:49152/`
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port())
    }

    /// 이 서버의 세션 토큰(32자 16진수).
    ///
    /// 경로가 `/api/`로 시작하는 요청은 머리말 `X-Session-Token`에 이 값을 실어야 한다.
    /// 핸들러가 화면(HTML)에 이 값을 심어 주고, 화면의 스크립트가 fetch마다 붙인다.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// 서버를 멈추게 하는 손잡이.
    pub fn shutdown_handle(&self) -> ShutdownHandle {
        ShutdownHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// 연결을 받아 처리한다. [`ShutdownHandle::request`]로 종료를 요청할 때까지 돌아오지 않는다.
    ///
    /// - 연결마다 스레드 하나를 쓰고, 응답 하나를 보낸 뒤 연결을 닫는다. keep-alive는 지원하지 않는다.
    /// - 동시 연결이 [`ServerConfig::max_connections`]에 이르면 자리가 날 때까지 새 연결을 받지 않는다.
    /// - 돌아올 때는 포트가 닫혀 있다. 처리 중이던 요청은 [`ServerConfig::shutdown_grace`]까지 기다려 준다.
    /// - 종료가 요청된 뒤에는 핸들러를 새로 부르지 않는다. 다만 유예 시간이 지나도록 끝나지 않은
    ///   핸들러는 `serve`가 돌아온 뒤에도 자기 스레드에서 끝까지 돈다(멈출 방법이 없다).
    ///   요청 없이 열려만 있던 연결의 스레드도 상대가 닫거나 읽기 시간 제한이 지날 때까지 잠깐 남는다.
    ///
    /// 연결 받기가 계속 실패하면 그 오류를 돌려준다. 그 밖에는 `Ok(())`다.
    pub fn serve(self, handler: Arc<dyn Handler>) -> io::Result<()> {
        let Server {
            listener,
            config,
            token,
            shared,
        } = self;
        let grace = config.shutdown_grace;
        let max_connections = config.max_connections;
        let context = Arc::new(Context {
            port: shared.addr.port(),
            config,
            token,
            handler,
            shared: Arc::clone(&shared),
        });

        let mut failures = 0u32;
        let outcome = loop {
            if !wait_for_free_slot(&shared, max_connections) {
                break Ok(());
            }
            // 여기서 잠들어 기다린다. 종료 요청은 자기 자신에게 연결해서 깨운다.
            match listener.socket.accept() {
                Ok((stream, peer)) => {
                    failures = 0;
                    if shared.is_shutdown() {
                        break Ok(());
                    }
                    if !peer.ip().is_loopback() {
                        // 127.0.0.1에만 묶었으므로 올 수 없는 연결이다. 받지 않는다.
                        continue;
                    }
                    start_connection(stream, &context);
                }
                Err(error) => {
                    if shared.is_shutdown() {
                        break Ok(());
                    }
                    failures += 1;
                    context.log(
                        LogKind::Error,
                        &format!("연결을 받지 못했습니다({failures}번째): {error}"),
                    );
                    if failures >= MAX_ACCEPT_FAILURES {
                        break Err(error);
                    }
                    // 오류가 이어질 때만 잠깐 쉰다. 정상 경로에서는 쉬지 않는다.
                    thread::sleep(Duration::from_millis(20));
                }
            }
        };

        // 새 연결을 더 받지 않게 포트부터 닫고, 처리 중인 요청을 정리한다.
        drop(listener);
        shared.mark_shutdown();
        finish_connections(&shared, grace);
        outcome
    }
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 토큰은 로그에 찍히지 않게 뺀다.
        f.debug_struct("Server")
            .field("addr", &self.shared.addr)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// `127.0.0.1`의 포트를 연다. 다른 주소는 쓰지 않는다.
fn bind_loopback(choice: &PortChoice) -> io::Result<TcpListener> {
    if let PortChoice::Preferred(ports) = choice {
        for &port in ports {
            if let Ok(socket) = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)) {
                return Ok(socket);
            }
        }
    }
    TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("127.0.0.1에 포트를 열지 못했습니다: {error}"),
        )
    })
}

/// 연결 자리가 날 때까지 기다린다. 종료가 요청되었으면 `false`.
fn wait_for_free_slot(shared: &Shared, max_connections: usize) -> bool {
    let mut state = shared.lock();
    loop {
        if state.shutdown {
            return false;
        }
        if state.conns.len() < max_connections {
            return true;
        }
        state = shared
            .changed
            .wait(state)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

/// 연결 목록에서 자기 자리를 빼는 일을 맡는다. 연결 스레드가 어떻게 끝나든(panic 포함) 불린다.
struct Registration {
    shared: Arc<Shared>,
    id: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.conns.retain(|(id, _)| *id != self.id);
        drop(state);
        self.shared.changed.notify_all();
    }
}

/// 받은 연결을 목록에 올리고 전용 스레드를 띄운다.
fn start_connection(stream: TcpStream, context: &Arc<Context>) {
    let shared = &context.shared;
    let conn = Arc::new(Conn {
        stream,
        idle: AtomicBool::new(true),
    });
    let id = {
        let mut state = shared.lock();
        let id = state.next_id;
        state.next_id = state.next_id.wrapping_add(1);
        state.conns.push((id, Arc::clone(&conn)));
        id
    };
    let registration = Registration {
        shared: Arc::clone(shared),
        id,
    };
    let thread_context = Arc::clone(context);
    let spawned = thread::Builder::new()
        .name("pg_httpd-conn".to_string())
        .spawn(move || {
            run_connection(&conn, &thread_context);
            // 이 스레드가 쥔 손을 먼저 놓는다. 그러면 목록에서 빠지는 순간 소켓이 닫히므로,
            // 목록이 비었을 때는 소켓도 모두 닫혀 있다.
            drop(conn);
            drop(registration);
        });
    if let Err(error) = spawned {
        // 스레드를 못 띄우면 클로저가 버려지면서 등록이 풀리고 연결도 닫힌다.
        context.log(
            LogKind::Error,
            &format!("연결을 처리할 스레드를 만들지 못했습니다: {error}"),
        );
    }
}

/// 종료 처리: 요청을 처리 중인 연결이 끝나기를 `grace`까지 기다린다.
///
/// 요청을 처리하고 있지 않은 연결(아직 아무것도 보내지 않았거나, 응답을 받고도 닫지 않은 연결)은
/// 기다리지 않는다. Windows에서는 다른 스레드가 소켓을 `shutdown`해도 읽기에 걸려 있는 스레드가
/// 깨어나지 않으므로(이 PC에서 확인), 그런 스레드를 밖에서 끝낼 방법이 없기 때문이다. 대신
/// "더 보낼 것이 없다"고 알려(FIN) 상대가 연결을 닫게 한다. 상대가 닫으면 그 스레드는 바로 끝나고,
/// 닫지 않아도 읽기 시간 제한이 지나면 끝난다. 그 사이에 요청이 오더라도 핸들러는 부르지 않는다.
fn finish_connections(shared: &Shared, grace: Duration) {
    let deadline = deadline_after(grace);
    let mut state = shared.lock();
    for (_, conn) in &state.conns {
        if conn.idle.load(Ordering::SeqCst) {
            let _ = conn.stream.shutdown(Shutdown::Write);
        }
    }
    loop {
        let busy = state
            .conns
            .iter()
            .any(|(_, conn)| !conn.idle.load(Ordering::SeqCst));
        if !busy {
            return;
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        state = shared
            .changed
            .wait_timeout(state, deadline - now)
            .map(|(guard, _)| guard)
            .unwrap_or_else(|poisoned| poisoned.into_inner().0);
    }
    // 기다려 줄 만큼 기다렸다. 남은 연결은 양쪽을 다 닫아 상대가 더 기다리지 않게 한다.
    for (_, conn) in &state.conns {
        let _ = conn.stream.shutdown(Shutdown::Both);
    }
}

/// 연결 스레드가 쓰는 것들.
struct Context {
    config: ServerConfig,
    port: u16,
    token: String,
    handler: Arc<dyn Handler>,
    shared: Arc<Shared>,
}

impl Context {
    fn log(&self, kind: LogKind, message: &str) {
        self.shared.log(kind, message);
    }
}

/// 로그에 적을, 지금까지 알아낸 요청 정보.
#[derive(Default)]
struct Seen {
    method: String,
    path: String,
    head_only: bool,
}

impl Seen {
    fn label(&self) -> String {
        if self.method.is_empty() {
            "(해석하지 못한 요청)".to_string()
        } else {
            format!("{} {}", clip(&self.method, 16), clip(&self.path, 120))
        }
    }
}

/// 로그에 넣을 글을 한 줄로, 정한 길이까지만 남긴다.
fn clip(text: &str, max_chars: usize) -> String {
    let mut out: String = text
        .chars()
        .take(max_chars)
        .map(|ch| if ch.is_control() { '?' } else { ch })
        .collect();
    if text.chars().count() > max_chars {
        out.push('…');
    }
    out
}

/// 요청을 더 처리하지 않고 끝내는 까닭.
enum Stop {
    /// 응답 없이 연결을 닫는다(아무것도 오지 않았거나 연결이 이미 끊겼다).
    Silent,
    /// 오류 응답을 보내고 닫는다.
    Reject(Reject),
}

impl From<Reject> for Stop {
    fn from(reject: Reject) -> Stop {
        Stop::Reject(reject)
    }
}

/// 지금부터 `after`만큼 뒤의 시각. 설정값이 터무니없이 커서 넘치면 하루 뒤로 친다.
fn deadline_after(after: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(after)
        .or_else(|| now.checked_add(Duration::from_secs(24 * 60 * 60)))
        .unwrap_or(now)
}

fn is_timeout(error: &io::Error) -> bool {
    // Windows는 TimedOut, Unix 계열은 WouldBlock으로 알려 준다.
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

/// 연결 하나를 처음부터 끝까지 처리한다: 요청 하나를 읽고, 응답 하나를 쓰고, 닫는다.
fn run_connection(conn: &Conn, context: &Context) {
    let stream = &conn.stream;
    let _ = stream.set_nodelay(true);
    if stream
        .set_write_timeout(Some(context.config.write_timeout))
        .is_err()
    {
        return;
    }
    let started = Instant::now();
    let mut seen = Seen::default();

    let received = receive(conn, context, &mut seen).and_then(|request| {
        // 본문을 받는 사이에 종료가 요청되었을 수 있다. 핸들러를 부르기 직전에 한 번 더 본다.
        refuse_if_shutting_down(context)?;
        Ok(request)
    });
    // 거절했을 때 남길 로그 한 줄. 응답을 다 보낸 뒤에 남긴다(아래 설명 참고).
    let (response, rejected_line) = match received {
        // 요청을 값으로 넘긴다. 핸들러가 본문을 복사 없이 가져갈 수 있고, 가져가지 않은 본문은
        // 핸들러가 끝날 때 버려져 큰 본문의 메모리가 응답을 쓰기 전에 돌아간다.
        Ok(request) => (call_handler(context, request, &seen), None),
        Err(Stop::Silent) => return,
        Err(Stop::Reject(reject)) => {
            let detail = if reject.detail.is_empty() {
                String::new()
            } else {
                format!(" [{}]", clip(&reject.detail, 120))
            };
            let line = format!(
                "{} → {} 거절: {}{}",
                seen.label(),
                reject.status,
                reject.message,
                detail
            );
            (reject.to_response(), Some(line))
        }
    };

    let response = if (200..=599).contains(&response.status()) {
        response
    } else {
        context.log(
            LogKind::Error,
            &format!(
                "{} → 핸들러가 쓸 수 없는 상태 코드 {}을(를) 돌려주어 500으로 바꿨습니다.",
                seen.label(),
                response.status()
            ),
        );
        Response::error_json(500, INTERNAL_ERROR_MESSAGE)
    };

    let sent = send_response(stream, &response, &context.config.csp, seen.head_only);
    if sent.is_ok() {
        // 로그를 남기기 전에 한다. 까닭은 end_of_response의 설명에 있다.
        end_of_response(stream);
    }
    // 거절 로그도 응답을 다 보낸 뒤에 남긴다. 로그 콜백이 멈추면(예: Windows 콘솔에서 글자를 선택하는
    // 동안 println!이 멈춘다) 응답까지 함께 멈추지 않게 하려는 것이다. 응답 쓰기가 실패해도 남긴다.
    if let Some(line) = &rejected_line {
        context.log(LogKind::Rejected, line);
    }
    match sent {
        Ok(dropped_headers) => {
            if rejected_line.is_none() {
                context.log(
                    LogKind::Access,
                    &format!(
                        "{} → {} ({} ms)",
                        seen.label(),
                        response.status(),
                        started.elapsed().as_millis()
                    ),
                );
            }
            if dropped_headers > 0 {
                context.log(
                    LogKind::Error,
                    &format!(
                        "{} → 응답 머리말 {dropped_headers}개에 줄바꿈 등 쓸 수 없는 글자가 있어 버렸습니다.",
                        seen.label()
                    ),
                );
            }
        }
        Err(error) => {
            context.log(
                LogKind::Error,
                &format!("{} → 응답을 보내지 못했습니다: {error}", seen.label()),
            );
            return;
        }
    }
    drop(response);
    close_gracefully(conn, context);
}

const INTERNAL_ERROR_MESSAGE: &str = "프로그램 안에서 오류가 나 요청을 처리하지 못했습니다. 같은 일이 반복되면 프로그램을 끄고 다시 실행해 주세요.";

/// 종료가 요청된 뒤에는 핸들러를 새로 부르지 않는다. 503으로 답한다.
fn refuse_if_shutting_down(context: &Context) -> Result<(), Reject> {
    if context.shared.is_shutdown() {
        Err(Reject::new(
            503,
            "프로그램을 종료하는 중이라 요청을 처리하지 않았습니다.",
        ))
    } else {
        Ok(())
    }
}

/// 핸들러를 부른다. 요청은 소유권째 넘긴다. 핸들러 안의 panic은 500 응답으로 바꾼다.
fn call_handler(context: &Context, request: Request, seen: &Seen) -> Response {
    match panic::catch_unwind(AssertUnwindSafe(move || {
        context.handler.handle_owned(request)
    })) {
        Ok(response) => response,
        Err(payload) => {
            context.log(
                LogKind::Error,
                &format!(
                    "{} → 처리 중 프로그램 오류(panic): {}",
                    seen.label(),
                    clip(&panic_text(payload.as_ref()), 300)
                ),
            );
            Response::error_json(500, INTERNAL_ERROR_MESSAGE)
        }
    }
}

fn panic_text(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&'static str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "(설명 없음)".to_string()
    }
}

/// 본문이 필요 없는 요청에 본문이 실렸거나, 토큰 검사를 받지 않는 경로에 큰 본문이 실렸으면 거절한다.
///
/// - GET·HEAD에 본문(Content-Length > 0)이 있으면 400.
/// - `/api/` 밖으로 가는 POST의 본문이 [`MAX_OPEN_BODY`]를 넘으면 413. 이런 경로는 세션 토큰을
///   묻지 않으므로, 이 PC의 아무 프로그램이나 큰 본문을 보내 메모리를 잡게 할 수 있기 때문이다.
///
/// 어느 경우든 본문은 읽지 않는다.
fn check_body_is_expected(method: Method, path: &str, length: usize) -> Result<(), Reject> {
    if matches!(method, Method::Get | Method::Head) && length > 0 {
        return Err(Reject::new(
            400,
            "GET·HEAD 요청에는 본문을 실을 수 없습니다. 보낼 내용이 있으면 POST로 보내 주세요.",
        )
        .with_detail(format!("Content-Length: {length}")));
    }
    if method == Method::Post && !path.starts_with(API_PREFIX) && length > MAX_OPEN_BODY {
        return Err(Reject::new(
            413,
            format!(
                "이 주소로는 한 번에 {}까지만 보낼 수 있습니다. 파일은 화면의 단추로 올려 주세요.",
                human_size(MAX_OPEN_BODY)
            ),
        )
        .with_detail(format!("Content-Length: {length}")));
    }
    Ok(())
}

/// 본문 전체를 받는 데 주는 시간: 읽기 시간 제한 + 길이 ÷ [`MIN_BODY_RATE`].
fn body_time_limit(read_timeout: Duration, length: usize) -> Duration {
    let length = u64::try_from(length).unwrap_or(u64::MAX);
    let transfer = Duration::from_millis(length.saturating_mul(1000) / MIN_BODY_RATE);
    read_timeout.saturating_add(transfer)
}

/// 요청 하나를 읽고 검사한다. 통과하면 핸들러에 넘길 [`Request`]를 돌려준다.
///
/// 순서: 머리 부분 읽기 → 해석 → 본문 길이 정하기(501·400·411·413) → 메서드(405) →
/// Host(403) → Origin(403) → 세션 토큰(403) → 본문이 맞는 요청인지(400·413) → 종료 중인지(503) →
/// Expect → 본문 읽기(408: 한동안 아무것도 오지 않거나 전체 시한을 넘김).
/// 본문은 모든 검사를 통과한 뒤에만 읽는다.
fn receive(conn: &Conn, context: &Context, seen: &mut Seen) -> Result<Request, Stop> {
    let config = &context.config;
    let deadline = deadline_after(config.read_timeout);
    let (head_bytes, rest) = match read_head(conn, config.max_header_bytes, deadline) {
        HeadRead::Complete { head, rest } => (head, rest),
        HeadRead::Nothing | HeadRead::Broken => return Err(Stop::Silent),
        HeadRead::TimedOut => {
            return Err(
                Reject::new(408, "요청이 제시간에 다 도착하지 않아 연결을 닫습니다.").into(),
            );
        }
        HeadRead::ClosedEarly => {
            return Err(Reject::new(400, "요청이 다 오기 전에 연결이 닫혔습니다.").into());
        }
        HeadRead::TooLong {
            in_request_line: true,
        } => {
            return Err(Reject::new(414, "요청 주소가 너무 깁니다.").into());
        }
        HeadRead::TooLong {
            in_request_line: false,
        } => {
            return Err(Reject::new(
                431,
                format!(
                    "요청 머리말이 너무 큽니다(최대 {}).",
                    human_size(config.max_header_bytes)
                ),
            )
            .into());
        }
    };

    let head = parse_head(&head_bytes, config.max_header_count)?;
    drop(head_bytes);
    seen.method.clone_from(&head.method);
    seen.path.clone_from(&head.path);
    seen.head_only = head.method == "HEAD";

    let length = body_length(&head, config.max_body_bytes)?;
    let method = known_method(&head)?;
    check_host(&head, context.port)?;
    check_origin(&head, method, context.port)?;
    check_token(&head, &context.token)?;
    check_body_is_expected(method, &head.path, length)?;
    refuse_if_shutting_down(context)?;

    if head.http11
        && let Some(expectation) = head.header("Expect")
    {
        if !expectation.eq_ignore_ascii_case("100-continue") {
            return Err(Reject::new(417, "지원하지 않는 Expect 머리말입니다.")
                .with_detail(format!("Expect: {expectation}"))
                .into());
        }
        if length > rest.len() {
            // 본문을 보내도 된다고 먼저 알려 준다.
            let mut writer = &conn.stream;
            if writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").is_err() {
                return Err(Stop::Silent);
            }
        }
    }

    let body_deadline = deadline_after(body_time_limit(config.read_timeout, length));
    let body = match read_body(
        &conn.stream,
        rest,
        length,
        config.read_timeout,
        body_deadline,
    ) {
        Ok(body) => body,
        Err(BodyFail::OutOfMemory) => {
            return Err(Reject::new(
                503,
                "메모리가 부족해 보낸 내용을 받을 수 없습니다. 다른 프로그램을 닫고 다시 시도해 주세요.",
            )
            .with_detail(format!("본문 {length}바이트"))
            .into());
        }
        Err(BodyFail::ClosedEarly(received)) => {
            return Err(
                Reject::new(400, "보낸 내용이 중간에 끊겼습니다. 다시 시도해 주세요.")
                    .with_detail(format!("본문 {length}바이트 중 {received}바이트만 도착"))
                    .into(),
            );
        }
        Err(BodyFail::TimedOut(received)) => {
            return Err(Reject::new(
                408,
                "보낸 내용이 제시간에 다 도착하지 않아 연결을 닫습니다.",
            )
            .with_detail(format!("본문 {length}바이트 중 {received}바이트만 도착"))
            .into());
        }
        Err(BodyFail::Broken) => return Err(Stop::Silent),
    };

    Ok(Request::from_parts(
        method,
        head.path,
        head.query,
        head.headers,
        body,
    ))
}

/// 머리 부분 읽기의 결과.
enum HeadRead {
    /// 빈 줄까지 다 받았다. `rest`는 함께 읽힌 본문의 앞부분이다.
    Complete { head: Vec<u8>, rest: Vec<u8> },
    /// 한 바이트도 오지 않은 채 연결이 닫히거나 시간이 다 됐다.
    Nothing,
    /// 일부만 오고 시간이 다 됐다.
    TimedOut,
    /// 일부만 오고 연결이 닫혔다.
    ClosedEarly,
    /// 한도를 넘었다. `in_request_line`이면 첫 줄조차 끝나지 않았다.
    TooLong { in_request_line: bool },
    /// 소켓 오류.
    Broken,
}

/// 요청 줄과 머리말을 빈 줄까지 읽는다. 전체가 `deadline` 안에, `max_bytes` 안에 와야 한다.
fn read_head(conn: &Conn, max_bytes: usize, deadline: Instant) -> HeadRead {
    let mut stream = &conn.stream;
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; HEAD_CHUNK];
    let mut scanned = 0;
    loop {
        let now = Instant::now();
        if now >= deadline {
            return if buffer.is_empty() {
                HeadRead::Nothing
            } else {
                HeadRead::TimedOut
            };
        }
        // 남은 시간만큼만 기다린다. 조금씩 흘려 보내며 연결을 오래 붙잡는 것을 막는다.
        let wait = (deadline - now).max(Duration::from_millis(1));
        if stream.set_read_timeout(Some(wait)).is_err() {
            return HeadRead::Broken;
        }
        match stream.read(&mut chunk) {
            Ok(0) => {
                return if buffer.is_empty() {
                    HeadRead::Nothing
                } else {
                    HeadRead::ClosedEarly
                };
            }
            Ok(count) => {
                if buffer.is_empty() {
                    // 요청이 오기 시작했다. 이제부터는 종료할 때 이 연결이 끝나기를 기다려 준다.
                    conn.idle.store(false, Ordering::SeqCst);
                }
                buffer.extend_from_slice(&chunk[..count]);
                if let Some(end) = find_head_end(&buffer, scanned) {
                    if end > max_bytes {
                        return HeadRead::TooLong {
                            in_request_line: false,
                        };
                    }
                    let rest = buffer.split_off(end);
                    return HeadRead::Complete { head: buffer, rest };
                }
                if buffer.len() >= max_bytes {
                    return HeadRead::TooLong {
                        in_request_line: !buffer.contains(&b'\n'),
                    };
                }
                scanned = buffer.len();
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if is_timeout(&error) => {
                return if buffer.is_empty() {
                    HeadRead::Nothing
                } else {
                    HeadRead::TimedOut
                };
            }
            Err(_) => return HeadRead::Broken,
        }
    }
}

/// 본문 읽기가 실패한 까닭. 숫자는 그때까지 받은 바이트 수다.
#[derive(Debug, PartialEq, Eq)]
enum BodyFail {
    OutOfMemory,
    ClosedEarly(usize),
    TimedOut(usize),
    Broken,
}

/// 받을 자리가 모자랄 때 새로 잡을 자리의 크기. 두 배씩 늘리되 `needed` 이상, `length` 이하다.
fn grown_capacity(capacity: usize, needed: usize, length: usize) -> usize {
    capacity
        .saturating_mul(2)
        .max(BODY_FIRST_RESERVE)
        .min(length)
        .max(needed)
}

/// 본문을 정확히 `length`바이트 읽는다. `rest`는 머리 부분과 함께 이미 읽힌 앞부분이다.
///
/// 받을 자리는 처음에 `length`와 [`BODY_FIRST_RESERVE`] 가운데 작은 쪽만큼 잡고, 모자라면 두 배씩
/// 늘린다(마지막에는 정확히 `length`). 그래서 선언한 길이가 커도 실제로 온 바이트의 두 배를 넘게
/// 잡지 않는다. `idle` 동안 한 바이트도 오지 않거나 `deadline`이 지나면 그만둔다.
fn read_body(
    stream: &TcpStream,
    mut rest: Vec<u8>,
    length: usize,
    idle: Duration,
    deadline: Instant,
) -> Result<Vec<u8>, BodyFail> {
    if rest.len() >= length {
        // 본문이 머리 부분과 함께 다 왔다. 길이를 넘는 나머지는 버린다.
        rest.truncate(length);
        return Ok(rest);
    }
    let mut body: Vec<u8> = Vec::new();
    if body
        .try_reserve_exact(length.min(BODY_FIRST_RESERVE).max(rest.len()))
        .is_err()
    {
        return Err(BodyFail::OutOfMemory);
    }
    body.extend_from_slice(&rest);
    drop(rest);

    let mut reader = stream;
    let mut chunk = vec![0u8; BODY_CHUNK.min(length - body.len())];
    while body.len() < length {
        let now = Instant::now();
        if now >= deadline {
            return Err(BodyFail::TimedOut(body.len()));
        }
        // 남은 시간이 짧으면 그만큼만 기다린다. 조금씩 흘려 보내며 연결을 오래 붙잡는 것을 막는다.
        let wait = idle.min(deadline - now).max(Duration::from_millis(1));
        if stream.set_read_timeout(Some(wait)).is_err() {
            return Err(BodyFail::Broken);
        }
        let want = chunk.len().min(length - body.len());
        match reader.read(&mut chunk[..want]) {
            Ok(0) => return Err(BodyFail::ClosedEarly(body.len())),
            Ok(count) => {
                let needed = body.len() + count; // count ≤ length - body.len()이라 넘치지 않는다
                if needed > body.capacity() {
                    let target = grown_capacity(body.capacity(), needed, length);
                    if body.try_reserve_exact(target - body.len()).is_err() {
                        return Err(BodyFail::OutOfMemory);
                    }
                }
                body.extend_from_slice(&chunk[..count]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if is_timeout(&error) => return Err(BodyFail::TimedOut(body.len())),
            Err(_) => return Err(BodyFail::Broken),
        }
    }
    Ok(body)
}

/// 응답을 쓴다. 돌려주는 수는 버린 머리말 개수다.
fn send_response(
    stream: &TcpStream,
    response: &Response,
    csp: &str,
    head_only: bool,
) -> io::Result<usize> {
    let (mut head, dropped_headers) = response.encode_head(csp);
    let body: &[u8] = if head_only || !response.may_carry_body() {
        &[]
    } else {
        response.body()
    };
    let mut writer = stream;
    if body.len() <= SMALL_BODY {
        head.extend_from_slice(body);
        writer.write_all(&head)?;
    } else {
        writer.write_all(&head)?;
        writer.write_all(body)?;
    }
    writer.flush()?;
    Ok(dropped_headers)
}

/// 보내는 쪽을 닫아 "응답은 여기까지"라고 알린다(FIN). 응답을 다 쓴 **바로 다음**에 부른다.
///
/// 서두르는 까닭: 연결을 먼저 닫은 쪽의 운영체제는 그 연결을 2분쯤 더 기억해 둔다(TIME_WAIT).
/// 서버가 먼저 닫으면 기억되는 것은 늘 같은 서버 포트라 아무 문제가 없다. 브라우저가 먼저 닫으면
/// 브라우저가 그 요청에 쓴 임시 포트가 2분 동안 묶인다. 요청마다 새 연결을 쓰므로, 화면이 요청을
/// 아주 자주 보내면 PC 전체의 임시 포트(Windows 기본 16,384개)가 바닥나 다른 프로그램의 연결까지
/// 실패할 수 있다. Chromium은 응답을 다 받는 즉시 연결을 닫기 때문에, 서버가 로그를 남기느라 조금만
/// 늦어도 브라우저가 먼저 닫게 된다. 이 PC에서 요청 400여 개로 재 보니, 로그를 남긴 뒤에 닫으면
/// 브라우저 쪽에 419개가 남았고, 응답 직후에 닫으면 3개만 남았다(나머지는 서버 쪽).
fn end_of_response(stream: &TcpStream) {
    let _ = stream.shutdown(Shutdown::Write);
}

/// 응답을 보낸 뒤 연결을 차례로 닫는다.
///
/// 받지 않은 데이터가 남은 채로 소켓을 바로 닫으면 운영체제가 연결을 강제로 끊고(RST), 상대는 방금
/// 보낸 응답을 읽기도 전에 잃을 수 있다. 본문을 읽지 않고 413·403으로 답한 경우가 그렇다.
/// 그래서 (1) 보내는 쪽만 먼저 닫아 "응답 끝"을 알리고, (2) 상대가 닫을 때까지 오는 데이터를 읽어서
/// 버린 다음, (3) 소켓을 닫는다. 기다리는 시간에는 한도를 둔다.
///
/// (1)은 응답을 쓴 바로 다음에 `run_connection`이 이미 했다(`end_of_response`). 여기서는 (2)와 (3)을 한다.
fn close_gracefully(conn: &Conn, context: &Context) {
    let mut stream = &conn.stream;
    // 요청 처리는 끝났다. 여기부터는 종료할 때 이 연결을 기다려 주지 않아도 된다.
    // 표시를 먼저 세우고 종료 여부를 확인한다(순서가 바뀌면 종료 처리가 이 연결을 계속 기다릴 수 있다).
    conn.idle.store(true, Ordering::SeqCst);
    if context.shared.is_shutdown() {
        // 종료 중이면 상대가 닫기를 기다리지 않고 바로 닫는다. 연결 목록에서 빠지면서 종료 처리를 깨운다.
        return;
    }
    let idle = LINGER_IDLE.min(context.config.read_timeout);
    let deadline = deadline_after(context.config.read_timeout);
    let mut scratch = [0u8; 16 * 1024];
    loop {
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        let wait = idle.min(deadline - now).max(Duration::from_millis(1));
        if stream.set_read_timeout(Some(wait)).is_err() {
            return;
        }
        match stream.read(&mut scratch) {
            Ok(0) => return,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_keeps_one_short_line() {
        assert_eq!(clip("abc", 10), "abc");
        assert_eq!(clip("abcdef", 3), "abc…");
        assert_eq!(clip("a\r\nb\tc", 10), "a??b?c");
        assert_eq!(clip("한글경로", 2), "한글…");
        assert_eq!(clip("", 5), "");
    }

    #[test]
    fn panic_text_reads_common_payloads() {
        let from_str: Result<(), _> = panic::catch_unwind(|| panic!("고정 문구"));
        assert_eq!(
            panic_text(from_str.expect_err("panic").as_ref()),
            "고정 문구"
        );
        let number = 7;
        let from_string: Result<(), _> = panic::catch_unwind(|| panic!("값 {number}"));
        assert_eq!(panic_text(from_string.expect_err("panic").as_ref()), "값 7");
        let other: Result<(), _> = panic::catch_unwind(|| panic::panic_any(42u8));
        assert_eq!(
            panic_text(other.expect_err("panic").as_ref()),
            "(설명 없음)"
        );
    }

    #[test]
    fn seen_label_is_readable_before_and_after_parsing() {
        let mut seen = Seen::default();
        assert_eq!(seen.label(), "(해석하지 못한 요청)");
        seen.method = "GET".to_string();
        seen.path = "/시료/1".to_string();
        assert_eq!(seen.label(), "GET /시료/1");
    }

    /// 서버 없이, 주어진 주소를 "듣고 있다"고 믿는 공유 상태와 그 로그를 만든다.
    fn bare_shared(addr: SocketAddr) -> (Arc<Shared>, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        let log: LogFn = Arc::new(move |_kind, line: &str| {
            sink.lock().expect("잠금").push(line.to_string());
        });
        let shared = Arc::new(Shared {
            addr,
            state: Mutex::new(State {
                shutdown: false,
                next_id: 0,
                conns: Vec::new(),
            }),
            changed: Condvar::new(),
            shutdown: AtomicBool::new(false),
            listening: AtomicBool::new(true),
            waking: AtomicBool::new(false),
            log: Some(log),
        });
        (shared, lines)
    }

    #[test]
    fn wake_does_nothing_once_the_listener_is_closed() {
        // 아무도 듣지 않는 주소라도, 듣는 소켓이 닫혔다고 표시되어 있으면 연결을 시도하지 않는다.
        let placeholder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let addr = placeholder.local_addr().expect("addr");
        drop(placeholder);
        let (shared, lines) = bare_shared(addr);
        shared.listening.store(false, Ordering::SeqCst);
        let handle = ShutdownHandle {
            shared: Arc::clone(&shared),
        };
        let started = Instant::now();
        handle.request();
        assert!(handle.is_requested());
        assert!(started.elapsed() < Duration::from_millis(400));
        assert!(!shared.waking.load(Ordering::SeqCst));
        assert!(lines.lock().expect("잠금").is_empty());
    }

    #[test]
    fn failed_wake_up_is_retried_in_the_background_until_it_works() {
        // 종료를 알리는 연결이 실패하는 상황(새 연결에 쓸 포트가 바닥났을 때 등)을 흉내 낸다:
        // 포트 번호만 얻어 두고 닫아서 처음에는 연결이 안 되게 하고, 조금 뒤에 같은 포트를 다시 연다.
        let policy = WakePolicy {
            connect_timeout: Duration::from_millis(200),
            attempts: 1,
            retry_pause: Duration::from_millis(40),
            retry_limit: 500,
        };
        for _ in 0..5 {
            let placeholder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
            let addr = placeholder.local_addr().expect("addr");
            drop(placeholder);
            let (shared, lines) = bare_shared(addr);
            let handle = ShutdownHandle {
                shared: Arc::clone(&shared),
            };

            handle.request_with(policy);
            assert!(handle.is_requested());
            if !shared.waking.load(Ordering::SeqCst) {
                // 닫아 둔 포트를 그 사이 다른 서버가 열어 연결이 되어 버렸다(드묾). 다른 포트로 다시 한다.
                continue;
            }
            // 또 요청해도 다시 시도하는 스레드를 하나 더 만들지 않는다.
            handle.request_with(policy);

            let Ok(listener) = TcpListener::bind(addr) else {
                // 그 사이 다른 프로그램이 같은 포트를 가져갔다(드묾). 재시도를 멈추게 하고 다른 포트로 다시 한다.
                shared.listening.store(false, Ordering::SeqCst);
                continue;
            };
            listener.set_nonblocking(true).expect("nonblocking");
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match listener.accept() {
                    Ok(_) => break,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "깨우는 연결이 오지 않았다");
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("accept: {error}"),
                }
            }
            // 연결에 성공했으니 다시 시도하던 스레드는 끝난다.
            while shared.waking.load(Ordering::SeqCst) {
                assert!(Instant::now() < deadline, "재시도 스레드가 끝나지 않았다");
                thread::sleep(Duration::from_millis(10));
            }
            let lines = lines.lock().expect("잠금");
            let retries = lines
                .iter()
                .filter(|line| line.contains("뒤에서 다시 시도"))
                .count();
            assert_eq!(retries, 1, "{lines:?}");
            assert!(lines.iter().all(|line| !line.contains("끝내")), "{lines:?}");
            return;
        }
        panic!(
            "다섯 번 모두 실패했다: 뒤에서 다시 시도하지 않았거나, 시험에 쓸 포트를 다시 열지 못했다"
        );
    }

    #[test]
    fn wake_up_gives_up_after_the_retry_limit() {
        let policy = WakePolicy {
            connect_timeout: Duration::from_millis(100),
            attempts: 1,
            retry_pause: Duration::from_millis(10),
            retry_limit: 2,
        };
        let placeholder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let addr = placeholder.local_addr().expect("addr");
        drop(placeholder);
        let (shared, lines) = bare_shared(addr);
        let handle = ShutdownHandle {
            shared: Arc::clone(&shared),
        };
        handle.request_with(policy);
        let deadline = Instant::now() + Duration::from_secs(10);
        while shared.waking.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "재시도 스레드가 끝나지 않았다");
            thread::sleep(Duration::from_millis(10));
        }
        let lines = lines.lock().expect("잠금");
        assert!(
            lines
                .iter()
                .any(|line| line.contains("끝내 되지 않았습니다")),
            "{lines:?}"
        );
    }

    /// 127.0.0.1에서 서로 연결된 소켓 한 쌍을 만든다.
    fn socket_pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let client = TcpStream::connect(listener.local_addr().expect("addr")).expect("connect");
        let (server, _) = listener.accept().expect("accept");
        (client, server)
    }

    /// 시험에서 쓰는, 걸리지 않을 만큼 먼 본문 시한.
    fn far() -> Instant {
        deadline_after(Duration::from_secs(60))
    }

    #[test]
    fn body_ends_in_an_allocation_of_exactly_its_length() {
        let (mut client, server) = socket_pair();
        let length = 3 * 1024 * 1024 + 123;
        let payload: Vec<u8> = (0..length).map(|i| (i % 251) as u8).collect();
        let to_send = payload.clone();
        let writer = thread::spawn(move || {
            // 처음 100바이트는 머리 부분과 함께 읽힌 것으로 치고, 나머지를 소켓으로 보낸다.
            client.write_all(&to_send[100..]).expect("write");
            client
        });
        let body = read_body(
            &server,
            payload[..100].to_vec(),
            length,
            Duration::from_secs(10),
            far(),
        )
        .expect("본문 읽기");
        assert_eq!(body.len(), length);
        // 두 배씩 늘리다가 마지막에는 길이에 딱 맞춘다. 남는 자리가 없다.
        assert_eq!(body.capacity(), length, "마지막 자리는 길이와 같아야 한다");
        assert!(body == payload);
        drop(writer.join().expect("writer"));
    }

    /// 선언한 길이가 터무니없이 커도(64 TiB), 실제로 온 2바이트에 맞는 자리만 잡는다.
    /// 처음부터 선언한 길이만큼 잡으려 했다면 메모리 부족(OutOfMemory)이 났을 것이다.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn body_allocation_follows_the_bytes_that_arrived() {
        let (mut client, server) = socket_pair();
        client.write_all(b"ab").expect("write");
        client.shutdown(Shutdown::Write).expect("shutdown");
        assert_eq!(
            read_body(
                &server,
                Vec::new(),
                1usize << 46,
                Duration::from_secs(5),
                far()
            ),
            Err(BodyFail::ClosedEarly(2))
        );
    }

    #[test]
    fn capacity_doubles_up_to_the_declared_length() {
        const MIB: usize = 1024 * 1024;
        // 처음 늘릴 때도 최소 BODY_FIRST_RESERVE는 잡는다.
        assert_eq!(grown_capacity(0, 10, 100 * MIB), BODY_FIRST_RESERVE);
        assert_eq!(grown_capacity(MIB, MIB + 1, 100 * MIB), 2 * MIB);
        assert_eq!(grown_capacity(32 * MIB, 32 * MIB + 5, 100 * MIB), 64 * MIB);
        // 길이를 넘게 잡지 않는다.
        assert_eq!(grown_capacity(64 * MIB, 64 * MIB + 5, 100 * MIB), 100 * MIB);
        assert_eq!(grown_capacity(10, 11, 50), 50);
        // 꼭 필요한 만큼은 잡는다. 넘침도 없다.
        assert_eq!(grown_capacity(0, 70, 50), 70);
        assert_eq!(
            grown_capacity(usize::MAX - 1, usize::MAX, usize::MAX),
            usize::MAX
        );
    }

    #[test]
    fn body_time_limit_grows_with_length_and_never_overflows() {
        let base = Duration::from_secs(30);
        assert_eq!(body_time_limit(base, 0), base);
        assert_eq!(
            body_time_limit(base, 64 * 1024 * 10),
            base + Duration::from_secs(10)
        );
        assert_eq!(body_time_limit(Duration::MAX, usize::MAX), Duration::MAX);
        // 넘치는 시한도 deadline_after가 받아 준다.
        let _ = deadline_after(body_time_limit(Duration::MAX, usize::MAX));
    }

    #[test]
    fn body_on_get_or_large_body_on_open_path_is_refused() {
        let status = |method, path, length| {
            check_body_is_expected(method, path, length)
                .expect_err("거절")
                .status
        };
        assert_eq!(status(Method::Get, "/", 1), 400);
        assert_eq!(status(Method::Head, "/api/x", 1), 400);
        assert_eq!(status(Method::Post, "/x", MAX_OPEN_BODY + 1), 413);
        assert_eq!(status(Method::Post, "/apix", MAX_OPEN_BODY + 1), 413);
        assert!(check_body_is_expected(Method::Get, "/", 0).is_ok());
        assert!(check_body_is_expected(Method::Post, "/x", MAX_OPEN_BODY).is_ok());
        assert!(check_body_is_expected(Method::Post, "/api/x", MAX_OPEN_BODY + 1).is_ok());
    }

    #[test]
    fn body_already_in_rest_needs_no_socket_read() {
        let (_client, server) = socket_pair();
        // rest가 길이보다 길면(뒤따라온 다른 데이터) 길이까지만 쓴다.
        let body = read_body(
            &server,
            b"hello world".to_vec(),
            5,
            Duration::from_millis(50),
            far(),
        )
        .expect("본문 읽기");
        assert_eq!(body, b"hello");
        let empty =
            read_body(&server, Vec::new(), 0, Duration::from_millis(50), far()).expect("본문 읽기");
        assert!(empty.is_empty());
    }

    #[test]
    fn short_body_is_reported_as_closed_early_or_timed_out() {
        let (mut client, server) = socket_pair();
        client.write_all(b"12345").expect("write");
        client.shutdown(Shutdown::Write).expect("shutdown");
        assert_eq!(
            read_body(&server, Vec::new(), 10, Duration::from_secs(5), far()),
            Err(BodyFail::ClosedEarly(5))
        );

        let (mut client, server) = socket_pair();
        client.write_all(b"123").expect("write");
        assert_eq!(
            read_body(&server, Vec::new(), 10, Duration::from_millis(150), far()),
            Err(BodyFail::TimedOut(3))
        );
        drop(client);
    }

    #[test]
    fn body_stops_at_the_total_deadline_even_if_bytes_keep_coming() {
        // 한 바이트씩 20 ms마다 오므로 한동안 아무것도 오지 않는 시간 제한(5초)에는 걸리지 않는다.
        // 전체 시한(200 ms)에 걸려 그만둔다.
        let (mut client, server) = socket_pair();
        client.set_nodelay(true).expect("nodelay");
        let writer = thread::spawn(move || {
            for _ in 0..500 {
                if client.write_all(b"x").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        let started = Instant::now();
        let result = read_body(
            &server,
            Vec::new(),
            1000,
            Duration::from_secs(5),
            deadline_after(Duration::from_millis(200)),
        );
        let waited = started.elapsed();
        assert!(
            matches!(result, Err(BodyFail::TimedOut(received)) if received > 0 && received < 1000),
            "{result:?}"
        );
        assert!(waited < Duration::from_secs(2), "{waited:?}");
        drop(server);
        writer.join().expect("writer");
    }
}
