//! SSH tunnels to databases: `ssh -N -L`, kept open while Devixar runs,
//! one for each SSH host and database address. The database's own client
//! on this machine reaches through it a database only the SSH host can:
//! one that listens on the server's localhost, or behind a bastion.
//!
//! The system's `ssh` makes them, so `~/.ssh/config` applies (Host aliases,
//! ProxyJump, keys) and the SSH agent signs in. Nothing is asked: a host
//! that needs a password or an unknown host key is an error saying so.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail};

/// How a database is reached through SSH.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Ssh {
    /// `user@host`, a `Host` of ~/.ssh/config, or `ssh://user@host:port`.
    pub target: String,
    pub port: Option<u16>,
    /// A private key to sign in with, instead of the agent's and the config's.
    pub key: Option<PathBuf>,
}

impl Ssh {
    /// Refuses values that `ssh` would read as something else: an option,
    /// or more than one argument.
    pub fn check(&self) -> anyhow::Result<()> {
        let target = self.target.as_str();
        if target.is_empty()
            || target.starts_with('-')
            || target.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            bail!("ssh must be user@host, a Host of ~/.ssh/config or ssh://user@host:port");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    ssh: Ssh,
    host: String,
    port: u16,
}

struct Tunnel {
    child: Child,
    local_port: u16,
    /// What ssh wrote to stderr since it was last asked.
    messages: Arc<Mutex<Vec<String>>>,
}

static TUNNELS: LazyLock<Mutex<HashMap<Key, Tunnel>>> = LazyLock::new(Default::default);

/// What ssh prints once the forwarding listens, through LocalCommand: that
/// runs after the forwardings are set up.
const READY: &str = "devixar-tunnel-ready";

/// How long signing in may take, ProxyJump hops included.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// The port on 127.0.0.1 that reaches `host:port` as the SSH host sees it:
/// of a tunnel open already, or of a new one. Blocks while ssh signs in.
pub fn open(ssh: &Ssh, host: &str, port: u16) -> anyhow::Result<u16> {
    let key = Key {
        ssh: ssh.clone(),
        host: host.to_string(),
        port,
    };
    let mut tunnels = TUNNELS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(tunnel) = tunnels.get_mut(&key) {
        if matches!(tunnel.child.try_wait(), Ok(None)) {
            return Ok(tunnel.local_port);
        }
        // It ended: the network went away, the laptop slept.
        tunnels.remove(&key);
    }
    let tunnel = start(&key)?;
    let local_port = tunnel.local_port;
    tunnels.insert(key, tunnel);
    Ok(local_port)
}

/// What the tunnel to `host:port` reported since the last call: "channel 2:
/// open failed: connect failed: Connection refused" when nothing listens
/// at that address on the SSH host.
pub fn take_messages(ssh: &Ssh, host: &str, port: u16) -> Vec<String> {
    let key = Key {
        ssh: ssh.clone(),
        host: host.to_string(),
        port,
    };
    let tunnels = TUNNELS.lock().unwrap_or_else(|e| e.into_inner());
    tunnels
        .get(&key)
        .map(|t| std::mem::take(&mut *t.messages.lock().unwrap_or_else(|e| e.into_inner())))
        .unwrap_or_default()
}

/// Closes every tunnel: Devixar quits.
pub fn close_all() {
    let mut tunnels = TUNNELS.lock().unwrap_or_else(|e| e.into_inner());
    for (_, mut tunnel) in tunnels.drain() {
        _ = tunnel.child.kill();
        _ = tunnel.child.wait();
    }
}

fn start(key: &Key) -> anyhow::Result<Tunnel> {
    key.ssh.check()?;
    if key.host.is_empty()
        || key.host.starts_with('-')
        || !key
            .host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '%'))
    {
        bail!("host must be a host name or an IP address as the SSH host sees it");
    }
    let ssh = crate::languages::which("ssh").ok_or_else(|| {
        anyhow!("ssh is not installed (dnf install openssh-clients, apt install openssh-client)")
    })?;
    let local_port = std::net::TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()?
        .port();
    // An IPv6 address goes in brackets.
    let host = if key.host.contains(':') {
        format!("[{}]", key.host)
    } else {
        key.host.clone()
    };
    let mut cmd = Command::new(ssh);
    cmd.args([
        "-N",
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "ConnectTimeout=15",
        "-o",
        "ServerAliveInterval=30",
        "-o",
        "ServerAliveCountMax=3",
        // A connection of its own: through a shared one (ControlMaster in
        // ~/.ssh/config) the forwarding would outlive it, and LocalCommand
        // would not run.
        "-o",
        "ControlMaster=no",
        "-o",
        "ControlPath=none",
        "-o",
        "PermitLocalCommand=yes",
        "-o",
        &format!("LocalCommand=echo {READY}"),
        "-L",
        &format!("127.0.0.1:{local_port}:{host}:{}", key.port),
    ]);
    if let Some(port) = key.ssh.port {
        cmd.args(["-p", &port.to_string()]);
    }
    if let Some(identity) = &key.ssh.key {
        cmd.arg("-i")
            .arg(identity)
            .args(["-o", "IdentitiesOnly=yes"]);
    }
    cmd.arg("--").arg(&key.ssh.target);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    die_with_parent(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|err| anyhow!("could not start ssh: {err}"))?;

    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let stdout = child.stdout.take().expect("piped");
    std::thread::spawn(move || {
        let ready = BufReader::new(stdout)
            .lines()
            .any(|line| line.is_ok_and(|line| line.trim() == READY));
        _ = ready_tx.send(ready);
    });
    // Read all along: a full pipe would stop ssh.
    let messages = Arc::new(Mutex::new(Vec::new()));
    let stderr = child.stderr.take().expect("piped");
    let reader = std::thread::spawn({
        let messages = messages.clone();
        move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                let line = line.trim().to_string();
                if line.is_empty() {
                    continue;
                }
                let mut messages = messages.lock().unwrap_or_else(|e| e.into_inner());
                messages.push(line);
                if messages.len() > 50 {
                    messages.remove(0);
                }
            }
        }
    });

    if ready_rx.recv_timeout(START_TIMEOUT) == Ok(true) {
        return Ok(Tunnel {
            child,
            local_port,
            messages,
        });
    }
    _ = child.kill();
    _ = child.wait();
    _ = reader.join();
    let said = std::mem::take(&mut *messages.lock().unwrap_or_else(|e| e.into_inner()));
    Err(anyhow!(explain(&key.ssh.target, &said)))
}

/// Why ssh could not open the tunnel, and what to do about it.
fn explain(target: &str, said: &[String]) -> String {
    let text = said
        .iter()
        .filter(|l| !l.starts_with("Warning: Permanently added"))
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    if text.contains("Permission denied") {
        format!(
            "ssh {target}: permission denied. Devixar signs in without asking: \
             add the key to your SSH agent (ssh-add), or name it with ssh_key."
        )
    } else if text.contains("Host key verification failed") {
        format!(
            "ssh {target}: the host's key is not known yet. Connect once with \
             `ssh {target}` in a terminal and accept it."
        )
    } else if text.is_empty() {
        format!(
            "ssh {target} did not connect in {} seconds",
            START_TIMEOUT.as_secs()
        )
    } else {
        format!("ssh {target}: {text}")
    }
}

/// The tunnel ends with Devixar, even when Devixar crashes (Linux).
#[cfg(target_os = "linux")]
fn die_with_parent(cmd: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    // SAFETY: prctl is async-signal-safe; nothing else runs between fork
    // and exec.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn die_with_parent(_: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_that_read_as_options_are_refused() {
        let ssh = |target: &str| Ssh {
            target: target.into(),
            port: None,
            key: None,
        };
        assert!(ssh("deploy@shop.example.com").check().is_ok());
        assert!(ssh("ssh://deploy@shop.example.com:2222").check().is_ok());
        assert!(ssh("prod").check().is_ok());
        assert!(ssh("-oProxyCommand=sh").check().is_err());
        assert!(ssh("a b").check().is_err());
        assert!(ssh("").check().is_err());
    }

    /// Opt-in: `DEVIXAR_TEST_SSH=user@host cargo test -- --ignored tunnel`,
    /// for a host you can sign in to without being asked (agent or key;
    /// DEVIXAR_TEST_SSH_PORT and DEVIXAR_TEST_SSH_KEY if needed). The
    /// tunnel goes to the SSH server itself, which greets with its banner.
    #[test]
    #[ignore]
    fn a_tunnel_reaches_what_the_ssh_host_can() {
        use std::io::Read as _;
        let Ok(target) = std::env::var("DEVIXAR_TEST_SSH") else {
            panic!("set DEVIXAR_TEST_SSH=user@host");
        };
        let port = std::env::var("DEVIXAR_TEST_SSH_PORT")
            .ok()
            .and_then(|p| p.parse().ok());
        let ssh = Ssh {
            target,
            port,
            key: std::env::var_os("DEVIXAR_TEST_SSH_KEY").map(PathBuf::from),
        };
        let local = open(&ssh, "127.0.0.1", port.unwrap_or(22)).unwrap();
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", local)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut banner = [0u8; 8];
        stream.read_exact(&mut banner).unwrap();
        assert_eq!(&banner, b"SSH-2.0-");
        // Open still: the same tunnel.
        assert_eq!(open(&ssh, "127.0.0.1", port.unwrap_or(22)).unwrap(), local);
        close_all();
    }

    #[test]
    fn errors_say_what_to_do() {
        let said = ["deploy@x: Permission denied (publickey).".to_string()];
        assert!(explain("x", &said).contains("ssh-add"));
        let said = ["Host key verification failed.".to_string()];
        assert!(explain("x", &said).contains("accept it"));
    }
}
