//! The watch kept on a tab's link: one for every tab, shown or parked,
//! held by the pool. It is what decides that a daemon has stopped
//! answering, that a link is to be given up on, and when one is made
//! again -- the same way wherever the session is, so that a session
//! nobody is looking at is not left frozen behind a link that died
//! without saying so, and comes back by itself as the shown one does.
//!
//! It is a machine with the clock passed in, and does nothing itself:
//! each tick it is told how the link stands (`Link`) and says what to
//! do (`Do`): send a ping, or attach again. Whoever holds the link does
//! it -- the window for the session it shows (`standing`), the pool for
//! the rest.
//!
//! A ping goes every few seconds; one not answered in time and the link
//! is stalled (the daemon is not answering, the link still open); stalled
//! long enough, it is given up on and made again, unless edits made here
//! have not reached the daemon, which a link still open may yet deliver.
//! A link that closed, or an attach that failed, is tried again soon and
//! then less often. When the Mac wakes or its network changes (`woke`:
//! the pool notices both) a link is asked at once and given a moment to
//! answer, not the whole of a ping's patience, and whatever was waiting
//! to be tried again is tried now, the waits starting over.
//!
//! Silence is only judged by one who was listening. A tick that comes
//! late -- the app was not running: napped, or stopped at a beachball --
//! may find an answer not yet read, so it judges nothing by the time
//! that passed, and the waits it had begun start over from it.

use std::time::{Duration, Instant};

/// Seconds between attaches tried by themselves: soon, then less often.
const BACKOFF: [u64; 6] = [1, 2, 5, 10, 20, 30];
/// How often a link is pinged.
pub const PING: Duration = Duration::from_secs(3);
/// A ping not answered in this long: the link is stalled.
pub const PATIENCE: Duration = Duration::from_secs(8);
/// A stalled link given up on, this long after the ping it did not
/// answer.
pub const GIVE_UP: Duration = Duration::from_secs(15);
/// After a wake, an answer this soon or the link is taken for dead --
/// or four round trips of the link's own, when that is longer (a link
/// that has always been slow is not dead for being slow).
pub const PROBE: Duration = Duration::from_secs(2);

/// A tick this long after the last was not listening meanwhile (the
/// pool ticks every second, a window ten times that).
pub const LATE: Duration = Duration::from_secs(3);

/// The next try, `step` tries in.
pub fn backoff(step: usize) -> Duration {
    Duration::from_secs(BACKOFF[step.min(BACKOFF.len() - 1)])
}

/// When the next attach is tried, and how many have been.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retry {
    pub at: Instant,
    pub step: usize,
}

/// How a tab's link stands, as whoever holds it sees it this tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// There is one, and it has not closed: when its last pong came, and
    /// whether edits made here have not yet reached the daemon.
    Open { pong: Option<Instant>, unconfirmed: bool },
    /// There is none (it closed, or an attach failed), and whether
    /// trying again could mend that.
    Down { hopeless: bool },
    /// One is being made.
    Coming,
}

/// What the tick asks of whoever holds the link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Do {
    /// Send a ping.
    pub ping: bool,
    /// Attach again: the link there is (if any) is let go first.
    pub attach: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watch {
    /// The ping still waiting for its answer: when it went.
    asked: Option<Instant>,
    /// When a ping last went at all.
    pinged: Option<Instant>,
    /// How long the last answer took.
    pub rtt: Option<Duration>,
    /// The link is stalled: since the ping it has not answered.
    stalled: Option<Instant>,
    /// The Mac woke (or its network changed) and the link has not
    /// answered since: when that was, once its ping has gone; and
    /// whether it has yet to go.
    probed: Option<Instant>,
    probe: bool,
    /// When the next attach is tried by itself.
    pub retry: Option<Retry>,
    /// When the last tick was.
    ticked: Option<Instant>,
}

impl Watch {
    /// The daemon has stopped answering, the link still open.
    pub fn stalled(&self) -> bool {
        self.stalled.is_some()
    }

    /// A link was just made for the tab: it starts unwatched.
    pub fn fresh(&mut self) {
        *self = Watch::default();
    }

    /// The Mac woke, or its network changed: a link there is may have
    /// died without saying so, and is asked now; a try that was waiting
    /// its turn is made now, and the waits start over.
    pub fn woke(&mut self, now: Instant) {
        self.probe = true;
        if self.retry.is_some() {
            self.retry = Some(Retry { at: now, step: 0 });
        }
    }

    /// One tick: what to do, the link standing as `link` says.
    pub fn tick(&mut self, now: Instant, link: Link) -> Do {
        let mut act = Do::default();
        let late = self.ticked.is_some_and(|t| now.duration_since(t) > LATE);
        self.ticked = Some(now);
        match link {
            Link::Coming => {
                self.quiet();
            }
            Link::Down { hopeless } => {
                self.quiet();
                if hopeless {
                    self.retry = None;
                } else if self.retry.is_none() {
                    self.retry = Some(Retry { at: now + backoff(0), step: 0 });
                }
            }
            Link::Open { pong, unconfirmed } => {
                // answered: the pong came after the ping that waits
                if let Some(asked) = self.asked {
                    if let Some(pong) = pong.filter(|p| *p >= asked) {
                        self.rtt = Some(pong.duration_since(asked));
                        self.asked = None;
                        self.stalled = None;
                        self.probed = None;
                    }
                }
                // not listening since the last tick: the silence proves
                // nothing, and is counted from now
                if late {
                    for wait in [&mut self.asked, &mut self.stalled, &mut self.probed] {
                        *wait = wait.map(|_| now);
                    }
                }
                // a wake: asked now, whatever the last ping's age
                if std::mem::take(&mut self.probe) {
                    act.ping = true;
                    self.probed = Some(now);
                }
                // every few seconds, answered or not: one not answered
                // is asked again as often, the wait counted from the first
                if self.pinged.is_none_or(|p| now.duration_since(p) >= PING) {
                    act.ping = true;
                }
                if act.ping {
                    self.asked = self.asked.or(Some(now));
                    self.pinged = Some(now);
                }
                // no answer in a ping's patience: stalled
                if let Some(asked) = self.asked {
                    if self.stalled.is_none() && now.duration_since(asked) > PATIENCE {
                        self.stalled = Some(asked);
                    }
                }
                // no answer soon after a wake: dead, and tried again at
                // once -- unless edits wait on it, which only this link
                // can still deliver
                let patience = PROBE.max(self.rtt.map_or(Duration::ZERO, |r| r * 4));
                if let Some(woke) = self.probed {
                    if self.asked.is_some() && now.duration_since(woke) > patience {
                        self.probed = None;
                        self.stalled = self.stalled.or(self.asked);
                        if !unconfirmed {
                            self.retry = Some(Retry { at: now, step: 0 });
                        }
                    }
                }
                match self.stalled {
                    // up: nothing to try again
                    None => self.retry = None,
                    Some(since) => {
                        if self.retry.is_none() && !unconfirmed && now.duration_since(since) > GIVE_UP {
                            self.retry = Some(Retry { at: now, step: 0 });
                        }
                        // edits that have turned up unconfirmed since:
                        // the link is waited for after all
                        if unconfirmed {
                            self.retry = None;
                        }
                    }
                }
            }
        }
        if let Some(r) = self.retry {
            if now >= r.at && link != Link::Coming {
                act.attach = true;
                act.ping = false;
                self.retry = Some(Retry { at: now + backoff(r.step + 1), step: r.step + 1 });
            }
        }
        act
    }

    /// No link to ask anything of.
    fn quiet(&mut self) {
        self.asked = None;
        self.pinged = None;
        self.stalled = None;
        self.probed = None;
        self.probe = false;
    }
}

/// Whether the Mac slept between two looks at the wall clock that should
/// have been `every` apart: the time that passed is far more than that.
/// (By the wall clock, since the one timers run by stops while the Mac
/// sleeps and so never shows the gap.)
pub fn slept(before: std::time::SystemTime, now: std::time::SystemTime, every: Duration) -> bool {
    now.duration_since(before).is_ok_and(|gap| gap > every + Duration::from_secs(5))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A link that answers each ping `rtt` after it went, ticked every
    /// 100 ms from `t0` for `for_`: where the clock ends.
    fn answering(w: &mut Watch, t0: Instant, for_: Duration, rtt: Duration) -> Instant {
        let mut pong = None;
        let mut sent: Option<Instant> = None;
        let mut now = t0;
        while now < t0 + for_ {
            if let Some(s) = sent.filter(|s| now >= *s + rtt) {
                pong = Some(s + rtt);
                sent = None;
            }
            let act = w.tick(now, Link::Open { pong, unconfirmed: false });
            assert!(!act.attach, "a link that answers is not made again");
            if act.ping {
                sent = sent.or(Some(now));
            }
            now += Duration::from_millis(100);
        }
        now
    }

    #[test]
    fn tries_come_soon_then_less_often() {
        assert_eq!(backoff(0), secs(1));
        assert!(backoff(1) > backoff(0) && backoff(3) > backoff(2));
        assert_eq!(backoff(99), secs(30));
    }

    #[test]
    fn a_link_that_answers_is_pinged_every_few_seconds_and_stays_up() {
        let t0 = Instant::now();
        let mut w = Watch::default();
        let mut pings = 0;
        let mut pong = None;
        for i in 0..300u64 {
            let now = t0 + Duration::from_millis(100 * i);
            let act = w.tick(now, Link::Open { pong, unconfirmed: false });
            if act.ping {
                pings += 1;
                pong = Some(now + Duration::from_millis(40));
            }
            assert!(!w.stalled() && w.retry.is_none() && !act.attach);
        }
        // thirty seconds: a ping at once and one each three seconds
        // after its answer, never faster
        assert!((9..=10).contains(&pings), "{pings} pings");
        assert_eq!(w.rtt, Some(Duration::from_millis(40)));
    }

    #[test]
    fn a_ping_missed_is_a_stall_then_the_link_is_given_up_on_and_made_again() {
        let t0 = Instant::now();
        let mut w = Watch::default();
        let t = answering(&mut w, t0, secs(10), Duration::from_millis(30));
        // the daemon stops answering; the link stays open
        let last = Link::Open { pong: Some(t), unconfirmed: false };
        let mut now = t;
        let mut stalled_at = None;
        let mut attached_at = None;
        let mut pings = 0;
        while now < t + secs(40) && attached_at.is_none() {
            let act = w.tick(now, last);
            pings += u32::from(act.ping);
            if w.stalled() && stalled_at.is_none() {
                stalled_at = Some(now);
            }
            if act.attach {
                attached_at = Some(now);
            }
            now += Duration::from_millis(100);
        }
        let (stalled_at, attached_at) = (stalled_at.expect("never stalled"), attached_at.expect("never given up on"));
        // stalled a ping's patience after the ping it missed (which went
        // within three seconds), given up on fifteen after that ping
        assert!(stalled_at.duration_since(t) > PATIENCE && stalled_at.duration_since(t) < PATIENCE + PING + secs(1), "{:?}", stalled_at.duration_since(t));
        assert!(attached_at.duration_since(t) > GIVE_UP && attached_at.duration_since(t) < GIVE_UP + PING + secs(1), "{:?}", attached_at.duration_since(t));
        // asked again meanwhile, no faster than a link that answers is
        assert!((4..=7).contains(&pings), "{pings} pings");
        // the attach is on its way, then fails: tried again after two
        // seconds, then five -- less and less often
        assert_eq!(w.tick(now, Link::Coming), Do::default());
        let down = Link::Down { hopeless: false };
        let mut tries = Vec::new();
        let from = attached_at;
        while now < from + secs(70) {
            if w.tick(now, down).attach {
                tries.push(now.duration_since(from).as_secs());
            }
            now += Duration::from_millis(100);
        }
        assert_eq!(tries, [2, 7, 17, 37, 67]);
        // and it comes up: the link is new, nothing waits to be tried
        w.fresh();
        answering(&mut w, now, secs(10), Duration::from_millis(30));
        assert!(!w.stalled() && w.retry.is_none());
    }

    #[test]
    fn a_stall_that_ends_is_only_that() {
        let t0 = Instant::now();
        let mut w = Watch::default();
        let t = answering(&mut w, t0, secs(5), Duration::from_millis(30));
        let quiet = Link::Open { pong: Some(t), unconfirmed: false };
        let mut now = t;
        while now < t + secs(12) {
            assert!(!w.tick(now, quiet).attach);
            now += Duration::from_millis(100);
        }
        assert!(w.stalled());
        // the daemon answers after all, before the link is given up on
        let act = w.tick(now, Link::Open { pong: Some(now), unconfirmed: false });
        assert!(!w.stalled() && w.retry.is_none() && !act.attach);
    }

    #[test]
    fn a_stalled_link_with_edits_on_it_is_waited_for() {
        let t0 = Instant::now();
        let mut w = Watch::default();
        let t = answering(&mut w, t0, secs(5), Duration::from_millis(30));
        // edits made here have not reached the daemon: only this link
        // can still deliver them, however long it is stalled
        let waiting = Link::Open { pong: Some(t), unconfirmed: true };
        let mut now = t;
        while now < t + secs(120) {
            assert!(!w.tick(now, waiting).attach);
            now += Duration::from_millis(100);
        }
        assert!(w.stalled() && w.retry.is_none());
        // they arrive, the link still silent: given up on now
        assert!(w.tick(now, Link::Open { pong: Some(t), unconfirmed: false }).attach);
    }

    #[test]
    fn a_link_that_closed_is_tried_soon_and_one_past_mending_never() {
        let t0 = Instant::now();
        let mut w = Watch::default();
        let down = Link::Down { hopeless: false };
        assert!(!w.tick(t0, down).attach);
        assert_eq!(w.retry, Some(Retry { at: t0 + secs(1), step: 0 }));
        assert!(!w.tick(t0 + Duration::from_millis(900), down).attach);
        assert!(w.tick(t0 + secs(1), down).attach);
        // a daemon of another build, a tab let go: nothing is tried
        let mut w = Watch::default();
        for i in 0..100 {
            assert!(!w.tick(t0 + secs(i), Link::Down { hopeless: true }).attach);
        }
        assert_eq!(w.retry, None);
    }

    #[test]
    fn waking_asks_the_link_at_once_and_starts_the_waits_over() {
        let t0 = Instant::now();
        // a link that was fine, the Mac asleep an hour: on waking it is
        // asked at once, and answers -- nothing more
        let mut w = Watch::default();
        let t = answering(&mut w, t0, secs(4), Duration::from_millis(30));
        w.woke(t);
        assert!(w.tick(t, Link::Open { pong: Some(t - secs(1)), unconfirmed: false }).ping);
        let act = w.tick(t + Duration::from_millis(100), Link::Open { pong: Some(t + Duration::from_millis(50)), unconfirmed: false });
        assert!(!act.attach && !w.stalled() && w.retry.is_none());
        // one that died while the Mac slept says nothing: taken for dead
        // in two seconds, not a ping's eight and a stall's fifteen
        let mut w = Watch::default();
        let t = answering(&mut w, t0, secs(4), Duration::from_millis(30));
        let dead = Link::Open { pong: Some(t - secs(1)), unconfirmed: false };
        w.woke(t);
        let mut now = t;
        let mut attached = None;
        while now < t + secs(10) && attached.is_none() {
            if w.tick(now, dead).attach {
                attached = Some(now.duration_since(t));
            }
            now += Duration::from_millis(100);
        }
        let took = attached.expect("a dead link was not made again");
        assert!(took > PROBE && took < PROBE + secs(1), "{took:?}");
        // a link that has always been slow is given four of its round
        // trips, not taken for dead at two seconds
        let mut w = Watch::default();
        let t = answering(&mut w, t0, secs(12), Duration::from_millis(900));
        assert_eq!(w.rtt, Some(Duration::from_millis(900)));
        w.woke(t);
        let slow = Link::Open { pong: Some(t - secs(1)), unconfirmed: false };
        let mut now = t;
        while now < t + secs(3) {
            assert!(!w.tick(now, slow).attach, "given up on after {:?}", now.duration_since(t));
            now += Duration::from_millis(100);
        }
        // a tab far into its tries (the host was off all night): waking
        // tries it now, and the waits start over from the first
        let mut w = Watch::default();
        let down = Link::Down { hopeless: false };
        let mut now = t0;
        while now < t0 + secs(60) {
            w.tick(now, down);
            now += Duration::from_millis(100);
        }
        assert!(w.retry.is_some_and(|r| r.step >= 4 && r.at > now + secs(2)), "{:?}", w.retry);
        w.woke(now);
        assert!(w.tick(now, down).attach);
        assert_eq!(w.retry, Some(Retry { at: now + backoff(1), step: 1 }));
        // and waking does not start a tab nobody was trying (let go)
        let mut w = Watch::default();
        w.tick(now, Link::Down { hopeless: true });
        w.woke(now);
        assert!(!w.tick(now, Link::Down { hopeless: true }).attach);
    }

    #[test]
    fn a_tick_that_comes_late_judges_nothing_by_the_silence_it_was_not_there_for() {
        let t0 = Instant::now();
        let mut w = Watch::default();
        let t = answering(&mut w, t0, secs(4), Duration::from_millis(30));
        // a ping goes, and the app is not run for a minute (napped):
        // its answer may be waiting unread
        let unread = Link::Open { pong: Some(t - secs(2)), unconfirmed: false };
        let mut now = t;
        while now < t + secs(4) {
            w.tick(now, unread);
            now += Duration::from_millis(100);
        }
        let back = now + secs(60);
        let act = w.tick(back, unread);
        assert!(!act.attach && !w.stalled(), "judged by a minute it was not listening for");
        // read a moment later, it is an answer like any other
        let act = w.tick(back + Duration::from_millis(100), Link::Open { pong: Some(back + Duration::from_millis(50)), unconfirmed: false });
        assert!(!act.attach && !w.stalled() && w.retry.is_none());
        // and one that truly never comes is judged from there, in full
        let mut now = back + Duration::from_millis(200);
        let silent = Link::Open { pong: Some(back + Duration::from_millis(50)), unconfirmed: false };
        let mut gave_up = None;
        while now < back + secs(40) && gave_up.is_none() {
            if w.tick(now, silent).attach {
                gave_up = Some(now.duration_since(back));
            }
            now += Duration::from_millis(100);
        }
        assert!(gave_up.is_some_and(|d| d > GIVE_UP), "{gave_up:?}");
    }

    #[test]
    fn the_mac_slept_when_the_wall_clock_ran_far_ahead_of_the_tick() {
        let t = std::time::SystemTime::now();
        assert!(!slept(t, t + secs(1), secs(1)));
        assert!(!slept(t, t + secs(4), secs(1)), "a busy moment is not a sleep");
        assert!(slept(t, t + secs(3600), secs(1)));
        // the clock set back is no sleep
        assert!(!slept(t + secs(100), t, secs(1)));
    }
}
