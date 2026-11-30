//! Render mermaid files as SVG, to look at what the layout makes of
//! them: `cargo run -p apex-mermaid --example render -- OUT FILE...`.

use apex_mermaid::{layout, parse, svg, Font, Measure, Options, Role, Weight};

/// Roughly Helvetica's widths, which is what the SVG will be seen in:
/// nearer than `Rough`, so that what is centred looks centred.
struct Sans;

impl Measure for Sans {
    fn width(&self, text: &str, font: Font) -> f32 {
        if font.mono {
            return text.chars().count() as f32 * font.size * 0.602;
        }
        let em: f32 = text
            .chars()
            .map(|c| match c {
                'i' | 'j' | 'l' | '\'' | '|' | 'I' => 0.24,
                ' ' | '.' | ',' | ':' | ';' | '!' | '/' | 'f' | 't' | '[' | ']' => 0.28,
                '(' | ')' | 'r' | '-' | '*' | '"' => 0.34,
                'm' | 'M' | 'W' => 0.86,
                'w' => 0.72,
                'A'..='Z' => 0.69,
                's' | 'c' | 'k' | 'v' | 'x' | 'y' | 'z' => 0.5,
                '→' | '↔' | '⌘' => 1.0,
                _ => 0.556,
            })
            .sum();
        em * font.size * if font.weight == Weight::Bold { 1.06 } else { 1. }
    }
    fn line_height(&self, font: Font) -> f32 {
        font.size * 1.3
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("usage: render OUT FILE...");
    std::fs::create_dir_all(&out).expect("the output directory");
    // Pele's own defaults, so that a picture can be held against one of its
    let colors = |role: Role| -> String {
        match role {
            Role::Ink | Role::Line => "#1f1f1f",
            Role::Dim => "#6e6e6e",
            Role::Node => "#f3f3f3",
            Role::Group => "#eeeeee",
            Role::Note => "#e6e6e6",
            Role::Accent => "#5b7bd5",
            Role::Paper => "#ffffff",
            Role::Border => "#8a8a8a",
            Role::Critical => "#e45756",
        }
        .to_string()
    };
    for file in args {
        let src = std::fs::read_to_string(&file).expect("a readable file");
        let name = std::path::Path::new(&file).file_stem().unwrap().to_string_lossy().to_string();
        match parse(&src) {
            Ok(diagram) => {
                let start = std::time::Instant::now();
                let scene = layout(&diagram, &Sans, &Options { font_size: 13. });
                std::fs::write(format!("{out}/{name}.svg"), svg(&scene, &colors)).expect("a writable file");
                println!("{name}: {}x{} in {:?}", scene.width.round(), scene.height.round(), start.elapsed());
            }
            Err(e) => println!("{name}: {e}"),
        }
    }
}
