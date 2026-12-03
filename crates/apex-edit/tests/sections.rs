//! Sections, the third unit beside lines and runes (`@`): each form of
//! the address against a small text with a nested outline, `=@`, and
//! that a text with no outline is addressed as it always was.

use apex_edit::{apply, Edit, NoHost, Outline, Section};

/// A document: a title, two sections, the first with two subsections.
const TEXT: &str = "# Guide\nintro\n## Design\nd1\n### Icons\ni1\n### Colours\nc1\n## Use\nu1\nu2\n";

fn at(needle: &str) -> usize {
    let b = TEXT.find(needle).unwrap();
    TEXT[..b].chars().count()
}

fn outline() -> Outline {
    let len = TEXT.chars().count();
    Outline::from_starts(
        [
            (Some("guide".to_string()), 1, "Guide".to_string(), at("# Guide"), None),
            (Some("design".to_string()), 2, "Design".to_string(), at("## Design"), None),
            (Some("icons".to_string()), 3, "Icons".to_string(), at("### Icons"), None),
            (Some("colours".to_string()), 3, "Colours".to_string(), at("### Colours"), None),
            (Some("7".to_string()), 2, "Use".to_string(), at("## Use"), None),
        ],
        len,
    )
    .named("%12%preview")
}

/// What `program` prints, and the dot it leaves, over the document.
fn run(dot: (usize, usize), program: &str) -> Result<(String, (usize, usize)), String> {
    let t: Vec<char> = TEXT.chars().collect();
    Edit::new().run_over(&t, &outline(), dot, Some("/a/guide.md"), program, &mut NoHost).map(|o| (o.output_string(), o.dot)).map_err(|e| e.0)
}

fn prints(dot: (usize, usize), program: &str) -> String {
    match run(dot, program) {
        Ok((out, _)) => out,
        Err(e) => panic!("{program}: {e}"),
    }
}

#[test]
fn a_sections_extent_is_to_the_next_at_its_level_or_a_shallower_one() {
    let o = outline();
    let len = TEXT.chars().count();
    let ext = |id: &str| o.by_id(id).map(|s| (s.start, s.end)).unwrap();
    assert_eq!(ext("guide"), (0, len), "its subsections are in it");
    assert_eq!(ext("design"), (at("## Design"), at("## Use")));
    assert_eq!(ext("icons"), (at("### Icons"), at("### Colours")));
    assert_eq!(ext("colours"), (at("### Colours"), at("## Use")));
    assert_eq!(ext("7"), (at("## Use"), len));
    // an entry with no id has its place in the outline, from 1
    let o = Outline::from_starts([(None, 1, "a".to_string(), 0, None), (None, 1, "b".to_string(), 4, None)], 9);
    assert_eq!(o.sections, vec![Section { id: "1".into(), level: 1, title: "a".into(), start: 0, end: 4 }, Section { id: "2".into(), level: 1, title: "b".into(), start: 4, end: 9 }]);
}

#[test]
fn a_section_is_addressed_by_its_id_and_is_its_whole_extent() {
    assert_eq!(prints((0, 0), "@icons p"), "### Icons\ni1\n");
    assert_eq!(prints((0, 0), "@design p"), "## Design\nd1\n### Icons\ni1\n### Colours\nc1\n");
    // digits are an id like any other, not a place in the outline
    assert_eq!(prints((0, 0), "@7 p"), "## Use\nu1\nu2\n");
    assert_eq!(run((0, 0), "@7").unwrap().1, (at("## Use"), TEXT.chars().count()));
    assert_eq!(run((0, 0), "@34 p").unwrap_err(), "no section @34");
    assert_eq!(run((0, 0), "@2 p").unwrap_err(), "no section @2");
    // an id runs as far as its runes do, so a command is set off from it
    assert_eq!(run((0, 0), "@iconsp").unwrap_err(), "no section @iconsp");
    assert_eq!(prints((0, 0), "@icons="), "/a/guide.md:5,6\n");
}

#[test]
fn a_section_is_found_by_its_title_forwards_and_back_and_round() {
    // forwards from a caret, wrapping
    assert_eq!(prints((0, 0), "@/Use/ p"), "## Use\nu1\nu2\n");
    assert_eq!(prints((at("u1"), at("u1")), "@/Des/ p").lines().next(), Some("## Design"));
    // a caret where a section starts finds that section
    assert_eq!(prints((0, 0), "@/Gui/ p").lines().next(), Some("# Guide"));
    // backwards, wrapping
    assert_eq!(prints((at("u1"), at("u1")), "@?o? p"), "### Colours\nc1\n");
    // (the one the caret is in starts before it, and is the first looked at)
    assert_eq!(prints((at("i1"), at("i1")), "@?s? p").lines().next(), Some("### Icons"));
    assert_eq!(prints((at("### Icons"), at("### Icons")), "@?s? p").lines().next(), Some("## Design"));
    assert_eq!(prints((0, 0), "@?Use? p"), "## Use\nu1\nu2\n");
    assert_eq!(prints((at("u1"), at("u1")), "-@/o/ p"), "### Colours\nc1\n");
    // titles are matched, not the text
    assert_eq!(run((0, 0), "@/intro/ p").unwrap_err(), "no section matches");
    assert_eq!(prints((0, 0), "@/^[A-Z]o/ p"), "### Colours\nc1\n");
}

#[test]
fn the_section_a_position_is_in_is_the_innermost() {
    assert_eq!(prints((at("i1"), at("i1")), "@ p"), "### Icons\ni1\n");
    assert_eq!(prints((at("d1"), at("d1")), "@ p").lines().count(), 6, "Design, with its subsections");
    assert_eq!(prints((0, 0), "@="), "/a/guide.md:1,11\n");
    // a line's, the end's
    assert_eq!(prints((0, 0), "6@ p"), "### Icons\ni1\n");
    assert_eq!(prints((0, 0), "$@ p"), "## Use\nu1\nu2\n");
    assert_eq!(prints((0, 0), "/c1/@ p"), "### Colours\nc1\n");
    // a selection across two is in what holds both
    assert_eq!(prints((at("i1"), at("c1")), "@ p").lines().next(), Some("## Design"));
    // a caret at a section's end is in the next, which starts there
    assert_eq!(prints((at("## Use"), at("## Use")), "@ p"), "## Use\nu1\nu2\n");
    // and where there is none, that is said
    let t: Vec<char> = "pre\n# A\na\n".chars().collect();
    let o = Outline::from_starts([(None, 1, "A".to_string(), 4, None)], t.len());
    let e = Edit::new().run_over(&t, &o, (1, 1), None, "@ p", &mut NoHost).unwrap_err();
    assert_eq!(e.0, "no section here");
}

#[test]
fn sections_are_stepped_over_in_the_outlines_order() {
    let i1 = (at("i1"), at("i1"));
    assert_eq!(prints(i1, "+@ p"), "### Colours\nc1\n");
    assert_eq!(prints(i1, "+@2 p"), "## Use\nu1\nu2\n");
    assert_eq!(prints(i1, "-@ p").lines().next(), Some("## Design"));
    assert_eq!(prints(i1, "-@2 p").lines().next(), Some("# Guide"));
    assert_eq!(run(i1, "+@3 p").unwrap_err(), "address out of range");
    assert_eq!(run(i1, "-@3 p").unwrap_err(), "address out of range");
    // from a section: on is its first subsection, at any level
    assert_eq!(prints((0, 0), "@design+@ p"), "### Icons\ni1\n");
    // (a hyphen is a rune of an id, a slug having them: a blank ends it)
    assert_eq!(prints((0, 0), "@icons -@ p").lines().next(), Some("## Design"));
    assert_eq!(prints((0, 0), "@7 -@2 p"), "### Icons\ni1\n");
    assert_eq!(run((0, 0), "@icons-@ p").unwrap_err(), "no section @icons-");
}

#[test]
fn sections_compose_as_addresses_do() {
    assert_eq!(prints((0, 0), "@icons,@colours p"), "### Icons\ni1\n### Colours\nc1\n");
    assert_eq!(prints((0, 0), "@icons,@7 p").lines().count(), 7);
    // a search begun from a section looks inside it first
    assert_eq!(prints((0, 0), "@/Design/@/Icons/ p"), "### Icons\ni1\n");
    assert_eq!(prints((0, 0), "@/Design/@/o/ p"), "### Icons\ni1\n", "not Colours after it, nor Design itself");
    // lines and runes within one, and patterns from one
    assert_eq!(prints((0, 0), "@icons+1 p"), "### Colours\n", "the line after it, as after a pattern");
    assert_eq!(prints((0, 0), "@design/c1/ p"), "c1");
    assert_eq!(prints((0, 0), "@icons;+@ p"), "### Icons\ni1\n### Colours\nc1\n");
    assert_eq!(run((0, 0), "@7,@icons p").unwrap_err(), "addresses out of order");
    // the loops work within one
    assert_eq!(prints((0, 0), "@7 x/u./ p"), "u1u2");
}

#[test]
fn every_command_works_on_a_section() {
    let mut t: Vec<char> = TEXT.chars().collect();
    let o = Edit::new().run_over(&t, &outline(), (0, 0), None, "@icons d", &mut NoHost).unwrap();
    apply(&mut t, &o.changes);
    assert_eq!(t.iter().collect::<String>(), TEXT.replace("### Icons\ni1\n", ""));
    let mut t: Vec<char> = TEXT.chars().collect();
    let o = Edit::new().run_over(&t, &outline(), (0, 0), None, "@7 s/u/U/g", &mut NoHost).unwrap();
    apply(&mut t, &o.changes);
    assert!(t.iter().collect::<String>().ends_with("## Use\nU1\nU2\n"));
}

#[test]
fn the_address_of_a_selection_is_its_section_where_it_is_one() {
    // a caret in a section: the innermost
    assert_eq!(prints((at("i1") + 1, at("i1") + 1), "=@"), "%12%preview:@icons\n");
    assert_eq!(prints((at("intro"), at("intro")), "=@"), "%12%preview:@guide\n");
    // a section selected exactly
    assert_eq!(prints((at("## Design"), at("## Use")), "=@"), "%12%preview:@design\n");
    assert_eq!(prints((0, 0), "@7=@"), "%12%preview:@7\n");
    // whole lines that are no section: lines, as = prints them
    assert_eq!(prints((at("d1"), at("### Colours")), "=@"), "%12%preview:4,6\n");
    assert_eq!(prints((at("u1"), TEXT.chars().count()), "=@"), "%12%preview:10,11\n");
    // part of a line: runes, exactly
    assert_eq!(prints((at("intro") + 1, at("intro") + 3), "=@"), format!("%12%preview:#{},#{}\n", at("intro") + 1, at("intro") + 3));
    // = and =# are what they were, under the name they had
    assert_eq!(prints((at("i1"), at("i1")), "="), "/a/guide.md:6\n");
    assert_eq!(prints((0, 0), "@icons=#"), format!("/a/guide.md:#{},#{}\n", at("### Icons"), at("### Colours")));
}

#[test]
fn with_no_outline_the_address_is_as_it_was() {
    let t: Vec<char> = TEXT.chars().collect();
    let run = |o: &Outline, dot, program: &str| Edit::new().run_over(&t, o, dot, Some("/a/guide.md"), program, &mut NoHost).map(|o| o.output_string()).map_err(|e| e.0);
    // =@ with no sections: what = prints, under the reference's name
    // where there is one
    assert_eq!(run(&Outline::none(), (at("i1"), at("i1")), "=@").unwrap(), "/a/guide.md:6\n");
    assert_eq!(run(&Outline::none().named("%12"), (at("i1"), at("i1")), "=@").unwrap(), "%12:6\n");
    // a caret in no section: its line
    let o = Outline::from_starts([(None, 1, "Use".to_string(), at("## Use"), None)], t.len()).named("%12");
    assert_eq!(run(&o, (at("i1"), at("i1")), "=@").unwrap(), "%12:6\n");
    assert_eq!(run(&o, (at("u1"), at("u1")), "=@").unwrap(), "%12:@1\n");
    // and @ finds nothing
    assert_eq!(run(&Outline::none(), (0, 0), "@1 p").unwrap_err(), "no section @1");
    assert_eq!(run(&Outline::none(), (0, 0), "@ p").unwrap_err(), "no section here");
    assert_eq!(Edit::new().run(&t, (0, 0), None, "@/x/").unwrap_err().0, "no section matches");
    // the addresses there always were are untouched
    for (program, want) in [("2 p", "intro\n"), ("2,3 p", "intro\n## Design\n"), ("/d1/ p", "d1"), ("$-1 p", "u2\n"), ("#2,#7 p", "Guide"), ("/Icons/+ p", "i1\n"), ("-/Use/ p", "Use")] {
        assert_eq!(run(&Outline::none(), (0, 0), program).unwrap(), want, "{program}");
        assert_eq!(run(&outline(), (0, 0), program).unwrap(), want, "{program}");
    }
}

#[test]
fn the_forms_parse_and_what_is_no_form_does_not() {
    use apex_edit::commands;
    for ok in ["@", "@3", "@a.b_c-d", "@/re/", "@?re?", "+@", "-@", "+@2", "-@3", "120@", "$@", "@3,@5", "@/Design/@/Icons/", ".@", "@3+1", "@3;+@", "+@/x/", "@ p", "@3 d", "@3\np"] {
        assert!(commands(ok).is_ok(), "{ok}: {:?}", commands(ok));
    }
    // a bare address is the newline command, and nothing else
    assert_eq!(commands("@3,@5").unwrap(), vec!['\n']);
    assert_eq!(commands("$@ p").unwrap(), vec!['p']);
    assert_eq!(commands("+@2p").unwrap(), vec!['p'], "a count ends at its digits");
    for bad in ["@.", "@$", "\"x\"@"] {
        assert!(commands(bad).is_err(), "{bad}: {:?}", commands(bad));
    }
}

/// A provider that knows where its entries end says so (a language
/// server: a function's range), and that is the section: it stops short
/// of the next, what lies between two is in neither, and one inside
/// another is the innermost where the position is in both.
#[test]
fn an_end_a_provider_says_is_the_sections_extent() {
    let t: Vec<char> = "use x;
impl A {
  fn f() {
  }

  fn g() {
  }
}

fn h() {}
".chars().collect();
    let at = |s: &str| { let n: Vec<char> = s.chars().collect(); t.windows(n.len()).position(|w| w == n.as_slice()).unwrap() };
    let end = |s: &str| at(s) + s.chars().count();
    let o = Outline::from_starts(
        [
            (Some("A".to_string()), 1, "impl A".to_string(), at("impl A"), Some(end("  fn g() {\n  }\n}\n"))),
            (Some("A.f".to_string()), 2, "f".to_string(), at("  fn f"), Some(end("  fn f() {\n  }\n"))),
            (Some("A.g".to_string()), 2, "g".to_string(), at("  fn g"), Some(end("  fn g() {\n  }\n"))),
            // one with no end said is reckoned, as ever
            (Some("h".to_string()), 1, "h".to_string(), at("fn h"), None),
        ],
        t.len(),
    )
    .named("/a/x.rs");
    let run = |dot: (usize, usize), program: &str| Edit::new().run_over(&t, &o, dot, None, program, &mut NoHost).map(|o| o.output_string()).map_err(|e| e.0);
    assert_eq!(run((0, 0), "@A.f p").unwrap(), "  fn f() {\n  }\n");
    assert_eq!(run((0, 0), "@A p").unwrap(), "impl A {\n  fn f() {\n  }\n\n  fn g() {\n  }\n}\n");
    assert_eq!(o.by_id("h").map(|s| s.end), Some(t.len()));
    // the section containing a line: the innermost
    assert_eq!(run((0, 0), "3@ =@").unwrap(), "/a/x.rs:@A.f\n");
    assert_eq!(run((0, 0), "6@ =@").unwrap(), "/a/x.rs:@A.g\n");
    // the blank line between f and g is A's and neither's
    assert_eq!(run((0, 0), "5@ =@").unwrap(), "/a/x.rs:@A\n");
    // before the first, and between A and h: in none
    assert_eq!(run((0, 0), "1@ p").unwrap_err(), "no section here");
    assert_eq!(run((0, 0), "9@ p").unwrap_err(), "no section here");
    // an end past the text's is the text's; one before its start, the start
    let o = Outline::from_starts([(None, 1, "a".to_string(), 4, Some(99)), (None, 1, "b".to_string(), 6, Some(2))], 9);
    assert_eq!(o.sections.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(), vec![(4, 9), (6, 6)]);
}
