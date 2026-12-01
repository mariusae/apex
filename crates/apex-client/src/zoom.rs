//! A page's zoom, kept by site. ⌘+ ⌘− ⌘0 with the pointer over a page at
//! an address make that page bigger or smaller, or its own size again
//! (WebKit's `pageZoom`, which is what a browser's zoom is), and leave
//! apex's text as it is; anywhere else they are the text's, as ever. What
//! a site was last set to is remembered -- its host and port, since two
//! dev servers on one machine are two sites -- for every page of it in
//! any window, and across launches (the `pagezoom` file beside the
//! client's other state). A site at its own size is not kept at all.

use std::collections::BTreeMap;
use std::sync::Mutex;

/// The sizes a page goes through, a browser's: from half to three times.
pub const STEPS: [f64; 13] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

/// The size a step on from `now`: the next one up (`by` over nothing) or
/// down, staying at the ends; a `by` of nothing is the page's own size.
pub fn step(now: f64, by: i8) -> f64 {
    match by {
        0 => 1.0,
        b if b > 0 => STEPS.iter().copied().find(|s| *s > now + 0.005).unwrap_or(STEPS[STEPS.len() - 1]),
        _ => STEPS.iter().rev().copied().find(|s| *s < now - 0.005).unwrap_or(STEPS[0]),
    }
}

/// A size as it is said: `125%`.
pub fn percent(zoom: f64) -> u32 {
    (zoom * 100.).round() as u32
}

/// The site an address is of, by which its zoom is kept: an http or
/// https address's host and port (the scheme aside), a tool's page's
/// tool. None for a file's page and for anything with no host: zoomed
/// for as long as its view, and not remembered.
pub fn site(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    // (who is asking is no part of where)
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h).to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    match scheme {
        "http" | "https" => Some(host),
        "tool" => Some(format!("tool://{host}")),
        _ => None,
    }
}

/// The sites that are not at their own size, and what each is at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Zooms(BTreeMap<String, f64>);

impl Zooms {
    /// As the file has them: a line a site, `SITE FACTOR`. A line that
    /// is not one, or a factor out of range, is left out.
    pub fn parse(text: &str) -> Zooms {
        let (least, most) = (STEPS[0], STEPS[STEPS.len() - 1]);
        Zooms(
            text.lines()
                .filter_map(|l| {
                    let (site, z) = l.trim().rsplit_once(' ')?;
                    let z: f64 = z.parse().ok()?;
                    (!site.is_empty() && z >= least && z <= most && percent(z) != 100).then(|| (site.to_string(), z))
                })
                .collect(),
        )
    }

    pub fn text(&self) -> String {
        self.0.iter().map(|(site, z)| format!("{site} {z}\n")).collect()
    }

    /// What `site` is at: its own size unless it was set.
    pub fn of(&self, site: &str) -> f64 {
        self.0.get(site).copied().unwrap_or(1.0)
    }

    /// `site` set to `zoom`; its own size forgets it. True when that
    /// changed anything.
    pub fn set(&mut self, site: &str, zoom: f64) -> bool {
        if percent(zoom) == 100 {
            self.0.remove(site).is_some()
        } else {
            self.0.insert(site.to_string(), zoom) != Some(zoom)
        }
    }
}

/// The sites' zooms for the life of the app, read from the file the
/// first time one is asked for.
static KEPT: Mutex<Option<Zooms>> = Mutex::new(None);

fn file() -> std::path::PathBuf {
    crate::shell::state_file().with_file_name("pagezoom")
}

/// What `site` was last set to.
pub fn kept(site: &str) -> f64 {
    let mut k = KEPT.lock().unwrap();
    k.get_or_insert_with(|| Zooms::parse(&std::fs::read_to_string(file()).unwrap_or_default())).of(site)
}

/// `site` is at `zoom` from now on, here and at the next launch.
pub fn keep(site: &str, zoom: f64) {
    let mut k = KEPT.lock().unwrap();
    let zooms = k.get_or_insert_with(|| Zooms::parse(&std::fs::read_to_string(file()).unwrap_or_default()));
    if zooms.set(site, zoom) {
        let _ = std::fs::write(file(), zooms.text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_goes_a_step_bigger_or_smaller_and_stops_at_the_ends() {
        assert_eq!(step(1.0, 1), 1.1);
        assert_eq!(step(1.1, 1), 1.25);
        assert_eq!(step(1.0, -1), 0.9);
        assert_eq!(step(0.67, -1), 0.5);
        // from the ends, no further
        assert_eq!(step(3.0, 1), 3.0);
        assert_eq!(step(0.5, -1), 0.5);
        // from a size that is no step of ours (a file written by hand):
        // the next step either way
        assert_eq!(step(1.2, 1), 1.25);
        assert_eq!(step(1.2, -1), 1.1);
        // up all the way and down again comes through every step
        let mut z = STEPS[0];
        for want in &STEPS[1..] {
            z = step(z, 1);
            assert_eq!(z, *want);
        }
        for want in STEPS[..STEPS.len() - 1].iter().rev() {
            z = step(z, -1);
            assert_eq!(z, *want);
        }
    }

    #[test]
    fn cmd_0_is_the_pages_own_size_from_anywhere() {
        for z in STEPS {
            assert_eq!(step(z, 0), 1.0);
        }
        assert_eq!((percent(1.0), percent(0.67), percent(1.25)), (100, 67, 125));
    }

    #[test]
    fn a_site_is_its_host_and_port() {
        assert_eq!(site("http://localhost:3000/a/b?c#d").as_deref(), Some("localhost:3000"));
        assert_eq!(site("http://localhost:8080/").as_deref(), Some("localhost:8080"), "another server, another site");
        assert_eq!(site("https://Docs.RS/gpui").as_deref(), Some("docs.rs"));
        assert_eq!(site("https://docs.rs").as_deref(), Some("docs.rs"));
        assert_eq!(site("https://me:secret@example.com/x").as_deref(), Some("example.com"));
        assert_eq!(site("tool://agent/run/3").as_deref(), Some("tool://agent"));
        // a file's page, and what has no host, is no site
        for none in ["apexfile:///tmp/x.html", "file:///tmp/x.html", "about:blank", "", "https:///x"] {
            assert_eq!(site(none), None, "{none}");
        }
    }

    #[test]
    fn a_sites_zoom_is_kept_until_it_is_its_own_size_again() {
        let mut z = Zooms::default();
        assert_eq!(z.of("docs.rs"), 1.0);
        assert!(z.set("docs.rs", 1.25));
        assert!(!z.set("docs.rs", 1.25), "the same again changes nothing");
        assert!(z.set("localhost:3000", 0.9));
        assert_eq!((z.of("docs.rs"), z.of("localhost:3000"), z.of("localhost:8080")), (1.25, 0.9, 1.0));
        // written and read back the same
        assert_eq!(z.text(), "docs.rs 1.25\nlocalhost:3000 0.9\n");
        assert_eq!(Zooms::parse(&z.text()), z);
        // its own size is not kept
        assert!(z.set("docs.rs", 1.0));
        assert!(!z.set("docs.rs", 1.0));
        assert_eq!(z.text(), "localhost:3000 0.9\n");
    }

    #[test]
    fn a_file_with_lines_that_are_not_zooms_loses_only_those() {
        let z = Zooms::parse("docs.rs 1.5\n\nnonsense\nexample.com big\nfar.example 40\nsmall.example 0.1\nplain.example 1\n  spaced.example 0.75  \n");
        assert_eq!(z.text(), "docs.rs 1.5\nspaced.example 0.75\n");
    }
}
