//! Single writer thread. Jobs arrive over a bounded channel and are folded into
//! one transaction (one savepoint each). Replies are sent only after commit, so
//! a caller never sees `Ok` for data that was not durably written.

use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;

use rusqlite::Connection;

use crate::{StoreError, StoreOptions};

type Finisher = Box<dyn FnOnce(Result<(), String>) + Send>;
/// A job runs inside its savepoint and returns (succeeded, finisher).
type Job = Box<dyn FnOnce(&Connection) -> (bool, Finisher) + Send>;

#[derive(Debug)]
pub(crate) struct Writer {
    tx: Option<SyncSender<Job>>,
    handle: Option<JoinHandle<()>>,
}

impl Writer {
    pub(crate) fn spawn(conn: Connection, opts: StoreOptions) -> Result<Self, StoreError> {
        let (tx, rx) = sync_channel::<Job>(opts.queue_capacity.max(1));
        let max_batch = opts.max_batch.max(1);
        let handle = std::thread::Builder::new()
            .name("stratadb-store-writer".into())
            .spawn(move || run(conn, rx, max_batch))
            .map_err(|e| StoreError::Config(format!("spawn writer: {e}")))?;
        Ok(Self {
            tx: Some(tx),
            handle: Some(handle),
        })
    }

    pub(crate) fn submit<R, F>(&self, f: F) -> Result<R, StoreError>
    where
        R: Send + 'static,
        F: FnOnce(&Connection) -> Result<R, StoreError> + Send + 'static,
    {
        let (reply_tx, reply_rx) = sync_channel::<Result<R, StoreError>>(1);
        let job: Job = Box::new(move |conn: &Connection| {
            let outcome = f(conn);
            let ok = outcome.is_ok();
            let fin: Finisher = Box::new(move |commit: Result<(), String>| {
                let r = match (outcome, commit) {
                    (Ok(v), Ok(())) => Ok(v),
                    (Err(e), _) => Err(e),
                    (Ok(_), Err(msg)) => Err(StoreError::Config(format!("commit failed: {msg}"))),
                };
                let _ = reply_tx.send(r);
            });
            (ok, fin)
        });
        let sender = self.tx.as_ref().ok_or(StoreError::WriterGone)?;
        // Blocking send = backpressure when the queue is full.
        match sender.try_send(job) {
            Ok(()) => {}
            Err(TrySendError::Full(job)) => sender.send(job).map_err(|_| StoreError::WriterGone)?,
            Err(TrySendError::Disconnected(_)) => return Err(StoreError::WriterGone),
        }
        reply_rx.recv().map_err(|_| StoreError::WriterGone)?
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(mut conn: Connection, rx: Receiver<Job>, max_batch: usize) {
    while let Ok(first) = rx.recv() {
        let mut jobs = Vec::with_capacity(16);
        jobs.push(first);
        while jobs.len() < max_batch {
            match rx.try_recv() {
                Ok(j) => jobs.push(j),
                Err(_) => break,
            }
        }
        let mut finishers: Vec<Finisher> = Vec::with_capacity(jobs.len());
        let commit = (|| -> Result<(), rusqlite::Error> {
            let mut tx = conn.transaction()?;
            for job in jobs.drain(..) {
                let sp = tx.savepoint()?;
                let (ok, fin) = job(&sp);
                finishers.push(fin);
                if ok {
                    sp.commit()?; // RELEASE: keep this job's writes
                } else {
                    drop(sp); // ROLLBACK TO + RELEASE: undo only this job
                }
            }
            tx.commit()
        })();
        let msg = commit.map_err(|e| e.to_string());
        for f in finishers {
            f(msg.clone());
        }
    }
}
