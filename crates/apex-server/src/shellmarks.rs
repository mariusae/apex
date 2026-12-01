//! Prompt marks by default: a terminal's shell says where each command
//! begins and ends (OSC 133) without the user having set anything up,
//! so the outline of commands, the keys that go from one to the next,
//! a command's output to copy, its status and its running again are
//! there in a shell as it comes.
//!
//! Nothing of the user's is written. Each shell is reached by what it
//! reads from its environment or its arguments:
//!
//! - **zsh** reads `$ZDOTDIR/.zshenv` first: `ZDOTDIR` names a directory
//!   of apex's whose `.zshenv` puts `ZDOTDIR` back as it was
//!   (`APEX_ZDOTDIR` carries it), reads the user's own `.zshenv`, and
//!   then installs the marks. Every other file zsh reads is the user's.
//! - **bash** runs `$PROMPT_COMMAND` before each prompt: its first word
//!   sources apex's file the first time, and is the marks' own command
//!   after. A startup file that sets `PROMPT_COMMAND` anew loses it, as
//!   it loses anything given so.
//! - **fish** is started with `-C`, a command run after its own
//!   configuration, which sources apex's file. fish marks its own
//!   prompts from 4.0 on, and the file does nothing there.
//! - **rc** marks its own (its `rcmain`).
//!
//! Each waits for the first prompt, when the user's files have been
//! read, and stands down if something there marks prompts already: a
//! mark made twice is two commands where there was one. The session's
//! `Newterm.marks` setting, `off`, turns all of it off.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The setting that turns the marks off (`apex set Newterm.marks off`).
pub const SETTING: &str = "Newterm.marks";

/// Does the setting, as it stands, leave the marks on? They are on
/// unless it says otherwise.
pub fn on(value: Option<&str>) -> bool {
    !matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("off" | "no" | "false" | "0"))
}

/// zsh's marks: what `apex shell-integration zsh` prints, and the end of
/// the `.zshenv` apex's `ZDOTDIR` holds.
pub const ZSH: &str = r#"# apex: prompt marks (OSC 133) round each command and the directory
# (OSC 7), in apex terminals. Where something marks prompts already -- a
# prompt that says 133;A, a precmd that does, powerlevel10k told to --
# these stand down.
if [[ -o interactive && "$TERM_PROGRAM" == apex && -z "$__apex_marks" ]]; then
  __apex_marks=1
  _apex_precmd() {
    local s=$?
    [[ -n "$_apex_ran" ]] && printf '\e]133;D;%s\a' "$s"
    _apex_ran=
    printf '\e]7;file://%s%s\a' "$HOST" "$PWD"
    printf '\e]133;A\a'
  }
  # what is run, with it (percent-encoded: what would end the mark)
  _apex_preexec() {
    _apex_ran=1
    local c=$1
    c=${c//\%/%25}; c=${c//;/%3B}; c=${c//$'\n'/%0A}; c=${c//$'\a'/%07}; c=${c//$'\e'/%1B}
    printf '\e]133;C;cmdline_url=%s\a' "$c"
  }
  # at the first prompt, the user's files read: does anything mark?
  _apex_marks_start() {
    local f
    add-zsh-hook -d precmd _apex_marks_start
    [[ "$POWERLEVEL9K_TERM_SHELL_INTEGRATION" == true || "$PS1" == *'133;A'* ]] && return
    for f in precmd $precmd_functions; do
      [[ "${functions[$f]}" == *'133;A'* ]] && return
    done
    add-zsh-hook precmd _apex_precmd
    add-zsh-hook preexec _apex_preexec
    _apex_precmd
  }
  autoload -Uz add-zsh-hook
  add-zsh-hook precmd _apex_marks_start
fi
"#;

/// bash's marks: what `apex shell-integration bash` prints, and the file
/// `PROMPT_COMMAND` sources the first time (`bash_file`). From 4.4 on a
/// command is marked by `PS0`, shown as a line read is about to run;
/// before it by a `DEBUG` trap, armed when the prompt commands are done
/// -- and left alone where there is a trap that is not ours.
pub const BASH: &str = r#"# apex: prompt marks (OSC 133) round each command and the directory
# (OSC 7), in apex terminals. Where something marks prompts already -- a
# prompt, a prompt command or a function that says 133;A -- these stand
# down, and before a DEBUG trap that is not theirs.
_apex_keep() { return $?; }
if [ "$TERM_PROGRAM" = apex ] && [ -z "$__apex_marks" ] && [ "${-#*i}" != "$-" ]; then
  __apex_marks=1
  __apex_prompt=_apex_keep __apex_armed=_apex_keep
  case "${PROMPT_COMMAND[*]}$PS1$(declare -f)" in
  *'133;A'*) ;;
  *)
    _apex_prompt() {
      local s=$?
      [ -n "$_apex_ran" ] && printf '\e]133;D;%s\a' "$s"
      _apex_ran= _apex_typing=
      printf '\e]7;file://%s%s\a' "$HOSTNAME" "$PWD"
      printf '\e]133;A\a'
      return $s
    }
    # what is run, with it (percent-encoded: what would end the mark):
    # the line history has, its number left off
    _apex_cmd() {
      local c
      c=$(HISTTIMEFORMAT= builtin history 1)
      c=${c#"${c%%[![:space:]]*}"}; c=${c#*[[:space:]]}; c=${c#"${c%%[![:space:]]*}"}
      c=${c//%/%25}; c=${c//;/%3B}; c=${c//$'\n'/%0A}; c=${c//$'\a'/%07}; c=${c//$'\e'/%1B}
      printf '\e]133;C;cmdline_url=%s\a' "$c"
    }
    if [ "${BASH_VERSINFO[0]:-0}" -gt 4 ] || { [ "${BASH_VERSINFO[0]:-0}" -eq 4 ] && [ "${BASH_VERSINFO[1]:-0}" -ge 4 ]; }; then
      PS0=$PS0'${PS0:$((_apex_ran=1)):0}$(_apex_cmd)'
      __apex_prompt=_apex_prompt
    elif [ -z "$(trap -p DEBUG)" ]; then
      _apex_armed() { local s=$?; _apex_typing=1; return $s; }
      _apex_preexec() {
        [ -n "$COMP_LINE" ] && return
        [ -z "$_apex_typing" ] && return
        _apex_typing= _apex_ran=1
        _apex_cmd
      }
      trap _apex_preexec DEBUG
      __apex_prompt=_apex_prompt __apex_armed=_apex_armed
    fi
    case "${PROMPT_COMMAND[*]}" in
    *__apex_prompt*) ;;
    *) PROMPT_COMMAND='${__apex_prompt}'${PROMPT_COMMAND:+;$PROMPT_COMMAND}';${__apex_armed}' ;;
    esac
    ;;
  esac
fi
"#;

/// fish's marks, for a fish before 4.0 (later ones mark their own):
/// what `apex shell-integration fish` prints and `-C` sources.
pub const FISH: &str = r#"# apex: prompt marks (OSC 133) round each command, in apex terminals.
# fish marks its own prompts from 4.0 on; and where a prompt or an event
# handler says 133;A already, these stand down.
if status is-interactive; and test "$TERM_PROGRAM" = apex; and not set -q __apex_marks
    set -g __apex_marks 1
    if not string match -rq '^([4-9]|[1-9][0-9])\.' -- "$version"
        function __apex_marks_start --on-event fish_prompt
            functions -e __apex_marks_start
            for f in fish_prompt fish_right_prompt (functions --handlers | string match -rv '^Event |^$' | string replace -r '^\S+ ' '')
                if functions $f 2>/dev/null | string match -q '*133;A*'
                    return
                end
            end
            function __apex_prompt_mark --on-event fish_prompt
                printf '\e]133;A\a'
            end
            function __apex_preexec --on-event fish_preexec
                printf '\e]133;C;cmdline_url=%s\a' (string escape --style=url -- $argv[1])
            end
            function __apex_postexec --on-event fish_postexec
                printf '\e]133;D;%s\a' $status
            end
            __apex_prompt_mark
        end
    end
end
"#;

/// The `.zshenv` of apex's `ZDOTDIR`: `ZDOTDIR` as it was, the user's own
/// `.zshenv`, then the marks.
pub fn zshenv() -> String {
    format!(
        r#"# apex wrote this (apex help shell-integration): the user's own zsh
# files are read from where they are, and then prompts are marked.
if [[ -n "${{APEX_ZDOTDIR+x}}" ]]; then
  ZDOTDIR=$APEX_ZDOTDIR
else
  unset ZDOTDIR
fi
unset APEX_ZDOTDIR
[[ -f "${{ZDOTDIR:-$HOME}}/.zshenv" ]] && source "${{ZDOTDIR:-$HOME}}/.zshenv"
{ZSH}"#
    )
}

/// The file bash's `PROMPT_COMMAND` sources at the first prompt: the
/// marks, and that prompt's own.
pub fn bash_file() -> String {
    format!("{BASH}$__apex_prompt\n")
}

/// bash's `PROMPT_COMMAND` with the marks in it, round what it was: the
/// first word sources `file` once and is the marks' command after, the
/// last arms the mark of the command typed next. None where it has them
/// already, or `file`'s name is not one to put in a command unquoted.
pub fn prompt_command(file: &Path, was: Option<&str>) -> Option<String> {
    let f = file.to_str()?;
    if !f.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+@".contains(c)) || was.is_some_and(|w| w.contains("__apex_prompt")) {
        return None;
    }
    let was = was.map(str::trim).filter(|w| !w.is_empty()).map(|w| format!(";{}", w.trim_end_matches(';'))).unwrap_or_default();
    Some(format!("${{__apex_prompt:-. {f}}}{was};${{__apex_armed:-:}}"))
}

/// The shells there is something to do for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    Zsh,
    Bash,
    Fish,
}

/// Which of them a program is, by its name (`-zsh`, a login shell's).
pub fn shell(program: &Path) -> Option<Shell> {
    match program.file_name()?.to_str()?.trim_start_matches('-') {
        "zsh" => Some(Shell::Zsh),
        "bash" => Some(Shell::Bash),
        "fish" => Some(Shell::Fish),
        _ => None,
    }
}

/// Where apex keeps the files the shells read: `~/.apex/marks`.
pub fn dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".apex/marks"))
}

/// Write `text` to `path` unless it is there already, whole or not at
/// all: a shell may be reading it.
fn keep(path: &Path, text: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|was| was == text) {
        return Ok(());
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Arrange for `program`, about to be started in a terminal with `env`
/// over this process's environment and `args`, to mark its prompts: the
/// files written under `dir`, and what leads the shell to them put in
/// `env` (zsh, bash) or `args` (fish, when it is to prompt at all:
/// `interactive`). A shell there is nothing to do for is left as it is,
/// and so is one whose files could not be written.
pub fn arrange(program: &Path, dir: &Path, env: &mut HashMap<String, String>, args: &mut Vec<String>, interactive: bool) {
    let had = |env: &HashMap<String, String>, k: &str| env.get(k).cloned().or_else(|| std::env::var(k).ok());
    match shell(program) {
        Some(Shell::Zsh) => {
            let ours = dir.join("zsh");
            if keep(&ours.join(".zshenv"), &zshenv()).is_err() {
                return;
            }
            let ours = ours.display().to_string();
            match had(env, "ZDOTDIR") {
                Some(was) if was == ours => {}
                Some(was) => {
                    env.insert("APEX_ZDOTDIR".into(), was);
                }
                None => {
                    env.remove("APEX_ZDOTDIR");
                }
            }
            env.insert("ZDOTDIR".into(), ours);
        }
        Some(Shell::Bash) => {
            let file = dir.join("marks.bash");
            if let Some(pc) = prompt_command(&file, had(env, "PROMPT_COMMAND").as_deref()) {
                if keep(&file, &bash_file()).is_ok() {
                    env.insert("PROMPT_COMMAND".into(), pc);
                }
            }
        }
        Some(Shell::Fish) if interactive => {
            let file = dir.join("marks.fish");
            if keep(&file, FISH).is_ok() {
                let f = file.display().to_string().replace('\\', "\\\\").replace('\'', "\\'");
                args.push("-C".into());
                args.push(format!("test -r '{f}'; and source '{f}'"));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("apex-marks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("home")).unwrap();
        d
    }

    /// What `shell` writes, given `typed`, started as a terminal would
    /// start it with `env`; none where the shell is not on this machine.
    fn run(shell: &str, args: &[&str], d: &Path, env: &HashMap<String, String>, typed: &str) -> Option<String> {
        let mut c = Command::new(shell);
        c.args(args).env_clear().env("HOME", d.join("home")).env("PATH", "/usr/bin:/bin").env("TERM", "dumb").env("TERM_PROGRAM", "apex").envs(env);
        let mut child = c.current_dir(d).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
        child.stdin.take().unwrap().write_all(typed.as_bytes()).unwrap();
        let out = child.wait_with_output().ok()?;
        Some(format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    #[test]
    fn the_setting_turns_the_marks_off_and_nothing_else_does() {
        assert!(on(None) && on(Some("")) && on(Some("on")) && on(Some("zsh")));
        assert!(!on(Some("off")) && !on(Some(" Off ")) && !on(Some("0")) && !on(Some("no")) && !on(Some("false")));
    }

    #[test]
    fn a_shell_is_known_by_its_name() {
        assert_eq!(shell(Path::new("/bin/zsh")), Some(Shell::Zsh));
        assert_eq!(shell(Path::new("-bash")), Some(Shell::Bash));
        assert_eq!(shell(Path::new("/usr/local/bin/fish")), Some(Shell::Fish));
        assert_eq!(shell(Path::new("/bin/sh")), None);
        assert_eq!(shell(Path::new("/usr/local/bin/rc")), None);
    }

    #[test]
    fn each_snippet_marks_a_command_whole_and_only_in_an_apex_terminal() {
        for s in [ZSH, BASH, FISH] {
            for mark in ["133;A", "133;C;cmdline_url=%s", "133;D;%s"] {
                assert!(s.contains(mark), "{mark}");
            }
            // only in apex's terminals, once, and no raw control bytes
            assert!(s.contains("TERM_PROGRAM") && s.contains("__apex_marks"));
            assert!(!s.bytes().any(|b| b == 0x07 || b == 0x1b));
        }
        // zsh's file hands over to the user's own before anything else
        let z = zshenv();
        assert!(z.find("source \"${ZDOTDIR:-$HOME}/.zshenv\"").unwrap() < z.find("_apex_precmd").unwrap());
        assert!(z.contains("ZDOTDIR=$APEX_ZDOTDIR") && z.contains("unset APEX_ZDOTDIR"));
        // bash's makes the first prompt's mark itself
        assert!(bash_file().ends_with("$__apex_prompt\n"));
    }

    #[test]
    fn bashs_prompt_command_keeps_what_was_there_between_its_two_words() {
        let f = Path::new("/home/u/.apex/marks/marks.bash");
        assert_eq!(prompt_command(f, None).unwrap(), "${__apex_prompt:-. /home/u/.apex/marks/marks.bash};${__apex_armed:-:}");
        assert_eq!(prompt_command(f, Some("history -a;")).unwrap(), "${__apex_prompt:-. /home/u/.apex/marks/marks.bash};history -a;${__apex_armed:-:}");
        // there already (a terminal started from a terminal's shell)
        assert!(prompt_command(f, Some("${__apex_prompt:-. /x};${__apex_armed:-:}")).is_none());
        // a name that would need quoting is not put in a command
        assert!(prompt_command(Path::new("/home/a b/.apex/marks/marks.bash"), None).is_none());
    }

    #[test]
    fn arranging_writes_apexs_files_and_leaves_the_users_place_known() {
        let d = scratch("arrange");
        let marks = d.join("marks");
        // zsh: ZDOTDIR is ours, and the one there was is carried
        let (mut env, mut args) = (HashMap::from([("ZDOTDIR".to_string(), "/u/zd".to_string())]), vec!["-l".to_string()]);
        arrange(Path::new("/bin/zsh"), &marks, &mut env, &mut args, true);
        assert_eq!(env["ZDOTDIR"], marks.join("zsh").display().to_string());
        assert_eq!(env["APEX_ZDOTDIR"], "/u/zd");
        assert_eq!(std::fs::read_to_string(marks.join("zsh/.zshenv")).unwrap(), zshenv());
        assert_eq!(args, ["-l"]);
        // again, from that environment: nothing changes
        let was = env.clone();
        arrange(Path::new("/bin/zsh"), &marks, &mut env, &mut args, true);
        assert_eq!(env, was);
        // fish: a command after its configuration, only when it prompts
        let (mut env, mut args) = (HashMap::new(), vec!["-l".to_string()]);
        arrange(Path::new("fish"), &marks, &mut env, &mut args, false);
        assert_eq!(args, ["-l"]);
        arrange(Path::new("fish"), &marks, &mut env, &mut args, true);
        assert_eq!(args[1], "-C");
        assert!(args[2].contains("marks.fish") && env.is_empty());
        // a shell with marks of its own, or none to give: untouched
        let (mut env, mut args) = (HashMap::new(), vec!["-l".to_string()]);
        arrange(Path::new("/usr/local/bin/rc"), &marks, &mut env, &mut args, true);
        assert!(env.is_empty() && args == ["-l"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// zsh as a terminal starts it: the user's files read from the
    /// user's place, each command marked, and nothing marked where the
    /// user's own files already mark prompts.
    #[test]
    fn zsh_marks_its_commands_and_stands_down_before_another_that_does() {
        let d = scratch("zsh");
        std::fs::write(d.join("home/.zshenv"), "echo USERS-ZSHENV\n").unwrap();
        std::fs::write(d.join("home/.zshrc"), "PS1='P> '\n").unwrap();
        let (mut env, mut args) = (HashMap::new(), Vec::new());
        arrange(Path::new("/bin/zsh"), &d.join("marks"), &mut env, &mut args, true);
        env.remove("APEX_ZDOTDIR");
        let Some(out) = run("/bin/zsh", &["-i"], &d, &env, "echo hi; false\necho $ZDOTDIR.\nexit\n") else { return };
        assert!(out.contains("USERS-ZSHENV"), "{out:?}");
        // (the prompt itself goes to the other stream here)
        assert!(out.contains("\x1b]133;A\x07\x1b]133;C;cmdline_url=echo hi%3B false\x07hi\n"), "{out:?}");
        assert!(out.contains("\x1b]133;D;1\x07"), "{out:?}");
        // ZDOTDIR is the user's again (unset here), not apex's
        assert!(out.contains("\x07.\n"), "{out:?}");
        // the user's own precmd marks prompts: ours is not added to it
        std::fs::write(d.join("home/.zshrc"), "PS1='P> '\n_mine() { printf '\\e]133;A\\a' }\nprecmd_functions+=(_mine)\n").unwrap();
        let out = run("/bin/zsh", &["-i"], &d, &env, "echo hi\nexit\n").unwrap();
        assert_eq!(out.matches("133;A").count(), 2, "one a prompt, the user's: {out:?}");
        assert!(!out.contains("133;C") && !out.contains("133;D"), "{out:?}");
        // so does a prompt that says it, and powerlevel10k told to
        for rc in ["PS1=$'%{\\e]133;A\\a%}P> '\n", "PS1='P> '\nPOWERLEVEL9K_TERM_SHELL_INTEGRATION=true\n"] {
            std::fs::write(d.join("home/.zshrc"), rc).unwrap();
            let out = run("/bin/zsh", &["-i"], &d, &env, "echo hi\nexit\n").unwrap();
            assert!(!out.contains("133;C"), "{rc}: {out:?}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// bash as a terminal starts it, a prompt command of the session's
    /// between ours: each command marked once, the one typed and not
    /// the prompt's own; and nothing where prompts are marked already.
    #[test]
    fn bash_marks_its_commands_and_stands_down_before_another_that_does() {
        let d = scratch("bash");
        std::fs::write(d.join("home/.bash_profile"), "PS1='B> '\n").unwrap();
        let (mut env, mut args) = (HashMap::from([("PROMPT_COMMAND".to_string(), "__n=$((__n+1))".to_string())]), Vec::new());
        arrange(Path::new("/bin/bash"), &d.join("marks"), &mut env, &mut args, true);
        if !env["PROMPT_COMMAND"].starts_with("${__apex_prompt:-. ") {
            return; // a temporary directory whose name needs quoting
        }
        let Some(out) = run("/bin/bash", &["-l", "-i"], &d, &env, "echo hi; false\necho two\necho two\nexit\n") else { return };
        assert!(out.contains("\x1b]133;C;cmdline_url=echo hi%3B false\x07hi\n"), "{out:?}");
        assert!(out.contains("\x1b]133;D;1\x07"), "{out:?}");
        // a command run twice is marked twice, and the prompt's own never
        assert_eq!(out.matches("cmdline_url=echo two\x07").count(), 2, "{out:?}");
        assert_eq!(out.matches("133;C").count(), 4, "{out:?}");
        assert_eq!(out.matches("133;A").count(), 4, "{out:?}");
        // the user's prompt marks already: nothing of ours
        std::fs::write(d.join("home/.bash_profile"), "PS1='\\[\\e]133;A\\a\\]B> '\n").unwrap();
        let out = run("/bin/bash", &["-l", "-i"], &d, &env, "echo hi\nexit\n").unwrap();
        assert!(!out.contains("133;C") && !out.contains("133;D"), "{out:?}");
        // a DEBUG trap of the user's, on a bash with no PS0: left alone
        std::fs::write(d.join("home/.bash_profile"), "PS1='B> '\ntrap ': mine' DEBUG\n").unwrap();
        let out = run("/bin/bash", &["-l", "-i"], &d, &env, "trap -p DEBUG\nexit\n").unwrap();
        assert!(out.contains("': mine'") || out.contains("PS0") || out.contains("133;C"), "{out:?}");
        assert!(!out.contains("_apex_preexec"), "{out:?}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
