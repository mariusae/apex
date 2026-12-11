// Package apex lets a program take part in an apex session as a tool:
// make and write windows, offer verbs in their tools menus, answer
// those verbs when they are used, and follow what others type.
//
// A tool attaches by name and works through the apex command, which
// must be on the path (or named in Options): the package starts
// `apex tool bridge NAME` and talks JSON to it, so nothing here depends
// on the wire protocol or the state model behind it. Text offsets count
// characters, not bytes, as apex does throughout.
//
// The shape of a tool:
//
//	t, err := apex.Attach("shout", nil)
//	...
//	defer t.Close()
//	w, err := t.New("/tmp/shout")
//	t.Offer(apex.Rule{Verb: "Shout", Window: w}, func(p apex.Plumb) bool {
//		w.Append(strings.ToUpper(p.Text) + "\n")
//		return true
//	})
//	t.Serve(context.Background())
//
// Serve runs the handlers until the session ends or the context is
// done. A handler answers within a second, or the verb is taken to be
// refused and the next rule is tried.
package apex

import (
	"bufio"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"sync"
)

// Options for Attach; the zero value takes everything from the
// environment apex sets for commands it runs (APEX_SOCKET,
// apexsession) and finds `apex` on the path.
type Options struct {
	// The daemon's socket; empty means apex's default.
	Socket string
	// The session; empty means the one this program was started in,
	// else apex's default.
	Session string
	// The apex binary; empty means "apex" on the path.
	Binary string
}

// A Tool is an attachment to a session: the program's presence there.
type Tool struct {
	name       string
	cmd        *exec.Cmd
	in         io.WriteCloser
	writeMu    sync.Mutex
	nextID     int64
	pendingMu  sync.Mutex
	pending    map[int64]chan map[string]json.RawMessage
	events     *queue
	handlersMu sync.Mutex
	handlers   map[RuleID]func(Plumb) bool
	verbs      map[string]func(Plumb) bool
	watchers   map[[2]int]func(Edit)
	onRename   func(*Window, string)
	onRelabel  func(*Window, *string)
	onDelete   func(*Window)
	onNavigate func(Navigation) NavAnswer
	onPage     func(*Window, PageEvent)
	onRequest  func(Request) Response
	session    string
	attachment int
	done       chan struct{}
	err        error
}

// Attach joins the session as the tool called name. The name is what
// rules and the session's process list know the tool by.
func Attach(name string, opts *Options) (*Tool, error) {
	if opts == nil {
		opts = &Options{}
	}
	bin := opts.Binary
	if bin == "" {
		bin = "apex"
	}
	args := []string{}
	if opts.Socket != "" {
		args = append(args, "-socket="+opts.Socket)
	}
	if opts.Session != "" {
		args = append(args, "-session="+opts.Session)
	}
	args = append(args, "tool", "bridge", name)
	cmd := exec.Command(bin, args...)
	cmd.Stderr = os.Stderr
	in, err := cmd.StdinPipe()
	if err != nil {
		return nil, err
	}
	out, err := cmd.StdoutPipe()
	if err != nil {
		return nil, err
	}
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("apex: %w", err)
	}
	t := &Tool{
		name:     name,
		cmd:      cmd,
		in:       in,
		pending:  map[int64]chan map[string]json.RawMessage{},
		events:   newQueue(),
		handlers: map[RuleID]func(Plumb) bool{},
		verbs:    map[string]func(Plumb) bool{},
		watchers: map[[2]int]func(Edit){},
		done:     make(chan struct{}),
	}
	go t.read(out)
	// the bridge says hello first, or not at all
	ev, ok := t.events.pop(t.done)
	if !ok || ev["event"] == nil {
		_ = cmd.Wait()
		return nil, errors.New("apex: the bridge did not attach (is the daemon running, and apex on the path?)")
	}
	var hello struct {
		Session    string `json:"session"`
		Attachment int    `json:"attachment"`
	}
	_ = unmarshalAll(ev, &hello)
	t.session, t.attachment = hello.Session, hello.Attachment
	return t, nil
}

// Session is the name of the session the tool is attached to.
func (t *Tool) Session() string { return t.session }

// Close detaches: the bridge exits, and with it every rule the tool
// installed and its live marks on windows.
func (t *Tool) Close() error {
	t.writeMu.Lock()
	err := t.in.Close()
	t.writeMu.Unlock()
	_ = t.cmd.Wait()
	return err
}

// read is the goroutine that takes the bridge's lines apart: answers to
// whoever waits for them, events onto the queue for Serve.
func (t *Tool) read(out io.Reader) {
	sc := bufio.NewScanner(out)
	sc.Buffer(make([]byte, 1<<20), 64<<20)
	for sc.Scan() {
		var m map[string]json.RawMessage
		if err := json.Unmarshal(sc.Bytes(), &m); err != nil {
			continue
		}
		if raw, ok := m["id"]; ok {
			var id int64
			if json.Unmarshal(raw, &id) == nil {
				t.pendingMu.Lock()
				ch := t.pending[id]
				delete(t.pending, id)
				t.pendingMu.Unlock()
				if ch != nil {
					ch <- m
				}
			}
			continue
		}
		t.events.push(m)
	}
	t.err = sc.Err()
	close(t.done)
	// nobody waits on a closed bridge
	t.pendingMu.Lock()
	for id, ch := range t.pending {
		close(ch)
		delete(t.pending, id)
	}
	t.pendingMu.Unlock()
}

// call sends one command and waits for its answer.
func (t *Tool) call(cmd string, args map[string]any, result any) error {
	t.pendingMu.Lock()
	t.nextID++
	id := t.nextID
	ch := make(chan map[string]json.RawMessage, 1)
	t.pending[id] = ch
	t.pendingMu.Unlock()
	msg := map[string]any{"id": id, "cmd": cmd}
	for k, v := range args {
		msg[k] = v
	}
	line, err := json.Marshal(msg)
	if err != nil {
		return err
	}
	t.writeMu.Lock()
	_, err = t.in.Write(append(line, '\n'))
	t.writeMu.Unlock()
	if err != nil {
		return fmt.Errorf("apex: %w", err)
	}
	reply, ok := <-ch
	if !ok {
		return errors.New("apex: the session is gone")
	}
	var okv bool
	_ = json.Unmarshal(reply["ok"], &okv)
	if !okv {
		var e string
		_ = json.Unmarshal(reply["error"], &e)
		return fmt.Errorf("apex: %s: %s", cmd, e)
	}
	if result != nil {
		return unmarshalAll(reply, result)
	}
	return nil
}

func unmarshalAll(m map[string]json.RawMessage, into any) error {
	b, err := json.Marshal(m)
	if err != nil {
		return err
	}
	return json.Unmarshal(b, into)
}

// ---- windows -------------------------------------------------------------

// A Window is a window in the session, known by its id (ids are never
// reused) -- or, with Face set, a face of that window: a lens a tool
// put on it (Lens, LensText), another body of the same window, shown in
// its place. A face is no window and has no id of its own; it is its
// window's id and its number among that window's faces. Everything a
// Window does it does to the body it names: the window's own (Face 0),
// or that face.
type Window struct {
	ID int
	// The face of window ID this is, by its number there; 0 for the
	// window's own body.
	Face int
	t    *Tool
}

// at is args with the body w names: its window, and its face if it is one.
func (w *Window) at(args map[string]any) map[string]any {
	args["window"] = w.ID
	if w.Face != 0 {
		args["face"] = w.Face
	}
	return args
}

// A FaceInfo is a face on a window, as Windows lists them: its number
// there and its name ("conversation", "preview").
type FaceInfo struct {
	Face int    `json:"face"`
	Name string `json:"name"`
}

// WindowInfo describes a window as Windows lists them.
type WindowInfo struct {
	ID int `json:"id"`
	// Where it is: a file's path, a directory's (with its slash), a
	// terminal's directory, a URL; empty for a window not yet given one.
	Path string `json:"path"`
	// Words beside the path (a terminal's title, a tool's name for its
	// pane); nil for none.
	Label *string `json:"label"`
	// How the work behind it stands; nil for none.
	Status *Status `json:"status"`
	// file, dir, term, errors, web or preview.
	Kind string `json:"kind"`
	// Never saved and never dirty (an errors window, a tool's pane).
	Scratch bool `json:"scratch"`
	// A process is behind it (a shell's, a tool's).
	Live bool `json:"live"`
	// It holds text its file has not had (what Del asks about).
	Dirty bool `json:"dirty"`
	// Put away in the stash: open, and in no column.
	Stashed bool `json:"stashed"`
	// All that is said of it, a value under a key (Window.Set): its
	// label and the tool that owns it among them.
	Meta map[string]string `json:"meta"`
	// What kind of text it holds: what it says under "type", else its
	// name's suffix; "" for neither.
	Type string `json:"type"`
	// The faces on it, as they were put on: the last is the one
	// showing. What is said above is the window's own body's, whatever
	// shows.
	Faces []FaceInfo `json:"faces"`
}

// Windows lists the session's windows.
func (t *Tool) Windows() ([]WindowInfo, error) {
	var r struct {
		Windows []WindowInfo `json:"windows"`
	}
	if err := t.call("windows", nil, &r); err != nil {
		return nil, err
	}
	return r.Windows, nil
}

// Window is the window with this id, for a tool that learned the id
// elsewhere (a plumb, Windows).
func (t *Tool) Window(id int) *Window { return &Window{ID: id, t: t} }

// FaceOf is face number face of the window: for a tool that learned
// the number elsewhere (Windows).
func (w *Window) FaceOf(face int) *Window { return &Window{ID: w.ID, Face: face, t: w.t} }

// body is the body an event says it happened in.
func (t *Tool) body(id, face int) *Window { return &Window{ID: id, Face: face, t: t} }

// Info describes the window now.
func (w *Window) Info() (WindowInfo, error) {
	var r struct {
		Window WindowInfo `json:"window"`
	}
	err := w.t.call("window", w.at(map[string]any{}), &r)
	return r.Window, err
}

// New makes a new, empty window for the file at path, in the last
// column: Put writes it there.
func (t *Tool) New(path string) (*Window, error) {
	return t.newWindow(map[string]any{"path": path})
}

// NewScratch makes a new, empty scratch window at path (a directory, or
// a file it is about), labelled: the tool's own pane, never saved and
// never dirty.
func (t *Tool) NewScratch(path, label string) (*Window, error) {
	args := map[string]any{"path": path, "scratch": true}
	if label != "" {
		args["label"] = label
	}
	return t.newWindow(args)
}

// NewDiagnostic makes a new diagnostic window at path, labelled: the
// tool's report on how things stand (its errors, a server's diagnostics
// and state), a scratch window made stashed as an +Errors window is,
// what is new in it said in a toast, its progress (SetStatus) shown on
// its card in the stash.
func (t *Tool) NewDiagnostic(path, label string) (*Window, error) {
	args := map[string]any{"path": path, "scratch": true, "diagnostic": true}
	if label != "" {
		args["label"] = label
	}
	return t.newWindow(args)
}

func (t *Tool) newWindow(args map[string]any) (*Window, error) {
	var r struct {
		Window int `json:"window"`
	}
	if err := t.call("new", args, &r); err != nil {
		return nil, err
	}
	return &Window{ID: r.Window, t: t}, nil
}

// NewPage makes a window showing html as a page, in the last column, at
// path (the file or directory it is about; relative links resolve
// there), labelled. Writing to the window rewrites the page.
func (t *Tool) NewPage(path, label, html string) (*Window, error) {
	args := map[string]any{"path": path, "html": html}
	if label != "" {
		args["label"] = label
	}
	var r struct {
		Window int `json:"window"`
	}
	if err := t.call("page", args, &r); err != nil {
		return nil, err
	}
	return &Window{ID: r.Window, t: t}, nil
}

// Diff shows text, a unified diff (what diff -u or git diff writes), as
// one: its text in a window that apex draws as the diff it is, each file
// under its name, the old beside the new where there is the room, each
// line's number a way into its file at that line. The paths in the diff
// are taken under dir (the bridge's own directory when dir is empty); the
// window is a scratch one at DIR labelled Diff, made the first time and
// written over after that.
func (t *Tool) Diff(text, dir string) (*Window, error) {
	args := map[string]any{"text": text}
	if dir != "" {
		args["dir"] = dir
	}
	var r struct {
		Window int `json:"window"`
	}
	if err := t.call("diff", args, &r); err != nil {
		return nil, err
	}
	return &Window{ID: r.Window, t: t}, nil
}

// Open shows the file (or directory) of this name, opening it if it is
// not open, at line (1-based) when line is not 0.
func (t *Tool) Open(name string, line int) (*Window, error) {
	args := map[string]any{"name": name}
	if line > 0 {
		args["line"] = line
	}
	var r struct {
		Window int `json:"window"`
	}
	if err := t.call("open", args, &r); err != nil {
		return nil, err
	}
	return &Window{ID: r.Window, t: t}, nil
}

// Exec runs text as a command in the session, as B2 on it in the top
// row would: a builtin (Newcol, Exit), or a shell command on the host.
func (t *Tool) Exec(text string) error {
	return t.call("exec", map[string]any{"text": text}, nil)
}

// Snarf puts text in the snarf buffer, where Paste and Send find it, and
// on the clipboard of every UI on the session.
func (t *Tool) Snarf(text string) error {
	return t.call("snarf", map[string]any{"text": text}, nil)
}

// Errors appends text to the +Errors window of dir (the session's when
// dir is empty), where tools say things.
func (t *Tool) Errors(dir, text string) error {
	args := map[string]any{"text": text}
	if dir != "" {
		args["dir"] = dir
	}
	return t.call("errors", args, nil)
}

// Output puts text in the output window of dir (the session's when dir
// is empty) as an entry there under title, which says what it answers
// as a command would be written: what the user asked the tool for,
// which is put on screen and kept. Errors is for what went wrong or is
// worth a note, which is shown in passing.
func (t *Tool) Output(dir, title, text string) error {
	args := map[string]any{"title": title, "text": text}
	if dir != "" {
		args["dir"] = dir
	}
	return t.call("output", args, nil)
}

// Switch shows another session, at the window with this id there when
// window is not 0. The session is named by its id, a unique prefix of
// it, or its label. The UI showing this session switches to it.
func (t *Tool) Switch(session string, window int) error {
	args := map[string]any{"session": session}
	if window != 0 {
		args["window"] = window
	}
	return t.call("switch", args, nil)
}

// Icon gives the session an icon set called name (a word): a drawing in
// outline and, for a window holding something not yet saved or sent, one
// filled ("" for none: the outline is marked then). Each is an SVG in one
// ink -- only where it has ink is read -- and is shown a dozen points
// across, so the simpler the better. A window takes it by name:
// w.Set("icon", name). It says what the window is, where the user has
// icons shown in place of handles; how its work stands is SetStatus's.
func (t *Tool) Icon(name, outline, filled string) error {
	args := map[string]any{"name": name, "outline": outline}
	if filled != "" {
		args["filled"] = filled
	}
	return t.call("icon", args, nil)
}

// Set records a setting of the tool's own (gone when it detaches).
func (t *Tool) Set(key, value string) error {
	return t.call("set", map[string]any{"key": key, "value": value}, nil)
}

// Setting reads a setting: the tool's own, else the session's; the
// bool says whether one is set.
func (t *Tool) Setting(key string) (string, bool, error) {
	var r struct {
		Value *string `json:"value"`
	}
	if err := t.call("setting", map[string]any{"key": key}, &r); err != nil {
		return "", false, err
	}
	if r.Value == nil {
		return "", false, nil
	}
	return *r.Value, true, nil
}

// End, as an offset to Replace, means the end of the text.
const End = -1

// Read returns the window's whole text.
func (w *Window) Read() (string, error) {
	var r struct {
		Text string `json:"text"`
	}
	if err := w.t.call("read", w.at(map[string]any{}), &r); err != nil {
		return "", err
	}
	return r.Text, nil
}

// Lens makes a page of html a lens on the window (DESIGN.md "Lenses"):
// a face of it, shown in its place over whatever it showed, until the
// face is taken away (Delete on it), the window goes, or the tool does.
// face is what this way of seeing the window is called ("preview",
// "conversation": lower case letters, digits and hyphens): the lens is
// named by it after its window, %12%preview. "" is "lens". What comes
// back is the face: a Window that names it, with no id of its own.
func (w *Window) Lens(face, path, label, html string) (*Window, error) {
	args := map[string]any{"base": w.ID, "path": path, "html": html}
	if face != "" {
		args["face"] = face
	}
	if label != "" {
		args["label"] = label
	}
	var r struct {
		Window int `json:"window"`
		Face   int `json:"face"`
	}
	if err := w.t.call("lens", args, &r); err != nil {
		return nil, err
	}
	return &Window{ID: r.Window, Face: r.Face, t: w.t}, nil
}

// SetInput gives the window an input strip with text in it, the caret
// at its end: text the user writes there and sends (Send, ⌘↩ in the
// strip) for the tool to take.
func (w *Window) SetInput(text string) error {
	return w.t.call("input", w.at(map[string]any{"text": text}), nil)
}

// NoInput takes the window's input strip away.
func (w *Window) NoInput() error {
	return w.t.call("input", w.at(map[string]any{"text": nil}), nil)
}

// An OutlineItem is one of a text's outline's items: how deep (1 the
// top), its title, and where it is in the text (a character offset).
// ID is what the item is addressed by as a section of the text (@ID in
// the Edit language), which its tool keeps the same while the text
// changes; left empty, the item has its place in the outline, from 1.
// End is where the item's extent ends, when the tool knows (a
// function's body's end); left 0, it runs to the next item at its level
// or a shallower one. Crop is where its title is cut when it is too long
// for its row in the list: CropEnd (the default: prose, a command),
// CropStart (a path, which says most by its end) or CropMiddle.
type OutlineItem struct {
	Level int    `json:"level"`
	Title string `json:"title"`
	At    int    `json:"at"`
	ID    string `json:"id,omitempty"`
	End   int    `json:"end,omitempty"`
	Crop  string `json:"crop,omitempty"`
}

// Where an outline item's title is cut when it does not fit its row.
const (
	CropEnd    = "end"
	CropStart  = "start"
	CropMiddle = "middle"
)

// An OutlineShow is how a tool would have its outline's list shown. The
// means are apex's and the choice the tool's, which knows what its
// entries are. Lead is what the titles begin with that need be said
// once (the directory a diff's files share): a title that begins with it
// is listed without it, and it is shown once over the list; the title is
// still the whole of it to a search or an address. Wide has the list
// made as wide as its longest title needs, where there is the room.
type OutlineShow struct {
	Lead string `json:"lead,omitempty"`
	Wide bool   `json:"wide,omitempty"`
}

// SetOutline gives the window's text an outline, its items in order, each
// at a place that moves with the edits; nil takes it away. The client
// shows it down the window's scrollbar.
func (w *Window) SetOutline(items []OutlineItem) error {
	var v any
	if items != nil {
		v = items
	}
	return w.t.call("outline", w.at(map[string]any{"items": v}), nil)
}

// SetOutlineShown is SetOutline with how the list is to be shown.
func (w *Window) SetOutlineShown(items []OutlineItem, show OutlineShow) error {
	var v any
	if items != nil {
		v = items
	}
	return w.t.call("outline", w.at(map[string]any{"items": v, "show": show}), nil)
}

// LensText makes text of the tool's, a scratch buffer at path, a lens on
// the window: a face of it called face (as Lens names one), shown in its
// place until the face is taken away, the window goes, or the tool does.
// Replace rewrites it.
func (w *Window) LensText(face, path, text string) (*Window, error) {
	args := map[string]any{"base": w.ID, "path": path, "text": text}
	if face != "" {
		args["face"] = face
	}
	var r struct {
		Window int `json:"window"`
		Face   int `json:"face"`
	}
	if err := w.t.call("lens_text", args, &r); err != nil {
		return nil, err
	}
	return &Window{ID: r.Window, Face: r.Face, t: w.t}, nil
}

// An OutlineAt is where an outline's entry is, in its window's terms:
// one of a place in the text, a history line of the terminal, or the
// page's nth entry.
type OutlineAt struct {
	Text *int `json:"text,omitempty"`
	Term *int `json:"term,omitempty"`
	Page *int `json:"page,omitempty"`
}

// An OutlineEntry is one of a window's outline's entries, whatever its
// body: a symbol a tool gave a text, a terminal's command (Detail its
// when and how long, Failed if it did), a page's heading. ID is what
// it is addressed by as a section (NAME:@ID).
type OutlineEntry struct {
	Level  int       `json:"level"`
	Title  string    `json:"title"`
	Detail string    `json:"detail,omitempty"`
	Failed bool      `json:"failed"`
	At     OutlineAt `json:"at"`
	ID     string    `json:"id,omitempty"`
	Crop   string    `json:"crop,omitempty"`
}

// Outline is the window's outline, as its scrollbar shows it, and the
// index of the entry it is showing (-1 when unknown: a page's); nil
// when it has none.
func (w *Window) Outline() ([]OutlineEntry, int, error) {
	var r struct {
		Entries []OutlineEntry `json:"entries"`
		Current *int           `json:"current"`
	}
	if err := w.t.call("outline_of", w.at(map[string]any{}), &r); err != nil {
		return nil, -1, err
	}
	cur := -1
	if r.Current != nil {
		cur = *r.Current
	}
	return r.Entries, cur, nil
}

// Reveal shows the window at one of its outline's entries, on every
// client.
func (w *Window) Reveal(at OutlineAt) error {
	return w.t.call("reveal", w.at(map[string]any{"at": at}), nil)
}

// TakeInput takes the text in the window's input strip, leaving it empty.
func (w *Window) TakeInput() (string, error) {
	var r struct {
		Text string `json:"text"`
	}
	if err := w.t.call("take_input", w.at(map[string]any{}), &r); err != nil {
		return "", err
	}
	return r.Text, nil
}

// TermSend types text into the window's terminal as a paste; a final
// newline is the Enter key.
func (w *Window) TermSend(text string) error {
	return w.t.call("term_send", w.at(map[string]any{"text": text}), nil)
}

// A Change is one range of several replaced at once (Edits).
type Change struct {
	Q0   int    `json:"q0"`
	Q1   int    `json:"q1"`
	Text string `json:"text"`
}

// Edits replaces several ranges at once, each in the text as it stands
// now, in order and apart: one undo step, and all or nothing.
func (w *Window) Edits(edits []Change) error {
	return w.t.call("edits", w.at(map[string]any{"edits": edits}), nil)
}

// Selection returns the window's selection (dot) as character offsets.
func (w *Window) Selection() (q0, q1 int, err error) {
	var r struct {
		Q0 int `json:"q0"`
		Q1 int `json:"q1"`
	}
	if err := w.t.call("selection", w.at(map[string]any{}), &r); err != nil {
		return 0, 0, err
	}
	return r.Q0, r.Q1, nil
}

// Replace replaces the characters [q0, q1) with text; End for either
// means the end of the text, so Replace(End, End, s) appends.
func (w *Window) Replace(q0, q1 int, text string) error {
	return w.t.call("write", w.at(map[string]any{"q0": q0, "q1": q1, "text": text}), nil)
}

// Append adds text at the end.
func (w *Window) Append(text string) error { return w.Replace(End, End, text) }

// Select sets the window's selection.
func (w *Window) Select(q0, q1 int) error {
	return w.t.call("select", w.at(map[string]any{"q0": q0, "q1": q1}), nil)
}

// Show brings the text at character offset at into view: the window is
// scrolled only if at is off screen. Nothing else moves: not the
// selection, not the mouse, not the back stack. A tool keeping a line
// it changed in sight wants this, where Open would jump the user there.
func (w *Window) Show(at int) error {
	return w.t.call("show", w.at(map[string]any{"at": at}), nil)
}

// ShowLine is Show at the start of line n (1-based).
func (w *Window) ShowLine(n int) error {
	return w.t.call("show", w.at(map[string]any{"line": n}), nil)
}

// Line returns the character range [q0, q1) of line n (1-based), the
// newline excluded.
func (w *Window) Line(n int) (q0, q1 int, err error) {
	var r struct {
		Q0 int `json:"q0"`
		Q1 int `json:"q1"`
	}
	if err := w.t.call("line", w.at(map[string]any{"line": n}), &r); err != nil {
		return 0, 0, err
	}
	return r.Q0, r.Q1, nil
}

// Rename puts the window somewhere else: a text window's file renamed
// (nothing is written until Put), a terminal's directory.
func (w *Window) Rename(path string) error {
	return w.t.call("rename", w.at(map[string]any{"path": path}), nil)
}

// Set says value of the window under key (a word of letters, digits,
// ".", "-" and "_"; a tool's own keys best under its name, "agent.thread");
// "" takes back what was said. "type" says what kind of text the window
// holds where its name has no suffix to say it ("md": View draws it as a
// document). Kept with the window; read back in Info().Meta, by apex win
// get, and asked by a rule (apex plumb rule add -says).
func (w *Window) Set(key, value string) error {
	args := w.at(map[string]any{"key": key})
	if value != "" {
		args["value"] = value
	}
	return w.t.call("set", args, nil)
}

// SetLabel gives the window words beside its path; "" takes them away.
func (w *Window) SetLabel(label string) error {
	args := w.at(map[string]any{})
	if label != "" {
		args["label"] = label
	}
	return w.t.call("label", args, nil)
}

// Tag is the window's tag's text: the user's words. The path, the label
// and apex's verbs (Del, Snarf, Undo, Put and the rest) are drawn before
// it from the window's state, and are not in it.
func (w *Window) Tag() (string, error) {
	var r struct {
		Text string `json:"text"`
	}
	if err := w.t.call("tag", w.at(map[string]any{}), &r); err != nil {
		return "", err
	}
	return r.Text, nil
}

// SetTag writes it: text, and nothing that was there is put back, Look
// included, so a tool furnishing its window's tag says the whole of it
// ("Look Send"). It is the window
// saying what it is for, and the place for a verb that wants to be
// clicked without going by way of the tools menu.
func (w *Window) SetTag(text string) error {
	return w.t.call("settag", w.at(map[string]any{"text": text}), nil)
}

// Status is how the work behind a window stands, as a program says its
// own in the Program Status Protocol (OSC 7501).
type Status struct {
	// idle, working, done, blocked or error.
	State string `json:"state"`
	// What a blocked one waits on: permission, question or auth; "" for
	// none.
	Kind string `json:"kind,omitempty"`
	// How far along, in percent, when working or blocked; nil when it
	// does not say.
	Progress *int `json:"progress,omitempty"`
	// What it says beside the window's label and in the sidebar.
	Msg string `json:"msg,omitempty"`
}

// SetStatus says how the work behind the window stands: working, its
// handle turning (its circle filled as far as Progress says); done,
// blocked or error, asking for the user; its Msg beside the label and
// in the sidebar, with how long it has stood. It holds while the tool is
// attached.
func (w *Window) SetStatus(s Status) error {
	args := w.at(map[string]any{"state": s.State})
	if s.Kind != "" {
		args["kind"] = s.Kind
	}
	if s.Progress != nil {
		args["progress"] = min(max(*s.Progress, 0), 100)
	}
	if s.Msg != "" {
		args["msg"] = s.Msg
	}
	return w.t.call("status", args, nil)
}

// ClearStatus takes the window's status away: it says nothing.
func (w *Window) ClearStatus() error {
	return w.t.call("status", w.at(map[string]any{}), nil)
}

// Notify asks for the user's attention about the window: its handle shows
// it, the session's handle and its tab take the notification colour, and a
// click on the session's handle takes the user to the oldest notified
// window. A window has one notification at a time; raising it again keeps
// its place in the queue. It goes when the tool retracts it, when the user
// takes it or uses the window, when the window goes, or when the tool
// detaches.
func (w *Window) Notify() error {
	return w.t.call("notify", w.at(map[string]any{}), nil)
}

// Unnotify retracts the window's notification, if this tool raised one.
func (w *Window) Unnotify() error {
	return w.t.call("unnotify", w.at(map[string]any{}), nil)
}

// Notified reports whether the window is still notified: false once the
// notification has been retracted, or the user has taken it or used the
// window.
func (w *Window) Notified() (bool, error) {
	var r struct {
		On bool `json:"on"`
	}
	if err := w.t.call("notified", w.at(map[string]any{}), &r); err != nil {
		return false, err
	}
	return r.On, nil
}

// SetLive marks the window as having this tool behind it: its handle
// shows so, and Del does not ask about unsaved text. The mark goes when
// the tool detaches.
func (w *Window) SetLive(on bool) error {
	return w.t.call("live", w.at(map[string]any{"on": on}), nil)
}

// SetOwner claims the window as this tool's: the tool made it and
// writes it, so what is in it is the tool's doing and not a file's
// contents. The tag loses its file menu — no Undo, Redo, Put or Get —
// and Del asks nothing, as acme does for as long as a program holds a
// window's event file. A rule may name the owner (Rule.Owner) to speak
// to one tool's windows and no others. The claim ends when the tool
// detaches, or with false. It is not SetLive or SetStatus, which come
// and go with the work: a window is owned for as long as its tool is
// there.
func (w *Window) SetOwner(on bool) error {
	return w.t.call("own", w.at(map[string]any{"on": on}), nil)
}

// SetClean says the window holds what it should hold: the handle stops
// saying otherwise and Del stops asking. A window a tool writes is
// dirtied by the writing, and this is how it says the writing was the
// point — acme's `ctl clean`, which win writes after every write of its
// own. What the reader types afterwards makes it dirty again, which is
// then worth saying: it is theirs, and has not been acted on.
func (w *Window) SetClean() error {
	return w.t.call("clean", w.at(map[string]any{}), nil)
}

// Delete closes the window (Del there), all of it, whatever face it
// shows. On a face it takes the face away, and what was under it shows.
func (w *Window) Delete() error {
	return w.t.call("delete", w.at(map[string]any{}), nil)
}

// Exec runs text as a command in the window, as B2 on it there would.
func (w *Window) Exec(text string) error {
	return w.t.call("exec", w.at(map[string]any{"text": text}), nil)
}

// An Edit is a change someone else made to a watched window's body.
type Edit struct {
	Window *Window
	// Q0 is where it happened, Nd how many characters were deleted
	// there, Text what was inserted, in the text as the tool last saw it.
	Q0, Nd int
	Text   string
}

// Watch reports edits by others to the window's body, to fn from
// Serve, in order.
func (w *Window) Watch(fn func(Edit)) error {
	w.t.handlersMu.Lock()
	w.t.watchers[[2]int{w.ID, w.Face}] = fn
	w.t.handlersMu.Unlock()
	return w.t.call("watch", w.at(map[string]any{}), nil)
}

// Unwatch stops the reports.
func (w *Window) Unwatch() error {
	w.t.handlersMu.Lock()
	delete(w.t.watchers, [2]int{w.ID, w.Face})
	w.t.handlersMu.Unlock()
	return w.t.call("unwatch", w.at(map[string]any{}), nil)
}

// OnRename is told, from Serve, when a window the tool made, opened or
// watches is somewhere else by someone else's doing (a shell's cd, a Put
// under a new path, the user's rename); the tool's own Rename is not
// told.
func (t *Tool) OnRename(fn func(w *Window, path string)) { t.onRename = fn }

// OnRelabel is told, from Serve, when such a window's label changes by
// someone else's doing (a terminal's title); nil for none.
func (t *Tool) OnRelabel(fn func(w *Window, label *string)) { t.onRelabel = fn }

// OnDelete is told, from Serve, when such a window is deleted, and
// when a face the tool put on a window is gone (taken away, or its
// window closed): w.Face says which.
func (t *Tool) OnDelete(fn func(w *Window)) { t.onDelete = fn }

// A Navigation is a link followed in a page the tool owns.
type Navigation struct {
	Window *Window
	URL    string
}

// A NavAnswer says where a followed link goes.
type NavAnswer struct {
	kind, url string
}

var (
	// Allow: there, as followed.
	Allow = NavAnswer{kind: "allow"}
	// Handled: nowhere; the tool has done what it means (opened a
	// file in apex, given the address to the system).
	Handled = NavAnswer{kind: "handled"}
	// Default: what the link would do with no owner to ask.
	Default = NavAnswer{kind: "default"}
)

// Redirect: somewhere else instead.
func Redirect(url string) NavAnswer { return NavAnswer{kind: "redirect", url: url} }

// A PageEvent is something that happened in a page the tool owns. What
// is "navigated" (URL), "loading" (Started), "title" (Title),
// "message" (Message: what the page's script sent, as JSON) or
// "scrolled" (Line: the source line of the mark at a buffer page's top;
// End: whether it is at its end).
type PageEvent struct {
	What    string          `json:"what"`
	URL     string          `json:"url"`
	Started bool            `json:"started"`
	Title   string          `json:"title"`
	Message json.RawMessage `json:"message"`
	Line    int             `json:"line"`
	End     bool            `json:"end"`
}

// A Request asks for something the tool serves: what a page at
// tool://NAME/... loads (a page via the tool).
type Request struct {
	Method string
	// URL is the whole address; Path the part after the tool's name,
	// with its query.
	URL, Path string
	Headers   [][2]string
	Body      []byte
}

// A Response answers a Request.
type Response struct {
	Status  int
	Headers [][2]string
	Body    []byte
}

// Post says msg (anything that marshals to JSON) to the script of this
// page, which the tool owns: its apex.onmessage is handed it.
func (w *Window) Post(msg any) error {
	return w.t.call("post", w.at(map[string]any{"message": msg}), nil)
}

// HandleRequests has the tool serve what its pages load, from Serve:
// each request for tool://NAME/... (NAME the tool's own) is answered
// by fn. With no fn a request is answered 404.
func (t *Tool) HandleRequests(fn func(Request) Response) { t.onRequest = fn }

// HandlePages has the tool handle the pages it owns, from Serve: nav
// answers where each followed link goes (nil: Default), and page is
// told what happens in them (nil: nothing). Before this, a link does
// what it would with no owner.
func (t *Tool) HandlePages(nav func(Navigation) NavAnswer, page func(w *Window, e PageEvent)) error {
	t.onNavigate, t.onPage = nav, page
	return t.call("pages", nil, nil)
}

// ---- rules and verbs -------------------------------------------------------

// A Rule says where a verb of the tool's is offered. The zero value
// offers it everywhere; each field set narrows that.
type Rule struct {
	// The verb: a word offered in the tools menu of matching windows and
	// run by B2 wherever it is written, a tag or the menu alike. Empty
	// means plumb: B3 (Look) on text the rule matches goes to the tool.
	//
	// A word apex knows (Put, Get, Del, any built-in) may be taken as
	// well, so long as the rule says which windows it is about, through
	// Window, File or Kind. The handler returning true means the word
	// meant what the tool says; returning false hands it back, and apex
	// does with it what it always does.
	Verb string
	// A regexp the plumbed text (or the verb's arguments) must match
	// whole; its groups arrive in Plumb.Groups.
	Text string
	// A regexp the window's name must match.
	File string
	// A regexp the name of the tool that owns the window
	// (Window.SetOwner) must match: `win-.*` for any win's window.
	// A window no tool owns is owned by nobody, and its owner's name
	// is the empty one, so NoOwner is what says a rule is about real
	// files and not a tool's windows. Empty means the rule does not
	// care either way.
	Owner string
	// file, dir, term, errors or page.
	Kind string
	// This one window only, whatever its name.
	Window *Window
	// Higher goes first among rules that match; 0 is usual.
	Priority int
	// The verb is no word in the tools menu. It still runs when B2
	// takes it — from the tag, from the window's own text, from
	// `apex exec` — so this is for a verb that wants a place (a word
	// the tool wrote into its window, to be clicked where it stands)
	// or an argument (`Mode plan`), and would only crowd the menu.
	Unlisted bool
	// The verb is drawn in the tag of each window the rule applies to,
	// after apex's own words and before the user's, where the user
	// cannot erase it: the words a tool's window always has.
	Tag bool
	// The verb puts a lens of this name on the window ("preview",
	// "conversation"): every window the rule applies to has that lens,
	// and its tag says so -- lit while it is on, quiet while it is not
	// -- and a press there runs the verb, or takes the face away. Its
	// icon is the set "lens-NAME" (Tool.Icon), where the tool gives one.
	Lens string
	// The command that starts this tool when none of its name is
	// attached (Plan 9's plumb client): what the rule matched waits for
	// it. Such a rule is for OfferLasting, which outlives the tool.
	Start string
}

// NoOwner is the Owner of a window no tool owns: a real file, and not
// a window a tool made and writes.
const NoOwner = "^$"

// A RuleID names an installed rule.
type RuleID int

// A Plumb is a use of one of the tool's rules: the verb run, or text
// plumbed, in a window.
type Plumb struct {
	Rule RuleID
	Verb string
	// The verb's arguments, or the text plumbed.
	Text string
	// The window's directory, where relative names resolve.
	Dir string
	// The window it happened in; nil from the top row.
	Window *Window
	// The Text regexp's groups, $0 first.
	Groups []string
	// At is where it happened in the window's body: for a verb, the
	// window's dot (the selection, or the insertion point); for B3, the
	// pointer. Sel is what B3 took, the text swept or expanded; nil for
	// a verb. Range picks the one to act on.
	At, Sel *Span
	// Word is, for a verb B2 took from the window's body, where the
	// word was: a word in a list acts on the item it is in, wherever
	// dot is. Nil from the tag, or typed.
	Word *Span
}

// Range is the text a handler should act on: what B3 took when there
// is such a thing, else the window's dot; ok is false when there is
// neither, or it is empty.
func (p Plumb) Range() (q0, q1 int, ok bool) {
	for _, s := range []*Span{p.Sel, p.At} {
		if s != nil && s.Q1 > s.Q0 {
			return s.Q0, s.Q1, true
		}
	}
	return 0, 0, false
}

// A Span is a range of characters in a window's body.
type Span struct {
	Q0 int `json:"q0"`
	Q1 int `json:"q1"`
}

// Offer installs a rule answered by handle, which runs from Serve and
// returns whether the tool took it (false lets the next rule try, and,
// for a word apex knows, apex's own meaning of it last of all). It must
// return within a second for plumbed text and within ten for a verb;
// returning nothing at all is a failure rather than a refusal, and a
// word apex knows does not fall through after one.
func (t *Tool) Offer(r Rule, handle func(Plumb) bool) (RuleID, error) {
	id, err := t.offer(r, false)
	if err != nil {
		return 0, err
	}
	t.handlersMu.Lock()
	t.handlers[id] = handle
	t.handlersMu.Unlock()
	return id, nil
}

// OfferLasting installs a rule as the session's own: it stays when the
// tool goes, and with Start it starts the tool again when next it
// matches. What it brings goes to HandleVerb's handler for its verb.
func (t *Tool) OfferLasting(r Rule) (RuleID, error) {
	return t.offer(r, true)
}

// HandleVerb answers a verb, or plumbed text when verb is empty, for
// any rule that sends it to this tool and was not offered with a
// handler of its own: the session's rules that start the tool, and
// those it offered lasting.
func (t *Tool) HandleVerb(verb string, handle func(Plumb) bool) {
	if verb == "" {
		verb = "plumb"
	}
	t.handlersMu.Lock()
	t.verbs[verb] = handle
	t.handlersMu.Unlock()
}

func (t *Tool) offer(r Rule, lasting bool) (RuleID, error) {
	args := map[string]any{}
	if r.Verb != "" {
		args["verb"] = r.Verb
	}
	if r.Text != "" {
		args["text"] = r.Text
	}
	if r.File != "" {
		args["file"] = r.File
	}
	if r.Owner != "" {
		args["owner"] = r.Owner
	}
	if r.Kind != "" {
		args["kind"] = r.Kind
	}
	if r.Window != nil {
		r.Window.at(args)
	}
	if r.Priority != 0 {
		args["priority"] = r.Priority
	}
	if r.Unlisted {
		args["unlisted"] = true
	}
	if r.Tag {
		args["tag"] = true
	}
	if r.Lens != "" {
		args["lens"] = r.Lens
	}
	if r.Start != "" {
		args["start"] = r.Start
	}
	if lasting {
		args["lasting"] = true
	}
	var res struct {
		Rule int `json:"rule"`
	}
	if err := t.call("rule", args, &res); err != nil {
		return 0, err
	}
	return RuleID(res.Rule), nil
}

// Withdraw removes a rule.
func (t *Tool) Withdraw(id RuleID) error {
	t.handlersMu.Lock()
	delete(t.handlers, id)
	t.handlersMu.Unlock()
	return t.call("unrule", map[string]any{"rule": int(id)}, nil)
}

// Serve runs the tool's handlers as things happen, until the context
// is done, the session ends, or the bridge is gone. It returns nil
// when the session ended cleanly.
func (t *Tool) Serve(ctx context.Context) error {
	for {
		var ev map[string]json.RawMessage
		var ok bool
		popped := make(chan struct{})
		go func() {
			ev, ok = t.events.pop(t.done)
			close(popped)
		}()
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-popped:
		}
		if !ok {
			return t.err
		}
		var kind string
		_ = json.Unmarshal(ev["event"], &kind)
		switch kind {
		case "bye":
			return nil
		case "plumb":
			var p struct {
				Plumb  int      `json:"plumb"`
				Rule   int      `json:"rule"`
				Verb   string   `json:"verb"`
				Text   string   `json:"text"`
				Dir    string   `json:"dir"`
				Window *int     `json:"window"`
				Face   int      `json:"face"`
				Groups []string `json:"groups"`
				At     *Span    `json:"at"`
				Sel    *Span    `json:"sel"`
				Word   *Span    `json:"word"`
			}
			_ = unmarshalAll(ev, &p)
			t.handlersMu.Lock()
			h := t.handlers[RuleID(p.Rule)]
			if h == nil {
				h = t.verbs[p.Verb]
			}
			t.handlersMu.Unlock()
			taken := false
			if h != nil {
				pl := Plumb{Rule: RuleID(p.Rule), Verb: p.Verb, Text: p.Text, Dir: p.Dir, Groups: p.Groups, At: p.At, Sel: p.Sel, Word: p.Word}
				if p.Window != nil {
					pl.Window = t.body(*p.Window, p.Face)
				}
				taken = h(pl)
			}
			_ = t.call("ack", map[string]any{"plumb": p.Plumb, "ok": taken}, nil)
		case "edit":
			var e struct {
				Window int    `json:"window"`
				Face   int    `json:"face"`
				Q0     int    `json:"q0"`
				Nd     int    `json:"nd"`
				Text   string `json:"text"`
			}
			_ = unmarshalAll(ev, &e)
			t.handlersMu.Lock()
			fn := t.watchers[[2]int{e.Window, e.Face}]
			t.handlersMu.Unlock()
			if fn != nil {
				fn(Edit{Window: t.body(e.Window, e.Face), Q0: e.Q0, Nd: e.Nd, Text: e.Text})
			}
		case "renamed":
			var r struct {
				Window int    `json:"window"`
				Path   string `json:"path"`
			}
			_ = unmarshalAll(ev, &r)
			if t.onRename != nil {
				t.onRename(t.Window(r.Window), r.Path)
			}
		case "relabeled":
			var r struct {
				Window int     `json:"window"`
				Label  *string `json:"label"`
			}
			_ = unmarshalAll(ev, &r)
			if t.onRelabel != nil {
				t.onRelabel(t.Window(r.Window), r.Label)
			}
		case "navigate":
			var n struct {
				Navigation int    `json:"navigation"`
				Window     int    `json:"window"`
				Face       int    `json:"face"`
				URL        string `json:"url"`
			}
			_ = unmarshalAll(ev, &n)
			answer := Default
			if t.onNavigate != nil {
				answer = t.onNavigate(Navigation{Window: t.body(n.Window, n.Face), URL: n.URL})
			}
			args := map[string]any{"navigation": n.Navigation, "answer": answer.kind}
			if answer.url != "" {
				args["url"] = answer.url
			}
			_ = t.call("navigation", args, nil)
		case "request":
			var r struct {
				Stream  int         `json:"stream"`
				Method  string      `json:"method"`
				URL     string      `json:"url"`
				Path    string      `json:"path"`
				Headers [][2]string `json:"headers"`
				Body    *string     `json:"body"`
				Body64  *string     `json:"body64"`
			}
			_ = unmarshalAll(ev, &r)
			req := Request{Method: r.Method, URL: r.URL, Path: r.Path, Headers: r.Headers}
			if r.Body != nil {
				req.Body = []byte(*r.Body)
			} else if r.Body64 != nil {
				req.Body, _ = base64.StdEncoding.DecodeString(*r.Body64)
			}
			resp := Response{Status: 404, Body: []byte("not served")}
			if t.onRequest != nil {
				resp = t.onRequest(req)
			}
			if resp.Status == 0 {
				resp.Status = 200
			}
			_ = t.call("respond", map[string]any{"stream": r.Stream, "status": resp.Status, "headers": resp.Headers, "body64": base64.StdEncoding.EncodeToString(resp.Body)}, nil)
		case "page":
			var p struct {
				Window int `json:"window"`
				Face   int `json:"face"`
				PageEvent
			}
			_ = unmarshalAll(ev, &p)
			if t.onPage != nil {
				t.onPage(t.body(p.Window, p.Face), p.PageEvent)
			}
		case "deleted":
			var d struct {
				Window int `json:"window"`
			}
			_ = unmarshalAll(ev, &d)
			t.handlersMu.Lock()
			delete(t.watchers, [2]int{d.Window, 0})
			t.handlersMu.Unlock()
			if t.onDelete != nil {
				t.onDelete(t.Window(d.Window))
			}
		case "unfaced":
			// a face of ours gone: taken away, or its window closed
			var d struct {
				Window int `json:"window"`
				Face   int `json:"face"`
			}
			_ = unmarshalAll(ev, &d)
			t.handlersMu.Lock()
			delete(t.watchers, [2]int{d.Window, d.Face})
			t.handlersMu.Unlock()
			if t.onDelete != nil {
				t.onDelete(t.body(d.Window, d.Face))
			}
		}
	}
}

// ---- an unbounded queue of events ---------------------------------------

type queue struct {
	mu    sync.Mutex
	cond  *sync.Cond
	items []map[string]json.RawMessage
}

func newQueue() *queue {
	q := &queue{}
	q.cond = sync.NewCond(&q.mu)
	return q
}

func (q *queue) push(m map[string]json.RawMessage) {
	q.mu.Lock()
	q.items = append(q.items, m)
	q.mu.Unlock()
	q.cond.Broadcast()
}

// pop waits for an item, or for done to close with nothing queued.
func (q *queue) pop(done <-chan struct{}) (map[string]json.RawMessage, bool) {
	// done closing wakes the waiter through a broadcast from a helper
	stop := make(chan struct{})
	go func() {
		select {
		case <-done:
			q.cond.Broadcast()
		case <-stop:
		}
	}()
	defer close(stop)
	q.mu.Lock()
	defer q.mu.Unlock()
	for len(q.items) == 0 {
		select {
		case <-done:
			return nil, false
		default:
		}
		q.cond.Wait()
	}
	m := q.items[0]
	q.items = q.items[1:]
	return m, true
}
