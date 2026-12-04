//! Single-instance IPC and `classicaddonmanager://` deeplink handling ([`Deeplink`]).
//! Unix: the socket in [`Paths::socket`]. Windows: loopback TCP.
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::path::PathBuf;

use percent_encoding::percent_decode_str;

use super::paths::Paths;
use super::startup::DEEPLINK_SCHEME;

const MAX_LINE: u64 = 64 * 1024;

/// A recognized `classicaddonmanager://` link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deeplink {
    /// `classicaddonmanager://auth?t=<token>`: the decoded `t` query value, empty when the link has none.
    Auth(String),
    /// `classicaddonmanager://addon/<name>`: the percent-decoded addon name, never empty.
    Addon(String),
}

/// Parses a `classicaddonmanager://` link: the scheme is case-insensitive, the host (`auth` or `addon`) exact, and
/// links with control characters (C0, DEL, C1) or userinfo are rejected.
pub fn parse_deeplink(raw: &str) -> Option<Deeplink> {
    if raw.chars().any(char::is_control) {
        return None;
    }
    let (scheme, rest) = raw.split_once(':')?;
    if !scheme.eq_ignore_ascii_case(DEEPLINK_SCHEME) {
        return None;
    }
    let rest = rest.strip_prefix("//")?;
    let (host, after) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    match host {
        "auth" => Some(Deeplink::Auth(auth_token(after))),
        "addon" => addon_name(after).map(Deeplink::Addon),
        _ => None,
    }
}

/// The `t` query value of what follows the `auth` host, empty when absent. The path is ignored.
fn auth_token(after: &str) -> String {
    let before_fragment = after.split('#').next().unwrap_or("");
    let query = before_fragment.split_once('?').map_or("", |(_, q)| q);
    form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == "t").map(|(_, v)| v.into_owned()).unwrap_or_default()
}

/// The decoded single path segment after the `addon` host. One trailing `/` is accepted (Windows appends it to some
/// launched URLs), a query or fragment is ignored. Empty names, further segments and names that decode to invalid
/// UTF-8 or control characters are rejected. Malformed escapes (`%ZZ`) are kept literally rather than rejected: the
/// lookup then fails and the user sees "Addon not found" instead of a silently ignored link.
fn addon_name(after: &str) -> Option<String> {
    let path = after.split(['?', '#']).next().unwrap_or("");
    let segment = path.strip_prefix('/')?;
    let segment = segment.strip_suffix('/').unwrap_or(segment);
    if segment.is_empty() || segment.contains('/') {
        return None;
    }
    let name = percent_decode_str(segment).decode_utf8().ok()?;
    if name.chars().any(char::is_control) {
        return None;
    }
    Some(name.into_owned())
}

#[cfg(windows)]
const TCP_ADDR: &str = "127.0.0.1:47329";

/// This process as the running instance. [`Instance::start_server`] takes the deeplinks of later launches.
pub struct Instance {
    #[cfg(unix)]
    socket: PathBuf,
    /// Bound by [`claim_instance`] and handed to the server. `None` when binding failed for another reason than a
    /// taken port: the server tries again.
    #[cfg(windows)]
    listener: Option<std::net::TcpListener>,
    /// The deeplink this process was launched with, emitted first by [`Instance::start_server`].
    initial: Option<Deeplink>,
}

/// Tries to reach an already running instance, forwarding `first_arg` when it is a deeplink. Returns `None` when
/// another instance answered (the caller should exit), otherwise this process is the instance and keeps an addon
/// deeplink in `first_arg` for [`Instance::start_server`].
#[cfg_attr(windows, allow(unused_variables))]
pub fn claim_instance(paths: &Paths, first_arg: Option<&str>) -> Option<Instance> {
    let deeplink = first_arg.and_then(parse_deeplink);
    #[cfg(unix)]
    let conn = std::os::unix::net::UnixStream::connect(&paths.socket);
    #[cfg(windows)]
    let conn = {
        // Connecting to a loopback port nobody listens on takes ~2 s on Windows (the SYN is retried after each RST),
        // so claim the port instead: a successful bind means no other instance, and the listener is kept for
        // `start_server`. Only an occupied port is worth connecting to, which then answers immediately.
        match std::net::TcpListener::bind(TCP_ADDR) {
            Ok(listener) => return Some(Instance { listener: Some(listener), initial: cold_start(deeplink) }),
            Err(e) if e.kind() != std::io::ErrorKind::AddrInUse => {
                return Some(Instance { listener: None, initial: cold_start(deeplink) });
            }
            Err(_) => std::net::TcpStream::connect(TCP_ADDR),
        }
    };

    match conn {
        Ok(mut c) => {
            // Validated above: no control characters, so the link cannot break out of its line.
            if let (Some(_), Some(arg)) = (&deeplink, first_arg) {
                let _ = writeln!(c, "{arg}");
            }
            None
        }
        #[cfg(unix)]
        Err(_) => Some(Instance { socket: paths.socket.clone(), initial: cold_start(deeplink) }),
        #[cfg(windows)]
        Err(_) => Some(Instance { listener: None, initial: cold_start(deeplink) }),
    }
}

/// The launch deeplink worth replaying once the UI is up. Only addon links: an auth token given at a cold start is
/// not applied, as before, so it cannot race the restore of the stored session.
fn cold_start(deeplink: Option<Deeplink>) -> Option<Deeplink> {
    deeplink.filter(|d| matches!(d, Deeplink::Addon(_)))
}

impl Instance {
    /// Starts the IPC server on a background thread. `on_deeplink` is called with the launch deeplink kept by
    /// [`claim_instance`] (right away, on this thread), then from the server thread with each valid deeplink of a
    /// later launch. Auth links always carry a non-empty token. The UI should raise the window and act on it.
    pub fn start_server(&mut self, on_deeplink: impl Fn(Deeplink) + Send + Sync + 'static) {
        if let Some(link) = self.initial.take() {
            log::info!("Opening launch deeplink");
            on_deeplink(link);
        }
        let on_deeplink = std::sync::Arc::new(on_deeplink);
        #[cfg(unix)]
        let path = self.socket.clone();
        #[cfg(windows)]
        let claimed = self.listener.take();
        std::thread::spawn(move || {
            #[cfg(unix)]
            {
                // Remove an existing socket (stale from a crash).
                let _ = std::fs::remove_file(&path);
                let listener = match std::os::unix::net::UnixListener::bind(&path) {
                    Ok(l) => l,
                    Err(e) => {
                        log::error!("Error starting Unix socket server: {e:#}");
                        return;
                    }
                };
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Err(e) = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)) {
                        log::error!("Error setting socket permissions: {e:#}");
                    }
                }
                for conn in listener.incoming() {
                    match conn {
                        Ok(c) => {
                            let cb = on_deeplink.clone();
                            std::thread::spawn(move || handle_connection(c, &*cb));
                        }
                        Err(e) => log::error!("Error accepting connection: {e:#}"),
                    }
                }
            }
            #[cfg(windows)]
            {
                let listener = match claimed.map_or_else(|| std::net::TcpListener::bind(TCP_ADDR), Ok) {
                    Ok(l) => l,
                    Err(e) => {
                        log::error!("Error starting pipe server: {e:#}");
                        return;
                    }
                };
                for conn in listener.incoming() {
                    match conn {
                        Ok(c) => {
                            let cb = on_deeplink.clone();
                            std::thread::spawn(move || handle_connection(c, &*cb));
                        }
                        Err(e) => log::error!("Error accepting connection: {e:#}"),
                    }
                }
            }
        });
    }

    /// Removes the socket file (call on shutdown).
    pub fn cleanup(&self) {
        #[cfg(unix)]
        {
            let _ = std::fs::remove_file(&self.socket);
        }
    }
}

fn handle_connection<C: Read>(conn: C, on_deeplink: &dyn Fn(Deeplink)) {
    let mut reader = BufReader::new(conn.take(MAX_LINE));
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(0) => {
            log::warn!("Received empty data from socket (no deeplink URL provided by client)");
            return;
        }
        Ok(_) => {}
        Err(e) => {
            log::error!("Error reading from socket: {e:#}");
            return;
        }
    }
    handle_deeplink(line.trim_end_matches(['\r', '\n']), on_deeplink);
}

fn handle_deeplink(raw: &str, on_deeplink: &dyn Fn(Deeplink)) {
    match parse_deeplink(raw) {
        None => log::warn!("Ignoring unrecognized deeplink"),
        Some(Deeplink::Auth(token)) if token.is_empty() => log::warn!("No token found in deeplink URL"),
        Some(link) => {
            match &link {
                Deeplink::Auth(_) => log::info!("Received authentication token"),
                Deeplink::Addon(name) => log::info!("Received addon deeplink for {name}"),
            }
            on_deeplink(link);
        }
    }
}

/// Registers the URL scheme handler for the current user.
pub fn register_deeplink() {
    #[cfg(target_os = "linux")]
    register_deeplink_linux();
    #[cfg(windows)]
    register_deeplink_windows();
}

#[cfg(target_os = "linux")]
fn register_deeplink_linux() {
    let Some(home) = dirs::home_dir() else {
        log::error!("Failed to get home directory: no home directory");
        return;
    };
    let applications_dir = home.join(".local").join("share").join("applications");
    if let Err(e) = std::fs::create_dir_all(&applications_dir) {
        log::error!("Failed to create applications directory: {e:#}");
        return;
    }
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            log::error!("Failed to get executable path: {e:#}");
            return;
        }
    };
    let desktop_file = applications_dir.join("classic-addon-manager.desktop");
    if desktop_file.exists() {
        log::info!("Deeplink handler already registered.");
        return;
    }
    let content = format!(
        "[Desktop Entry]\nVersion=1.0\nName=Classic Addon Manager\nComment=An addon manager for ArcheAge Classic\nExec={} %u\nTerminal=false\nType=Application\nIcon=classicaddonmanager\nCategories=Utility;\nStartupWMClass=classicaddonmanager\nMimeType=x-scheme-handler/classicaddonmanager;\n",
        exe.display()
    );
    if let Err(e) = std::fs::write(&desktop_file, content) {
        log::error!("Failed to write .desktop file: {e:#}");
        return;
    }
    log::info!("Desktop file created successfully at {}", desktop_file.display());
    log::info!("You may need to run: update-desktop-database ~/.local/share/applications");
}

#[cfg(windows)]
fn register_deeplink_windows() {
    let reg_path = format!(r"HKCU\Software\Classes\{DEEPLINK_SCHEME}");
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            log::error!("Failed to get executable path: {e:#}");
            return;
        }
    };
    let command = format!("\"{}\" \"%1\"", exe.display());
    let steps: [Vec<String>; 3] = [
        vec!["add".into(), reg_path.clone(), "/ve".into(), "/d".into(), format!("URL:{DEEPLINK_SCHEME}"), "/f".into()],
        vec![
            "add".into(),
            reg_path.clone(),
            "/v".into(),
            "URL Protocol".into(),
            "/d".into(),
            String::new(),
            "/f".into(),
        ],
        vec!["add".into(), format!(r"{reg_path}\shell\open\command"), "/ve".into(), "/d".into(), command, "/f".into()],
    ];
    for args in steps {
        match crate::process::hidden_command("reg").args(&args).output() {
            Ok(o) if o.status.success() => {}
            Ok(o) => {
                log::error!("Failed to set registry value: {}", String::from_utf8_lossy(&o.stderr));
                return;
            }
            Err(e) => {
                log::error!("Failed to set registry value: {e:#}");
                return;
            }
        }
    }
    log::info!("Deeplink key created successfully");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth(t: &str) -> Option<Deeplink> {
        Some(Deeplink::Auth(t.into()))
    }

    fn addon(name: &str) -> Option<Deeplink> {
        Some(Deeplink::Addon(name.into()))
    }

    #[test]
    fn auth_links_parse_like_before() {
        let yes = [
            ("classicaddonmanager://auth?t=abc", "abc"),
            ("ClassicAddonManager://auth?t=abc", "abc"),
            ("classicaddonmanager://auth/?t=abc", "abc"),
            ("classicaddonmanager://auth", ""),
            ("classicaddonmanager://auth?t=a%2Bb&x=1", "a+b"),
            ("classicaddonmanager://auth?x=1#t=no", ""),
        ];
        for (s, token) in yes {
            assert_eq!(parse_deeplink(s), auth(token), "{s}");
        }
    }

    #[test]
    fn addon_links_decode_one_segment() {
        let yes = [
            ("classicaddonmanager://addon/ExampleAlpha", "ExampleAlpha"),
            ("CLASSICADDONMANAGER://addon/ExampleAlpha", "ExampleAlpha"),
            ("classicaddonmanager://addon/ExampleAlpha/", "ExampleAlpha"),
            ("classicaddonmanager://addon/Example%20Addon", "Example Addon"),
            ("classicaddonmanager://addon/a+b", "a+b"),
            ("classicaddonmanager://addon/A%2FB", "A/B"),
            ("classicaddonmanager://addon/Ex%C3%A4mple", "Exämple"),
            ("classicaddonmanager://addon/ExampleAlpha?ref=web#top", "ExampleAlpha"),
            ("classicaddonmanager://addon/Addon%ZZ", "Addon%ZZ"),
        ];
        for (s, name) in yes {
            assert_eq!(parse_deeplink(s), addon(name), "{s}");
        }
    }

    #[test]
    fn malformed_links_are_rejected() {
        let no = [
            "",
            "--check-updates",
            "-check-updates",
            r"C:\foo\bar.txt",
            "/tmp/file",
            "https://auth?t=abc",
            "https://aac.gaijin.dev/addon/ExampleAlpha",
            "classicaddonmanager://other?t=abc",
            "classicaddonmanager:auth?t=abc",
            "classicaddonmanager:addon/ExampleAlpha",
            "classicaddonmanager://auth?t=abc\n--check-updates",
            "classicaddonmanager://user@evil/auth",
            "classicaddonmanager://user@evil/addon/ExampleAlpha",
            "classicaddonmanager://Addon/ExampleAlpha",
            "classicaddonmanager://addon",
            "classicaddonmanager://addon/",
            "classicaddonmanager://addon//",
            "classicaddonmanager://addon?name=ExampleAlpha",
            "classicaddonmanager://addon/ExampleAlpha//",
            "classicaddonmanager://addon/ExampleAlpha/extra",
            "classicaddonmanager://addon//ExampleAlpha",
            "classicaddonmanager://addon/ExampleAlpha\u{7f}",
            "classicaddonmanager://addon/ExampleAlpha\u{85}",
            "classicaddonmanager://addon/ExampleAlpha?ref=\u{85}",
            "classicaddonmanager://auth?t=abc&x=\u{85}",
            "classicaddonmanager://addon/ExampleAlpha%0A--check-updates",
            "classicaddonmanager://addon/ExampleAlpha%C2%85",
            "classicaddonmanager://addon/%00",
            "classicaddonmanager://addon/%FF",
        ];
        for s in no {
            assert_eq!(parse_deeplink(s), None, "{s:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn server_roundtrip_forwards_deeplinks() {
        let sb = crate::testutil::sandbox();
        let paths = sb.paths();
        let mut instance = claim_instance(paths, None).expect("no other instance runs in the sandbox");
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        instance.start_server(move |link| {
            let _ = tx.lock().unwrap().send(link);
        });
        let mut up = false;
        for _ in 0..100 {
            if paths.socket.exists() {
                up = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(up, "server did not start");
        let timeout = std::time::Duration::from_secs(5);
        assert!(claim_instance(paths, Some("classicaddonmanager://auth?t=abc")).is_none());
        assert_eq!(rx.recv_timeout(timeout).ok(), auth("abc"));
        assert!(claim_instance(paths, Some("classicaddonmanager://addon/Example%20Addon")).is_none());
        assert_eq!(rx.recv_timeout(timeout).ok(), addon("Example Addon"));
        instance.cleanup();
    }

    #[cfg(unix)]
    #[test]
    fn cold_start_replays_only_addon_links() {
        for (arg, expected) in [
            ("classicaddonmanager://addon/ExampleAlpha", addon("ExampleAlpha")),
            ("classicaddonmanager://auth?t=abc", None),
            ("--check-updates", None),
        ] {
            // A sandbox per case: the previous case's server thread may still bind its socket after `cleanup`.
            let sb = crate::testutil::sandbox();
            let mut instance = claim_instance(sb.paths(), Some(arg)).expect("no other instance runs in the sandbox");
            let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let sink = got.clone();
            instance.start_server(move |link| sink.lock().unwrap().push(link));
            // The launch link is emitted synchronously, before the server thread runs.
            assert_eq!(got.lock().unwrap().first().cloned(), expected, "{arg}");
            instance.cleanup();
        }
    }

    #[test]
    fn connection_delivers_valid_deeplinks_once() {
        let got = std::sync::Mutex::new(Vec::new());
        let push = |link: Deeplink| got.lock().unwrap().push(link);
        handle_connection(&b"classicaddonmanager://auth?t=tok\n"[..], &push);
        handle_connection(&b"classicaddonmanager://auth\n"[..], &push);
        handle_connection(&b"classicaddonmanager://addon/ExampleAlpha/\r\n"[..], &push);
        handle_connection(&b"classicaddonmanager://addon/\n"[..], &push);
        handle_connection(&b"junk\n"[..], &push);
        handle_connection(&b""[..], &push);
        assert_eq!(*got.lock().unwrap(), vec![Deeplink::Auth("tok".into()), Deeplink::Addon("ExampleAlpha".into())]);
    }
}
