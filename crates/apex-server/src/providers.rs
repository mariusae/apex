//! Attaching to a session on another machine (§6, §7) through a
//! *provider*: a command that runs a shell command line on a destination
//! with stdin and stdout connected, exactly as `ssh HOST COMMAND` does.
//! `ssh` is the built-in provider; any other is an executable named
//! `apex-remote-<provider>` on the PATH, called as
//!
//! ```text
//! apex-remote-<provider> DESTINATION COMMAND
//! ```
//!
//! where COMMAND is one argument, a shell command line for the
//! destination (it uses `&&`, redirections and the destination's
//! `$HOME`). A provider over an argv-style tool wraps it: `apex-remote-sprite`
//! is `exec sprite exec -s "$1" -- sh -c "$2"`. There is no other
//! configuration: the provider script is it.
//!
//! A destination is written `provider:name`, or just `name` for ssh
//! (`user@host`). The destination needs nothing but the provider's
//! access: we carry an `apex` for its OS and architecture, put it in
//! `~/.apex/bin` there (or update it when ours differs), let it start
//! the daemon, and bridge frames through `apex attach -stdio`.
//!
//! `APEX_PROVIDER_<NAME>` (and `APEX_SSH` for ssh) name the program to
//! use instead; tests point them at a script that runs the commands
//! locally.
//!
//! The built-in `ssh`, and only it, is run with options of ours
//! (`ssh_options`): it gives up on a host that does not answer, notices
//! a connection gone quiet, and shares one connection to a host among
//! everything apex runs there. A provider of the user's -- a script, or
//! a program named by the variables above, `APEX_SSH=ssh` too -- is
//! called exactly as written.

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Where the host keeps our command.
pub const REMOTE_BIN: &str = "$HOME/.apex/bin/apex";

/// A destination: which provider reaches it, and its name there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dest {
    pub provider: String,
    pub name: String,
}

impl Dest {
    /// `provider:name`, or `name` for ssh (`user@host`).
    pub fn parse(spec: &str) -> Dest {
        match spec.split_once(':') {
            Some((p, n)) if !p.is_empty() && !n.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') => {
                Dest { provider: p.to_string(), name: n.to_string() }
            }
            _ => Dest { provider: "ssh".into(), name: spec.to_string() },
        }
    }

    /// The spec as the user writes it: ssh destinations are bare.
    pub fn spec(&self) -> String {
        if self.provider == "ssh" {
            self.name.clone()
        } else {
            format!("{}:{}", self.provider, self.name)
        }
    }

    /// The program for this provider: `APEX_PROVIDER_<NAME>` if set
    /// (`APEX_SSH` for ssh), else `apex-remote-<provider>` on the PATH, else
    /// `ssh` itself for ssh.
    pub fn program(&self) -> io::Result<String> {
        self.resolve().map(|(p, _)| p)
    }

    /// The program, and whether it is the built-in ssh: the one apex
    /// chose, and so the only one it gives options to.
    fn resolve(&self) -> io::Result<(String, bool)> {
        let var = format!("APEX_PROVIDER_{}", self.provider.to_ascii_uppercase().replace('-', "_"));
        if let Ok(p) = std::env::var(&var) {
            return Ok((p, false));
        }
        if self.provider == "ssh" {
            if let Ok(p) = std::env::var("APEX_SSH") {
                return Ok((p, false));
            }
        }
        let name = format!("apex-remote-{}", self.provider);
        if let Some(p) = on_path(&name) {
            return Ok((p.to_string_lossy().to_string(), false));
        }
        if self.provider == "ssh" {
            return Ok(("ssh".into(), true));
        }
        Err(io::Error::new(io::ErrorKind::NotFound, format!("no {name} command on the PATH for provider {}", self.provider)))
    }

    /// What is run to reach the destination, before the destination's
    /// name and the command: the program, and for the built-in ssh the
    /// options apex gives it (`ssh_options`). A provider of the user's
    /// is the program alone.
    pub fn argv(&self) -> io::Result<Vec<String>> {
        let (program, built_in) = self.resolve()?;
        let mut argv = vec![program];
        if built_in {
            argv.extend(ssh_options(control_dir().as_deref()));
        }
        Ok(argv)
    }
}

/// How long ssh waits for a host to answer before giving up on it.
pub const SSH_CONNECT_SECS: u32 = 10;
/// How often ssh asks a quiet connection whether it is still there, and
/// how many askings may go unanswered: a connection dead without saying
/// so (a laptop that slept, a network that changed) ends in the product
/// of the two, and the link over it with it.
pub const SSH_ALIVE_SECS: u32 = 5;
pub const SSH_ALIVE_COUNT: u32 = 3;
/// How long a shared connection to a host outlives its last user: long
/// enough that one try after another, and a host's listing after an
/// attach, ride the same one; short enough that apex leaves nothing
/// behind for long.
pub const SSH_PERSIST_SECS: u32 = 60;

/// The options the built-in ssh is run with. A host that does not
/// answer is given up on (`ConnectTimeout`), not waited for until TCP
/// gives up; a connection gone quiet is noticed (`ServerAlive…`), so a
/// link over one that died without saying so ends rather than standing
/// frozen; and with somewhere to keep its socket (`control`), one
/// connection to a host is shared by everything apex runs there
/// (`ControlMaster`): the probes before an attach, the bridge, a host's
/// listing -- one handshake and one authentication, not one each. Given
/// on the command line, they come before the user's ssh configuration,
/// which still says everything else (the key, the port, a jump host).
pub fn ssh_options(control: Option<&std::path::Path>) -> Vec<String> {
    let mut o = vec![format!("ConnectTimeout={SSH_CONNECT_SECS}"), format!("ServerAliveInterval={SSH_ALIVE_SECS}"), format!("ServerAliveCountMax={SSH_ALIVE_COUNT}")];
    if let Some(dir) = control {
        // %C: a hash of the local host, the remote host, the port and the
        // user -- a connection's name, of a fixed length
        o.extend(["ControlMaster=auto".to_string(), format!("ControlPath={}/%C", dir.display()), format!("ControlPersist={SSH_PERSIST_SECS}")]);
    }
    o.into_iter().flat_map(|o| ["-o".to_string(), o]).collect()
}

/// The longest directory a control socket's path can begin with: a Unix
/// socket's path holds 104 bytes on macOS (with its NUL), and ssh puts
/// after the directory a slash, `%C`'s forty characters, and while it
/// makes the socket a suffix of seventeen more.
const CONTROL_DIR_MAX: usize = 103 - 1 - 40 - 17;

/// Where the shared connections' sockets go: the first of `candidates`
/// short enough for a socket's path to fit under it.
fn control_dir_of(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|d| d.as_os_str().len() <= CONTROL_DIR_MAX).cloned()
}

/// The directory apex keeps its ssh connections' sockets in, made if it
/// must be, the user's alone: `ssh` in apex's runtime directory (where
/// this machine's daemon has its socket) when that is short enough,
/// which macOS's per-user temporary directory rarely is; else `~/.apex/ssh`;
/// else one under /tmp. None when none can be made: ssh is then run
/// without sharing.
pub fn control_dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let mut candidates = Vec::new();
    if let Some(d) = crate::daemon::default_socket().parent() {
        candidates.push(d.join("ssh"));
    }
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        candidates.push(PathBuf::from(home).join(".apex/ssh"));
    }
    // SAFETY: a plain libc query.
    let uid = unsafe { libc::getuid() };
    candidates.push(PathBuf::from(format!("/tmp/apex-ssh-{uid}")));
    let dir = control_dir_of(&candidates)?;
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    // ours, and nobody else's to look in: ssh refuses a socket in a
    // directory others can write, and so should we
    let m = std::fs::metadata(&dir).ok()?;
    if !m.is_dir() || m.uid() != uid {
        return None;
    }
    if m.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).ok()?;
    }
    Some(dir)
}

/// The providers a session can be reached through: `local` (this
/// machine's daemon), `ssh` (built in), and every `apex-remote-NAME` on
/// the PATH, as NAME.
pub fn available() -> Vec<String> {
    let mut out = vec!["local".to_string(), "ssh".to_string()];
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if let Some(p) = name.strip_prefix("apex-remote-") {
                    if !p.is_empty() && e.path().is_file() && !out.iter().any(|x| x == p) {
                        out.push(p.to_string());
                    }
                }
            }
        }
    }
    out
}

fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}

/// How long a command on a destination may take before it is given up
/// on (`run`): none of those apex runs this way does anything long. An
/// install, which carries a binary, has longer (`INSTALL`).
pub const RUN: std::time::Duration = std::time::Duration::from_secs(60);
const INSTALL: std::time::Duration = std::time::Duration::from_secs(600);

/// Run `cmd` (a shell command line) on the destination `spec`, with
/// `stdin` fed to it. Returns stdout; a failure carries stderr. Given up
/// on after `RUN`.
pub fn run(spec: &str, cmd: &str, stdin: Option<&[u8]>) -> io::Result<String> {
    run_within(spec, cmd, stdin, RUN)
}

/// `run`, given up on (and the provider ended) after `limit`: a
/// provider that hangs must not hold the thread that asked for ever.
/// The built-in ssh gives up on a silent host by itself, sooner
/// (`ssh_options`); this is for whatever else hangs.
pub fn run_within(spec: &str, cmd: &str, stdin: Option<&[u8]>, limit: std::time::Duration) -> io::Result<String> {
    let dest = Dest::parse(spec);
    let host = dest.name.as_str();
    let argv = dest.argv()?;
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .arg(host)
        .arg(cmd)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // what it says is read by threads, so that waiting for it is only
    // waiting for it: something it started and left behind, holding its
    // output open (a shared ssh connection's keeper, a script's child),
    // holds nothing of ours
    type Heard = std::sync::Arc<std::sync::Mutex<(Vec<u8>, bool)>>;
    fn reading(from: Option<impl Read + Send + 'static>) -> Heard {
        let heard = Heard::default();
        let h = heard.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            if let Some(mut from) = from {
                loop {
                    match from.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => h.lock().unwrap().0.extend_from_slice(&buf[..n]),
                    }
                }
            }
            h.lock().unwrap().1 = true;
        });
        heard
    }
    // all of it: its end, or -- held open by something left behind --
    // what there is once nothing more has come for a moment
    fn all(heard: &Heard) -> Vec<u8> {
        let mut quiet = 0;
        let mut had = 0;
        loop {
            let g = heard.lock().unwrap();
            if g.1 || quiet >= 20 {
                return g.0.clone();
            }
            quiet = if g.0.len() == had { quiet + 1 } else { 0 };
            had = g.0.len();
            drop(g);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let (out, err) = (reading(child.stdout.take()), reading(child.stderr.take()));
    let deadline = std::time::Instant::now() + limit;
    // fed from a thread too: a provider that stops reading must not hold us
    if let (Some(bytes), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let bytes = bytes.to_vec();
        std::thread::spawn(move || {
            let _ = pipe.write_all(&bytes);
        });
    }
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(io::ErrorKind::TimedOut, format!("{host}: no answer within {} s", limit.as_secs())));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let (out, err) = (all(&out), all(&err));
    if !status.success() {
        let err = String::from_utf8_lossy(&err).trim().to_string();
        return Err(io::Error::other(if err.is_empty() { format!("{host}: {cmd}: {status}") } else { format!("{host}: {err}") }));
    }
    Ok(String::from_utf8_lossy(&out).to_string())
}

/// The destination's OS and architecture as we name binaries:
/// `linux-amd64`, `linux-arm64`, `darwin-arm64`, ...
pub fn remote_target(host: &str) -> io::Result<String> {
    let uname = run(host, "uname -sm", None)?;
    let mut parts = uname.split_whitespace();
    let os = match parts.next().unwrap_or("") {
        "Linux" => "linux",
        "Darwin" => "darwin",
        other => return Err(io::Error::other(format!("{host}: unsupported OS {other:?}"))),
    };
    let arch = match parts.next().unwrap_or("") {
        "x86_64" | "amd64" => "amd64",
        "aarch64" | "arm64" => "arm64",
        other => return Err(io::Error::other(format!("{host}: unsupported architecture {other:?}"))),
    };
    Ok(format!("{os}-{arch}"))
}

/// This machine, named the same way.
pub fn local_target() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        o => o,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        a => a,
    };
    format!("{os}-{arch}")
}

/// What we carry for other machines: our command, and rc to run
/// commands with.
pub const CARRIED: [&str; 2] = ["apex", "rc"];

/// Our `apex` for `target` (see [`bundled`]).
pub fn bundled_binary(target: &str) -> Option<PathBuf> {
    bundled(target, "apex")
}

/// Our `name` (`apex` or `rc`) for `target`: in the app bundle under
/// `Resources/remote/`, beside a dev binary under `remote/`, in a
/// cross-build's target directory, or — for this machine's own kind —
/// beside us.
pub fn bundled(target: &str, name: &str) -> Option<PathBuf> {
    let exe = crate::self_exe()?;
    let dir = exe.parent()?.to_path_buf();
    let mut candidates = Vec::new();
    if let Ok(d) = std::env::var("APEX_REMOTE_BINARIES") {
        candidates.push(PathBuf::from(d).join(target).join(name));
    }
    candidates.push(dir.join("../Resources/remote").join(target).join(name));
    candidates.push(dir.join("remote").join(target).join(name));
    let triple = match target {
        "linux-amd64" => Some("x86_64-unknown-linux-musl"),
        "linux-arm64" => Some("aarch64-unknown-linux-musl"),
        _ => None,
    };
    // a dev tree: target/<triple>/release/apex and target/rc-<target>/bin/rc
    // beside target/release
    if let Some(t) = dir.parent() {
        if let Some(triple) = triple {
            candidates.push(t.join(triple).join("release").join(name));
        }
        candidates.push(t.join(format!("rc-{target}")).join("bin").join(name));
        if target == local_target() {
            candidates.push(t.join("rc-host").join("bin").join(name));
        }
    }
    if target == local_target() {
        candidates.push(dir.join(name));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn sha256_of(path: &std::path::Path) -> io::Result<String> {
    let out = Command::new("shasum").arg("-a").arg("256").arg(path).output()?;
    if !out.status.success() {
        return Err(io::Error::other("shasum failed"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap_or("").to_string())
}

/// Make sure the destination has our `apex` and `rc`, current with
/// ours, in `~/.apex/bin`. Returns apex's path there, and whether
/// anything was (re)installed. A missing `rc` for the target is not an
/// error: commands there run with `sh` then.
pub fn deploy(host: &str) -> io::Result<(String, bool)> {
    let target = remote_target(host)?;
    let mut installed = false;
    for name in CARRIED {
        let Some(bin) = bundled(&target, name) else {
            if name == "apex" {
                return Err(io::Error::other(format!("no apex for {target} in this build")));
            }
            continue;
        };
        let there = format!("$HOME/.apex/bin/{name}");
        let want = sha256_of(&bin)?;
        let have = run(host, &format!("(sha256sum {there} 2>/dev/null || shasum -a 256 {there} 2>/dev/null) | cut -c1-64"), None)
            .unwrap_or_default()
            .trim()
            .to_string();
        if have == want {
            continue;
        }
        let mut bytes = Vec::new();
        std::fs::File::open(&bin)?.read_to_end(&mut bytes)?;
        // written beside, then moved: a daemon still running the old one keeps it
        let install = format!("mkdir -p $HOME/.apex/bin && cat > {there}.new && chmod +x {there}.new && mv {there}.new {there}");
        run_within(host, &install, Some(&bytes), INSTALL)?;
        installed = true;
    }
    Ok((REMOTE_BIN.to_string(), installed))
}

/// What this run of the program knows of a destination's install.
#[derive(Clone, Debug, PartialEq)]
enum Contact {
    /// Our apex was seen to be there, current: nothing to do again.
    Deployed,
    /// The last try failed, when and how: tabs that come for the same
    /// host a moment later are told the same, not made to wait in turn.
    Failed(std::time::Instant, io::ErrorKind, String),
}

/// How long a failed deploy answers for the tries right behind it.
const FAILED_FOR: std::time::Duration = std::time::Duration::from_secs(3);

/// Whether a destination is to be deployed to now: yes when nothing is
/// known of it (the first contact in this run, or after `redeploy`); no
/// when it was deployed to; and a failure a moment old is the answer
/// again, as it was.
fn deploy_needed(known: Option<&Contact>, now: std::time::Instant) -> Result<bool, io::Error> {
    match known {
        None => Ok(true),
        Some(Contact::Deployed) => Ok(false),
        Some(Contact::Failed(at, kind, why)) if now.saturating_duration_since(*at) < FAILED_FOR => Err(io::Error::new(*kind, why.clone())),
        Some(Contact::Failed(..)) => Ok(true),
    }
}

type Contacts = std::collections::HashMap<String, std::sync::Arc<std::sync::Mutex<Option<Contact>>>>;
static CONTACTS: std::sync::Mutex<Option<Contacts>> = std::sync::Mutex::new(None);

fn contact(host: &str) -> std::sync::Arc<std::sync::Mutex<Option<Contact>>> {
    CONTACTS.lock().unwrap().get_or_insert_with(Default::default).entry(host.to_string()).or_default().clone()
}

/// `deploy`, once: on the first contact with a destination in this run
/// of the program, and not again until `redeploy` says the install there
/// is in doubt. For a client that attaches again and again (every tab of
/// a host at launch, every try after a link drops): the three commands a
/// deploy runs on the destination are run once, not before each attach.
/// Tabs coming for one host together wait for the one deploy.
pub fn deploy_once(host: &str) -> io::Result<()> {
    let slot = contact(host);
    let mut known = slot.lock().unwrap();
    if !deploy_needed(known.as_ref(), std::time::Instant::now())? {
        return Ok(());
    }
    match deploy(host) {
        Ok(_) => {
            *known = Some(Contact::Deployed);
            Ok(())
        }
        Err(e) => {
            *known = Some(Contact::Failed(std::time::Instant::now(), e.kind(), e.to_string()));
            Err(e)
        }
    }
}

/// The install on a destination is in doubt: the next `deploy_once`
/// looks again.
pub fn redeploy(host: &str) {
    *contact(host).lock().unwrap() = None;
}

/// Whether an attach's failure puts the install in doubt: a daemon of
/// another protocol (the apex there is not ours, or ours has changed
/// under a daemon still running the old one), or a bridge that could not
/// run our command at all (it was removed). Anything else -- a host not
/// reached, a session gone -- says nothing of it, and is tried again
/// without deploying.
pub fn doubts_install(e: &io::Error) -> bool {
    let why = e.to_string();
    e.kind() == io::ErrorKind::Unsupported || why.contains("No such file") || why.contains("not found") || why.contains("Permission denied") && why.contains(".apex/bin")
}

/// The command whose stdin and stdout carry the frames: `apex attach
/// -stdio` on the destination, which starts the daemon there if it
/// must. Run it through a local shell.
pub fn attach_command(spec: &str, session: &str) -> io::Result<String> {
    let dest = Dest::parse(spec);
    // the remote command is one single-quoted word so `$HOME` is the
    // destination's, not ours
    let session: String = session.chars().filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).collect();
    Ok(attach_command_with(&dest.argv()?, &dest.name, &session))
}

/// `attach_command`, of what reaches the destination (`Dest::argv`), its
/// name, and the session's name already made safe.
fn attach_command_with(argv: &[String], name: &str, session: &str) -> String {
    let argv: Vec<String> = argv.iter().map(|a| shell_quote(a)).collect();
    format!("{} {} '{REMOTE_BIN} -session={session} attach -stdio'", argv.join(" "), shell_quote(name))
}

/// The sessions on the destination's daemon (started if it is not running).
pub fn list_sessions(host: &str) -> io::Result<Vec<crate::proto::SessionInfo>> {
    let out = run_within(host, &format!("{REMOTE_BIN} -ensure-server ls"), None, std::time::Duration::from_secs(30))?;
    Ok(out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            // `label<TAB>id`; an older apex printed the label alone
            let (label, id) = l.split_once('\t').unwrap_or((l, ""));
            crate::proto::SessionInfo { id: id.to_string(), label: label.to_string() }
        })
        .collect())
}

/// `destination/session` from a name the user typed (`provider:name` or
/// `user@host` before the slash); `None` without a slash.
pub fn split_spec(spec: &str) -> Option<(&str, &str)> {
    let (dest, session) = spec.split_once('/')?;
    if dest.is_empty() {
        return None;
    }
    Some((dest, if session.is_empty() { DEFAULT_SESSION } else { session }))
}

/// A daemon's first session.
pub const DEFAULT_SESSION: &str = "default";

/// A session's label: a lowercase letter first, then lowercase letters,
/// digits and `-`, not ending with a `-`. What people type and read;
/// the identity is a UUID beside it (and, starting with a letter, a
/// label is never mistaken for a prefix of one).
pub fn valid_label(s: &str) -> Result<(), String> {
    if s.is_empty() {
        return Err("a session label is needed".into());
    }
    let first_ok = s.chars().next().is_some_and(|c| c.is_ascii_lowercase());
    if !first_ok || !s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') || s.ends_with('-') {
        return Err(format!("{s:?}: a session label starts with a letter, then lowercase letters, digits and -"));
    }
    Ok(())
}

/// A session anywhere, as a URL: `local:///name` (this machine's daemon,
/// the pseudo-provider that takes no argument), `ssh://user@host/name`,
/// `sprite://box/name`. The scheme is the provider, the authority its
/// argument, the path the session.
#[derive(Clone, Debug)]
pub struct SessionUrl {
    pub provider: String,
    pub arg: String,
    /// The label, for people; what a hand types.
    pub session: String,
    /// The identity, once known (attached, or listed): what the session
    /// is known by, whatever its label becomes. Written as `#id` after
    /// the URL.
    pub id: Option<String>,
}

/// Two URLs name the same session when they name the same host and
/// the same identity — or, while either identity is unknown, the same
/// label.
impl PartialEq for SessionUrl {
    fn eq(&self, o: &SessionUrl) -> bool {
        if self.provider != o.provider || self.arg != o.arg {
            return false;
        }
        match (&self.id, &o.id) {
            (Some(a), Some(b)) => a == b,
            _ => self.session == o.session,
        }
    }
}

impl Eq for SessionUrl {}

impl std::hash::Hash for SessionUrl {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.provider.hash(h);
        self.arg.hash(h);
    }
}

impl SessionUrl {
    pub fn local(session: &str) -> SessionUrl {
        SessionUrl { provider: "local".into(), arg: String::new(), session: session.to_string(), id: None }
    }

    /// The URL with its identity known.
    pub fn with_id(mut self, id: &str) -> SessionUrl {
        self.id = if id.is_empty() { None } else { Some(id.to_string()) };
        self
    }

    /// What names the session to its daemon: the identity when known,
    /// else the label.
    pub fn session_ref(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.session)
    }

    /// A URL, or what older files and hands write: a bare name is a local
    /// session, `dest/name` a destination through its provider; `#id`
    /// after any of them is the identity.
    pub fn parse(s: &str) -> Option<SessionUrl> {
        let s = s.trim();
        let (s, id) = match s.rsplit_once('#') {
            Some((u, id)) if !id.is_empty() => (u, Some(id.to_string())),
            _ => (s, None),
        };
        if s.is_empty() {
            return None;
        }
        Some(SessionUrl::parse_bare(s)?.with_id(id.as_deref().unwrap_or("")))
    }

    fn parse_bare(s: &str) -> Option<SessionUrl> {
        if let Some((scheme, rest)) = s.split_once("://") {
            if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return None;
            }
            let (arg, session) = rest.split_once('/').unwrap_or((rest, ""));
            let session = if session.is_empty() { DEFAULT_SESSION } else { session };
            if scheme != "local" && arg.is_empty() {
                return None;
            }
            if session.contains('/') {
                return None;
            }
            return Some(SessionUrl { provider: scheme.to_string(), arg: if scheme == "local" { String::new() } else { arg.to_string() }, session: session.to_string(), id: None });
        }
        match split_spec(s) {
            Some((dest, session)) => {
                let d = Dest::parse(dest);
                Some(SessionUrl { provider: d.provider, arg: d.name, session: session.to_string(), id: None })
            }
            // a bare destination (`user@host`, `sprite:box`) is its default
            // session; anything else is a local session's name
            None if s.contains('@') || s.contains(':') => {
                let d = Dest::parse(s);
                Some(SessionUrl { provider: d.provider, arg: d.name, session: DEFAULT_SESSION.to_string(), id: None })
            }
            None => Some(SessionUrl::local(s)),
        }
    }

    pub fn is_local(&self) -> bool {
        self.provider == "local"
    }

    /// How a session is spoken of: its label, with the host in
    /// parentheses; the default session is just its host. `notes
    /// (blah.host.com)`, `blah.host.com`, `notes`, `local`.
    pub fn describe(&self) -> String {
        let host = if self.is_local() { "local".to_string() } else { self.arg.clone() };
        if self.session == DEFAULT_SESSION {
            host
        } else if self.is_local() {
            self.session.clone()
        } else {
            format!("{} ({host})", self.session)
        }
    }

    /// The destination for `providers.rs`'s functions (`None` for local).
    pub fn dest(&self) -> Option<String> {
        if self.is_local() {
            None
        } else {
            Some(Dest { provider: self.provider.clone(), name: self.arg.clone() }.spec())
        }
    }

    /// The same session under a new label.
    pub fn with_session(&self, session: &str) -> SessionUrl {
        SessionUrl { session: session.to_string(), ..self.clone() }
    }
}

impl std::fmt::Display for SessionUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}://{}/{}", self.provider, self.arg, self.session)?;
        if let Some(id) = &self.id {
            write!(f, "#{id}")?;
        }
        Ok(())
    }
}

fn shell_quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.@:/".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod reach_tests {
    use super::*;

    #[test]
    fn the_built_in_ssh_gives_up_notices_and_shares() {
        let o = ssh_options(Some(std::path::Path::new("/Users/me/.apex/ssh")));
        assert_eq!(
            o,
            ["-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3", "-o", "ControlMaster=auto", "-o", "ControlPath=/Users/me/.apex/ssh/%C", "-o", "ControlPersist=60"]
        );
        // nowhere to keep a socket: not shared, and still not waited on for ever
        assert_eq!(ssh_options(None), ["-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3"]);
    }

    #[test]
    fn a_control_socket_goes_where_its_path_fits() {
        // macOS's per-user temporary directory is too long for a socket
        // forty characters and a suffix under it; the home is not
        let tmp = PathBuf::from("/var/folders/3x/0k2m9w1d5qg8r7b6c4n3v2z00000gn/T/apex-me/ssh");
        let home = PathBuf::from("/Users/me/.apex/ssh");
        assert_eq!(control_dir_of(&[tmp.clone(), home.clone()]), Some(home.clone()));
        assert_eq!(control_dir_of(&[PathBuf::from("/tmp/apex-me/ssh"), home]), Some(PathBuf::from("/tmp/apex-me/ssh")));
        assert_eq!(control_dir_of(&[tmp]), None);
    }

    #[test]
    fn a_users_own_provider_is_called_as_written() {
        // a provider named by its variable: the program alone, whatever
        // it is -- ssh itself too, when the user says so
        std::env::set_var("APEX_PROVIDER_REACHTEST", "/opt/bin/reach");
        assert_eq!(Dest::parse("reachtest:box").argv().unwrap(), ["/opt/bin/reach"]);
        std::env::remove_var("APEX_PROVIDER_REACHTEST");
        assert_eq!(attach_command_with(&["/opt/bin/reach".to_string()], "box", "notes"), "/opt/bin/reach box '$HOME/.apex/bin/apex -session=notes attach -stdio'");
        // the built-in one's options are words of the command, quoted
        // where a shell would read them otherwise
        let ssh: Vec<String> = std::iter::once("ssh".to_string()).chain(ssh_options(Some(std::path::Path::new("/Users/me/.apex/ssh")))).collect();
        let cmd = attach_command_with(&ssh, "me@box", "notes");
        assert!(cmd.starts_with("ssh -o 'ConnectTimeout=10' ") && cmd.contains(" -o 'ControlPath=/Users/me/.apex/ssh/%C' ") && cmd.ends_with(" me@box '$HOME/.apex/bin/apex -session=notes attach -stdio'"), "{cmd}");
    }

    #[test]
    fn a_host_is_deployed_to_on_first_contact_and_after_a_mismatch_only() {
        let now = std::time::Instant::now();
        // nothing known: the first contact
        assert!(deploy_needed(None, now).unwrap());
        // deployed: every attach after that goes straight to the bridge
        assert!(!deploy_needed(Some(&Contact::Deployed), now).unwrap());
        // a failure a moment old answers for the tabs right behind it,
        // with its kind; an older one is tried again
        let failed = Contact::Failed(now, io::ErrorKind::TimedOut, "box: no answer".into());
        let e = deploy_needed(Some(&failed), now + std::time::Duration::from_secs(1)).unwrap_err();
        assert_eq!((e.kind(), e.to_string().as_str()), (io::ErrorKind::TimedOut, "box: no answer"));
        assert!(deploy_needed(Some(&failed), now + std::time::Duration::from_secs(10)).unwrap());
        // what puts an install in doubt, and what does not
        assert!(doubts_install(&crate::remote::check_build(crate::proto::PROTOCOL + 1, "x").unwrap_err()));
        assert!(doubts_install(&io::Error::new(io::ErrorKind::ConnectionAborted, "closed before welcome: sh: /home/me/.apex/bin/apex: not found")));
        assert!(!doubts_install(&io::Error::new(io::ErrorKind::ConnectionAborted, "closed before welcome: ssh: connect to host box port 22: Connection refused")));
        assert!(!doubts_install(&io::Error::other("no session notes")));
        assert!(!doubts_install(&io::Error::new(io::ErrorKind::ConnectionAborted, "closed before welcome: me@box: Permission denied (publickey).")));
    }

    #[test]
    fn a_provider_that_hangs_is_given_up_on() {
        let dir = std::env::temp_dir().join(format!("apex-hang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("hang");
        // (not exec'd: the sleep outlives the script, holding its output)
        std::fs::write(&script, "#!/bin/sh\nsleep 30\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("APEX_PROVIDER_HANGTEST", &script);
        let began = std::time::Instant::now();
        let e = run_within("hangtest:box", "true", None, std::time::Duration::from_millis(300)).unwrap_err();
        std::env::remove_var("APEX_PROVIDER_HANGTEST");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(e.kind(), io::ErrorKind::TimedOut, "{e}");
        assert!(began.elapsed() < std::time::Duration::from_secs(10));
    }
}

#[cfg(test)]
mod available_tests {
    #[test]
    fn providers_are_the_built_in_ones_and_what_the_path_carries() {
        let dir = std::env::temp_dir().join(format!("apex-providers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("apex-remote-zed"), "#!/bin/sh\n").unwrap();
        let old = std::env::var_os("PATH").unwrap_or_default();
        let mut paths: Vec<std::path::PathBuf> = std::env::split_paths(&old).collect();
        paths.insert(0, dir.clone());
        std::env::set_var("PATH", std::env::join_paths(paths).unwrap());
        let got = super::available();
        std::env::set_var("PATH", old);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(&got[..2], &["local".to_string(), "ssh".to_string()]);
        assert!(got.contains(&"zed".to_string()), "{got:?}");
    }
}

#[cfg(test)]
mod describe_tests {
    use super::SessionUrl;

    #[test]
    fn a_session_is_its_label_and_host() {
        assert_eq!(SessionUrl::parse("ssh://blah.host.com/testingsomething").unwrap().describe(), "testingsomething (blah.host.com)");
        assert_eq!(SessionUrl::parse("ssh://blah.host.com/default").unwrap().describe(), "blah.host.com");
        assert_eq!(SessionUrl::parse("sprite://apex-test/notes").unwrap().describe(), "notes (apex-test)");
        assert_eq!(SessionUrl::local("notes").describe(), "notes");
        assert_eq!(SessionUrl::local("default").describe(), "local");
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn a_session_url_carries_its_identity_and_is_equal_by_it() {
        let u = SessionUrl::parse("ssh://me@box/notes#0b8c2f4e-1111-4222-8333-444455556666").unwrap();
        assert_eq!((u.provider.as_str(), u.arg.as_str(), u.session.as_str()), ("ssh", "me@box", "notes"));
        assert_eq!(u.id.as_deref(), Some("0b8c2f4e-1111-4222-8333-444455556666"));
        assert_eq!(u.session_ref(), "0b8c2f4e-1111-4222-8333-444455556666");
        assert_eq!(u.to_string(), "ssh://me@box/notes#0b8c2f4e-1111-4222-8333-444455556666");
        // the same identity under another label is the same session;
        // another identity under the same label is not; without an
        // identity on either side the label decides
        assert_eq!(u, u.with_session("renamed"));
        assert_ne!(u, SessionUrl::parse("ssh://me@box/notes#other").unwrap());
        assert_eq!(u, SessionUrl::parse("ssh://me@box/notes").unwrap());
        assert_ne!(u, SessionUrl::parse("ssh://me@box/else").unwrap());
        assert_eq!(SessionUrl::parse("notes").unwrap().session_ref(), "notes");
        assert_eq!(SessionUrl::local("x").with_id("").id, None);
    }
}

#[cfg(test)]
mod label_tests {
    use super::valid_label;

    #[test]
    fn labels_are_lowercase_digits_and_dashes() {
        for ok in ["default", "notes", "my-notes", "x2", "a-b-c"] {
            assert!(valid_label(ok).is_ok(), "{ok}");
        }
        for bad in ["", "Notes", "my notes", "a/b", "-x", "x-", "café", "a_b", "2x", "9"] {
            assert!(valid_label(bad).is_err(), "{bad:?}");
        }
    }
}
