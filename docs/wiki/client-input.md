# Mouse, Keyboard and Look

apex keeps acme's interaction model. The keyboard goes to the text under the pointer. Three mouse buttons select (B1), execute (B2) and look (B3), and chords cut and paste while B1 is held. apex adds a fourth button, B4, which pops up a menu of the verbs that plumbing rules offer for the window. All of this lives in the gpui client, mostly in `Acme`'s handlers in `crates/apex-client/src/app.rs`. Every change still goes through the leader `Node` as log entries (see [The Node](node.md)). The client only decides what a gesture means. It then calls `node.select`, `node.insert`, `node.exec` and the like, or sends a plumb to the server.

This page follows input from the gpui event to the edit. It covers mapping a Mac's one button onto acme's three, sweeps and chords, the B4 menu, keyboard editing in `text_key`, the pointer warps acme makes after layout changes, how the caret and pointer are drawn, and the "look as you type" behind ⌘F/⌘G. Pickers and other overlays, which take the keys while they are open, are covered in [Pickers and Overlays](client-overlays.md). The client's overall structure is in [The UI Client](client.md), and the tiling that warps refer to is in [Tiling and Layout](tiling-and-layout.md).

## Where input arrives

`main.rs` puts all the listeners on the root element. Mouse down, up and up-outside go to `Acme::mouse_down` and `Acme::mouse_up` for Left, Middle, Right and `Navigate(Back)` (B4). A force click goes to `mouse_pressure`, B5 (`Navigate(Forward)`) to `b5_down`, moves to `mouse_move`, modifier changes to `modifiers_changed`, and keys to `key_down`. A press outside the window goes to `mouse_down_out`. Menu-bar shortcuts (⌘F, ⌘G, ⌘⇧G, ⌘[, ⌘], Undo, Copy, and so on) are key bindings in `shell.rs` that arrive as gpui actions, before any key event. The actions are routed in `main.rs` to `find_start`, `find_next`, `menu_command` and `menu_edit`.

Before any of this runs, the client has to know what is under the pointer. `locate` turns a point into a `Target` (a text `View`, a `Term`, or a page's `Web` scrollbar) and a `Region` (a text offset, an atom in a tag's head, the scrollbar, the layout box, a terminal cell). It reads the `TextLayout`s and `TermLayout`s that the previous frame recorded. An overlay over the point hides what is beneath it, so `locate` returns `None` there (`over_overlay` says so). The one exception is the stash's preview, which is a real window ([app.rs:3146-3203](crates/apex-client/src/app.rs#L3146-L3203)).

```mermaid
flowchart TD
    EV["gpui event (main.rs listeners)"] --> LB["logical_button: alt=B2, cmd=B3, shift=B4"]
    LB -->|B4| MENU["menu_open (menu.rs), or fold_box on a layout box"]
    LB --> CH{"B1 or terminal drag held?"}
    CH -->|"B2 or B3"| CHORD["chord: cut / paste (terminal: copy / paste clipboard)"]
    CH -->|no| LOC["locate(pos): Target and Region"]
    LOC --> BOX["layout box or column/window edge: box_drag"]
    LOC --> ATOM["tag head atom: press_atom; session pill: press_proc"]
    LOC --> SB["scrollbar: start_scrolling"]
    LOC --> TXT["text: Drag in mouse.b1 / b2 / b3"]
    LOC --> TERM["terminal: term_sel / term_sweep"]
    TXT -->|"mouse_up B2"| EXEC["execute: node.exec"]
    TXT -->|"mouse_up B3"| LOOK["look_at: Plumb to the server"]
    MENU -->|"button up"| EXEC
```

Sources: [main.rs:189-216](crates/apex-client/src/main.rs#L189-L216), [app.rs:3146-3203](crates/apex-client/src/app.rs#L3146-L3203), [shell.rs:262-311](crates/apex-client/src/shell.rs#L262-L311)

## The three-button model

### Buttons on a laptop

A Mac trackpad has one button, so `logical_button` follows plan9port's mapping. Option-click is B2, command-click is B3, and shift-click is B4 (`MouseButton::Navigate(Back)`, the tools menu). Real Middle and Right buttons pass through unchanged. The button that a left press stood for is remembered in `mouse.left_as`, so that `mouse_up` releases the same logical button ([app.rs:3322-3337](crates/apex-client/src/app.rs#L3322-L3337)). `logical_button_peek` makes the same mapping without recording it ([app.rs:4741-4756](crates/apex-client/src/app.rs#L4741-L4756)).

There are two more ways in:

- **Force click** on a trackpad (`mouse_pressure`) turns a B1 press into a B3 press at the same spot. This only happens if the B1 press has not swept anything yet. The unfinished B1 is dropped and a synthetic ⌘-click is fed back through `mouse_down` ([app.rs:4713-4739](crates/apex-client/src/app.rs#L4713-L4739)).
- **B5**, a mouse's forward button, runs `Back` in the subject's window, just as ⌘[ does. With shift held it runs `Fwd`, as ⌘] does: gpui reports only two buttons past the third, and the other one is B4. Both go through `menu_command`, so each beeps when there is nowhere to go. It does nothing while the B4 menu is up ([app.rs:4675-4687](crates/apex-client/src/app.rs#L4675-L4687)).

### What each press records

`mouse_down` starts by clearing transient state. It first calls `flash_watching` (when another client holds the lease, the standing banner flashes) and drops the standing card, then makes the caret solid, ends any live look and gives keyboard focus back from a web view. A click away from a page's address field, the session name, the dropped-down sessions, a tag's field, the path or cwd picker, ^F's list or the command palette puts that thing away. A click outside the finder, quick-open or session selector closes that overlay and does nothing else, and so does the one that closes the palette. While the B4 menu is up, every other press is ignored. A B4 press is then handled before anything else: on a layout box it folds at once, elsewhere in a window it opens the menu. After that, the press is dispatched on `(target, button, region)` ([app.rs:3339-3570](crates/apex-client/src/app.rs#L3339-L3570)):

| Press | Region | Effect |
|---|---|---|
| B1 | text | Select a caret, or a `double_click` expansion on a double click. Record `mouse.b1 = Drag{view, anchor}` and make this the active column. |
| B1 while B2 held | text | Set `chord_arg`, so the B2 command takes the last selection as its argument (acme's `textselect2`). |
| B2 / B3 | text | Record `mouse.b2` / `mouse.b3`. B3 also records `b3_reverse` (shift) and `b3_cmd`. |
| any | layout box | Record `box_drag`. The tiling op runs on release (acme's `coldragwin` / `rowdragcol`). |
| B4 | layout box | `fold_box` at once: the window down to its tag, the column to a strip. |
| any | scrollbar | `start_scrolling` (acme's `textscroll`). |
| any | tag head atom | `press_atom`: the path, label and verbs of the tag's head. |
| any | process pill in the session's tag (the top row's atoms) | `press_proc`. |
| B1 | the session's own square, while a tool wants the user | `take_notification`: the oldest notification is taken and the pointer goes where it points. |
| B1 | terminal cell | Start a client-side `term_sel`, or select a word, line or bracketed text on a double click. |
| B2 / B3 | terminal cell | Start a `term_sweep` and draw it as `term_hl`. |
| B1 | the top row past its text | `window.start_window_move()`, as on a title bar. |

`BoxTarget` also has `Edge` and `WinEdge` variants for the lines between columns and between windows. On release they move the edge only if the pointer travelled at least two pixels.

The `Mouse` struct holds all of this per-gesture state: the three drags, `chorded`, `chord_arg`, `wheel_rest` (the wheel's unscrolled fraction of a line), `box_drag`, `scrolling`, `autoscroll`, `term_drag`, `term_sweep`, `b3_reverse`, `b3_cmd`, `left_as` and the modifiers ([app.rs:77-105](crates/apex-client/src/app.rs#L77-L105)).

### Sweeps

`mouse_move` extends whichever drag is live. For B1 it re-selects from the anchor to `offset_at(pos)` through `node.select`, so the selection is replicated as the user sweeps. If the pointer goes above or below the text, it starts acme's `framescroll`: a spawned task calls `autoscroll_step` every 80 ms. That scrolls by however many lines the pointer is past the edge and extends the selection to the text at that edge ([app.rs:3635-3793](crates/apex-client/src/app.rs#L3635-L3793), [app.rs:4187-4208](crates/apex-client/src/app.rs#L4187-L4208)).

B2 and B3 sweeps are not selections. They only set `self.hl = (view, lo, hi, HlKind::Exec | Look)`, which is drawn in that button's sweep colour. Scrollbar buttons repeat in the same way: one step at once, then after 200 ms one every 80 ms. Each step warps the pointer back onto the bar (`start_scrolling`, `scroll_step`: [app.rs:4115-4186](crates/apex-client/src/app.rs#L4115-L4186)).

### Chords

`chord` runs on every press, before `locate`. While B1 is down, B2 cuts and B3 pastes in the view where the B1 sweep started, wherever the pointer has gone since. In a terminal, B2 copies (there is nothing to cut) and B3 types the clipboard into the shell. Setting `chorded` freezes the sweep. A press that lands outside the window still reaches `chord` through `mouse_down_out` ([app.rs:3577-3633](crates/apex-client/src/app.rs#L3577-L3633)).

On a laptop there are no extra buttons to chord with, so `modifiers_changed` does the same job. Pressing ⌥ while B1 is held cuts, and pressing ⌘ pastes (in a terminal, ⌥ copies and ⌘ pastes the clipboard). The chord is a small state machine (`Trackpad::step`): in a text it is made as the modifier goes down, and a key arriving while that modifier is still held undoes it (`chord_undo`) before the key is dispatched, which `main.rs` arranges with `intercept_keystrokes`; in a terminal it waits for the modifier or the button to come up, and a key first cancels it. `modifiers_changed` also refreshes the ⌘/⌥ hint, ends the ctrl-tab walk when control is let go, and stops gpui hiding the pointer while control is down ([app.rs:3930-3985](crates/apex-client/src/app.rs#L3930-L3985)). Cut and paste use the system clipboard as acme's snarf buffer. A paste also appends `LayoutOp::Snarf` so that the session's snarf matches the clipboard.

### Release: what B2 runs and what B3 looks at

On release, `take_range_at` decides which text the button took ([app.rs:3989-4068](crates/apex-client/src/app.rs#L3989-L4068)):

1. **On purpose.** `explicit_range_at` takes the sweep if it is non-empty, or else the selection if the click was inside it.
2. **By expansion.** Otherwise it expands from the click. B2 uses `exec_word`, which grows over `is_exec_char` runes (file characters plus `<|>`). In a tag, a click inside a closed `Look/two words/` takes all of it. B3 uses `expand(.., is_file_char)`, acme's `isfilec`, which here also includes `~`.

For B2, the text plus any chord argument goes to `execute`. The range is stored in `self.ran`. It is drawn as B2's sweep for a moment more on the `RAN` clock: on, off for a blink at 30–60 ms, on again, then fading out from 90 ms until it is gone at 210 ms ([app.rs:712](crates/apex-client/src/app.rs#L712)). That shows what ran. `execute` handles a few words in the client itself before calling `node.exec`:

- `End` ends the session, but first asks `node.session_clean` and, if something is modified, only warns, as Del does. `End -f` ends it at once, and a second `End` with nothing changed also ends it.
- `Send` in a terminal types the selection into the shell.
- Words that a page from a buffer says it answers are run in that page.
- `Back`, `Fwd` and `Get` on an unowned URL page navigate the page.
- `Snarf` in a terminal copies.
- `Paste` syncs the clipboard into the session's snarf first.

After `node.exec`, `Cut` and `Snarf` copy the session's snarf to the system clipboard. A `Quit` result quits a local client, but only parks a remote one ([app.rs:5490-5599](crates/apex-client/src/app.rs#L5490-L5599)).

For B3, `look_at` sends a `PlumbReq` or a `ClientMsg::Plumb`. It carries the text, `at` (the anchor as a `Span`), `sel` (only when the range was explicit), the `reverse` flag (shift-B3) and an optional verb. Command-B3 sends verb `Def` (the LSP's rule), and shift-command-B3 runs `Back`. A real B3 counts as command-B3 when ⌘ is held. A ⌘-click stand-in counts only when control is held too (`b3_cmd`) ([app.rs:4758-4770](crates/apex-client/src/app.rs#L4758-L4770), [app.rs:5608-5623](crates/apex-client/src/app.rs#L5608-L5623)). The server does the expansion and the plumbing walk, as described in [Plumbing Rules and Verbs](plumbing.md).

Terminal sweeps end the same way, from the grid text. A B2 inside a terminal selection takes the selection, and the span that ran is drawn for a moment as `term_ran`. A plain B3 click prefers an OSC 8 link, then a whole `http(s)://` URL, then a file word, and plumbs it through `look`.

### The ⌘/⌥ hint

While ⌘ alone or ⌥ alone is held over text, and no button is down, `update_hint` computes what a click would take there: B3's range for ⌘, B2's for ⌥. The rule is the same as `take_range_at`. The result is stored in `self.hint`, and the text element draws it as a pill in that button's sweep colour (`Source::hint`). The pointer turns into the pointing hand. For ⌘ the host is asked what its rules would do with the text (a dry plumb, `hint_ask`); when it answers, a click that would open something or go somewhere puts a badge on the hand saying what (`hint_badge`, `hint_pointer`: a file by its kind, a folder, another session, the browser, this Mac), and one that would run a command or ask a tool draws a few words under the pill (`hint_words`, `hint_says_element`; a command gets the terminal badge as well). `update_hint` runs again on every move and modifier change, and after every warp, because no event reports that a warp moved the pointer ([app.rs:4646-4711](crates/apex-client/src/app.rs#L4646-L4711), [text_element.rs:2102-2130](crates/apex-client/src/text_element.rs#L2102-L2130)).

Sources: [app.rs:3322-3633](crates/apex-client/src/app.rs#L3322-L3633), [app.rs:3798-4068](crates/apex-client/src/app.rs#L3798-L4068), [app.rs:4646-4770](crates/apex-client/src/app.rs#L4646-L4770), [app.rs:5490-5623](crates/apex-client/src/app.rs#L5490-L5623)

### In a document: links and the copy handle

A body drawn as a document (DESIGN.md "Documents"; `doc.rs` is the model and `text_element.rs` draws it) takes the three buttons like any text, with two additions.

**Links.** A B3 click on a link's drawn words does not plumb the words. On release, `link_dest` asks the model what the link at the anchor leads to (`Doc::follows`, which returns `None` for a sweep, for a click inside a selection, and off any link), and `follow_doc_link` acts on the `doc::Dest`:

| Destination | What happens |
|---|---|
| `Dest::File` (a relative or absolute path, with an optional `:LINE` or `#L12`, and an optional `#heading`) | The path is resolved against the document's directory (`node::base_of` of the window's path, the base its images use) by `apex_html::resolve`, percent-decoded, and sent through `look_at` as `path` or `path:LINE`. No `at` span is sent, because the server would expand from it and find the link's words. |
| `Dest::Heading` (`#name` alone) | `goto_heading` selects the heading's source line and puts it at the top. Names follow GitHub's slug rule (`doc::slug`, `Doc::slugs`). An unknown name goes to the top of the text. A footnote's reference (`[^1]`) is this kind too: its destination is `#^label`, and its definition is in `Doc::headings` under that name (level 0), so the same call goes to it. |
| `Dest::Plumbed` (any scheme, including `apex://`, or `//host`) | Sent through `look_at` as written. |

When the destination is a markdown file and the link was in a document of a file (not a live window such as an agent's conversation), `follow_doc_link` records a `Followed`. `follow_tick`, called from `sync`, waits up to ten seconds for a window on that path, runs `View` on it once with `node.exec`, and goes to the fragment's heading when the document is there. A link with a fragment to any other file uses the same wait to select the heading in the file's own window.

The ⌘ hint asks about the same destination: `hint_ask` sends the dry plumb with the resolved text and no `at`. For a `#name` link it sets the words itself (`Go to #name`) without asking the host. ⌘-B3 (`Def`) is unchanged.

**The copy handle.** `mouse_move` keeps `code_hover`, the code block under the pointer (`TextLayout::code_at`, which tests each drawn code line's wash) and whether the pointer is on the block's handle box. It notifies only when that changes. During paint the element looks up the block under the pointer again from the lines it has just laid out (`code_under`) and paints the handle over the block's first line (`paint_handle`). A B1 press on the handle is taken in `mouse_down` before anything is selected: `copy_code` takes `Doc::code` (the block's drawn runes, without fences or container indentation, and without a trailing newline) and passes it to `snarf_text`, the same path `WebEvent::Copy` uses. `code_copied` then makes the handle a tick for `HANDLE_SAYS` (1.2 s), with one redraw scheduled by `draw_again_at`.

## The B4 tools menu

B4 (a real fourth button, or shift-click) on a window opens the verbs that the plumbing rules offer that window. `menu_open` gets them from `commands::menu_items(rows_for(window))`: the rows ⌘P lists from, cut down to the tools' verbs (`plumb::verbs_for`), or, where the window has none, to the window's own words (`Node::window_verbs`), those that destroy something last. It opens with the last choice under the pointer unless that choice destroys something (`commands::menu_start`); then it opens on the first item, so a click alone never runs `Del`. While the session has a current hit list, `Next`, `Prev` and `Hits` follow under a hairline (`Acme::hit_items`, `Menu::split`), the first two labelled with the places they go to (`menu::contracted`) behind a chevron; `Hits` is never the item it opens on again, and once the list is gone it opens on the verb chosen before (`menu_verb`). B4 on a layout box does something else: it folds the window or column (`fold_box`, [app.rs:4439](crates/apex-client/src/app.rs#L4439)).

`menu.rs` ports libdraw's `menuhit` as the mariusae/plan9port acme uses it. `Menu::place` positions the menu so that the item chosen last is under the pointer. The client remembers that item by text in `menu_last`. The menu is centred across the pointer and kept inside acme's area. It has 26 px rows (`ROW_H`) and a minimum width of 120. Past `MAXUNSCROLL` (25) items, or more than fit on screen, it shows `NSCROLL` (20) items at a time with a scroll lane down the right. `menu_open` then warps the pointer onto the centre of that item, as menuhit's `moveto` does, so a plain B4 click repeats the last choice ([menu.rs:19-32](crates/apex-client/src/menu.rs#L19-L32), [menu.rs:64-91](crates/apex-client/src/menu.rs#L64-L91), [app.rs:4772-4793](crates/apex-client/src/app.rs#L4772-L4793)).

| `Menu` function | Role |
|---|---|
| `place` | Compute `menur`, `textr`, `scrollr`, `off` and `lasti` for the items and the pointer |
| `sel(x, y)` | menusel: the drawn row under the point, or −1 outside the rows |
| `item_rect(i)` | The rectangle a row's highlight fills |
| `thumb()` | The scroll lane's thumb (menuscrollpaint) |
| `face()` | The interface font at 13.5 pt that items are drawn and measured in |

While the button is held, `mouse_move` sends every move to `menu_track`. It highlights the row under the pointer, or none outside the rows. On the lane it scrolls so that the pointer's height picks the window of items. `mouse_up` for `Navigate` calls `menu_up`. That runs the highlighted item through `execute(ExecCtx::Window(w), item)`, the same path B2 takes, and records it as `menu_last`. The menu is then kept as `menu_closing` so it can animate out.

`main.rs` draws the menu with B2's colours, because choosing an item runs it (`menu_element`). It fades in over 90 ms (`MENU_IN`). When the button comes up, the chosen row blinks on the `RAN` clock and the menu fades out. The hit list's items are drawn in B3's colours, because choosing one goes to a place (`Item::go`); on release they do not blink, and the menu fades over `MENU_IN`. If nothing was chosen, it simply fades ([main.rs:599-620](crates/apex-client/src/main.rs#L599-L620), [main.rs:1203](crates/apex-client/src/main.rs#L1203)). The tests in `menu.rs` check that the remembered item opens under the pointer, that the menu's width follows the widest item while staying on screen, and that long menus scroll.

Sources: [menu.rs:1-164](crates/apex-client/src/menu.rs#L1-L164), [app.rs:3388-3415](crates/apex-client/src/app.rs#L3388-L3415), [app.rs:4772-4826](crates/apex-client/src/app.rs#L4772-L4826), [main.rs:599-620](crates/apex-client/src/main.rs#L599-L620)

## The keyboard

### Where keys go

`key_down` first makes the caret solid, then offers the key to whatever has a field open. The order is: the overview (arrows, return, escape are its), ctrl-tab and the switcher, ^F's completion list, the finder, quick-open, a page's URL field, tag editing, the path picker, the cwd picker, the session name, the session dropdown (Escape closes it), the command palette, and the session selector. Each of these returns once it has handled the key.

If none of them took it, the key goes to the subject (see *The subject* below). `key_typed` calls `self.subject(window, cx)` and uses what comes back. If a page has the keys and the key is not a ⌘ key, the key was the page's, and `key_typed` returns. Otherwise the key goes to the terminal with the keys (`Subject::term`) or the text with the caret (`Subject::text`). Over a read-only body that text is the window's input strip, except for the keys that move through the body or copy from it (`body_keeps`). With neither a terminal nor a text (the pointer is on no window, or on a page's header or scrollbar) the key goes nowhere. A key in a window also attends to that window, which dismisses its notification ([app.rs:6713-6830](crates/apex-client/src/app.rs#L6713-L6830)).

### The subject

What a key or a command acts on is decided in one place, `subject::decide` in `subject.rs`. It is a pure function of a small `Inputs` struct, so it is tested without a window:

| Input | What it is |
|---|---|
| `place` | Where the pointer is, already resolved to a `Place`: `Text { view, strip }`, `Term`, `Page`, `PageEdge` (a page's header or scrollbar), `Overlay` (a toast, a panel, a list) or `Ground` |
| `heading` | The `Place` a pending warp is taking the pointer to, if there is one |
| `field` | Whether a one-line field has the keyboard (`has_field`) |
| `was` | The subject until now, which an `Overlay` keeps |
| `last` | The last text selected in (`node.seltext`) |

The `Subject` it returns has the window (`window`), whether that window is ringed (`marked`), the text with the caret (`view`), the read-only body the pointer is on while its strip has the caret (`over`), the terminal with the keys (`term`), and whether a page has them (`page`). The rules are:

- The pointer's place decides, unless a warp is under way. Then the place the warp is headed for decides, from the moment it is asked for until it lands.
- On an overlay the subject stays what it was.
- A column's tag and the top row have a caret but no window, and the ground has neither. With no window ringed, `window` is the window of the last selected text and `marked` is false. This is the only fallback.
- A field with the keyboard is flagged (`field`) and changes nothing else.

`Acme` gathers the inputs in `subject_now` (`place_at` resolves a point with `locate`, the page headers and the overlays; `heading` reads the pending warp) and stores the result in `Acme::subject`. `settle` brings it up to date and applies what follows from it: the ring (`key_window` returns `subject.ringed()`), `caret_view` and `caret_term`, the active window for notifications (`note_active`) and the terminal told it has the keyboard (`term_focus_now`). `settle` runs on every mouse move, on the tick (a page keeps the pointer's moves to itself), on every frame a warp is pending, and from `Acme::subject`, which every key calls before it acts. So the ring is always drawn from the same value the key used ([app.rs:2783-2893](crates/apex-client/src/app.rs#L2783-L2893)).

| Key | What it asks of the subject |
|---|---|
| ⌘W, ⌘S, ⌘R (`run_word` → `menu_command` with `Del`, `Put`, `Get`) | A ringed window (`wants_mark`), else a beep. The word runs in the body the window shows (`Node::ctx_of`), but ⌘W is `Del` in the window itself (`ExecCtx::Window`), which closes it, all of it, whatever face shows; `Del` in a face (its tag's ×) only takes the face away |
| ⌘M (`stash_key`) | A ringed window and no field with the keyboard, else a beep |
| Cut, Paste, Undo, Redo (`menu_edit`) | The terminal, or `text(true)`: the text with the caret. Else a beep |
| Copy, Select All (`menu_edit`) | The terminal, or `text(false)`: the body under the pointer. With no caret, the last selected text |
| Typing (`key_typed`) | The terminal or the text, else nothing |
| ⌘↩ (`run_word` with `Run { word: "View", strip: Some("Send") }`) | `Send` when the caret is in a strip and the pointer is on it (`on_strip`) or something is typed (`strip_waiting`). Else `View` in `window` |
| ⌘F, ⌘G (`find_start`, `find_next`), ⌘P (`open_commands`), the windows' menu, ⌘⇧O, `New`, `Back`, `Fwd` | `window`, marked or not |

A click, the wheel and a drop act where they happen. They use `locate` on the event's own position, which is the same hit test `place_at` is built on.

A terminal target gets ⌘↑/⌘↓ (jump between prompt marks), ⌘⌥C (copy the last command's output; ⌘⇧C is `Addr` there as everywhere, a binding, and is not taken), ⌘V (paste), and every un-⌘'d key encoded through `term_key`. A text target makes its column active for any key except the arrows and paging keys. Escape in a tag with a live look ends it through `look_done`. Escape in a body whose selection is one of the look's marks (`look_found`) ends it the same way, where `text_key` would have cut the selection. Anything else goes to `text_key`, and afterwards `live_look` for a tag. A key in a body ends any live look in that window.

### `text_key`

`text_key` follows acme's `texttype`. Each key becomes a node operation:

| Key | Effect |
|---|---|
| ⌘Z / ⌘⇧Z / ⌘Y | `node.undo` / `node.redo` |
| ⌘X ⌘C ⌘V ⌘A | cut, snarf, paste, select all |
| ^F or Insert | `complete`: file-name completion before the caret (see [Pickers and Overlays](client-overlays.md)) |
| ↑ / ↓ in a tag | Collapse the tag to one line or expand it (`WindowOp::TagExpand`, then `refit_window`) |
| ↑ / ↓ elsewhere, PgUp / PgDn | Scroll by a third, or two thirds, of the lines that fit |
| ^U ^W ^H, Backspace | `node.erase` with `Erase::Line`, `Word` or `Char` (acme's `textbswidth`) |
| ^A / ^E | Caret to the start or end of the line |
| other ^letters | Insert the control character itself (win reads ^C and ^D from the text) |
| Delete (fn-⌫) | DEL (`\x7f`) in the body of a live window, so win interrupts; otherwise `delete_forward` |
| Enter | A newline, plus the previous line's leading whitespace in a body when the window's `autoindent` is on. Ignored in column tags and the top row. |
| Tab | A tab character |
| Escape | Select what was typed since `typed_start` (acme's Esc) |
| ← / → | Move or collapse the caret |
| Home / End | acme's Khome/Kend: bring the last insertion point (`iq1`) back into view if it has scrolled off, otherwise go to the top of the text or show its end |
| anything with `key_char` | `type_text`: `node.insert` |

A selection that a key types over or erases is snarfed first (`Snarfed::Lost`): into the session's snarf buffer only. The system clipboard is written by Cut, Copy and the chords (`Snarfed::Asked`), not by typing. `type_text` records the start of the current typing in `typed_start` so that Escape can select it. After typing or erasing, `iq1` records where the typing ended, which Home and End return to. Every handled key marks the view `want_visible`, so the next render scrolls the caret into view ([app.rs:5248-5447](crates/apex-client/src/app.rs#L5248-L5447)). `text_key` calls `flash_watching` (in `standing.rs`) first. When another client holds the lease, typed keys have no effect and the standing banner flashes ([standing.rs:276](crates/apex-client/src/standing.rs#L276)).

A key or a menu item that runs a word is one action, `keys::Run { word, strip }`, and one handler, `Acme::run_word` (see "Keys and menus" in [Sessions, Tabs and Window Chrome](client-chrome.md)). It sends the text's words (Undo, Redo, Cut, Snarf, Paste) through `menu_edit`, as Select All goes; `Look` to `find_start`; `Stash` to `stash_key`; `Reopen` and `Seen` to their own functions; and every other word (Put, Get, Del, New, Back, Fwd, View, Exit…) through `menu_command`. With no window, `menu_command` runs a word at the top row if its row in the table says it needs none (`On::Anywhere`), and beeps otherwise. Select All selects all of what the keys are in: a field's line, a page, a tag's text, a body, an input strip, a terminal's screen. A key that finds nothing to do beeps (`attention::beep`) and writes nothing: no window for a command that wants one, `View` that no rule claims, `Back` or `Fwd` with an empty stack (`key_idle`), ⌘G that finds nothing, an Undo, Cut, Copy or Paste with nothing to work on. +Errors is for a word that was typed and failed. Both ask the subject. `menu_command` runs its word in the subject's window, and `Del`, `Put` and `Get` beep unless that window is ringed. `menu_edit` works on the text with the caret. While an overlay is open it works on the overlay's field instead, and over a page it works on the page ([app.rs:6895-7110](crates/apex-client/src/app.rs#L6895-L7110)).

Sources: [app.rs:4961-5447](crates/apex-client/src/app.rs#L4961-L5447), [standing.rs:276](crates/apex-client/src/standing.rs#L276)

## Pointer warps

acme moves the mouse after layout changes. On a new window it lands in the body near the tag (`coladd`). On a layout-box click it lands on the box (`winmousebut`, `colmousebut`). When a window closes, it moves onto the next window's Del (`colclose`'s movetodel), or returns to where it was before the closed window was made (savemouse/restoremouse). After a Look or a jump, it moves onto the selection.

The node records which of these is wanted as `node.warp: Option<tiling::Warp>`. It is replicated intent, not pixels (`enum Warp`, [tiling.rs:155-171](crates/apex-core/src/tiling.rs#L155-L171)). The client turns it into a real cursor move, but only after a frame has laid out the new geometry:

```mermaid
sequenceDiagram
    participant H as "Handler (click, key, Look)"
    participant S as "Acme::sync"
    participant R as "render (main.rs)"
    participant W as "warp.rs"
    H->>S: node sets warp, then after() calls sync()
    S->>S: take_warp: uncover the target, save or restore the mouse, set pending and warp_wait
    R->>R: resolve_warp returns early while warp_wait is set
    R->>R: frame laid out, then schedule_warp clears warp_wait and requests a frame
    R->>R: next frame: resolve_warp computes the target from layouts and glide
    R->>W: move_to(window, point)
    W->>W: CGWarpMouseCursorPosition, re-associate, show the pointer
    R->>R: pointer = Some(at), last_mouse = at, update_hint(at)
```

`take_warp` runs at the end of `sync`. It first calls `node.uncover`, so a window in a collapsed or hidden column is brought back before the warp lands. `Warp::NewWindow` saves the mouse position in `mouse_saved`. A `Warp::Closed` for that same window becomes `Pending::Restore` to that saved point. Otherwise it goes to the next window's Del, or nowhere if there is no next window ([app.rs:2414-2451](crates/apex-client/src/app.rs#L2414-L2451)).

`resolve_warp` runs at the top of `render`. It computes the target point:

- **New window:** in the body, just past the scrollbar and below the tag.
- **Window or column box:** the box's centre.
- **Closed:** the centre of the Del (or stacked-Del) atom in the next window's tag layout.
- **Selection:** the selection's first rune, halfway down its line, so that pressing B3 again goes to the next match. A terminal or page has no text layout, so it falls back to the top of the body.

If the target window is still gliding (see `glide.rs`), the pointer travels with it, re-warped every frame to where the window is drawn. Meanwhile the subject is the warp's destination (`heading`), which owns the keys and the focus ring whatever the pointer passes over. This holds from the moment the warp is queued, including the frames it waits for the new layout, and `resolve_warp` calls `settle` on each of them and once more when the pointer lands. The pending warp is only cleared once the window has landed ([app.rs:2452-2554](crates/apex-client/src/app.rs#L2452-L2554), [glide.rs:66-74](crates/apex-client/src/glide.rs#L66-L74)). Setting `APEX_DEBUG_WARP` logs each warp with its target and slot ([app.rs:2525](crates/apex-client/src/app.rs#L2525)).

macOS sends no event for a warp. `warp::move_to` converts the view point to global y-down display coordinates through the NSView's window and the main screen, and calls `CGWarpMouseCursorPosition`. It then calls `CGAssociateMouseAndMouseCursorPosition(true)`, because otherwise a warp briefly freezes mouse movement. Finally it calls `setHiddenUntilMouseMoves: false`, so that a pointer moved from the keyboard (ctrl-tab, a Goto) is not left hidden ([warp.rs:36-115](crates/apex-client/src/warp.rs#L36-L115)). The client keeps the warped position in `self.pointer`. `mouse_move` drops it, along with `warp_onto`, once the real mouse moves more than a pixel away. Until then, `pointer()` and `key_view` treat the warped position as where the pointer is. Over a page, `pointer()` asks the system for the native mouse position instead, because the page's moves never reach gpui ([app.rs:2555-2566](crates/apex-client/src/app.rs#L2555-L2566)).

The menu, the scrollbars and `scroll_step` call `move_to` directly, without going through `Warp`.

Sources: [app.rs:107-112](crates/apex-client/src/app.rs#L107-L112), [app.rs:2414-2566](crates/apex-client/src/app.rs#L2414-L2566), [warp.rs:1-115](crates/apex-client/src/warp.rs#L1-L115), [tiling.rs:155-171](crates/apex-core/src/tiling.rs#L155-L171)

## Caret and pointer drawing

### The keys' caret

Each text draws its own selection. Only one view has the *keys' caret*: the subject's `view`. That is the text under the pointer, or the warp's destination until the warp lands. There is none when apex is not in front, or when the pointer is over a terminal, a page or no window.

`caret_tick` runs on every mouse move and on the tick. It calls `settle`, which updates `caret_view` and `caret_term` from the subject. When either changes, it restarts the blink: solid for 500 ms, then toggling every 530 ms. With Settings ▸ Behaviour ▸ *Blink the cursor* off, the caret stays solid, and the keys' is a thin line (1.5 pt) with the accent's glow about it (`theme::caret_glow`, the `caretglow` state file; `paint_caret_glow` paints drop shadows before the line's glyphs, so the glow is behind the letters: a near and a far one on dark paper, the near one alone on light, where a far one is a smudge), or, with that off, a line with a dot at its head. A click or key also restarts it from solid. `caret_tick` returns true only when something visible changed, so frames are only redrawn when the caret changes. While the pointer is over a toast or panel it changes nothing ([app.rs:2254-2316](crates/apex-client/src/app.rs#L2254-L2316)).

`source()` passes `key_caret: Some(caret_on)` to that view's `TextElement`, except for the tag whose path picker is open ([app.rs:3062](crates/apex-client/src/app.rs#L3062)). The element paints the keys' caret (`paint_caret`) as a 2 px accent-coloured bar. Other views' carets are a thin bar in a quieter ink (`Theme::caret_idle`), so the keys' caret is always the stronger. Either stands with its middle on the gap between two letters, half a point off it towards a blank at one side (`caret_lean`), and is as tall as its row, centred on the capitals (`Stand`), so it goes well past the letters, as far under the capitals as over them. A terminal's cursor is drawn by the same rule. With blinking off, the keys' caret has no motion to be found by, and is drawn with a head instead (`pin`): a line 1 pt wide, the same height, with a 5 pt dot at its top, in the room over the capitals (3 pt in a row too short for it). It is a shape no letter has, where acme's tick, which it was, is a capital I. The other carets stay the thin quiet bar (`caret_span`'s `plain`): a dot on every window's caret was a screen of dots, and only the one is looked for. When the client is fenced (another client leads), both are drawn hollow. With View ▸ Smooth Cursor on, `glide_caret` moves the caret from where it was last drawn to its new position over 90 ms, easing out. If the text's frame or scroll changed, it jumps there at once ([text_element.rs:459-520](crates/apex-client/src/text_element.rs#L459-L520), [text_element.rs:2290-2330](crates/apex-client/src/text_element.rs#L2290-L2330)).

The same element paints the other input feedback. That includes the B2 and B3 sweep (`hl`), the fading `ran` range, the ⌘/⌥ hint pill, the faint wash over a live look's matches (`marks`), and the strike-through on a Look argument that found nothing (`strike`). These fields are documented on `Source` ([text_element.rs:1224-1290](crates/apex-client/src/text_element.rs#L1224-L1290)).

### Mouse cursors

`render` chooses the system cursor for acme's area. Over text it is the arrow, not the I-beam, because a click in apex does much more than place an insertion point. It is the pointing hand while a hint is showing -- badged, as `cursor::BADGED_HAND`, once the host has said where the click goes; the hand whose badge it is is chosen by `cursor::wear`, and `Acme::hint_pointer` sets it at once when the badge comes or changes, since gpui sets a cursor only when the style changes -- and the closed hand while a layout box is dragged. A column edge being dragged gets ResizeLeftRight, and a window edge ResizeUpDown. Over a page it is `cursor::NATIVE_CURSOR` ([main.rs:303-342](crates/apex-client/src/main.rs#L303-L342)).

`cursor.rs` exists because gpui only selects system cursors by name. `install()` swaps the implementations of three `NSCursor` class methods:

- `contextualMenuCursor` returns `ApexNoCursor`, whose `set` does nothing. gpui's cursor rect over a page then stays silent and the page's own tracking areas decide the cursor.
- `dragLinkCursor` returns plan9port's big arrow, built from its Plan 9 bitmaps at 1× and 2×.
- `dragCopyCursor` returns the box cursor, built the same way.

As the file's own comment notes, this branch's render asks for system styles, so of the three only the page no-op is used. `cursor::apply` sets a system cursor directly over a page. Setting `APEX_CURSOR_DEBUG` logs every `-[NSCursor set]` with the calling frames ([cursor.rs:1-13](crates/apex-client/src/cursor.rs#L1-L13), [cursor.rs:232-308](crates/apex-client/src/cursor.rs#L232-L308)).

Sources: [app.rs:2254-2316](crates/apex-client/src/app.rs#L2254-L2316), [app.rs:2927-3075](crates/apex-client/src/app.rs#L2927-L3075), [text_element.rs:459-520](crates/apex-client/src/text_element.rs#L459-L520), [main.rs:303-342](crates/apex-client/src/main.rs#L303-L342), [cursor.rs:1-308](crates/apex-client/src/cursor.rs#L1-L308)

## Look as you type, ⌘F and ⌘G

`look.rs` makes acme's tag `Look` behave like incremental search, while the state stays in the text. A new window's tag starts as `Look ` (`WIN_TAG`): the tag text holds only the user's words, while the path, label and apex's own verbs are drawn before it from the window's state. The query is the first `Look` in the window's tag. `Node::look_arg` parses it into a `LookArg` with `at`, `start`, `end`, `arg`, `live` and `closed` fields. Only an argument written `Look/word` is *live*, meaning it is searched as you type. The slash marks this in the text itself, because a word typed after a bare `Look ` could be a command. A closing slash, as in `Look/two words/`, lets the argument contain spaces: it is the first slash followed by white space or the end of the line (`look_closer`) ([node.rs:17-64](crates/apex-core/src/node.rs#L17-L64), [node.rs:1617-1676](crates/apex-core/src/node.rs#L1617-L1676)).

The client keeps the search session in `self.looking: Option<look::Live>`. It holds the window, the `anchor` (where the body's selection was when typing began), `term_at` for terminals, the last argument, and whether that argument `failed`.

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Live: "key in tag, caret inside live Look/arg (anchor = body selection)"
    Idle --> Live: "cmd-F (find_start)"
    Live --> Live: "arg changed: look again from anchor"
    Live --> Live: "cmd-G / cmd-shift-G: next or previous, anchor moves"
    Live --> Idle: "caret leaves the argument"
    Live --> Idle: "Escape (look_done): caret at end of match, pointer warped there"
    Live --> Idle: "any click, or a key in the body"
```

After each key in a tag, `live_look(w)` runs. If the caret is a point inside the live argument and the argument has changed, it searches again from the anchor with `find_match`. Adding a letter therefore narrows to the same place or a later one, and deleting a letter goes back. An empty argument puts the selection back at the anchor. If nothing is found, the selection stays where it is, `failed` is set, and the argument is drawn struck through. `look_from` keeps `node.seltext` pointing at the tag, so the keys keep going into the argument, and it records `show_at` so the match scrolls into view ([look.rs:58-121](crates/apex-client/src/look.rs#L58-L121), [look.rs:179-199](crates/apex-client/src/look.rs#L179-L199)).

The two shortcuts work on the subject's window. That is the ringed window, or with none ringed the window of the last selected text, since a look changes nothing:

- **⌘F (`find_start`).** If the tag has no `Look`, it types `Look// ` at the tag's start. It then calls `node.make_look_live` to rewrite the argument as `Look/…/`, selects the argument so it can be typed over, warps the pointer onto it with `Warp::Sel(Tag)`, and starts a `Live` look.
- **⌘G / ⌘⇧G (`find_next`).** It searches for the argument again past or before the body's selection. If the argument is empty, it uses the selected text and writes it into the tag with `set_look_arg`. If a match is found, the pointer warps onto it as it does after B3. During a live look, the anchor moves to the match ([look.rs:201-272](crates/apex-client/src/look.rs#L201-L272)).

Escape in the argument calls `look_done`. The selection collapses to a caret at the end of the match, and the pointer is warped there, so the next keys edit at the match. While you are still typing, the pointer is not moved, because keys follow the pointer ([look.rs:161-177](crates/apex-client/src/look.rs#L161-L177), [app.rs:5092-5101](crates/apex-client/src/app.rs#L5092-L5101)).

`look_marks` returns every occurrence of the argument in the body, found with `find_all`. The result is cached in `look_cache` by argument and buffer version. They are washed faintly while a look is live in that window, or while the body's selection is one of them, for example after ⌘G or a B3. Otherwise they are hidden, and the search is not run at all: a selection that is not the word cannot be one of its places, so typing in the body costs nothing. `look_strike` gives the argument's span to strike through when a live look found nothing ([look.rs:274-305](crates/apex-client/src/look.rs#L274-L305)).

While the marks stand, the same places are ticks in the window's scrollbar lane: every match in the whole text, not only those in view. `look_ticks` maps each match's start to a share of the text (`lane::share`, the reckoning the bar uses, in documents too) and `lane::ticks` puts them on whole pixels, merging matches closer together than a tick is tall, so there are never more ticks than the lane has pixel rows. The result is cached per window by word, buffer version and lane height (`lane::Ticks`), so a frame only reads it. A tick is a short horizontal line in B3's ink; the match the selection is on is drawn the lane's full inner width. An outline's stops are circles, its runs a wider track and its failures diamonds (see [The page scrollbar and outline](io-plane-and-pages.md#the-page-scrollbar-and-outline)), so each differs from a tick in shape. Neither a tick nor a stop is a click target: B1, B2 and B3 in the lane scroll as before, and the outline's own buttons are on the list the pointer brings out beside the lane.

Pages and terminals have no buffer to search. A page is searched by its web view's own find (`webs.find_typed`, `webs.find`). A terminal's screen and history exist only on the host, so `term_look` sends `ClientMsg::TermFind`, or calls `server.term_find` when the server is local. It searches from the terminal selection, or from the top of the view. The reply comes back through `term_found`, which sets `term_sel` (and `term_hit`, the one match the client knows of, drawn as a tick in the terminal's lane while it is still the selection) and the live look's `failed` flag ([look.rs:123-160](crates/apex-client/src/look.rs#L123-L160)). Terminals are covered in [Terminals](terminals.md), and pages in [The I/O Plane and Pages](io-plane-and-pages.md).

Sources: [look.rs:1-305](crates/apex-client/src/look.rs#L1-L305), [app.rs:5092-5109](crates/apex-client/src/app.rs#L5092-L5109), [main.rs:170-173](crates/apex-client/src/main.rs#L170-L173), [node.rs:17-64](crates/apex-core/src/node.rs#L17-L64), [node.rs:1617-1676](crates/apex-core/src/node.rs#L1617-L1676)

## Notes for working on input

- **Everything replicated goes through the node.** Selections during a sweep, cut, paste, typing and undo are all node operations. `hl`, `ran`, `hint`, `term_sel`, `looking`, the menu and `pointer` are only this client's. After a handler appends entries, it calls `after()`. That polls local execs, or flushes the link, and then calls `sync()`, which picks up gotos, notifications and the next warp ([app.rs:2844-2868](crates/apex-client/src/app.rs#L2844-L2868)).
- **Geometry comes from the previous frame.** `locate`, `offset_at`, the Del atom used by warps, and `menu_open`'s measurements all read the layouts the last render recorded. This is why warps wait one frame (`warp_wait`).
- **Stuck buttons.** A B1 press clears any earlier `b1`, `autoscroll` and `term_drag`. A release that never arrived would otherwise turn the next B2 or B3 into a chord ([app.rs:3418-3425](crates/apex-client/src/app.rs#L3418-L3425)).
- **Layout animations.** With View ▸ Layout Animations off, `glided_layout` places everything at once, so warps go straight to their targets ([glide.rs:84-98](crates/apex-client/src/glide.rs#L84-L98)).
- **Tests.** `app.rs` has unit tests for the `RAN` fade, for terminal double-click and selection hit-testing, and for scrolling. `menu.rs` tests menu placement. The live mouse and keyboard paths have no automated tests.

Sources: [app.rs:2844-2868](crates/apex-client/src/app.rs#L2844-L2868), [app.rs:3418-3425](crates/apex-client/src/app.rs#L3418-L3425), [glide.rs:84-146](crates/apex-client/src/glide.rs#L84-L146)
