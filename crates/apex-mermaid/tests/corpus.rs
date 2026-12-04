//! Every mermaid block in this repository's own documents (tests/corpus,
//! one file a block), read and laid out, and held to what a layout must
//! never do.

use std::time::{Duration, Instant};

use apex_mermaid::{layout, layout_boxes, parse, Item, Options, Rough, Scene};

fn corpus() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "mmd")).collect();
    files.sort();
    files.into_iter().map(|p| (p.file_name().unwrap().to_string_lossy().to_string(), std::fs::read_to_string(&p).unwrap())).collect()
}

const OPTIONS: Options = Options { font_size: 13. };

/// What is wrong with a scene, if anything.
fn faults(scene: &Scene) -> Vec<String> {
    let mut out = Vec::new();
    let (w, h) = (scene.width, scene.height);
    if !(w.is_finite() && h.is_finite() && w > 0. && h > 0.) {
        out.push(format!("a scene {w} by {h}"));
    }
    let inside = |x: f32, y: f32| x.is_finite() && y.is_finite() && x >= -1. && y >= -1. && x <= w + 1. && y <= h + 1.;
    for item in &scene.items {
        match item {
            Item::Rect { x, y, w: rw, h: rh, .. } => {
                if !inside(*x, *y) || !inside(x + rw, y + rh) || *rw < 0. || *rh < 0. {
                    out.push(format!("a box outside the scene: {item:?}"));
                }
            }
            Item::Ellipse { cx, cy, rx, ry, .. } => {
                if !inside(cx - rx, cy - ry) || !inside(cx + rx, cy + ry) {
                    out.push(format!("an ellipse outside the scene: {item:?}"));
                }
            }
            Item::Path { points, .. } => {
                if points.len() < 2 {
                    out.push(format!("a path of {} points", points.len()));
                }
                if points.iter().any(|p| !inside(p.0, p.1)) {
                    out.push(format!("a path outside the scene: {item:?}"));
                }
            }
            Item::Text { x, y, text, font, .. } => {
                if text.trim().is_empty() {
                    out.push("empty words".to_string());
                }
                if !inside(*x, *y) || !inside(x + apex_mermaid::Measure::width(&Rough, text, *font), y + apex_mermaid::Measure::line_height(&Rough, *font)) {
                    out.push(format!("words outside the scene: {item:?}"));
                }
            }
        }
    }
    out
}

type Rect = (f32, f32, f32, f32);

fn overlap(a: Rect, b: Rect) -> bool {
    a.0 + 0.5 < b.0 + b.2 && b.0 + 0.5 < a.0 + a.2 && a.1 + 0.5 < b.1 + b.3 && b.1 + 0.5 < a.1 + a.3
}

#[test]
fn every_diagram_in_the_corpus_is_read() {
    let corpus = corpus();
    assert!(corpus.len() >= 80, "the corpus is {} files", corpus.len());
    for (name, src) in &corpus {
        if let Err(e) = parse(src) {
            panic!("{name}: {e}");
        }
        assert!(apex_mermaid::supported(src));
    }
}

#[test]
fn every_diagram_in_the_corpus_is_laid_out_within_its_scene() {
    let mut wrong = Vec::new();
    for (name, src) in corpus() {
        let scene = layout(&parse(&src).unwrap(), &Rough, &OPTIONS);
        if scene.items.is_empty() {
            wrong.push(format!("{name}: nothing drawn"));
        }
        for fault in faults(&scene).into_iter().take(3) {
            wrong.push(format!("{name}: {fault}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn no_box_in_the_corpus_lies_over_another() {
    let mut wrong = Vec::new();
    for (name, src) in corpus() {
        let (_, boxes) = layout_boxes(&parse(&src).unwrap(), &Rough, &OPTIONS);
        assert!(!boxes.nodes.is_empty(), "{name}: no boxes");
        for (i, a) in boxes.nodes.iter().enumerate() {
            for (j, b) in boxes.nodes.iter().enumerate().skip(i + 1) {
                if overlap(*a, *b) {
                    wrong.push(format!("{name}: boxes {i} and {j} overlap: {a:?} {b:?}"));
                }
            }
            for (g, (group, members)) in boxes.groups.iter().enumerate() {
                if !members.contains(&i) && overlap(*a, *group) {
                    wrong.push(format!("{name}: box {i} is over group {g}, which it is not in: {a:?} {group:?}"));
                }
                if members.contains(&i) && !(a.0 >= group.0 - 0.5 && a.1 >= group.1 - 0.5 && a.0 + a.2 <= group.0 + group.2 + 0.5 && a.1 + a.3 <= group.1 + group.3 + 0.5) {
                    wrong.push(format!("{name}: box {i} is not within its group {g}: {a:?} {group:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_layout_is_the_same_every_time() {
    for (name, src) in corpus() {
        let first = layout(&parse(&src).unwrap(), &Rough, &OPTIONS);
        let again = layout(&parse(&src).unwrap(), &Rough, &OPTIONS);
        assert!(first == again, "{name}: two layouts of one diagram differ");
    }
}

#[test]
fn a_layout_scales_with_its_words() {
    for (name, src) in corpus() {
        let d = parse(&src).unwrap();
        let (small, big) = (layout(&d, &Rough, &Options { font_size: 13. }), layout(&d, &Rough, &Options { font_size: 26. }));
        assert!(faults(&big).is_empty(), "{name}: {:?}", faults(&big).first());
        assert!((big.width / small.width - 2.).abs() < 0.2, "{name}: {} then {}", small.width, big.width);
    }
}

#[test]
fn a_chain_of_two_hundred_nodes_is_laid_out_quickly() {
    let mut src = String::from("flowchart TD\n");
    for i in 0..199 {
        src.push_str(&format!("  n{i}[step {i}] --> n{}\n", i + 1));
    }
    let d = parse(&src).unwrap();
    let start = Instant::now();
    let (scene, boxes) = layout_boxes(&d, &Rough, &OPTIONS);
    let took = start.elapsed();
    println!("200-node chain: {took:?}");
    assert_eq!(boxes.nodes.len(), 200);
    assert!(faults(&scene).is_empty());
    // a straight chain: every box under the one before
    assert!(boxes.nodes.windows(2).all(|w| (w[0].0 + w[0].2 / 2. - w[1].0 - w[1].2 / 2.).abs() < 0.01 && w[1].1 > w[0].1));
    assert!(took < Duration::from_secs(1), "{took:?}");
}

#[test]
fn a_dense_graph_of_sixty_nodes_is_laid_out_quickly() {
    // every node to a handful of others, by a fixed rule
    let mut src = String::from("flowchart LR\n");
    let mut edges = 0;
    for i in 0..60usize {
        for k in [1, 3, 7, 13] {
            let j = (i * 7 + k * 11) % 60;
            if i != j {
                src.push_str(&format!("  n{i} --> n{j}\n"));
                edges += 1;
            }
        }
    }
    let d = parse(&src).unwrap();
    let start = Instant::now();
    let (scene, boxes) = layout_boxes(&d, &Rough, &OPTIONS);
    let took = start.elapsed();
    println!("60-node dense graph ({edges} edges): {took:?}");
    assert_eq!(boxes.nodes.len(), 60);
    assert!(faults(&scene).is_empty(), "{:?}", faults(&scene).first());
    for (i, a) in boxes.nodes.iter().enumerate() {
        for b in &boxes.nodes[i + 1..] {
            assert!(!overlap(*a, *b));
        }
    }
    assert!(took < Duration::from_secs(1), "{took:?}");
}

#[test]
fn every_kind_draws_something_from_a_small_example() {
    for src in [
        "flowchart LR\n subgraph one[One]\n  direction TB\n  a --> b\n end\n subgraph two\n  c{ask} -->|yes| d[(db)]\n  c -- no --> c\n end\n b ==> c\n one -.-> e((e))\n e --x f>flag]\n f --o g{{hex}}\n g <--> h[/lean/]\n h --> i[[sub]] --> j([stadium]) --> k[\\x/] --> l(((dc)))",
        "sequenceDiagram\n autonumber\n actor U as User\n participant S as Server\n U->>+S: ask\n Note right of S: thinking\n S-->>-U: answer\n loop often\n  U-)S: ping\n  S--xU: drop\n end\n alt ok\n  S->>S: note\n else bad\n  par one\n   U->S: a\n  and two\n   S-->U: b\n  end\n end\n rect rgb(1,2,3)\n  Note over U,S: both\n  Note left of U: left\n end\n critical must\n  U<<->>S: both ways\n option else\n  break stop\n   U->>S: end\n  end\n end",
        "stateDiagram-v2\n direction LR\n [*] --> A\n state A {\n  [*] --> In\n  In --> Out: go\n  Out --> [*]\n  state Deep {\n   X --> Y\n  }\n  Out --> Deep\n }\n state c <<choice>>\n state f <<fork>>\n state j <<join>>\n A --> c\n c --> f: one\n c --> B: two\n f --> C\n f --> D\n C --> j\n D --> j\n j --> [*]\n B --> B: again\n note right of B: a note\n note left of C\n  two\n  lines\n end note",
        "classDiagram\n direction LR\n class Shape {\n  <<interface>>\n  +area() f32\n  draw()*\n }\n class Square~T~ {\n  -T side\n  +area() f32\n }\n Shape <|.. Square : implements\n Square \"1\" *-- \"4\" Corner\n Square o-- Color\n Square --> Canvas : draws on\n Canvas ..> Shape\n Corner -- Corner\n note for Shape \"a shape\"\n note \"loose\"",
    ] {
        let d = parse(src).unwrap_or_else(|e| panic!("{e}"));
        for size in [10., 13., 20.] {
            let (scene, boxes) = layout_boxes(&d, &Rough, &Options { font_size: size });
            assert!(scene.items.len() > 10, "{src}");
            assert!(faults(&scene).is_empty(), "{src}\n{:?}", faults(&scene));
            for (i, a) in boxes.nodes.iter().enumerate() {
                for b in &boxes.nodes[i + 1..] {
                    assert!(!overlap(*a, *b), "{src}\n{a:?} {b:?}");
                }
                for (group, members) in &boxes.groups {
                    assert!(members.contains(&i) || !overlap(*a, *group), "{src}\n{a:?} {group:?}");
                }
            }
            // and it can be written out
            assert!(apex_mermaid::svg(&scene, &|_| "#000".to_string()).contains("<svg"));
        }
    }
}

#[test]
fn a_chain_through_a_diamond_stays_on_one_axis() {
    // the yes branch goes by way of another node and comes back
    let d = parse("flowchart TD\n A[start here] --> B{ask?}\n B -- yes --> C[do the long thing first]\n B -- no --> D[carry on]\n C --> D\n D --> E[end]").unwrap();
    let (_, boxes) = layout_boxes(&d, &Rough, &OPTIONS);
    let mid = |i: usize| boxes.nodes[i].0 + boxes.nodes[i].2 / 2.;
    // nodes are in the order they were written: A, B, C, D, E
    for i in [1, 3, 4] {
        assert!((mid(i) - mid(0)).abs() < 0.01, "node {i} is at {}, the chain at {}", mid(i), mid(0));
    }
}

#[test]
fn a_diagram_that_runs_across_is_turned_to_run_down() {
    let across = parse("flowchart LR\n subgraph one\n  direction LR\n  a --> b --> c\n end\n subgraph two\n  d --> e --> f\n end\n c --> d").unwrap();
    let down = across.turned().expect("it runs across");
    let (wide, tall) = (layout(&across, &Rough, &OPTIONS), layout(&down, &Rough, &OPTIONS));
    assert!(tall.width < wide.width && tall.height > wide.height, "{}x{} to {}x{}", wide.width, wide.height, tall.width, tall.height);
    // one that runs down already, or runs no way, is as it is
    assert!(down.turned().is_none());
    assert!(parse("flowchart TD\n a --> b").unwrap().turned().is_none());
    assert!(parse("sequenceDiagram\n A->>B: hi").unwrap().turned().is_none());
}
