//! A browser's download before it belongs to OrielFolder.
//!
//! The site is asked for real, because only that shows whether it answers the same way
//! as it did in the browser. The open answer is then held back: nothing is written and
//! no task exists until the browser agrees to give up its own copy.
use super::*;
use fetch::{Answer, Connections, Error};
use std::sync::{mpsc, Condvar};

/// The browser gives up its copy only after our confirmation, so a hold that nobody
/// confirms is simply forgotten.
const CONFIRM_WITHIN: Duration = Duration::from_secs(10);
pub(super) const PER_SITE: usize = 2;

/// One download as the browser describes it.
pub struct Click {
    pub request: Request,
    /// Where the redirects ended. A link that works only once may still answer there.
    pub last_url: Option<String>,
    pub size: Option<u64>,
    pub content_type: Option<String>,
    pub identity: fetch::Identity,
}

/// One way to ask for the file, tried in order.
pub(crate) struct Link {
    pub url: String,
    pub part: PathBuf,
    pub checkpoint: Vec<u8>,
    pub replacing: bool,
}

#[derive(Clone)]
pub(crate) enum HeldTarget {
    BuiltIn(usize),
    External(String),
}

enum Step {
    Asking {
        held: mpsc::Sender<()>,
        probe_finished: bool,
    },
    /// The answer to this link is good, and its connection is open.
    Held(HeldTarget),
    Taken(Connections),
    Declined,
}

/// What the download thread needs to know about a trial.
pub(crate) struct OnTrial {
    pub hold: Arc<Hold>,
    pub external_urls: Vec<String>,
    pub other_links: Vec<Link>,
}

/// Shared by the queue and the thread that holds the connection.
pub(crate) struct Hold {
    step: Mutex<Step>,
    changed: Condvar,
    size: Option<u64>,
    content_type: Option<String>,
    confirm_within: Duration,
}

impl Hold {
    fn new(held: mpsc::Sender<()>, confirm_within: Duration) -> Self {
        Self {
            step: Mutex::new(Step::Asking {
                held,
                probe_finished: false,
            }),
            changed: Condvar::new(),
            size: None,
            content_type: None,
            confirm_within,
        }
    }

    /// Runs on the download thread, for the answer to `link` using the browser's sign-in.
    pub fn wait(&self, answer: &Answer, link: usize) -> Result<Connections, Error> {
        let mut step = self.step.lock().unwrap();
        let held = match &*step {
            Step::Taken(connections) => return Ok(*connections),
            Step::Asking { held, .. } => held,
            _ => return Err(Error::Cancelled),
        };
        if !self.matches(answer) {
            return Err(Error::UseBrowser);
        }
        if held.send(()).is_err() {
            *step = Step::Declined;
            return Err(Error::Cancelled);
        }
        *step = Step::Held(HeldTarget::BuiltIn(link));
        step = self
            .changed
            .wait_timeout_while(step, self.confirm_within, |s| matches!(s, Step::Held(_)))
            .unwrap()
            .0;
        if let Step::Taken(connections) = &*step {
            return Ok(*connections);
        }
        *step = Step::Declined;
        Err(Error::Cancelled)
    }

    /// Runs for a credential-free probe when an external downloader is selected.
    /// Holds the open connection until confirmation, then returns so the connection closes.
    pub fn wait_external(&self, answer: &Answer, url: &str) -> Result<(), Error> {
        let mut step = self.step.lock().unwrap();
        let Step::Asking {
            held,
            probe_finished: false,
        } = &*step
        else {
            return Err(Error::Cancelled);
        };
        if !self.matches(answer) {
            return Err(Error::UseBrowser);
        }
        if held.send(()).is_err() {
            *step = Step::Declined;
            return Err(Error::Cancelled);
        }
        *step = Step::Held(HeldTarget::External(url.to_owned()));
        self.changed.notify_all();
        step = self
            .changed
            .wait_timeout_while(step, self.confirm_within, |s| matches!(s, Step::Held(_)))
            .unwrap()
            .0;
        if matches!(*step, Step::Held(_)) {
            *step = Step::Declined;
        }
        Err(Error::Cancelled)
    }

    pub(super) fn matches(&self, answer: &Answer) -> bool {
        if self.size.is_none() && self.content_type.is_none() {
            // A context-menu click has no browser response to compare. HTTP validation rejects pages.
            return true;
        }
        if let (Some(browser), Some(site)) = (self.size, answer.total) {
            return browser == site;
        }
        // Reopening a URL used by a browser form can return a different resource.
        match (
            normalized_content_type(self.content_type.as_deref()),
            normalized_content_type(answer.content_type.as_deref()),
        ) {
            (Some(browser), Some(site)) => browser == site,
            _ => false,
        }
    }

    fn held_target(&self) -> Option<HeldTarget> {
        match &*self.step.lock().unwrap() {
            Step::Held(target) => Some(target.clone()),
            _ => None,
        }
    }

    /// False if the wait is already over.
    fn take(&self, connections: Connections) -> bool {
        let mut step = self.step.lock().unwrap();
        if !matches!(*step, Step::Held(_)) {
            return false;
        }
        *step = Step::Taken(connections);
        self.changed.notify_all();
        true
    }

    /// Also tells whoever waits for the first answer that there will be none.
    pub fn decline(&self) {
        let mut step = self.step.lock().unwrap();
        if !matches!(*step, Step::Taken(_)) {
            *step = Step::Declined;
            self.changed.notify_all();
        }
    }

    pub fn is_asking(&self) -> bool {
        matches!(*self.step.lock().unwrap(), Step::Asking { .. })
    }

    /// The watchdog owns only the public probe's timeout. Once a connection is
    /// held, the browser gets its ordinary confirmation window.
    pub fn probe_should_stop(&self, timeout: Duration) -> bool {
        let step = self.step.lock().unwrap();
        let (mut step, _) = self
            .changed
            .wait_timeout_while(step, timeout, |step| {
                matches!(
                    step,
                    Step::Asking {
                        probe_finished: false,
                        ..
                    }
                )
            })
            .unwrap();
        match &mut *step {
            Step::Asking { probe_finished, .. } if !*probe_finished => {
                *probe_finished = true;
                true
            }
            Step::Declined => true,
            _ => false,
        }
    }

    pub fn finish_probe(&self) {
        let mut step = self.step.lock().unwrap();
        if let Step::Asking { probe_finished, .. } = &mut *step {
            *probe_finished = true;
        }
        self.changed.notify_all();
    }

    pub fn is_taken(&self) -> bool {
        matches!(*self.step.lock().unwrap(), Step::Taken(_))
    }

    fn is_declined(&self) -> bool {
        matches!(*self.step.lock().unwrap(), Step::Declined)
    }
}

fn normalized_content_type(content_type: Option<&str>) -> Option<String> {
    let content_type = content_type?.split(';').next()?.trim().to_ascii_lowercase();
    match content_type.as_str() {
        "" => None,
        "binary/octet-stream" => Some("application/octet-stream".to_owned()),
        _ => Some(content_type),
    }
}

pub(super) struct Trial {
    task: Task,
    /// The first link goes on with the part of this task, see `State::earlier_click`.
    earlier: Option<Task>,
    urls: Vec<String>,
    external: Selection,
    hold: Arc<Hold>,
    /// The thread that holds the connection has the only strong reference, so the
    /// sign-in of a forgotten trial ends with it.
    pub(super) identity: std::sync::Weak<fetch::Identity>,
    run: Option<Box<dyn Running>>,
}

#[cfg(test)]
impl Trial {
    pub(super) fn hold_for_test(&self) -> Arc<Hold> {
        self.hold.clone()
    }
}

impl Drop for Trial {
    fn drop(&mut self) {
        self.hold.decline();
        if let Some(run) = &mut self.run {
            run.cancel();
        }
    }
}

impl Queue {
    /// Asks the site for a browser's download. `held` hears once the site has sent the
    /// expected answer. It is dropped without a word if OrielFolder cannot take over.
    pub fn offer(&mut self, click: Click, held: mpsc::Sender<()>) -> io::Result<()> {
        self.offer_within(click, held, CONFIRM_WITHIN)
    }

    pub(super) fn offer_within(
        &mut self,
        click: Click,
        held: mpsc::Sender<()>,
        confirm_within: Duration,
    ) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        state.trials.retain(|_, trial| !trial.hold.is_declined());
        if !state.acquire()? {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let id = click.request.id;
        if state.trials.contains_key(&id) || state.tasks.iter().any(|t| t.id == id) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let first_url = click.request.url.clone();
        let mut task = Task::new(click.request)?;
        task.from_browser = true;
        task.form = click.identity.is_form();
        task.available().map_err(|_| io::ErrorKind::NotFound)?;
        task.skip_foreign_parts()?;

        let mut links = Vec::new();
        let earlier = state.earlier_click(&task, click.size).cloned();
        if let Some(earlier) = &earlier {
            links.push(Link {
                url: first_url.clone(),
                part: earlier.part(),
                checkpoint: earlier.checkpoint.clone(),
                replacing: true,
            });
        }
        let candidate_urls = if task.form {
            let final_url = click.last_url.unwrap_or_else(|| first_url.clone());
            // Using the browser's final URL must not send a form from HTTPS over plaintext HTTP.
            if first_url
                .get(..8)
                .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
                && final_url
                    .get(..7)
                    .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
            {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            vec![final_url]
        } else {
            let last_url = click.last_url.filter(|url| *url != first_url);
            [Some(first_url), last_url].into_iter().flatten().collect()
        };
        for url in &candidate_urls {
            links.push(Link {
                url: url.clone(),
                part: task.part(),
                checkpoint: Vec::new(),
                replacing: false,
            });
        }

        let allow_loopback = state.config.allow_loopback();
        let external = if task.form {
            Selection::BuiltIn
        } else {
            state.config.selection.clone()
        };
        let external_urls = if earlier.is_none() && !matches!(external, Selection::BuiltIn) {
            candidate_urls
                .into_iter()
                .filter(|url| selection::eligible_url_inner(url, allow_loopback))
                .collect()
        } else {
            Vec::new()
        };

        let hold = Arc::new(Hold {
            size: click.size,
            content_type: click.content_type,
            ..Hold::new(held, confirm_within)
        });
        let identity = Arc::new(click.identity);
        let mut trial = Trial {
            urls: links.iter().map(|link| link.url.clone()).collect(),
            external,
            hold: hold.clone(),
            identity: Arc::downgrade(&identity),
            earlier,
            run: None,
            task,
        };
        let mut links = links.into_iter();
        let first = links.next().ok_or(io::ErrorKind::InvalidInput)?;
        let work = Work {
            id,
            url: first.url,
            part: first.part,
            name: trial.task.hint.clone(),
            limit: state.config.speed_limit,
            checkpoint: first.checkpoint,
            replacing: first.replacing,
            identity: Some(identity),
            trial: Some(OnTrial {
                hold,
                external_urls,
                other_links: links.collect(),
            }),
            state: self.state.clone(),
            #[cfg(test)]
            allow_loopback,
        };
        trial.run = Some(self.backend.submit(work)?);
        state.trials.insert(id, trial);
        Ok(())
    }

    /// Makes the held download a task. After success, the browser may drop its copy.
    /// The same confirmation may arrive twice.
    pub fn take(&mut self, id: u64) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        if state.tasks.iter().any(|t| t.id == id) {
            return Ok(());
        }
        let trial = state.trials.remove(&id).ok_or(io::ErrorKind::NotFound)?;
        state.take(trial)?;
        drop(state);
        self.wake()
    }

    /// Drop a pending offer and report whether the task has already been saved.
    pub fn decline(&mut self, id: u64) -> bool {
        let mut state = self.state.lock().unwrap();
        state.trials.remove(&id);
        state
            .tasks
            .iter()
            .any(|task| task.id == id && task.adopted.is_none())
    }
}

fn hold_expired() -> io::Error {
    io::ErrorKind::TimedOut.into()
}

impl State {
    fn take(&mut self, trial: Trial) -> io::Result<()> {
        match trial.hold.held_target().ok_or_else(hold_expired)? {
            HeldTarget::External(url) => self.take_external(trial, &url),
            HeldTarget::BuiltIn(link) => self.take_built_in(trial, link),
        }
    }

    fn take_external(&mut self, mut trial: Trial, url: &str) -> io::Result<()> {
        let mut task = std::mem::take(&mut trial.task);
        task.host = host(url)?;
        task.link = fetch::protect(url.as_bytes())?;
        task.backend = trial.external.clone();
        task.from_browser = false;
        task.identity = None;
        task.phase = Phase::Queued;

        let before = self.tasks.clone();
        self.tasks.push(task);
        if let Err(error) = self.save() {
            self.tasks = before;
            return Err(error);
        }
        if !trial.hold.take(Connections::One) {
            self.tasks = before;
            self.save()?;
            return Err(hold_expired());
        }
        // Release the probe worker instead of inserting it as an active download;
        // `Queue::wake` immediately schedules the durable task onto its external backend.
        drop(trial.run.take());
        Ok(())
    }

    fn take_built_in(&mut self, mut trial: Trial, link: usize) -> io::Result<()> {
        let url = &trial.urls[link];
        let mut task = std::mem::take(&mut trial.task);
        task.host = host(url)?;
        task.link = fetch::protect(url.as_bytes())?;
        task.backend = Selection::BuiltIn;
        if !task.form {
            task.identity = trial.identity.upgrade();
        }
        task.phase = Phase::Downloading;
        let id = task.id;

        let before = self.tasks.clone();
        let connections = if task.form {
            Connections::One
        } else {
            self.connections_for(&task.host)
        };
        let continues = trial.earlier.is_some() && link == 0;
        // The user may have cancelled or continued it in the meantime.
        let earlier = trial.earlier.take().and_then(|earlier| {
            self.tasks.iter_mut().find(|t| {
                t.id == earlier.id && t.waits_for_click() && t.checkpoint == earlier.checkpoint
            })
        });
        match (earlier, continues) {
            (Some(earlier), true) => earlier.continue_as(task),
            (None, true) => return Err(hold_expired()),
            (Some(outdated), false) => {
                outdated.give_up();
                self.tasks.push(task);
            }
            (None, false) => self.tasks.push(task),
        }
        // Once this is on disk, the download survives even if this process does not.
        if let Err(error) = self.save() {
            self.tasks = before;
            return Err(error);
        }
        if !trial.hold.take(connections) {
            self.tasks = before;
            self.save()?;
            return Err(hold_expired());
        }
        if let Some(run) = trial.run.take() {
            self.active.insert(id, run);
        }
        Ok(())
    }

    /// A held connection cannot wait in line. Beyond the usual limits it stays alone,
    /// as it would in the browser.
    pub(super) fn connections_for(&self, host: &str) -> Connections {
        let same_site = self
            .tasks
            .iter()
            .filter(|t| t.host == host && self.active.contains_key(&t.id))
            .count();
        if same_site < PER_SITE && self.active.len() < self.config.max_active.clamp(1, 10) {
            Connections::Several
        } else {
            Connections::One
        }
    }
}

#[cfg(test)]
impl Hold {
    pub(super) fn expecting(size: Option<u64>, content_type: Option<&str>) -> Self {
        Self {
            size,
            content_type: content_type.map(str::to_owned),
            ..Self::new(mpsc::channel().0, CONFIRM_WITHIN)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trial_compares_lengths_when_both_are_known() {
        let browser = Hold::expecting(Some(5), Some("application/zip"));
        for (total, content_type, expected) in [
            (5, Some("application/pdf"), true),
            (5, None, true),
            (7, Some("application/zip"), false),
            (7, None, false),
            (0, Some("application/zip"), false),
        ] {
            let answer = Answer {
                total: Some(total),
                content_type: content_type.map(str::to_owned),
            };
            assert_eq!(
                browser.matches(&answer),
                expected,
                "site length {total}, type {content_type:?}"
            );
        }
    }

    #[test]
    fn trial_requires_matching_content_types_when_either_length_is_unknown() {
        let content_types = [
            Some("application/zip"),
            Some("application/pdf"),
            Some("application/octet-stream"),
            Some("binary/octet-stream"),
            None,
            Some(" ; x=y"),
        ];
        let expected_matches = [
            [true, false, false, false, false, false],
            [false, true, false, false, false, false],
            [false, false, true, true, false, false],
            [false, false, true, true, false, false],
            [false, false, false, false, false, false],
            [false, false, false, false, false, false],
        ];
        for (browser_size, site_size) in [(None, None), (Some(5), None), (None, Some(5))] {
            for (browser_index, browser_type) in content_types.into_iter().enumerate() {
                let browser = Hold::expecting(browser_size, browser_type);
                for (site_index, site_type) in content_types.into_iter().enumerate() {
                    let answer = Answer {
                        total: site_size,
                        content_type: site_type.map(str::to_owned),
                    };
                    assert_eq!(
                        browser.matches(&answer),
                        (browser_size.is_none() && browser_type.is_none())
                            || expected_matches[browser_index][site_index],
                        "browser length {browser_size:?}, type {browser_type:?}; site length {site_size:?}, type {site_type:?}"
                    );
                }
            }
        }
    }
}
