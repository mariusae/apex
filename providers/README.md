# Providers

apex reaches other machines through *providers*. A provider is an
executable named `apex-remote-<provider>` on the PATH, called as

```
apex-remote-<provider> DESTINATION COMMAND
```

It must run COMMAND, a single shell command line, on DESTINATION with
stdin and stdout connected, and exit with its status. That is `ssh`'s own
calling convention, and `ssh` is the built-in provider: `user@host` needs
no script. Any other destination is written `provider:name`, e.g.
`sprite:mybox`, and needs an `apex-remote-<provider>` script; `apex-remote-sprite` here is
an example. The command line is one argument (it uses `&&`, redirections
and the destination's `$HOME`), so a tool that takes argv wraps it in
`sh -c "$2"`.

That is the whole configuration: there is no configuration file. With a
provider in place, apex installs its own command and `rc` (the shell
commands run with) in `~/.apex/bin` on the destination and starts a daemon
there when you attach, from the command line

```
apex attach sprite:mybox/local
```

or from the session selector's "Remote…" entry.

`APEX_PROVIDER_<NAME>` (or `APEX_SSH`) names the program to use instead of
the one on the PATH; the tests use that.

## What apex adds to ssh, and to nothing else

The built-in `ssh` is run with a few options of apex's own, before the
destination:

```
-o ConnectTimeout=10
-o ServerAliveInterval=5 -o ServerAliveCountMax=3
-o ControlMaster=auto -o ControlPath=~/.apex/ssh/%C -o ControlPersist=60
```

A host that does not answer is given up on in ten seconds. A connection
that has died without closing (a laptop that slept, a network that
changed) ends in fifteen, and the session's link with it, which apex then
makes again. And everything apex runs on one host -- the checks before an
attach, the attach itself, the listing of its sessions -- shares one
connection, kept for a minute after its last use: one handshake and one
authentication, not one for each. The socket is in `~/.apex/ssh` (or
apex's runtime directory where a socket's path fits under it), a
directory of the user's alone. Given on the command line, the options come
before `~/.ssh/config`, which still says everything else: the key, the
port, a jump host.

Only the built-in ssh gets them. A provider script, and a program named by
`APEX_PROVIDER_<NAME>` or `APEX_SSH`, is called exactly as written -- so
`APEX_SSH=ssh` is plain ssh, with none of the above, if they are ever in
the way.

apex puts its command on a destination the first time it is reached in a
run of the app, not before every attach. What a provider writes on its
stderr is kept, and its last lines are shown where an attach that failed
says why: ssh's "Permission denied (publickey)." reaches the page of the
tab that could not connect.
