//! What the board asks the server, asked behind it: a key is never kept
//! waiting for an answer. Most answers come in a millisecond (this
//! machine's), and are shown at once; one that takes its time (another
//! machine's pane, its inbox, its files: the server asks that machine, which
//! may be slow or gone) is shown when it comes, the last one until then.
//! Each question is asked once at a time, however often the board looks.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// How many questions' last answers are kept: a round asks some 15; the
/// one looked at longest ago goes first (a pane's screen each, a directory
/// each: not kept for every one the board ever showed).
const KEPT: usize = 64;

/// The server's answer: exit code, what it printed, what it said was wrong.
pub type Answer = (i32, String, String);

/// Asks the server one question, waiting for its answer (run off the board's
/// thread).
pub type Ask = Arc<dyn Fn(&[String]) -> Answer + Send + Sync>;

/// What came back: a look's question, or an action's (`run`).
enum Came {
    Look(Vec<String>, Answer),
    Ran(u64, Vec<String>, Answer),
}

pub struct Asker {
    ask: Ask,
    tx: Sender<Came>,
    rx: Receiver<Came>,
    /// The last answer to each question.
    answers: HashMap<Vec<String>, Answer>,
    /// When each question was last looked at (counted in looks).
    looked: HashMap<Vec<String>, u64>,
    looks: u64,
    /// The questions asked and not answered yet.
    asking: HashSet<Vec<String>>,
    /// Actions run and not answered yet, by their number.
    running: HashSet<u64>,
    /// Actions answered and not told yet, by their number.
    ran: Vec<(u64, Vec<String>, Answer)>,
    next_run: u64,
}

impl Asker {
    pub fn new(ask: Ask) -> Self {
        let (tx, rx) = channel();
        Asker {
            ask,
            tx,
            rx,
            answers: HashMap::new(),
            looked: HashMap::new(),
            looks: 0,
            asking: HashSet::new(),
            running: HashSet::new(),
            ran: Vec::new(),
            next_run: 0,
        }
    }

    /// The answer to `argv`: a new one when it comes within `wait`, else
    /// the last one there was (None: none yet). Asked again only when the
    /// last ask has been answered; while one is under way, nothing is waited
    /// for.
    pub fn look(&mut self, argv: &[String], wait: Duration) -> Option<Answer> {
        self.collect();
        self.looks += 1;
        self.looked.insert(argv.to_vec(), self.looks);
        if self.asking.contains(argv) {
            return self.answers.get(argv).cloned();
        }
        self.asking.insert(argv.to_vec());
        let (ask, tx, q) = (self.ask.clone(), self.tx.clone(), argv.to_vec());
        std::thread::spawn(move || {
            let a = ask(&q);
            let _ = tx.send(Came::Look(q, a));
        });
        self.wait_for(wait, |s| !s.asking.contains(argv));
        self.answers.get(argv).cloned()
    }

    /// Runs `argv` (an action: never one answer for two runs): its answer
    /// when it comes within `wait`; else None, and the answer is given by
    /// `take_ran` once it comes.
    pub fn run(&mut self, argv: &[String], wait: Duration) -> Option<Answer> {
        self.collect();
        let n = self.next_run;
        self.next_run += 1;
        self.running.insert(n);
        let (ask, tx, q) = (self.ask.clone(), self.tx.clone(), argv.to_vec());
        std::thread::spawn(move || {
            let a = ask(&q);
            let _ = tx.send(Came::Ran(n, q, a));
        });
        self.wait_for(wait, |s| !s.running.contains(&n));
        if self.running.contains(&n) {
            return None;
        }
        // Answered in time: told now, not again later.
        let at = self.ran.iter().position(|(m, _, _)| *m == n)?;
        Some(self.ran.remove(at).2)
    }

    /// Actions answered since they were run and not waited for.
    pub fn take_ran(&mut self) -> Vec<(Vec<String>, Answer)> {
        self.collect();
        std::mem::take(&mut self.ran).into_iter().map(|(_, q, a)| (q, a)).collect()
    }

    /// Whether anything asked is still under way.
    pub fn busy(&self) -> bool {
        !self.asking.is_empty() || !self.running.is_empty()
    }

    /// Waits `within` for what comes from `input` (a key); the time up, or
    /// an answer still to come coming first (looked for every `poll`),
    /// gives None, and the board is read again; Err: the input is gone.
    pub fn wait_input<T>(&mut self, input: &Receiver<T>, within: Duration, poll: Duration) -> Result<Option<T>, ()> {
        let until = Instant::now() + within;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let slice = if self.busy() { left.min(poll) } else { left };
            match input.recv_timeout(slice) {
                Ok(e) => return Ok(Some(e)),
                Err(RecvTimeoutError::Timeout) => {
                    if self.collect() || Instant::now() >= until {
                        return Ok(None);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Err(()),
            }
        }
    }

    /// Takes in what came; whether anything did.
    pub fn collect(&mut self) -> bool {
        let mut any = false;
        while let Ok(c) = self.rx.try_recv() {
            self.take(c);
            any = true;
        }
        any
    }

    fn take(&mut self, c: Came) {
        match c {
            Came::Look(q, a) => {
                self.asking.remove(&q);
                self.answers.insert(q, a);
                self.forget_oldest();
            }
            Came::Ran(n, q, a) => {
                self.running.remove(&n);
                self.ran.push((n, q, a));
            }
        }
    }

    /// Past KEPT answers, the one looked at longest ago is forgotten (not
    /// one still being asked: its answer comes back to be kept).
    fn forget_oldest(&mut self) {
        while self.answers.len() > KEPT {
            let Some(old) = self
                .answers
                .keys()
                .filter(|q| !self.asking.contains(*q))
                .min_by_key(|q| self.looked.get(*q).copied().unwrap_or(0))
                .cloned()
            else {
                return;
            };
            self.answers.remove(&old);
            self.looked.remove(&old);
        }
    }

    /// Takes in what comes until `done` or `wait` is up.
    fn wait_for(&mut self, wait: Duration, done: impl Fn(&Self) -> bool) {
        let until = Instant::now() + wait;
        while !done(self) {
            let left = until.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(c) => self.take(c),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn q(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    /// A server that answers "here" at once and "there" after `slow`,
    /// counting what it is asked.
    fn server(slow: Duration) -> (Ask, Arc<AtomicUsize>) {
        let n = Arc::new(AtomicUsize::new(0));
        let count = n.clone();
        let ask: Ask = Arc::new(move |argv: &[String]| {
            let i = count.fetch_add(1, Ordering::SeqCst);
            if argv[0] == "there" {
                std::thread::sleep(slow);
            }
            (0, format!("{} {i}", argv.join(" ")), String::new())
        });
        (ask, n)
    }

    /// Waiting for a key, the board is read again as soon as an answer
    /// still to come comes, not a whole second later; a key comes first;
    /// no input left ends it.
    #[test]
    fn an_answer_that_comes_while_waiting_for_a_key_ends_the_wait() {
        let (ask, _) = server(Duration::from_millis(150));
        let mut a = Asker::new(ask);
        let (keys, input) = channel::<char>();
        let poll = Duration::from_millis(20);
        assert!(a.look(&q("there"), Duration::ZERO).is_none());
        let began = Instant::now();
        assert_eq!(a.wait_input(&input, Duration::from_secs(5), poll), Ok(None));
        let waited = began.elapsed();
        assert!(waited < Duration::from_secs(1), "waited {waited:?}");
        assert!(a.answers.contains_key(&q("there")), "taken in");
        // Nothing under way: the whole time, unless a key comes.
        let began = Instant::now();
        assert_eq!(a.wait_input(&input, Duration::from_millis(100), poll), Ok(None));
        assert!(began.elapsed() >= Duration::from_millis(100));
        keys.send('j').unwrap();
        assert_eq!(a.wait_input(&input, Duration::from_secs(5), poll), Ok(Some('j')));
        drop(keys);
        assert_eq!(a.wait_input(&input, Duration::from_secs(5), poll), Err(()));
    }

    /// This machine's answer comes at once and is new each time: the board
    /// shows what is, as it did when it waited.
    #[test]
    fn a_quick_answer_is_shown_at_once_and_new_each_look() {
        let (ask, n) = server(Duration::ZERO);
        let mut a = Asker::new(ask);
        let wait = Duration::from_secs(5);
        assert_eq!(a.look(&q("here"), wait).unwrap().1, "here 0");
        assert_eq!(a.look(&q("here"), wait).unwrap().1, "here 1");
        assert_eq!(n.load(Ordering::SeqCst), 2);
        assert!(!a.busy());
    }

    /// One that takes its time is not waited for past `wait`: nothing yet,
    /// then the last answer, never a second ask while the first is under
    /// way; once it comes, the next look asks again.
    #[test]
    fn a_slow_answer_is_not_waited_for_and_not_asked_twice() {
        let (ask, n) = server(Duration::from_millis(300));
        let mut a = Asker::new(ask);
        let wait = Duration::from_millis(20);
        let t = Instant::now();
        assert_eq!(a.look(&q("there"), wait), None, "none yet");
        for _ in 0..5 {
            assert_eq!(a.look(&q("there"), wait), None);
        }
        assert!(t.elapsed() < Duration::from_millis(200), "waited {:?}", t.elapsed());
        assert_eq!(n.load(Ordering::SeqCst), 1, "asked once");
        assert!(a.busy());
        // Answered: taken in, and the next look asks again, the last answer
        // shown meanwhile.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !a.collect() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!a.busy());
        assert_eq!(a.look(&q("there"), wait).unwrap().1, "there 0", "the last, while asked again");
        assert_eq!(n.load(Ordering::SeqCst), 2);
        // This machine's own question meanwhile: answered at once.
        assert_eq!(a.look(&q("here"), Duration::from_secs(5)).unwrap().1, "here 2");
    }

    /// An action is run each time it is asked for, and its answer is given
    /// once: at once when it comes in time, later by `take_ran` when not.
    #[test]
    fn an_action_runs_each_time_and_is_answered_once() {
        let (ask, n) = server(Duration::from_millis(200));
        let mut a = Asker::new(ask);
        assert_eq!(a.run(&q("here go"), Duration::from_secs(5)).unwrap().1, "here go 0");
        assert_eq!(a.run(&q("here go"), Duration::from_secs(5)).unwrap().1, "here go 1", "run again");
        assert!(a.take_ran().is_empty(), "told already");
        assert_eq!(a.run(&q("there go"), Duration::from_millis(10)), None, "not waited for");
        let deadline = Instant::now() + Duration::from_secs(5);
        let got = loop {
            let r = a.take_ran();
            if !r.is_empty() {
                break r;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(got, vec![(q("there go"), (0, "there go 2".to_string(), String::new()))]);
        assert_eq!(n.load(Ordering::SeqCst), 3);
        assert!(!a.busy());
    }

    /// The board open for hours, looking at pane after pane: no more than
    /// KEPT answers are kept, the ones looked at last.
    #[test]
    fn only_the_answers_looked_at_last_are_kept() {
        let (ask, _) = server(Duration::ZERO);
        let mut a = Asker::new(ask);
        let wait = Duration::from_secs(5);
        for i in 0..KEPT + 40 {
            assert!(a.look(&q(&format!("here {i}")), wait).is_some());
            // One looked at all along stays.
            assert!(a.look(&q("here always"), wait).is_some());
        }
        assert_eq!(a.answers.len(), KEPT);
        assert!(a.looked.len() <= KEPT);
        assert!(a.answers.contains_key(&q("here always")));
        assert!(a.answers.contains_key(&q(&format!("here {}", KEPT + 39))), "the last one");
        assert!(!a.answers.contains_key(&q("here 0")), "the first one, forgotten");
    }

    /// An answer that comes after the board stopped waiting is kept for the
    /// next look, not lost.
    #[test]
    fn a_late_answer_is_kept_for_the_next_look() {
        let gate = Arc::new(Mutex::new(()));
        let held = gate.lock().unwrap();
        let g = gate.clone();
        let ask: Ask = Arc::new(move |argv: &[String]| {
            drop(g.lock().unwrap());
            (0, argv.join(" "), String::new())
        });
        let mut a = Asker::new(ask);
        assert_eq!(a.look(&q("there"), Duration::from_millis(10)), None);
        drop(held);
        let deadline = Instant::now() + Duration::from_secs(5);
        while a.busy() {
            a.collect();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(a.answers.get(&q("there")).map(|a| a.1.as_str()), Some("there"));
    }
}
