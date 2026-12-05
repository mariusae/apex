//! What apex says of itself: Apex ▸ About Apex, and the Help menu -- the
//! user's guide, the keys, the logs. apex has no dialogs, so what is
//! more than a line is a scratch window of the session shown (`+About`,
//! `+Keys`, `+Logs`: `Node::written`), which is text like any other: to
//! be searched, copied from, and closed with Del.

use std::path::PathBuf;

use gpui::Context;

use apex_core::*;

use crate::app::Acme;

/// The windows' names.
pub const ABOUT: &str = "+About";
pub const KEYS: &str = "+Keys";
pub const LOGS: &str = "+Logs";

/// What is in the app that is not apex's own: the components
/// `assets/README.md` lists (which says where each is from and how it is
/// brought up to date), and what apex is built on or ported from.
pub const CREDITS: &[(&str, &str)] = &[
    ("acme and Plan 9 from User Space", "the editor apex remakes; Edit's language, the regular expressions and the tiling are ported from plan9port (LICENSE.plan9port)"),
    ("gpui", "the Zed editor's interface library, which draws apex. Apache License 2.0"),
    ("Ghostty", "its terminal emulation, in apex's terminals. MIT licence"),
    ("Pierre Computer's icons", "every icon apex draws. Apache License 2.0"),
    ("Go and Go Mono", "fonts. BSD licence"),
    ("Mona Sans", "fonts. SIL Open Font License 1.1"),
    ("Monaspace", "fonts. SIL Open Font License 1.1"),
    ("Nerd Fonts", "the symbols programs print as icons. MIT licence"),
    ("Mermaid", "the diagrams in previews. MIT licence"),
];

/// About Apex: the version, this app's build and the protocol it speaks,
/// the build of the daemon the session shown is on (`daemon`: what it
/// said, or why there is nothing to say), and the credits.
pub fn about(daemon: &str) -> String {
    let mut out = format!(
        "Apex {}\nacme, remade\n\nThis app     build {}, protocol {}\nThe daemon   {daemon}\n\nApex is built on, and comes with:\n\n",
        env!("CARGO_PKG_VERSION"),
        apex_server::BUILD_ID,
        apex_server::proto::PROTOCOL
    );
    for (what, says) in CREDITS {
        out.push_str(&format!("{what}\n    {says}\n"));
    }
    out.push_str("\nThe guide is Help ▸ Apex User's Guide; the keys, Help ▸ Keys.\n");
    out
}

/// Where the user's guide is on this Mac: in the app's bundle
/// (`Contents/Resources/guide`, where `mac/build-app.sh` puts it and its
/// pictures), or, run from a build's directory, the repository's copy.
pub fn guide() -> Option<PathBuf> {
    let bundled = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.parent()?.join("Resources/guide/userguide.html")));
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/userguide.html");
    bundled.into_iter().chain([repository]).find(|p| p.is_file()).map(|p| p.canonicalize().unwrap_or(p))
}

/// The client's log (`shell::log_line`) and this machine's daemon's.
pub fn logs() -> Vec<(&'static str, PathBuf)> {
    let mut out = vec![("The app's", crate::shell::state_file().with_file_name("log"))];
    if let Some(p) = apex_server::daemon::log_path(&apex_server::daemon::default_socket()) {
        out.push(("The daemon's, on this Mac", p));
    }
    out
}

impl Acme {
    /// A scratch window of the session shown that says `text`, and the
    /// window gone to.
    fn say(&mut self, name: &str, text: &str, cx: &mut Context<Self>) {
        match self.node.written(&mut self.log, name, text) {
            Ok(w) => self.show(w),
            Err(e) => self.notice(&format!("{name}: {e}\n")),
        }
        self.after();
        cx.notify();
    }

    /// Whether the session shown is on this Mac, where the app's own
    /// files are files of its host.
    fn here(&self) -> bool {
        self.in_process() || self.url.is_local()
    }

    /// Apex ▸ About Apex: `+About`.
    pub fn show_about(&mut self, cx: &mut Context<Self>) {
        let daemon = if self.in_process() {
            "none: this session is in the app itself".to_string()
        } else {
            let host = crate::restart::host_name(&self.url);
            format!("on {host}: {}", crate::restart::standing(&crate::restart::said_of(self.url.dest().as_deref())))
        };
        self.say(ABOUT, &about(&daemon), cx);
    }

    /// Help ▸ Keys: `+Keys`, every key and what it does (`keys::text`).
    pub fn show_keys(&mut self, cx: &mut Context<Self>) {
        self.say(KEYS, &crate::keys::text(), cx);
    }

    /// Help ▸ Apex User's Guide: the guide as a page in the session
    /// shown (the word `Web`, on its path) where the session is on this
    /// Mac, which is where the guide is; in the Mac's browser where the
    /// session is on another host, which has no such file, or where no
    /// rule offers `Web`.
    pub fn show_guide(&mut self, cx: &mut Context<Self>) {
        let Some(path) = guide() else {
            self.notice("Help: the user's guide is not in this app (docs/userguide.html)\n");
            return;
        };
        let path = path.to_string_lossy().to_string();
        let web = apex_core::plumb::offers_verb(&self.node.state.meta.rules, "Web", "", WinKind::File, None, apex_core::plumb::Said::none());
        if self.here() && web && !path.contains(char::is_whitespace) {
            self.execute(ExecCtx::Top, &format!("Web {path}"), cx);
            cx.notify();
        } else if let Err(e) = crate::app::client_do("open", &path) {
            self.notice(&format!("Help: {e}\n"));
        }
    }

    /// Help ▸ Show Logs: `+Logs`, which says where the app's log and
    /// this Mac's daemon's are -- B3 on a path opens it -- and, where the
    /// session shown is on this Mac, the logs opened beside it. On
    /// another host the paths are this Mac's, not the session's: they
    /// are shown in the Finder instead.
    pub fn show_logs(&mut self, cx: &mut Context<Self>) {
        let logs = logs();
        let here = self.here();
        let mut text = String::from("apex's logs, on this Mac.\n\n");
        for (whose, path) in &logs {
            let there = if path.is_file() { "" } else { "  (not written yet)" };
            text.push_str(&format!("{whose}:\n    {}{there}\n", path.display()));
        }
        if !here {
            text.push_str("\nThis session is on another host, where these are not files: they are shown in the Finder.\nThat host's daemon writes its own log there, beside its socket (apexd.log).\n");
        }
        self.say(LOGS, &text, cx);
        for (_, path) in logs.iter().filter(|(_, p)| p.is_file()) {
            let path = path.to_string_lossy().to_string();
            if here && !path.contains(char::is_whitespace) {
                self.execute(ExecCtx::Top, &format!("New {path}"), cx);
            } else if let Err(e) = std::process::Command::new("open").args(["-R", &path]).spawn() {
                self.notice(&format!("Help: open -R {path}: {e}\n"));
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_says_the_version_the_build_the_protocol_the_daemon_and_the_credits() {
        let a = about("on This Mac: this app's build: abc, protocol 1");
        assert!(a.starts_with(&format!("Apex {}\n", env!("CARGO_PKG_VERSION"))), "{a}");
        assert!(a.contains(&format!("build {}, protocol {}", apex_server::BUILD_ID, apex_server::proto::PROTOCOL)));
        assert!(a.contains("The daemon   on This Mac: this app's build: abc"));
        for (what, _) in CREDITS {
            assert!(a.contains(what), "{what}");
        }
        // every component the assets' README lists has a credit: one for
        // each of its four entries, the fonts' three by name
        let readme = include_str!("../assets/README.md");
        let entries: Vec<&str> = readme.lines().filter(|l| l.starts_with("- `")).collect();
        assert_eq!(entries.len(), 4, "a component was added or taken away: CREDITS says which there are");
        for named in ["Nerd Fonts", "Mermaid", "Mona Sans", "Monaspace", "Pierre Computer's icons"] {
            assert!(readme.contains(named) && CREDITS.iter().any(|(what, _)| what.contains(named)), "{named}");
        }
    }

    #[test]
    fn the_guide_is_found_and_the_logs_are_two() {
        // (run from the repository, the guide is its copy)
        let g = guide().expect("docs/userguide.html");
        assert!(g.ends_with("docs/userguide.html") && g.is_absolute(), "{g:?}");
        let l = logs();
        assert_eq!(l.len(), 2);
        assert!(l[0].1.ends_with("apex/log") && l[1].1.ends_with("apexd.log"), "{l:?}");
    }
}
