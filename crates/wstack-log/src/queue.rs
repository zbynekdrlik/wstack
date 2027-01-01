//! Between who says something and the disk: nobody waits for the disk, unless they want to.

use std::io::{Result, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use tracing_subscriber::fmt::MakeWriter;

/// So many lines wait for the disk.
const LINES: usize = 20_000;

enum Next {
    /// So many were left out just before it.
    Line(u64, Vec<u8>),
    Flush(SyncSender<()>),
}

#[derive(Clone, Debug)]
pub struct Queue {
    to: SyncSender<Next>,
    lost: Arc<AtomicU64>,
    /// So many wait for a place. Meanwhile all others are left out, or they would take it.
    waiting: Arc<AtomicUsize>,
    /// The thread that writes.
    writer: ThreadId,
}

impl Queue {
    pub fn new(disk: impl Write + Send + 'static) -> Result<Self> {
        Self::holding(LINES, disk)
    }

    fn holding(lines: usize, disk: impl Write + Send + 'static) -> Result<Self> {
        let (to, from) = sync_channel(lines);
        let write = move || write(&from, disk);
        let thread = std::thread::Builder::new().name("log".into());
        let writer = thread.spawn(write)?.thread().id();
        Ok(Self {
            to,
            lost: Arc::default(),
            waiting: Arc::default(),
            writer,
        })
    }

    fn say(&self, line: &[u8]) {
        if self.waiting.load(Ordering::SeqCst) > 0 {
            self.lost.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let lost = self.lost.swap(0, Ordering::Relaxed);
        if self.to.try_send(Next::Line(lost, line.into())).is_err() {
            self.lost.fetch_add(lost + 1, Ordering::Relaxed);
        }
    }

    /// What must not be left out. Waits for a place, and until it is written, and no longer than
    /// `most` in all.
    pub fn say_and_wait(&self, line: Vec<u8>, most: Duration) {
        if std::thread::current().id() == self.writer {
            // It would wait for itself.
            self.say(&line);
            return;
        }
        let until = Instant::now() + most;
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let lost = self.lost.swap(0, Ordering::Relaxed);
        let mut is_done = None;
        if self.find_a_place(Next::Line(lost, line), until) {
            is_done = self.mark(until);
        } else {
            self.lost.fetch_add(lost + 1, Ordering::Relaxed);
        }
        // What others say from now on stands behind it.
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        wait(is_done, until);
    }

    /// Waits until all that was said before is written, and no longer than `most`.
    pub fn flush(&self, most: Duration) {
        let until = Instant::now() + most;
        wait(self.mark(until), until);
    }

    fn find_a_place(&self, mut next: Next, until: Instant) -> bool {
        while let Err(error) = self.to.try_send(next) {
            let TrySendError::Full(again) = error else {
                return false;
            };
            if Instant::now() >= until {
                return false;
            }
            next = again;
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    /// What it gives hears when all before it is written.
    fn mark(&self, until: Instant) -> Option<Receiver<()>> {
        let (done, is_done) = sync_channel(1);
        let has_place = self.find_a_place(Next::Flush(done), until);
        has_place.then_some(is_done)
    }
}

fn wait(is_done: Option<Receiver<()>>, until: Instant) {
    if let Some(is_done) = is_done {
        // Written or not, more than waiting is not possible.
        let _ = is_done.recv_timeout(until.saturating_duration_since(Instant::now()));
    }
}

fn write(from: &Receiver<Next>, mut disk: impl Write) {
    // A panic in here must not end the log.
    let mut put = |text: &[u8]| {
        let written = catch_unwind(AssertUnwindSafe(|| disk.write_all(text)));
        matches!(written, Ok(Ok(())))
    };
    let mut lost = 0;
    // The disk failed, and half a line may stand there.
    let mut is_torn = false;
    for next in from {
        match next {
            Next::Line(before, line) => {
                lost += before;
                let written = if lost == 0 {
                    put(&line)
                } else {
                    let end = if is_torn { "\n" } else { "" };
                    let hole =
                        format!("{end}{lost} lines are missing here: the disk did not follow\n");
                    put(&[hole.as_bytes(), &line].concat())
                };
                // There is nobody to tell it but the log itself, when the disk works again.
                lost = if written { 0 } else { lost + 1 };
                is_torn = !written;
            }
            Next::Flush(done) => {
                let _ = done.try_send(());
            }
        }
    }
}

/// The subscriber writes each line whole.
impl Write for &Queue {
    fn write(&mut self, line: &[u8]) -> Result<usize> {
        self.say(line);
        Ok(line.len())
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Queue {
    type Writer = &'a Self;

    fn make_writer(&'a self) -> Self::Writer {
        self
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Error, ErrorKind};
    use std::sync::{Mutex, MutexGuard};

    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    /// It writes only while nobody holds it.
    #[derive(Clone, Default)]
    struct Disk {
        text: Arc<Mutex<String>>,
        fails: Arc<AtomicU64>,
        /// So often it was asked to write.
        asked: Arc<AtomicU64>,
    }

    impl Disk {
        fn hold(&self) -> MutexGuard<'_, String> {
            self.text.lock().unwrap()
        }
    }

    impl Write for Disk {
        fn write(&mut self, text: &[u8]) -> Result<usize> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let mut all = self.hold();
            if self.fails.load(Ordering::SeqCst) > 0 {
                self.fails.fetch_sub(1, Ordering::SeqCst);
                return Err(Error::from(ErrorKind::StorageFull));
            }
            all.push_str(std::str::from_utf8(text).unwrap());
            Ok(text.len())
        }

        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_disk_that_stands_still_holds_nobody_up_and_the_hole_is_told() {
        let disk = Disk::default();
        let queue = Queue::holding(2, disk.clone()).unwrap();
        let held = disk.hold();
        queue.say(b"a\n");
        while disk.asked.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
        queue.say(b"b\n");
        queue.say(b"b\n");
        for _ in 0..3 {
            queue.say(b"lost\n");
        }
        let start = Instant::now();
        queue.flush(Duration::from_millis(100));
        assert!((100..5_000).contains(&start.elapsed().as_millis()));
        drop(held);
        queue.flush(LONG);
        queue.say(b"c\n");
        queue.say(b"d\n");
        queue.flush(LONG);
        let hole = "3 lines are missing here: the disk did not follow\n";
        assert_eq!(*disk.hold(), format!("a\nb\nb\n{hole}c\nd\n"));
    }

    #[test]
    fn a_disk_that_fails_is_tried_again() {
        let disk = Disk::default();
        let queue = Queue::new(disk.clone()).unwrap();
        disk.fails.store(2, Ordering::SeqCst);
        for line in ["a\n", "b\n", "c\n"] {
            queue.say(line.as_bytes());
        }
        queue.flush(LONG);
        let all = "\n2 lines are missing here: the disk did not follow\nc\n";
        assert_eq!(*disk.hold(), all);
    }

    #[test]
    fn what_must_not_be_left_out_waits_for_a_place() {
        let disk = Disk::default();
        let queue = Queue::holding(1, disk.clone()).unwrap();
        let held = disk.hold();
        queue.say(b"a\n");
        while disk.asked.load(Ordering::SeqCst) == 0 {
            std::thread::yield_now();
        }
        for _ in 0..3 {
            queue.say(b"b\n");
        }
        let start = Instant::now();
        queue.say_and_wait(b"never\n".into(), Duration::from_millis(100));
        assert!((100..5_000).contains(&start.elapsed().as_millis()));
        std::thread::scope(|scope| {
            let panic = scope.spawn(|| queue.say_and_wait(b"panic\n".into(), LONG));
            std::thread::sleep(Duration::from_millis(50));
            drop(held);
            panic.join().unwrap();
            // It is there as soon as it returns.
            let hole = "3 lines are missing here: the disk did not follow\n";
            assert_eq!(*disk.hold(), format!("a\nb\n{hole}panic\n"));
        });
    }

    #[test]
    fn nobody_takes_the_place_of_what_waits() {
        let disk = Disk::default();
        let queue = Queue::new(disk.clone()).unwrap();
        queue.waiting.store(1, Ordering::SeqCst);
        queue.say(b"an error\n");
        queue.waiting.store(0, Ordering::SeqCst);
        queue.say(b"a\n");
        queue.flush(LONG);
        let hole = "1 lines are missing here: the disk did not follow\n";
        assert_eq!(*disk.hold(), format!("{hole}a\n"));
    }

    #[test]
    fn others_are_heard_while_it_waits_for_the_disk() {
        let disk = Disk::default();
        let queue = Queue::new(disk.clone()).unwrap();
        let held = disk.hold();
        std::thread::scope(|scope| {
            let panic = scope.spawn(|| queue.say_and_wait(b"panic\n".into(), LONG));
            std::thread::sleep(Duration::from_millis(200));
            queue.say(b"it starts again\n");
            assert!(!panic.is_finished());
            drop(held);
        });
        queue.flush(LONG);
        assert_eq!(*disk.hold(), "panic\nit starts again\n");
    }

    /// It needs a second and a half for what waits, and others go on without a pause.
    #[test]
    fn what_must_not_be_left_out_comes_through_a_storm() {
        #[derive(Clone)]
        struct Slow(Disk);
        impl Write for Slow {
            fn write(&mut self, text: &[u8]) -> Result<usize> {
                std::thread::sleep(Duration::from_millis(15));
                self.0.write(text)
            }

            fn flush(&mut self) -> Result<()> {
                Ok(())
            }
        }
        let disk = Disk::default();
        let queue = Queue::holding(100, Slow(disk.clone())).unwrap();
        let ended = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while !ended.load(Ordering::SeqCst) {
                        queue.say(b"an error\n");
                    }
                });
            }
            std::thread::sleep(Duration::from_millis(100));
            let start = Instant::now();
            queue.say_and_wait(b"panic\n".into(), LONG);
            assert!(start.elapsed() < LONG / 2);
            assert!(disk.hold().contains("panic\n"));
            let before = disk.hold().len();
            // The others are heard again.
            while disk.hold().len() == before && start.elapsed() < LONG {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(disk.hold().len() > before);
            ended.store(true, Ordering::SeqCst);
        });
    }

    #[test]
    fn a_panic_of_the_disk_does_not_end_the_log() {
        struct Panics(Disk, Arc<Mutex<Option<Queue>>>);
        impl Write for Panics {
            fn write(&mut self, text: &[u8]) -> Result<usize> {
                // As the hook of a panic does it in this thread. It must not wait for itself.
                let queue = self.1.lock().unwrap().take();
                if let Some(queue) = queue {
                    queue.say_and_wait(b"the panic\n".into(), LONG);
                    panic!("the disk");
                }
                self.0.write(text)
            }

            fn flush(&mut self) -> Result<()> {
                Ok(())
            }
        }
        let (disk, own) = (Disk::default(), Arc::default());
        let queue = Queue::new(Panics(disk.clone(), Arc::clone(&own))).unwrap();
        *own.lock().unwrap() = Some(queue.clone());
        let start = Instant::now();
        queue.say(b"a\n");
        queue.flush(LONG);
        queue.flush(LONG);
        assert!(start.elapsed() < LONG / 2);
        let hole = "\n1 lines are missing here: the disk did not follow\n";
        assert_eq!(*disk.hold(), format!("{hole}the panic\n"));
    }
}
