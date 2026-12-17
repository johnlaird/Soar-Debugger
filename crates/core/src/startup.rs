//! The debugger's command-line options.
//!
//! An SML application's `Agent::SpawnDebugger` starts a debugger with
//! `-remote -port N -agent NAME` (the options of the Soar Java Debugger).
//! The debugger accepts the same options, so it can stand in for the Java
//! debugger: it attaches to the kernel at that port and shows that agent.

use serde::Serialize;

/// What the command line asks the debugger to do at startup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupOptions {
    /// Attach to a running kernel at startup.
    pub attach: bool,
    /// The kernel's host (`-ip`); 127.0.0.1 when not given.
    pub host: Option<String>,
    /// The kernel's port (`-port`); Soar's default (12121) when not given.
    pub port: Option<u16>,
    /// The agent to show first (`-agent`).
    pub agent: Option<String>,
    /// Options that were not understood, reported to the user.
    pub ignored: Vec<String>,
}

/// Java debugger options that take a value but mean nothing here.
const IGNORED_WITH_VALUE: &[&str] = &["source", "listen", "width", "height", "x", "y", "layout"];

impl StartupOptions {
    /// Reads the options (without the program name). Options may start with
    /// `-` or `--`, and a value may follow as the next word or after `=`.
    /// `-ip`, `-port` or `-agent` on their own also mean attach, as they do
    /// for the Java debugger.
    pub fn parse<I, S>(args: I) -> StartupOptions
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut out = StartupOptions::default();
        let mut args = args.into_iter().map(Into::into).peekable();
        while let Some(arg) = args.next() {
            // Old macOS versions add a process serial number.
            if arg.starts_with("-psn_") {
                continue;
            }
            let Some(option) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
                out.ignored.push(arg);
                continue;
            };
            let (name, inline) = match option.split_once('=') {
                Some((n, v)) => (n.to_ascii_lowercase(), Some(v.to_owned())),
                None => (option.to_ascii_lowercase(), None),
            };
            let takes_value = matches!(name.as_str(), "ip" | "port" | "agent")
                || IGNORED_WITH_VALUE.contains(&name.as_str());
            let value = if takes_value {
                inline.or_else(|| args.next_if(|next| !next.starts_with('-')))
            } else {
                inline
            };
            match (name.as_str(), value) {
                ("remote", _) => out.attach = true,
                ("ip", Some(v)) => {
                    out.attach = true;
                    out.host = Some(v);
                }
                ("port", Some(v)) => match v.trim().parse() {
                    Ok(p) => {
                        out.attach = true;
                        out.port = Some(p);
                    }
                    Err(_) => out.ignored.push(format!("{arg} {v}")),
                },
                ("agent", Some(v)) => {
                    out.attach = true;
                    out.agent = Some(v);
                }
                (n, Some(v)) if IGNORED_WITH_VALUE.contains(&n) => {
                    out.ignored.push(format!("{arg} {v}"))
                }
                _ => out.ignored.push(arg),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_debugger_command_line() {
        let o = StartupOptions::parse(["-remote", "-port", "12121", "-agent", "drone 1"]);
        assert!(o.attach);
        assert_eq!(o.port, Some(12121));
        assert_eq!(o.agent.as_deref(), Some("drone 1"));
        assert_eq!(o.host, None);
        assert!(o.ignored.is_empty());
    }

    #[test]
    fn double_dashes_equals_and_ip() {
        let o = StartupOptions::parse(["--ip=10.0.0.2", "--port=4000"]);
        assert!(o.attach);
        assert_eq!(o.host.as_deref(), Some("10.0.0.2"));
        assert_eq!(o.port, Some(4000));
    }

    #[test]
    fn no_options_means_no_attach() {
        let o = StartupOptions::parse(Vec::<String>::new());
        assert_eq!(o, StartupOptions::default());
    }

    #[test]
    fn unknown_and_bad_options_are_reported() {
        let o = StartupOptions::parse(["-remote", "-maximize", "-layout", "x.xml", "-port", "abc"]);
        assert!(o.attach);
        assert_eq!(o.port, None);
        assert_eq!(o.ignored, vec!["-maximize", "-layout x.xml", "-port abc"]);
    }
}
