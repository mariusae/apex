//! Marks (`'NAME`, `k NAME`): sam's one mark, and the named ones that
//! are apex's. The address in each of its forms, `k` setting, replacing
//! and taking away, what `=@` and `='` print, and that none of it
//! changes the text.

use apex_edit::{Edit, Mark, Marking, NoHost, Outcome, Outline};

/// Five lines, the third and fourth marked `keep`, the word `two`
/// marked `m1`, a section over the last two lines.
const TEXT: &str = "one\ntwo\nthree\nfour\nfive\n";

fn at(needle: &str) -> usize {
    TEXT.find(needle).unwrap()
}

fn mark(name: &str, q0: usize, q1: usize) -> Mark {
    Mark { name: name.into(), q0, q1 }
}

fn outline() -> Outline {
    let len = TEXT.chars().count();
    Outline::from_starts([(Some("tail".to_string()), 1, "Tail".to_string(), at("four"), None)], len)
        .named("notes.md")
        .marked([mark("keep", at("three"), at("five")), mark("m1", at("two"), at("two") + 3), mark("b", at("five"), len)])
}

fn run_over(o: &Outline, dot: (usize, usize), program: &str) -> Result<Outcome, String> {
    let t: Vec<char> = TEXT.chars().collect();
    Edit::new().run_over(&t, o, dot, Some("/a/notes.md"), program, &mut NoHost).map_err(|e| e.0)
}

fn run(dot: (usize, usize), program: &str) -> Result<Outcome, String> {
    run_over(&outline(), dot, program)
}

fn prints(dot: (usize, usize), program: &str) -> String {
    match run(dot, program) {
        Ok(o) => o.output_string(),
        Err(e) => panic!("{program}: {e}"),
    }
}

#[test]
fn a_mark_is_addressed_by_its_name_and_is_its_range() {
    assert_eq!(prints((0, 0), "'keep p"), "three\nfour\n");
    assert_eq!(prints((0, 0), "'m1 p"), "two");
    // a bare address sets dot to it
    assert_eq!(run((0, 0), "'keep").unwrap().dot, (at("three"), at("five")));
}

#[test]
fn a_mark_composes_as_any_simple_address_does() {
    // from one mark through another
    assert_eq!(prints((0, 0), "'m1,'b p"), "two\nthree\nfour\nfive\n");
    // the line after it; a pattern after it
    assert_eq!(prints((0, 0), "'m1+1 p"), "three\n");
    assert_eq!(prints((0, 0), "'m1/f.../ p"), "four");
    // the section it is in
    assert_eq!(prints((0, 0), "'b@ p"), "four\nfive\n");
    // a name runs as far as its runes do, `-` among them, so a step back
    // is set off by a blank
    assert_eq!(prints((0, 0), "'keep -1 p"), "two\n");
    assert_eq!(run((0, 0), "'keep-1 p").unwrap_err(), "no mark 'keep-1");
    // a mark is where an address starts, not what follows a line
    assert_eq!(run((0, 0), "2'keep p").unwrap_err(), "bad address syntax");
}

#[test]
fn a_mark_nobody_set_is_said() {
    assert_eq!(run((0, 0), "'x p").unwrap_err(), "no mark 'x");
    // sam's mark, with no name, is a mark like another: unset until k
    assert_eq!(run((0, 0), "' p").unwrap_err(), "no mark '");
}

#[test]
fn k_sets_the_mark_with_no_name_and_k_name_a_named_one() {
    // k marks the range it is given, or dot; it prints nothing, changes
    // no text and leaves dot where it was, as sam's does
    let o = run((1, 2), "2,3 k a").unwrap();
    assert_eq!(o.marks, vec![Marking { name: "a".into(), range: Some((at("two"), at("four"))) }]);
    assert!(o.changes.is_empty() && o.output.is_empty());
    assert_eq!(o.dot, (1, 2));
    let o = run((1, 2), "k").unwrap();
    assert_eq!(o.marks, vec![Marking { name: String::new(), range: Some((1, 2)) }]);
    // the program that set it reads it
    assert_eq!(prints((0, 0), "2 k\n' p"), "two\n");
    assert_eq!(prints((0, 0), "2 k a\n'a,'b p"), "two\nthree\nfour\nfive\n");
    // set again, it is where it was last set
    assert_eq!(prints((0, 0), "1 k keep\n'keep p"), "one\n");
    assert_eq!(run((0, 0), "k a b").unwrap_err(), "bad mark name a b");
    assert_eq!(run((0, 0), "k .a").unwrap_err(), "bad mark name .a");
}

#[test]
fn k_minus_takes_a_mark_away() {
    let o = run((0, 0), "k -keep").unwrap();
    assert_eq!(o.marks, vec![Marking { name: "keep".into(), range: None }]);
    assert_eq!(run((0, 0), "k -keep\n'keep p").unwrap_err(), "no mark 'keep");
    assert_eq!(run((0, 0), "k -nope").unwrap_err(), "no mark 'nope");
    // the one with no name
    assert_eq!(run((0, 0), "k\nk -\n' p").unwrap_err(), "no mark '");
}

#[test]
fn a_mark_set_with_changes_is_in_the_text_the_program_ran_over() {
    // every address is in the text as it was; whoever keeps the marks
    // sets this one and then makes the changes, which move it
    let o = run((0, 0), "3,4 k a\n1d").unwrap();
    assert_eq!(o.marks, vec![Marking { name: "a".into(), range: Some((at("three"), at("five"))) }]);
    assert_eq!(o.changes.len(), 1);
}

#[test]
fn eq_at_says_a_mark_that_is_exactly_the_range() {
    // exactly a mark: its reference
    assert_eq!(prints((at("three"), at("five")), "=@"), "notes.md:'keep\n");
    assert_eq!(prints((at("two"), at("two") + 3), "=@"), "notes.md:'m1\n");
    // anything else, the range as it was said before there were marks
    assert_eq!(prints((at("three"), at("four")), "=@"), "notes.md:3\n");
    assert_eq!(prints((at("two"), at("two") + 2), "=@"), "notes.md:#4,#6\n");
    // a section that is exactly the range is said before a mark that is
    let len = TEXT.chars().count();
    let o = outline().marked([mark("m4", at("four"), len)]);
    assert_eq!(run_over(&o, (at("four"), len), "=@").unwrap().output_string(), "notes.md:@tail\n");
    // of two marks on one range, the one somebody named, then the older
    let o = outline().marked([mark("m2", 0, 3), mark("m9", 0, 3)]);
    assert_eq!(run_over(&o, (0, 3), "=@").unwrap().output_string(), "notes.md:'m2\n");
    let o = outline().marked([mark("m2", 0, 3), mark("word", 0, 3), mark("", 0, 3)]);
    assert_eq!(run_over(&o, (0, 3), "=@").unwrap().output_string(), "notes.md:'word\n");
    // the mark with no name is the next k's to move, and is not said
    let o = outline().marked([mark("", 0, 3)]);
    assert_eq!(run_over(&o, (0, 3), "=@").unwrap().output_string(), "notes.md:#0,#3\n");
    // and printing sets nothing
    assert!(run((at("two"), at("two") + 2), "=@").unwrap().marks.is_empty());
}

#[test]
fn eq_quote_lists_the_marks_in_the_texts_order() {
    assert_eq!(prints((0, 0), "='"), "notes.md:'m1\ttwo\nnotes.md:'keep\tthree\nnotes.md:'b\tfive\n");
    // with the one a program has just set, and without one it took away
    assert_eq!(prints((0, 0), "1 k\nk -b\n='"), "notes.md:'\tone\nnotes.md:'m1\ttwo\nnotes.md:'keep\tthree\n");
    // a text with none prints nothing
    assert_eq!(run_over(&Outline::none(), (0, 0), "='").unwrap().output_string(), "");
    // a long first line is cut
    let long: Vec<char> = "x".repeat(200).chars().collect();
    let o = Outline::none().marked([mark("a", 0, 200)]);
    let out = Edit::new().run_over(&long, &o, (0, 0), Some("f"), "='", &mut NoHost).unwrap().output_string();
    assert_eq!(out, format!("f:'a\t{}\u{2026}\n", "x".repeat(72)));
}

#[test]
fn a_text_with_no_marks_is_addressed_as_it_was() {
    let o = run_over(&Outline::none(), (0, 0), "2,3 p").unwrap();
    assert_eq!(o.output_string(), "two\nthree\n");
    assert!(o.marks.is_empty());
}
