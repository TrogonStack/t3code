//! Read-only local Tailscale status for Sharing & access. `remoteOpenTargets` only carries a
//! MagicDNS name when the machine also has an SSH route, so the managed desktop reads the same
//! `tailscale status --json` facts as the desktop Tailscale endpoint provider.

use serde_json::Value;
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

const STATUS_TIMEOUT: Duration = Duration::from_millis(3_500);
const MAX_STATUS_BYTES: u64 = 8 * 1024 * 1024;
static RUNTIME: OnceLock<tokio::runtime::Handle> = OnceLock::new();

pub fn bind_tailscale_runtime(runtime: tokio::runtime::Handle) {
    let _ = RUNTIME.set(runtime);
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TailscaleStatus {
    /// `null` when the CLI omits BackendState, matching `@t3tools/tailscale`.
    pub running: Option<bool>,
    pub magic_dns_name: Option<String>,
}

impl TailscaleStatus {
    /// `tailscale down` keeps Self from the last netmap, so a stopped daemon has no usable host.
    pub fn magic_dns_host(&self) -> Option<&str> {
        if self.running == Some(false) {
            return None;
        }
        self.magic_dns_name
            .as_deref()
            .and_then(normalize_magic_dns_name)
    }
}

fn normalize_magic_dns_name(raw: &str) -> Option<&str> {
    let name = raw.trim();
    let name = name.strip_suffix('.').unwrap_or(name);
    (!name.is_empty()).then_some(name)
}

pub type TailscaleStatusReader =
    Arc<dyn Fn() -> Result<TailscaleStatus, String> + Send + Sync + 'static>;

/// `parseTailscaleStatus`: tolerate missing fields, but never a stopped daemon's stale DNS name.
pub fn parse_status(raw: &str) -> Result<TailscaleStatus, String> {
    let status: Value =
        serde_json::from_str(raw).map_err(|_| "Tailscale status was not JSON.".to_owned())?;
    let running = match status.get("BackendState") {
        None => None,
        Some(Value::String(state)) => Some(state == "Running"),
        Some(_) => Some(false),
    };
    let magic_dns_name = status
        .get("Self")
        .and_then(|node| node.get("DNSName"))
        .and_then(Value::as_str)
        .and_then(normalize_magic_dns_name)
        .map(str::to_owned);
    Ok(TailscaleStatus {
        running,
        magic_dns_name,
    })
}

/// Bounded like the supported package's `readTailscaleStatus`; a missing binary, denied access,
/// a non-zero exit, malformed output, or a timeout all leave the caller on its fallback.
#[cfg(not(test))]
pub fn read_status() -> Result<TailscaleStatus, String> {
    let executable = if cfg!(windows) {
        "tailscale.exe"
    } else {
        "tailscale"
    };
    let mut command = Command::new(executable);
    command.args(["status", "--json"]);
    let runtime = RUNTIME.get().ok_or("Tailscale status is unavailable.")?;
    runtime.block_on(read_command(command, STATUS_TIMEOUT, MAX_STATUS_BYTES))
}

async fn read_command(
    mut command: Command,
    timeout: Duration,
    limit: u64,
) -> Result<TailscaleStatus, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Tailscale is not available.".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or("Tailscale status output was unavailable.")?;
    tokio::time::timeout(timeout, async move {
        let mut raw = String::new();
        let bytes = stdout
            .take(limit + 1)
            .read_to_string(&mut raw)
            .await
            .map_err(|_| "Tailscale status output could not be read.".to_owned())?;
        if bytes as u64 > limit {
            return Err("Tailscale status output was too large.".to_owned());
        }
        let exit = child
            .wait()
            .await
            .map_err(|_| "Tailscale status could not be read.".to_owned())?;
        if !exit.success() {
            return Err("Tailscale status is unavailable.".to_owned());
        }
        parse_status(&raw)
    })
    .await
    .map_err(|_| "Tailscale status timed out.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn the_status_reader_limits_output_and_runtime() {
        let mut output = Command::new("/bin/sh");
        output.args(["-c", "printf '12345'"]);
        assert_eq!(
            read_command(output, STATUS_TIMEOUT, 4).await.unwrap_err(),
            "Tailscale status output was too large."
        );

        let mut slow = Command::new("/bin/sh");
        slow.args(["-c", "exec sleep 30"]);
        assert_eq!(
            read_command(slow, Duration::from_millis(50), MAX_STATUS_BYTES)
                .await
                .unwrap_err(),
            "Tailscale status timed out."
        );
    }

    #[test]
    fn parses_the_supported_running_magicdns_status() {
        let status = parse_status(
            r#"{"BackendState":"Running","Self":{"DNSName":"host.tailnet.ts.net.","TailscaleIPs":["100.64.0.1"]}}"#,
        )
        .expect("status");
        assert_eq!(status.running, Some(true));
        assert_eq!(status.magic_dns_host(), Some("host.tailnet.ts.net"));
    }

    #[test]
    fn missing_backend_state_is_unknown_not_stopped() {
        let status =
            parse_status(r#"{"Self":{"DNSName":"host.tailnet.ts.net."}}"#).expect("status");
        assert_eq!(status.running, None);
        assert_eq!(status.magic_dns_host(), Some("host.tailnet.ts.net"));
    }

    #[test]
    fn stopped_or_malformed_status_has_no_usable_host() {
        let stopped = parse_status(
            r#"{"BackendState":"Stopped","Self":{"DNSName":"stale.tailnet.ts.net."}}"#,
        )
        .expect("status");
        assert_eq!(stopped.running, Some(false));
        assert_eq!(stopped.magic_dns_host(), None);
        assert!(parse_status("not json").is_err());
        assert_eq!(
            parse_status(r#"{"BackendState":"Running","Self":{}}"#)
                .expect("status")
                .magic_dns_host(),
            None
        );
    }
}
