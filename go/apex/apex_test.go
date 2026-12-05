package apex

import (
	"context"
	"os"
	"strings"
	"testing"
	"time"
)

// An integration test against a running daemon: set APEX_SOCKET (and
// apexsession) as apex does for the commands it runs, and have apex on
// the path or in APEX_BIN.
func TestAgainstASession(t *testing.T) {
	if os.Getenv("APEX_SOCKET") == "" {
		t.Skip("APEX_SOCKET not set: no session to test against")
	}
	tool, err := Attach("gotest", &Options{Binary: os.Getenv("APEX_BIN")})
	if err != nil {
		t.Fatal(err)
	}
	defer tool.Close()
	w, err := tool.New("/tmp/gotest-window")
	if err != nil {
		t.Fatal(err)
	}
	if err := w.Append("one\n"); err != nil {
		t.Fatal(err)
	}
	text, err := w.Read()
	if err != nil || text != "one\n" {
		t.Fatalf("read: %q, %v", text, err)
	}
	// a window a tool owns is no file: it says so, and says that what
	// it holds is what it should hold
	if err := w.SetOwner(true); err != nil {
		t.Fatal(err)
	}
	if err := w.SetClean(); err != nil {
		t.Fatal(err)
	}
	if err := w.SetTag("Shout"); err != nil {
		t.Fatal(err)
	}
	if tag, err := w.Tag(); err != nil || strings.TrimSpace(tag) != "Shout" {
		t.Fatalf("tag: %q, %v", tag, err)
	}
	// its path and label are its own, beside the tag
	if err := w.SetLabel("shouter"); err != nil {
		t.Fatal(err)
	}
	if info, err := w.Info(); err != nil || info.ID != w.ID || info.Path != "/tmp/gotest-window" || info.Label == nil || *info.Label != "shouter" || info.Kind != "file" {
		t.Fatalf("info: %+v, %v", info, err)
	}
	// and whatever else is said of it
	if err := w.Set("type", "md"); err != nil {
		t.Fatal(err)
	}
	if err := w.Set("gotest.n", "1"); err != nil {
		t.Fatal(err)
	}
	if info, err := w.Info(); err != nil || info.Type != "md" || info.Meta["gotest.n"] != "1" || info.Meta["label"] != "shouter" {
		t.Fatalf("said: %+v, %v", info, err)
	}
	got := make(chan Plumb, 1)
	if _, err := tool.Offer(Rule{Verb: "Shout", Window: w, Unlisted: true}, func(p Plumb) bool {
		got <- p
		return true
	}); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go tool.Serve(ctx)
	// a verb acts on the window's dot: set, then the verb run there
	if err := w.Select(0, 3); err != nil {
		t.Fatal(err)
	}
	if err := w.Exec("Shout loud"); err != nil {
		t.Fatal(err)
	}
	select {
	case p := <-got:
		if strings.TrimSpace(p.Text) != "loud" {
			t.Fatalf("got %q", p.Text)
		}
		if q0, q1, ok := p.Range(); !ok || q0 != 0 || q1 != 3 {
			t.Fatalf("range: %d %d %v (at %v, sel %v)", q0, q1, ok, p.At, p.Sel)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the verb never arrived")
	}
	// a lens on it: a face of the same window, with no id of its own,
	// written while it shows and taken away without the window going
	l, err := w.LensText("notes", "/tmp/gotest-window+notes", "a\n")
	if err != nil || l.ID != w.ID || l.Face == 0 {
		t.Fatalf("lens: %+v, %v", l, err)
	}
	if err := l.Append("b\n"); err != nil {
		t.Fatal(err)
	}
	if text, err := l.Read(); err != nil || text != "a\nb\n" {
		t.Fatalf("the face's text: %q, %v", text, err)
	}
	if text, err := w.Read(); err != nil || text != "one\n" {
		t.Fatalf("the window's own text under it: %q, %v", text, err)
	}
	if info, err := w.Info(); err != nil || len(info.Faces) != 1 || info.Faces[0].Name != "notes" || info.Faces[0].Face != l.Face {
		t.Fatalf("faces: %+v, %v", info, err)
	}
	if err := l.Delete(); err != nil {
		t.Fatal(err)
	}
	if info, err := w.Info(); err != nil || len(info.Faces) != 0 {
		t.Fatalf("the face taken away: %+v, %v", info, err)
	}
	if err := w.Delete(); err != nil {
		t.Fatal(err)
	}
}

func TestQueueEndsWhenDone(t *testing.T) {
	q := newQueue()
	done := make(chan struct{})
	go func() {
		time.Sleep(10 * time.Millisecond)
		close(done)
	}()
	if _, ok := q.pop(done); ok {
		t.Fatal("an item from an empty, finished queue")
	}
}
