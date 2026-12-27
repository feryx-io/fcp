//! SNMP managers for tests (`docs/SNMP.md` §4).
//!
//! - [`StandInManager`]: ours, in process. It takes v2c and v3 traps and
//!   informs for the communities and users it is given, answers informs
//!   (and discovery) unless told to stay silent, and records what came.
//! - [`NetSnmp`]: the reference implementation, net-snmp's `snmptrapd`
//!   and `snmptrap`/`snmpinform`, found as `FCP_NETSNMP_DIR` (an unpacked
//!   root with `usr/sbin` and `usr/bin`) or on the PATH. A test without it
//!   is skipped, unless `FCP_SNMP_TESTS=required` (as CI sets it).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fcp_snmp::message::{self, Pdu, PduKind, Received, V3Header, Value, Varbind};
use fcp_snmp::sender::{SNMP_TRAP_OID, USM_UNKNOWN_ENGINE_IDS};
use fcp_snmp::usm::UsmUser;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UdpSocket;
use tokio::sync::Notify;

/// A notification the stand-in took.
#[derive(Debug, Clone)]
pub struct Taken {
    /// `"v2c"` or `"v3"`.
    pub version: &'static str,
    pub kind: PduKind,
    /// The community (v2c) or user (v3).
    pub principal: String,
    /// v3: the authoritative engine's id; empty for v2c.
    pub engine_id: Vec<u8>,
    /// v3: authenticated, encrypted.
    pub authenticated: bool,
    pub encrypted: bool,
    pub pdu: Pdu,
}

impl Taken {
    /// `snmpTrapOID.0`.
    pub fn trap_oid(&self) -> Option<&[u32]> {
        match self.pdu.value(SNMP_TRAP_OID) {
            Some(Value::Oid(oid)) => Some(oid),
            _ => None,
        }
    }

    /// The text of the varbind named `oid`.
    pub fn text(&self, oid: &[u32]) -> Option<&str> {
        self.pdu.value(oid).and_then(Value::as_text)
    }

    /// The text of the FCP-MIB object `name` (`fcpAlarmId`).
    pub fn object(&self, name: &str) -> Option<&str> {
        self.text(&fcp_snmp::catalog::object_oid(name)?)
    }

    /// The number in the FCP-MIB object `name` (`fcpSeverity`,
    /// `fcpDroppedCount`).
    pub fn number(&self, name: &str) -> Option<i64> {
        match self.pdu.value(&fcp_snmp::catalog::object_oid(name)?)? {
            Value::Integer(n) => Some(*n),
            Value::Gauge32(n) | Value::Counter32(n) => Some(i64::from(*n)),
            _ => None,
        }
    }

    /// Whether it is the catalog's trap `name`, or the generic
    /// notification for `name` as an event type.
    pub fn is(&self, name: &str) -> bool {
        match fcp_snmp::catalog::trap(name) {
            Some(trap) => self.trap_oid() == Some(trap.oid().as_slice()),
            None => {
                self.trap_oid() == Some(fcp_snmp::catalog::generic_oid().as_slice())
                    && self.object("fcpEventType") == Some(name)
            }
        }
    }
}

struct State {
    communities: Vec<String>,
    users: Vec<UsmUser>,
    engine_id: Vec<u8>,
    started: Instant,
    taken: Mutex<Vec<Taken>>,
    refused: Mutex<Vec<String>>,
    arrived: Notify,
    silent: AtomicBool,
    unknown_engines: AtomicU32,
}

/// An SNMP manager in the test process.
pub struct StandInManager {
    addr: SocketAddr,
    state: Arc<State>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for StandInManager {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl StandInManager {
    /// A manager on 127.0.0.1 taking these communities and users.
    pub async fn start(communities: &[&str], users: Vec<UsmUser>) -> Self {
        Self::start_on(None, communities, users).await
    }

    /// As [`Self::start`], on every interface and addressed by `host`
    /// when given: for a sender in a container.
    pub async fn start_on(
        host: Option<std::net::IpAddr>,
        communities: &[&str],
        users: Vec<UsmUser>,
    ) -> Self {
        let socket = UdpSocket::bind(if host.is_some() {
            "0.0.0.0:0"
        } else {
            "127.0.0.1:0"
        })
        .await
        .expect("bind the stand-in manager");
        let mut addr = socket.local_addr().expect("its address");
        if let Some(host) = host {
            addr.set_ip(host);
        }
        let state = Arc::new(State {
            communities: communities.iter().map(|c| c.to_string()).collect(),
            users,
            engine_id: fcp_snmp::engine_id_text("stand-in-manager"),
            started: Instant::now(),
            taken: Mutex::new(Vec::new()),
            refused: Mutex::new(Vec::new()),
            arrived: Notify::new(),
            silent: AtomicBool::new(false),
            unknown_engines: AtomicU32::new(0),
        });
        let task = tokio::spawn(serve(socket, Arc::clone(&state)));
        Self { addr, state, task }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// This manager's engine id: an inform's authoritative engine.
    pub fn engine_id(&self) -> &[u8] {
        &self.state.engine_id
    }

    /// Stop answering informs and discovery (traps are still taken).
    pub fn set_silent(&self, silent: bool) {
        self.state.silent.store(silent, Ordering::Relaxed);
    }

    /// Everything taken so far.
    pub fn taken(&self) -> Vec<Taken> {
        self.state.taken.lock().expect("lock").clone()
    }

    /// Why messages were refused, so far.
    pub fn refused(&self) -> Vec<String> {
        self.state.refused.lock().expect("lock").clone()
    }

    /// The first notification taken that `matches`, waiting up to
    /// `within` for it.
    pub async fn expect(
        &self,
        within: Duration,
        matches: impl Fn(&Taken) -> bool,
    ) -> Option<Taken> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let notified = self.state.arrived.notified();
            if let Some(t) = self.taken().into_iter().find(|t| matches(t)) {
                return Some(t);
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return None;
            }
        }
    }
}

async fn serve(socket: UdpSocket, state: Arc<State>) {
    let mut buf = vec![0u8; 65_536];
    // Users' keys by (engine, user), made once.
    let mut keys: HashMap<(Vec<u8>, String), fcp_snmp::usm::LocalizedUser> = HashMap::new();
    loop {
        let Ok((n, from)) = socket.recv_from(&mut buf).await else {
            return;
        };
        let bytes = &buf[..n];
        // Localize every user to the message's engine before decoding.
        if let Ok(3) = message::version_of(bytes) {
            if let Some(engine) = engine_of(bytes) {
                for user in &state.users {
                    keys.entry((engine.clone(), user.name.clone()))
                        .or_insert_with(|| user.localized(&engine));
                }
            }
        }
        let lookup =
            |engine: &[u8], name: &str| keys.get(&(engine.to_vec(), name.to_string())).cloned();
        match message::decode(bytes, &lookup) {
            Ok(Received::V2c { community, pdu }) => {
                let community = String::from_utf8_lossy(&community).to_string();
                if !state.communities.contains(&community) {
                    refuse(&state, format!("community {community:?}"));
                    continue;
                }
                if pdu.kind == PduKind::Inform && !state.silent.load(Ordering::Relaxed) {
                    let mut answer = pdu.clone();
                    answer.kind = PduKind::Response;
                    if let Ok(out) = message::encode_v2c(community.as_bytes(), &answer) {
                        let _ = socket.send_to(&out, from).await;
                    }
                }
                if matches!(pdu.kind, PduKind::Trap | PduKind::Inform) {
                    take(
                        &state,
                        Taken {
                            version: "v2c",
                            kind: pdu.kind,
                            principal: community,
                            engine_id: Vec::new(),
                            authenticated: false,
                            encrypted: false,
                            pdu,
                        },
                    );
                }
            }
            Ok(Received::V3 { header, pdu }) => {
                let silent = state.silent.load(Ordering::Relaxed);
                if header.engine_id.is_empty() {
                    // Discovery: report our engine.
                    if !silent && header.flags & message::FLAG_REPORTABLE != 0 {
                        let count = state.unknown_engines.fetch_add(1, Ordering::Relaxed) + 1;
                        let report = Pdu::new(
                            PduKind::Report,
                            pdu.request_id,
                            vec![Varbind::new(
                                USM_UNKNOWN_ENGINE_IDS,
                                Value::Counter32(count),
                            )],
                        );
                        let out = message::encode_v3(
                            &V3Header {
                                msg_id: header.msg_id,
                                reportable: false,
                                engine_id: &state.engine_id,
                                engine_boots: 1,
                                engine_time: state.started.elapsed().as_secs() as u32,
                                user: None,
                                context_engine_id: &state.engine_id,
                                context_name: b"",
                                salt: 0,
                            },
                            &report,
                        );
                        if let Ok(out) = out {
                            let _ = socket.send_to(&out, from).await;
                        }
                    }
                    continue;
                }
                let user = lookup(&header.engine_id, &header.user_name);
                if pdu.kind == PduKind::Inform && !silent {
                    if let Some(user) = &user {
                        let mut answer = pdu.clone();
                        answer.kind = PduKind::Response;
                        let out = message::encode_v3(
                            &V3Header {
                                msg_id: header.msg_id,
                                reportable: false,
                                engine_id: &state.engine_id,
                                engine_boots: 1,
                                engine_time: state.started.elapsed().as_secs() as u32,
                                user: Some(user),
                                context_engine_id: &header.context_engine_id,
                                context_name: &header.context_name,
                                salt: rand::random(),
                            },
                            &answer,
                        );
                        if let Ok(out) = out {
                            let _ = socket.send_to(&out, from).await;
                        }
                    }
                }
                if matches!(pdu.kind, PduKind::Trap | PduKind::Inform) {
                    take(
                        &state,
                        Taken {
                            version: "v3",
                            kind: pdu.kind,
                            principal: header.user_name.clone(),
                            engine_id: header.engine_id.clone(),
                            authenticated: header.flags & message::FLAG_AUTH != 0,
                            encrypted: header.flags & message::FLAG_PRIV != 0,
                            pdu,
                        },
                    );
                }
            }
            Err(e) => refuse(&state, e.to_string()),
        }
    }
}

/// The authoritative engine id of a v3 message, read without keys.
fn engine_of(bytes: &[u8]) -> Option<Vec<u8>> {
    let message: rasn_snmp::v3::Message = rasn::ber::decode(bytes).ok()?;
    let usm: rasn_snmp::v3::USMSecurityParameters =
        rasn::ber::decode(&message.security_parameters).ok()?;
    Some(usm.authoritative_engine_id.to_vec())
}

fn take(state: &State, taken: Taken) {
    state.taken.lock().expect("lock").push(taken);
    state.arrived.notify_waiters();
}

fn refuse(state: &State, why: String) {
    state.refused.lock().expect("lock").push(why);
}

/// net-snmp's tools, found once.
#[derive(Debug, Clone)]
pub struct NetSnmp {
    sbin: PathBuf,
    bin: PathBuf,
    lib: Option<PathBuf>,
}

impl NetSnmp {
    /// net-snmp, or `None` (skip) when it is absent and not required.
    pub fn find() -> Option<Self> {
        let required = std::env::var("FCP_SNMP_TESTS").is_ok_and(|v| v == "required");
        let found = if let Some(root) = std::env::var_os("FCP_NETSNMP_DIR") {
            let root = PathBuf::from(root);
            let lib = root.join("usr/lib/x86_64-linux-gnu");
            Some(Self {
                sbin: root.join("usr/sbin"),
                bin: root.join("usr/bin"),
                lib: lib.exists().then_some(lib),
            })
        } else {
            std::env::var_os("PATH")
                .and_then(|paths| {
                    let dirs: Vec<PathBuf> = std::env::split_paths(&paths).collect();
                    let trapd = dirs.iter().find(|d| d.join("snmptrapd").exists())?;
                    let trap = dirs.iter().find(|d| d.join("snmptrap").exists())?;
                    Some(Self {
                        sbin: trapd.clone(),
                        bin: trap.clone(),
                        lib: None,
                    })
                })
                .or_else(|| {
                    let sbin = PathBuf::from("/usr/sbin");
                    let bin = PathBuf::from("/usr/bin");
                    (sbin.join("snmptrapd").exists() && bin.join("snmptrap").exists()).then_some(
                        Self {
                            sbin,
                            bin,
                            lib: None,
                        },
                    )
                })
        };
        match found {
            Some(n) if n.sbin.join("snmptrapd").exists() && n.bin.join("snmptrap").exists() => {
                Some(n)
            }
            _ => {
                assert!(
                    !required,
                    "FCP_SNMP_TESTS=required but net-snmp is not installed \
                     (FCP_NETSNMP_DIR, or snmptrapd and snmptrap on the PATH)"
                );
                eprintln!("net-snmp not found (FCP_NETSNMP_DIR or the PATH); skipping");
                None
            }
        }
    }

    fn command(&self, program: &Path, home: &Path) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(program);
        if let Some(lib) = &self.lib {
            command.env("LD_LIBRARY_PATH", lib);
        }
        command
            .env("SNMP_PERSISTENT_DIR", home.join("persist"))
            .env("SNMPCONFPATH", home)
            .env("HOME", home)
            .env("MIBS", "")
            .env("MIBDIRS", home)
            .kill_on_drop(true);
        command
    }

    /// Run one of net-snmp's tools (`snmpwalk`, `snmpbulkwalk`, `snmpget`)
    /// with `args`: whether it succeeded, and what it printed.
    pub async fn run(&self, tool: &str, args: &[&str]) -> (bool, String) {
        let home = tempfile::tempdir().expect("a directory");
        std::fs::create_dir_all(home.path().join("persist")).expect("persist directory");
        let out = self
            .command(&self.bin.join(tool), home.path())
            .args(args)
            .output()
            .await
            .unwrap_or_else(|e| panic!("run {tool}: {e}"));
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    /// Start `snmptrapd` on a free UDP port of 127.0.0.1 with `config`
    /// (an `snmptrapd.conf`'s lines), logging every notification it takes
    /// by number.
    pub async fn trapd(&self, config: &str) -> Trapd {
        self.trapd_with_mibs(config, &[], &[]).await
    }

    /// The same, loading `mibs` (module names) from `dirs`, so what it
    /// logs is named as the MIBs name it.
    pub async fn trapd_with_mibs(&self, config: &str, mibs: &[&str], dirs: &[PathBuf]) -> Trapd {
        let home = tempfile::tempdir().expect("snmptrapd's directory");
        std::fs::create_dir_all(home.path().join("persist")).expect("persist directory");
        let conf = home.path().join("snmptrapd.conf");
        std::fs::write(
            &conf,
            format!("{config}\ndoNotRetainNotificationLogs yes\n"),
        )
        .expect("write snmptrapd.conf");
        let port = {
            let probe = std::net::UdpSocket::bind("127.0.0.1:0").expect("a free port");
            probe.local_addr().expect("its address").port()
        };
        let mut command = self.command(&self.sbin.join("snmptrapd"), home.path());
        if mibs.is_empty() {
            command.arg("-On");
        } else {
            let dirs: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
            command
                .env("MIBDIRS", dirs.join(":"))
                .env("MIBS", mibs.join(":"));
        }
        let mut child = command
            .args(["-f", "-Lo", "-n", "-C", "-c"])
            .arg(&conf)
            .arg(format!("udp:127.0.0.1:{port}"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start snmptrapd");
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let arrived = Arc::new(Notify::new());
        for stream in [
            Box::new(child.stdout.take().expect("stdout"))
                as Box<dyn tokio::io::AsyncRead + Unpin + Send>,
            Box::new(child.stderr.take().expect("stderr")),
        ] {
            let lines = Arc::clone(&lines);
            let arrived = Arc::clone(&arrived);
            tokio::spawn(async move {
                let mut reader = BufReader::new(stream).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    lines.lock().expect("lock").push(line);
                    arrived.notify_waiters();
                }
            });
        }
        let trapd = Trapd {
            addr: SocketAddr::from(([127, 0, 0, 1], port)),
            lines,
            arrived,
            _child: child,
            _home: home,
        };
        assert!(
            trapd
                .wait_for(Duration::from_secs(10), |l| l.contains("NET-SNMP version"))
                .await,
            "snmptrapd did not start: {:?}",
            trapd.output()
        );
        trapd
    }

    /// Run `snmptrap` (or `snmpinform` when `inform`) with `args`, and
    /// whether it succeeded, with what it printed.
    pub async fn send(&self, inform: bool, args: &[String]) -> (bool, String) {
        let home = tempfile::tempdir().expect("a directory");
        std::fs::create_dir_all(home.path().join("persist")).expect("persist directory");
        let program = self
            .bin
            .join(if inform { "snmpinform" } else { "snmptrap" });
        let program = if program.exists() {
            program
        } else {
            self.bin.join("snmptrap")
        };
        let mut command = self.command(&program, home.path());
        if inform && !program.ends_with("snmpinform") {
            command.arg("-Ci");
        }
        let out = command.args(args).output().await.expect("run snmptrap");
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }
}

/// A running `snmptrapd`.
pub struct Trapd {
    pub addr: SocketAddr,
    lines: Arc<Mutex<Vec<String>>>,
    arrived: Arc<Notify>,
    _child: tokio::process::Child,
    _home: tempfile::TempDir,
}

impl Trapd {
    /// Everything it has printed.
    pub fn output(&self) -> String {
        self.lines.lock().expect("lock").join("\n")
    }

    /// Whether it prints a line that `matches` within `within`.
    pub async fn wait_for(&self, within: Duration, matches: impl Fn(&str) -> bool) -> bool {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let notified = self.arrived.notified();
            if self.lines.lock().expect("lock").iter().any(|l| matches(l)) {
                return true;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return false;
            }
        }
    }
}

/// The IETF's base MIB modules (SNMPv2-SMI, SNMPv2-TC, SNMPv2-CONF,
/// SNMP-FRAMEWORK-MIB), which Debian and Ubuntu leave out of libsmi and
/// net-snmp: the directory `FCP_MIB_DIR` names, else the copies kept in
/// this crate's `mibs/` (net-snmp's v5.9.4 source, `mibs/README.md`).
/// `None` (skip) only if neither holds them, and never under
/// `FCP_SNMP_TESTS=required`.
pub fn base_mibs() -> Option<PathBuf> {
    let required = std::env::var("FCP_SNMP_TESTS").is_ok_and(|v| v == "required");
    let dir = std::env::var_os("FCP_MIB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("mibs"));
    if dir.join("SNMPv2-SMI.txt").exists() {
        return Some(dir);
    }
    assert!(
        !required,
        "FCP_SNMP_TESTS=required but {} holds no SNMPv2-SMI.txt",
        dir.display()
    );
    eprintln!("no base MIBs in {}; skipping", dir.display());
    None
}

/// libsmi's `smilint`, found as `FCP_LIBSMI_DIR` (an unpacked root) or on
/// the PATH; `None` (skip) unless `FCP_SNMP_TESTS=required`.
#[derive(Debug, Clone)]
pub struct Smilint {
    program: PathBuf,
    lib: Option<PathBuf>,
}

impl Smilint {
    pub fn find() -> Option<Self> {
        let required = std::env::var("FCP_SNMP_TESTS").is_ok_and(|v| v == "required");
        let found = if let Some(root) = std::env::var_os("FCP_LIBSMI_DIR") {
            let root = PathBuf::from(root);
            let lib = root.join("usr/lib/x86_64-linux-gnu");
            Some(Self {
                program: root.join("usr/bin/smilint"),
                lib: lib.exists().then_some(lib),
            })
        } else {
            std::env::var_os("PATH").and_then(|paths| {
                std::env::split_paths(&paths)
                    .map(|d| d.join("smilint"))
                    .find(|p| p.exists())
                    .map(|program| Self { program, lib: None })
            })
        };
        match found {
            Some(s) if s.program.exists() => Some(s),
            _ => {
                assert!(
                    !required,
                    "FCP_SNMP_TESTS=required but smilint is not installed (smitools)"
                );
                eprintln!("smilint not found; skipping");
                None
            }
        }
    }

    /// What `smilint -l 6` says of `file`, finding imports in `dirs`:
    /// empty when the module is clean.
    pub fn lint(&self, file: &Path, dirs: &[PathBuf]) -> String {
        let mut command = std::process::Command::new(&self.program);
        if let Some(lib) = &self.lib {
            command.env("LD_LIBRARY_PATH", lib);
        }
        let dirs: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
        let out = command
            .env("SMIPATH", dirs.join(":"))
            .args(["-c", "/dev/null", "-l", "6", "-s"])
            .arg(file)
            .output()
            .expect("run smilint");
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }
}
