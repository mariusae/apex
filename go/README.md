# apex for Go

A Go package for writing apex tools: programs that take part in a
session, make and write windows, offer verbs in their tools menus and
answer them, and follow what others type.

```go
import "github.com/mariusae/apex/go/apex"

t, err := apex.Attach("shout", nil)
if err != nil { log.Fatal(err) }
defer t.Close()

w, _ := t.New("/tmp/shout")
t.Offer(apex.Rule{Verb: "Shout", Window: w}, func(p apex.Plumb) bool {
    w.Append(strings.ToUpper(p.Text) + "\n")
    return true
})
t.Serve(context.Background())
```

The package needs no knowledge of apex's wire protocol: it starts
`apex tool bridge NAME`, which attaches as the tool and speaks JSON on
its standard input and output, and talks to that. `apex` must be on the
path (or named in `Options`), and the tool finds its session the way
any command does, through `APEX_SOCKET` and `apexsession`, which apex
sets for everything it runs. So a tool started from a terminal in a
session, or from the profile with `&`, is in that session.

What a tool can do:

- `t.Windows()`, `t.New(name)`, `t.Open(name, line)`: the session's
  windows, a new one, a file shown.
- `w.Read()`, `w.Replace(q0, q1, text)`, `w.Append(text)`,
  `w.Select(q0, q1)`, `w.Selection()`, `w.Rename(name)`,
  `w.Set(key, value)` (what is said of it: `type`, a tool's own keys;
  read back in `Info().Meta`),
  `t.Icon(name, outline, filled)` with `w.Set("icon", name)` (what the
  window is, drawn in place of its handle where the user has icons
  shown: an SVG in outline and one filled, in one ink, simple),
  `w.SetLive(on)`, `w.Delete()`, `w.Exec(text)`: a window's text and
  state. Offsets count characters, not bytes.
- `w.SetOwner(on)`: the window is this tool's, not a file — no file
  menu in its tag, and nothing for `Del` to ask about. `w.SetClean()`
  says what it holds is what it should hold, which a tool writing a
  window says after every write, as acme's win does. `w.Tag()`,
  `w.SetTag(text)`: the user's half of the tag, what follows `|`, for a
  window to say what it is for.
- `t.Offer(rule, handler)`: a verb in the tools menu of the windows the
  rule matches (or B3 on text it matches, with `Verb` empty), answered
  by the handler, which returns whether it took it. A verb acts on the
  window's dot, `p.At`; B3 also brings what it took, `p.Sel`;
  `p.Range()` picks the one to act on. `t.Withdraw(id)`.
- A rule that says which windows it is about — `Window`, `File`,
  `Kind`, `Owner` — may take a word apex knows (`Put`, `Get`, `Del`):
  the handler returning false hands it back, and apex does with it what
  it always does. `Owner` is the tool whose window it is, `NoOwner` a
  real file. `Unlisted` keeps a verb out of the tools menu without
  taking it away, for one meant to be clicked where it stands or given
  an argument.
- `w.Watch(fn)`: edits by others to the window's body, as win follows
  typing; `t.OnRename`, `t.OnDelete`: the windows the tool made or
  watches.
- `w.Lens(face, path, label, html)`, `w.LensText(face, path, text)`: a
  lens on the window, another way to see it (a page, or text of the
  tool's), shown in its place. It is a face of that window and no
  window of its own: what comes back is a `*Window` with the window's
  `ID` and `Face` set, named after its window (`%12%preview`), and
  everything a `Window` does it does to that face. `Delete` on it takes
  the face away and what was under it shows; `Delete` on the window
  closes it, all of it. `t.OnDelete` is told of a face gone too
  (`w.Face` says which); `p.Window.Face` says which face a plumb was
  in; `w.Info().Faces` lists a window's faces, the last the one
  showing; `w.FaceOf(n)` names one by its number.
- `t.Switch(session, window)`: another session shown by the UI on this
  one, at a window there; sessions are named by id (a prefix will do)
  or label.
- `t.Errors(dir, text)`: a note in +Errors. `t.Exec(text)`: a command
  as B2 would run it. `t.Set`, `t.Setting`: settings of the tool's own.
- `t.Serve(ctx)`: runs the handlers until the session ends.

`examples/upper` is a whole tool: `Upper` in every file window,
upper-casing the selection. Run it from a terminal in a session.

A tool in Rust uses the `apex-tool` crate in-process instead; this
package and the bridge are built on the same surface.

The integration test runs against a session: set `APEX_SOCKET` (and
`APEX_BIN` if apex is not on the path) and `go test ./...`.
