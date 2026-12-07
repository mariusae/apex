//! How fast pages are drawn, over a corpus:
//!
//!     cargo run --release -p apex-pdf --example bench -- DIR-or-FILES [--png OUT]
//!
//! For each PDF: opening it; its first page from nothing; then pages
//! across it (40 at most) at 1800 pixels wide, as a window on a retina
//! screen has them, one after another on one thread -- the median, the
//! ninth in ten and the slowest -- each page's stand-in before it (a
//! fifth the width, without its images), the slowest page again (its
//! images kept from the first time), and the pages over four rasters at
//! once (PAR=n for another number; PDF_THREADS=n for how many threads
//! each raster shares its drawing over).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use apex_pdf::{Document, Raster};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn at(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if v.is_empty() {
        0.
    } else {
        v[((v.len() - 1) as f64 * p).round() as usize]
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args.iter().position(|a| a == "--png").map(|i| args[i + 1].clone());
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for a in args.iter().filter(|a| a.ends_with(".pdf") || std::path::Path::new(a).is_dir()) {
        let p = std::path::PathBuf::from(a);
        if p.is_dir() {
            files.extend(std::fs::read_dir(&p).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf")));
        } else {
            files.push(p);
        }
    }
    files.sort();
    let threads: u16 = std::env::var("PDF_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or_else(apex_pdf::raster::threads);
    // --outline: the first file's table of contents
    if args.iter().any(|a| a == "--outline") {
        let doc = Document::open(Arc::new(std::fs::read(&files[0]).unwrap())).unwrap();
        let t = Instant::now();
        let o = doc.outline();
        let took = ms(t);
        for e in &o {
            println!("{}{}  p{}{}", "  ".repeat(e.level as usize), e.title, e.page + 1, e.y.map_or(String::new(), |y| format!(" +{y:.0}")));
        }
        eprintln!("-- {} entries read in {took:.1} ms", o.len());
        return;
    }
    // --text N: that page of the first file as it is read, and how
    // long reading each page of the file takes
    if let Some(n) = args.iter().position(|a| a == "--text").map(|i| args[i + 1].parse::<usize>().unwrap()) {
        let doc = Document::open(Arc::new(std::fs::read(&files[0]).unwrap())).unwrap();
        let t = apex_pdf::text::PageText::read(&doc, n - 1);
        print!("{}", t.text(0..t.chars.len()));
        let mut times = Vec::new();
        let mut chars = 0;
        for i in 0..doc.pages() {
            let t = Instant::now();
            chars += apex_pdf::text::PageText::read(&doc, i).chars.len();
            times.push(ms(t));
        }
        let all: f64 = times.iter().sum();
        eprintln!("-- {} pages, {chars} characters read in {all:.0} ms: a page's median {:.2} ms, slowest {:.1}", doc.pages(), at(&mut times, 0.5), at(&mut times, 1.));
        return;
    }
    // --page N: that page of the first file alone, over and over (to
    // look at with a profiler)
    if let Some(n) = args.iter().position(|a| a == "--page").map(|i| args[i + 1].parse::<usize>().unwrap()) {
        let doc = Document::open(Arc::new(std::fs::read(&files[0]).unwrap())).unwrap();
        let mut r = Raster::with_threads(&doc, threads);
        let mut times = Vec::new();
        for _ in 0..40 {
            let t = Instant::now();
            r.draw(n - 1, 1800. / doc.size(n - 1).0, None, false);
            times.push(ms(t));
        }
        println!("page {n}: median {:.1} min {:.1}", at(&mut times, 0.5), at(&mut times, 0.));
        return;
    }
    const WIDE: f32 = 1800.;
    println!("{:<20} {:>5} {:>6} {:>6} | {:>6} {:>6} {:>6} | {:>6} {:>6} | {:>6} | {:>6}", "file", "pages", "open", "first", "median", "p90", "max", "lo-med", "lo-max", "again", "par");
    let mut all: Vec<f64> = Vec::new();
    let mut firsts: Vec<f64> = Vec::new();
    for path in &files {
        let name: String = path.file_stem().unwrap().to_string_lossy().chars().take(20).collect();
        let bytes = Arc::new(std::fs::read(path).unwrap());
        let t = Instant::now();
        let doc = match Document::open(bytes) {
            Ok(d) => d,
            Err(e) => {
                println!("{name:<20} {e}");
                continue;
            }
        };
        let open = ms(t);
        let n = doc.pages();
        let scale = |i: usize, wide: f32| wide / doc.size(i).0;
        let t = Instant::now();
        {
            let mut r = Raster::with_threads(&doc, threads);
            r.rgba = true;
            let b = r.draw(0, scale(0, WIDE), None, false);
            if let Some(dir) = &out {
                std::fs::create_dir_all(dir).unwrap();
                png(&format!("{dir}/{name}-1.png"), &b);
            }
        }
        let first = ms(t);
        firsts.push(first);
        let step = (n as f64 / 40.).max(1.);
        let sample: Vec<usize> = (0..n.min(40)).map(|i| ((i as f64 * step) as usize).min(n - 1)).collect();
        let mut r = Raster::with_threads(&doc, threads);
        let (mut hi, mut lo) = (Vec::new(), Vec::new());
        let mut slowest = (0., 0);
        for &i in &sample {
            // (the stand-in first, as it is asked for: none of the
            // page's images drawn yet)
            let t = Instant::now();
            r.draw(i, scale(i, WIDE / 5.), None, true);
            lo.push(ms(t));
            let t = Instant::now();
            r.draw(i, scale(i, WIDE), None, false);
            let d = ms(t);
            if d > slowest.0 {
                slowest = (d, i);
            }
            hi.push(d);
        }
        // the slowest again: what its first drawing left behind
        let t = Instant::now();
        r.draw(slowest.1, scale(slowest.1, WIDE), None, false);
        let again = ms(t);
        // (the document read anew: nothing kept of its images)
        let doc = Document::open(Arc::new(std::fs::read(path).unwrap())).unwrap();
        let t = Instant::now();
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..std::env::var("PAR").ok().and_then(|v| v.parse().ok()).unwrap_or(4) {
                s.spawn(|| {
                    let mut r = Raster::with_threads(&doc, threads);
                    while let Some(&i) = sample.get(next.fetch_add(1, Ordering::Relaxed)) {
                        r.draw(i, scale(i, WIDE), None, false);
                    }
                });
            }
        });
        let par = ms(t) / sample.len() as f64;
        all.extend(&hi);
        let max = at(&mut hi, 1.);
        println!("{name:<20} {n:>5} {open:>6.1} {first:>6.1} | {:>6.1} {:>6.1} {max:>6.1} | {:>6.1} {:>6.1} | {again:>6.1} | {par:>6.1}  slowest p{}", at(&mut hi, 0.5), at(&mut hi, 0.9), at(&mut lo, 0.5), at(&mut lo, 1.), slowest.1 + 1);
    }
    println!("all pages: median {:.1}  p90 {:.1}  p99 {:.1}  max {:.1}   first pages: median {:.1}  max {:.1}", at(&mut all, 0.5), at(&mut all, 0.9), at(&mut all, 0.99), at(&mut all, 1.), at(&mut firsts, 0.5), at(&mut firsts, 1.));
}

fn png(path: &str, b: &apex_pdf::Bitmap) {
    use hayro::vello_cpu::Pixmap;
    let mut p = Pixmap::new(b.width as u16, b.height as u16);
    p.data_as_u8_slice_mut().copy_from_slice(&b.data);
    std::fs::write(path, p.into_png().unwrap()).unwrap();
}
