//! Spawns and supervises the T3 server the way apps/desktop does
//! (DesktopBackendConfiguration.ts and DesktopBackendManager.ts): a JSON
//! bootstrap line on fd 3, readiness on /.well-known/t3/environment, SIGTERM
//! then SIGKILL on stop.

use crate::auth;
use crate::config::{Config, ServerCommand};
use crate::connection::{self, ActionReceiver, Backoff, Environment};
use crate::desktop_settings::DesktopSettings;
use crate::projects::MachineKind;
use crate::status::{Status, StatusSender, publish};
use serde::{Deserialize, Serialize};
use std::io;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout};

const READINESS_PATH: &str = "/.well-known/t3/environment";
// Large state databases can take over a minute to become ready.
const READINESS_TIMEOUT: Duration = Duration::from_secs(3 * 60);
const READINESS_INTERVAL: Duration = Duration::from_millis(100);
const READINESS_REQUEST_TIMEOUT: Duration = Duration::from_secs(1);
// Matches the service launcher's grace so the server can stop provider sessions.
const TERMINATE_GRACE: Duration = Duration::from_secs(5);
// A run this long counts as healthy, so the next failure restarts quickly again.
const HEALTHY_UPTIME: Duration = Duration::from_secs(30);
const BOOTSTRAP_FD: i32 = 3;
// packages/contracts/src/desktopBootstrap.ts: refusals a restart cannot fix.
const EXIT_MANAGED_POLICY: i32 = 77;
const EXIT_STATE_DIR_OWNED: i32 = 78;

// The server takes these from the bootstrap payload, never from the launcher's shell.
const ENV_REMOVED_FROM_SERVER: &[&str] = &[
    "T3CODE_PORT",
    "T3CODE_MODE",
    "T3CODE_NO_BROWSER",
    "T3CODE_HOST",
    "T3CODE_DESKTOP_WS_URL",
    "T3CODE_DESKTOP_LAN_HOST",
    "T3CODE_DESKTOP_HTTPS_ENDPOINTS",
    "T3CODE_TAILSCALE_SERVE",
    "T3CODE_TAILSCALE_SERVE_PORT",
];

/// Shape of packages/contracts/src/desktopBootstrap.ts. Optional telemetry and
/// browser descriptors are omitted: this client provides neither.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap<'a> {
    mode: &'static str,
    no_browser: bool,
    port: u16,
    t3_home: &'a str,
    host: &'static str,
    desktop_bootstrap_token: String,
    desktop_bootstrap_secret: &'a str,
    // The schema requires both even with Tailscale Serve off.
    tailscale_serve_enabled: bool,
    tailscale_serve_port: u16,
}

fn bootstrap_line(config: &Config, secret: &str) -> String {
    let bootstrap = Bootstrap {
        mode: "desktop",
        no_browser: true,
        port: config.port,
        t3_home: &config.t3_home,
        host: config.exposure.bind_host(),
        desktop_bootstrap_token: auth::bootstrap_token(secret, auth::now_ms()),
        desktop_bootstrap_secret: secret,
        tailscale_serve_enabled: config.exposure.tailscale_serve_enabled,
        tailscale_serve_port: config.exposure.tailscale_serve_port,
    };
    let mut line = serde_json::to_string(&bootstrap).expect("bootstrap serializes");
    line.push('\n');
    line
}

/// Pipe pre-filled with `payload`, write end already closed so the server sees EOF.
#[cfg(unix)]
fn bootstrap_pipe(payload: &[u8]) -> io::Result<std::os::fd::OwnedFd> {
    use std::io::Write;
    use std::os::fd::{FromRawFd, OwnedFd};

    let mut fds = [0i32; 2];
    // SAFETY: `fds` holds two ints, as pipe(2) requires.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both descriptors were just created and are owned by nobody else.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    for fd in [&read, &write] {
        use std::os::fd::AsRawFd;
        // Only the descriptor dup'd onto fd 3 may survive exec.
        // SAFETY: valid, owned descriptor.
        if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    // The payload is far below the pipe capacity, so this never blocks.
    std::fs::File::from(write).write_all(payload)?;
    Ok(read)
}

#[cfg(unix)]
fn spawn_server(config: &Config, secret: &str) -> io::Result<Child> {
    use std::os::fd::AsRawFd;

    let ServerCommand { program, args } = &config.command;
    let pipe = bootstrap_pipe(bootstrap_line(config, secret).as_bytes())?;
    let source = pipe.as_raw_fd();
    let mut command = Command::new(program);
    command
        .args(args)
        .args(["--bootstrap-fd", &BOOTSTRAP_FD.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Last resort if this task is dropped; the explicit stop path is `terminate`.
        .kill_on_drop(true);
    for name in ENV_REMOVED_FROM_SERVER {
        command.env_remove(name);
    }
    // SAFETY: the closure only calls async-signal-safe fcntl/dup2.
    unsafe {
        command.pre_exec(move || {
            if source == BOOTSTRAP_FD {
                let flags = libc::fcntl(source, libc::F_GETFD);
                if flags < 0 || libc::fcntl(source, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                    return Err(io::Error::last_os_error());
                }
            } else if libc::dup2(source, BOOTSTRAP_FD) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn();
    drop(pipe);
    child
}

#[cfg(not(unix))]
fn spawn_server(_config: &Config, _secret: &str) -> io::Result<Child> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "starting the server needs a unix fd 3 pipe",
    ))
}

fn forward_output(stream: impl AsyncRead + Unpin + Send + 'static) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            eprintln!("[server] {line}");
        }
    });
}

#[derive(Deserialize)]
struct Descriptor {
    #[serde(rename = "environmentId", default)]
    environment_id: String,
    label: String,
    #[serde(default)]
    platform: Platform,
    #[serde(default)]
    capabilities: Capabilities,
}

#[derive(Default, Deserialize)]
struct Platform {
    machine: Option<String>,
}

#[derive(Default, Deserialize)]
struct Capabilities {
    #[serde(rename = "projectOrganization", default)]
    project_organization: bool,
    #[serde(rename = "environmentName", default)]
    environment_name: bool,
    #[serde(rename = "environmentIcon", default)]
    environment_icon: bool,
    #[serde(rename = "peerLinkPairingCodes", default)]
    peer_link_pairing_codes: bool,
    #[serde(rename = "sessionKeyPairing", default)]
    session_key_pairing: bool,
    #[serde(rename = "accessTokenRenewal", default)]
    access_token_renewal: bool,
}

/// One attempt at the environment descriptor.
pub async fn fetch_environment(
    client: &reqwest::Client,
    http_base: &str,
) -> Result<Environment, String> {
    let response = client
        .get(format!("{http_base}{READINESS_PATH}"))
        .timeout(READINESS_REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|error| error.without_url().to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let descriptor: Descriptor = response
        .json()
        .await
        .map_err(|error| error.without_url().to_string())?;
    let detected_machine = descriptor
        .platform
        .machine
        .as_deref()
        .map(MachineKind::parse);
    Ok(Environment {
        id: descriptor.environment_id,
        label: descriptor.label,
        machine: detected_machine.unwrap_or(MachineKind::Server),
        detected_machine,
        environment_name: descriptor.capabilities.environment_name,
        environment_icon: descriptor.capabilities.environment_icon,
        project_organization: descriptor.capabilities.project_organization,
        peer_link_pairing_codes: descriptor.capabilities.peer_link_pairing_codes,
        session_key_pairing: descriptor.capabilities.session_key_pairing,
        access_token_renewal: descriptor.capabilities.access_token_renewal,
    })
}

/// Polls until the descriptor answers, returning what the connection needs from it.
pub async fn wait_until_ready(
    client: &reqwest::Client,
    http_base: &str,
) -> Result<Environment, String> {
    let deadline = Instant::now() + READINESS_TIMEOUT;
    loop {
        if let Ok(environment) = fetch_environment(client, http_base).await {
            return Ok(environment);
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "Server did not become ready within {}s",
                READINESS_TIMEOUT.as_secs()
            ));
        }
        sleep(READINESS_INTERVAL).await;
    }
}

/// SIGTERM the child this process spawned, then SIGKILL after the grace period.
async fn terminate(child: &mut Child) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: `pid` is the id of the child we spawned and have not yet reaped.
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    }
    match timeout(TERMINATE_GRACE, child.wait()).await {
        Ok(result) => result.map(|_| ()),
        Err(_) => child.kill().await,
    }
}

async fn shutdown_requested(shutdown: &mut watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|requested| *requested).await;
}

/// Waits out `delay`; true when shutdown arrived first.
async fn sleep_or_shutdown(delay: Duration, shutdown: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        _ = sleep(delay) => false,
        _ = shutdown_requested(shutdown) => true,
    }
}

async fn session(
    config: &Config,
    secret: &str,
    actions: &ActionReceiver,
    status: &StatusSender,
) -> String {
    let client = auth::http_client();
    match wait_until_ready(&client, &config.http_base()).await {
        Ok(environment) => {
            let credential = auth::Credential::DesktopSecret(secret.to_owned());
            connection::run(
                &config.http_base(),
                &credential,
                &environment,
                None,
                actions,
                status,
            )
            .await;
            unreachable_session()
        }
        Err(message) => message,
    }
}

// `connection::run` only ends by cancellation.
fn unreachable_session() -> String {
    "connection ended".to_owned()
}

/// Runs the server and its connection until shutdown, restarting after crashes.
async fn supervise(
    config: Config,
    actions: ActionReceiver,
    status: StatusSender,
    mut shutdown: watch::Receiver<bool>,
) -> io::Result<()> {
    let mut backoff = Backoff::new();
    loop {
        publish(&status, Status::Starting);
        let secret = match auth::generate_secret() {
            Ok(secret) => secret,
            Err(message) => {
                publish(&status, Status::Failed(message));
                return Ok(());
            }
        };
        let started = Instant::now();
        let mut child = match spawn_server(&config, &secret) {
            Ok(child) => child,
            Err(error) => {
                publish(
                    &status,
                    Status::Failed(format!("Could not start the server: {error}")),
                );
                if sleep_or_shutdown(backoff.next_delay(), &mut shutdown).await {
                    return Ok(());
                }
                continue;
            }
        };
        if let Some(stdout) = child.stdout.take() {
            forward_output(stdout);
        }
        if let Some(stderr) = child.stderr.take() {
            forward_output(stderr);
        }

        let failure = tokio::select! {
            _ = shutdown_requested(&mut shutdown) => {
                return terminate(&mut child).await;
            }
            exited = child.wait() => {
                let code = exited?.code();
                match code {
                    Some(EXIT_STATE_DIR_OWNED) => {
                        publish(&status, Status::Failed(
                            "Another T3 Code server already owns this T3 home. Stop it or use a different home.".to_owned(),
                        ));
                        shutdown_requested(&mut shutdown).await;
                        return Ok(());
                    }
                    Some(EXIT_MANAGED_POLICY) => {
                        publish(&status, Status::Failed("The server was refused by managed policy.".to_owned()));
                        shutdown_requested(&mut shutdown).await;
                        return Ok(());
                    }
                    Some(code) => format!("Server exited with code {code}"),
                    None => "Server exited unexpectedly".to_owned(),
                }
            }
            message = session(&config, &secret, &actions, &status) => {
                terminate(&mut child).await?;
                message
            }
        };
        if started.elapsed() >= HEALTHY_UPTIME {
            backoff.reset();
        }
        publish(&status, Status::Failed(format!("{failure}. Restarting...")));
        if sleep_or_shutdown(backoff.next_delay(), &mut shutdown).await {
            return Ok(());
        }
    }
}

struct Running {
    shutdown: watch::Sender<bool>,
    done: std::sync::mpsc::Receiver<io::Result<()>>,
}

impl Running {
    /// Blocks until the server we spawned is gone (bounded by the grace period).
    fn stop(&self) -> Result<(), String> {
        let _ = self.shutdown.send(true);
        self.done
            .recv_timeout(TERMINATE_GRACE + Duration::from_secs(2))
            .map_err(|_| "Could not confirm that the previous backend stopped.".to_owned())?
            .map_err(|error| format!("Could not stop the previous backend: {error}"))
    }
}

struct SupervisorState {
    running: Option<Running>,
    stopped: bool,
}

/// Owns the desktop-managed server. A restart keeps the launcher's command and port and applies
/// the desktop-owned exposure settings that were just saved.
pub struct Supervisor {
    runtime: tokio::runtime::Handle,
    actions: ActionReceiver,
    status: StatusSender,
    template: Config,
    state: Mutex<SupervisorState>,
}

impl Supervisor {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        config: Config,
        actions: ActionReceiver,
        status: StatusSender,
    ) -> Self {
        let running = Self::spawn(runtime, &config, actions.clone(), status.clone());
        Self {
            runtime: runtime.clone(),
            actions,
            status,
            template: config,
            state: Mutex::new(SupervisorState {
                running: Some(running),
                stopped: false,
            }),
        }
    }

    fn spawn(
        runtime: &tokio::runtime::Handle,
        config: &Config,
        actions: ActionReceiver,
        status: StatusSender,
    ) -> Running {
        let (shutdown, shutdown_rx) = watch::channel(false);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let config = config.clone();
        runtime.spawn(async move {
            let result = supervise(config, actions, status.clone(), shutdown_rx).await;
            if let Err(error) = &result {
                publish(
                    &status,
                    Status::Failed(format!("Could not stop the server: {error}")),
                );
            }
            let _ = done_tx.send(result);
        });
        Running {
            shutdown,
            done: done_rx,
        }
    }

    /// Restart with the saved exposure settings on the same command, port and T3 home.
    pub fn restart_with_exposure(&self, exposure: DesktopSettings) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "The backend supervisor is unavailable.".to_owned())?;
        if state.stopped {
            return Err("T3 Code is quitting.".to_owned());
        }
        if let Some(running) = state.running.as_ref() {
            running.stop()?;
        }
        let config = Config {
            exposure,
            ..self.template.clone()
        };
        state.running = Some(Self::spawn(
            &self.runtime,
            &config,
            self.actions.clone(),
            self.status.clone(),
        ));
        Ok(())
    }

    pub fn stop(&self) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "The backend supervisor is unavailable.".to_owned())?;
        state.stopped = true;
        if let Some(running) = state.running.as_ref() {
            running.stop()?;
        }
        state.running = None;
        Ok(())
    }
}

static SUPERVISOR: OnceLock<Arc<Supervisor>> = OnceLock::new();

/// An attached URL can point through a tunnel, even when its host is loopback.
#[cfg(all(target_os = "macos", not(test)))]
pub fn manages_primary() -> bool {
    SUPERVISOR.get().is_some()
}

/// The desktop-managed backend, installed only when this app spawned it.
pub fn install(supervisor: Arc<Supervisor>) {
    let _ = SUPERVISOR.set(supervisor);
}

/// Restart the backend this app spawned. Attached and remote environments have no supervisor.
pub fn restart_managed(exposure: DesktopSettings) -> Result<(), String> {
    SUPERVISOR
        .get()
        .ok_or_else(|| "This T3 Code does not manage the backend.".to_owned())?
        .restart_with_exposure(exposure)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config {
            port: 13773,
            t3_home: "/work/.t3".to_owned(),
            command: ServerCommand {
                program: "node".to_owned(),
                args: vec!["/work/apps/server/src/bin.ts".to_owned()],
            },
            exposure: crate::desktop_settings::DesktopSettings::default(),
        }
    }

    #[test]
    fn bootstrap_line_matches_the_contract() {
        let line = bootstrap_line(&config(), "secret");
        assert!(line.ends_with('\n'));
        let value: serde_json::Value = serde_json::from_str(line.trim_end()).expect("json");
        assert_eq!(value["mode"], "desktop");
        assert_eq!(value["noBrowser"], true);
        assert_eq!(value["port"], 13773);
        assert_eq!(value["host"], "127.0.0.1");
        assert_eq!(value["t3Home"], "/work/.t3");
        assert_eq!(value["desktopBootstrapSecret"], "secret");
        assert_eq!(value["tailscaleServeEnabled"], false);
        assert_eq!(value["tailscaleServePort"], 443);
        assert_eq!(
            value["desktopBootstrapToken"].as_str().map(str::len),
            Some(64)
        );
        for omitted in [
            "desktopTelemetryFd",
            "desktopBrowserFd",
            "shellEnvironmentPrepared",
        ] {
            assert!(value.get(omitted).is_none(), "{omitted} must be omitted");
        }
    }

    #[test]
    fn bootstrap_line_carries_the_desktop_network_settings() {
        let mut config = config();
        config.exposure.server_exposure_mode =
            crate::desktop_settings::ServerExposureMode::NetworkAccessible;
        config.exposure.tailscale_serve_enabled = true;
        config.exposure.tailscale_serve_port = 8443;
        let value: serde_json::Value =
            serde_json::from_str(bootstrap_line(&config, "secret").trim_end()).expect("json");
        assert_eq!(value["host"], "0.0.0.0");
        assert_eq!(value["tailscaleServeEnabled"], true);
        assert_eq!(value["tailscaleServePort"], 8443);
    }

    #[test]
    fn restart_replaces_the_synthetic_backend_process() {
        let directory = std::env::temp_dir().join(format!(
            "t3-supervisor-restart-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).expect("directory");
        let marker = directory.join("runs");
        let mut config = config();
        config.port = free_port();
        config.command = ServerCommand {
            program: "/bin/sh".to_owned(),
            args: vec![
                "-c".to_owned(),
                format!("printf 'run\\n' >> '{}'; exec sleep 30", marker.display()),
            ],
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("runtime");
        let (_actions_tx, actions_rx) = async_channel::unbounded();
        let (status_tx, _status_rx) = async_channel::unbounded();
        let supervisor = Supervisor::start(runtime.handle(), config, actions_rx, status_tx);
        assert!(wait_for_runs(&marker, 1), "the first process starts");
        let mut exposure = DesktopSettings::default();
        exposure.tailscale_serve_port = 8443;
        supervisor
            .restart_with_exposure(exposure)
            .expect("restart succeeds");
        assert!(wait_for_runs(&marker, 2), "the replacement process starts");
        supervisor.stop().expect("stop the fixture backend");
        let _ = std::fs::remove_dir_all(&directory);
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("address")
            .port()
    }

    fn wait_for_runs(path: &std::path::Path, count: usize) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            if std::fs::read_to_string(path).is_ok_and(|runs| runs.lines().count() >= count) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn child_reads_the_bootstrap_line_from_fd_3() {
        let mut config = config();
        config.command = ServerCommand {
            program: "/bin/sh".to_owned(),
            // `--bootstrap-fd 3` becomes $1 and $2 of the script.
            args: vec![
                "-c".to_owned(),
                "head -n 1 <&3; exit 7".to_owned(),
                "sh".to_owned(),
            ],
        };
        let mut child = spawn_server(&config, "secret").expect("spawn");
        let output = {
            use tokio::io::AsyncReadExt;
            let mut text = String::new();
            child
                .stdout
                .take()
                .expect("stdout")
                .read_to_string(&mut text)
                .await
                .expect("read");
            text
        };
        let exit = child.wait().await.expect("wait");
        assert_eq!(exit.code(), Some(7));
        let value: serde_json::Value = serde_json::from_str(output.trim()).expect("json line");
        assert_eq!(value["desktopBootstrapSecret"], "secret");
    }
}
