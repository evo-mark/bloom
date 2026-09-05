//! The byte stream between the engine thread and FFmpeg.

use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::{Arc, Mutex};

pub(crate) enum Chunk {
    Data(Vec<u8>),
    /// Everything queued before this is stale; end the current segment.
    Flush,
    /// No more data for now (a still, or a menu with nothing playing): end
    /// the current segment so what's been sent is probed and decoded.
    End,
}

/// Shared flush generation: bumped by the producer on every flush.
#[derive(Default)]
pub(crate) struct Generation(AtomicU64);

impl Generation {
    pub(crate) fn bump(&self) -> u64 {
        self.0.fetch_add(1, Ordering::AcqRel) + 1
    }
    pub(crate) fn get(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
}

pub(crate) fn channel(capacity: usize) -> (SyncSender<Chunk>, Inbox) {
    let (tx, rx) = std::sync::mpsc::sync_channel(capacity);
    (tx, Inbox::new(rx))
}

/// Consumer side of the chunk channel. Shared between successive FFmpeg
/// inputs (one per segment) via [`SegmentReader`].
pub(crate) struct Inbox {
    rx: Receiver<Chunk>,
    leftover: Vec<u8>,
    pos: usize,
    /// Number of `Flush` markers consumed so far.
    seen: u64,
    closed: bool,
}

impl Inbox {
    fn new(rx: Receiver<Chunk>) -> Self {
        Self {
            rx,
            leftover: Vec::new(),
            pos: 0,
            seen: 0,
            closed: false,
        }
    }

    /// The producer hung up; no more segments will follow.
    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    /// Generation of the data currently being read.
    pub(crate) fn generation(&self) -> u64 {
        self.seen
    }

    /// Read for the current segment. Returns `Ok(0)` (EOF) at a flush or
    /// end marker or when the producer is gone.
    fn read_segment(&mut self, out: &mut [u8], latest: &Generation) -> std::io::Result<usize> {
        loop {
            if self.pos < self.leftover.len() {
                let n = out.len().min(self.leftover.len() - self.pos);
                out[..n].copy_from_slice(&self.leftover[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            match self.rx.recv() {
                Ok(Chunk::Data(data)) => {
                    // Data queued before a not-yet-consumed flush is stale.
                    if self.seen == latest.get() {
                        self.leftover = data;
                        self.pos = 0;
                    }
                }
                Ok(Chunk::End) => return Ok(0),
                Ok(Chunk::Flush) => {
                    self.seen += 1;
                    self.leftover.clear();
                    self.pos = 0;
                    return Ok(0);
                }
                Err(_) => {
                    self.closed = true;
                    return Ok(0);
                }
            }
        }
    }
}

/// `Read` adapter handed to FFmpeg for one segment.
pub(crate) struct SegmentReader {
    pub(crate) inbox: Arc<Mutex<Inbox>>,
    pub(crate) latest: Arc<Generation>,
    pub(crate) ended: bool,
}

impl Read for SegmentReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        // FFmpeg may keep reading after EOF; stay at EOF for this segment.
        if self.ended || out.is_empty() {
            return Ok(0);
        }
        let mut inbox = self.inbox.lock().unwrap_or_else(|e| e.into_inner());
        let n = inbox.read_segment(out, &self.latest)?;
        if n == 0 {
            self.ended = true;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_keeps_data_and_ends_segment() {
        let (tx, inbox) = channel(16);
        let inbox = Arc::new(Mutex::new(inbox));
        let latest = Arc::new(Generation::default());
        tx.send(Chunk::Data(b"clip".to_vec())).unwrap();
        tx.send(Chunk::End).unwrap();
        tx.send(Chunk::Data(b"next".to_vec())).unwrap();

        let mut buf = [0u8; 16];
        let mut r = reader(&inbox, &latest);
        let n = r.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"clip");
        assert_eq!(r.read(&mut buf).unwrap(), 0, "segment ends at the marker");

        let mut r = reader(&inbox, &latest);
        let n = r.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"next", "same generation carries on");
        assert_eq!(inbox.lock().unwrap().generation(), 0);
    }

    fn reader(inbox: &Arc<Mutex<Inbox>>, latest: &Arc<Generation>) -> SegmentReader {
        SegmentReader {
            inbox: inbox.clone(),
            latest: latest.clone(),
            ended: false,
        }
    }

    #[test]
    fn flush_discards_stale_data_and_ends_segment() {
        let (tx, inbox) = channel(16);
        let inbox = Arc::new(Mutex::new(inbox));
        let latest = Arc::new(Generation::default());

        tx.send(Chunk::Data(b"old1".to_vec())).unwrap();
        tx.send(Chunk::Data(b"old2".to_vec())).unwrap();
        // Producer flushes while "old" data is still queued.
        latest.bump();
        tx.send(Chunk::Flush).unwrap();
        tx.send(Chunk::Data(b"new".to_vec())).unwrap();
        drop(tx);

        let mut buf = [0u8; 16];
        let mut r = reader(&inbox, &latest);
        assert_eq!(
            r.read(&mut buf).unwrap(),
            0,
            "stale data skipped, segment ends at flush"
        );
        assert_eq!(r.read(&mut buf).unwrap(), 0, "segment stays at EOF");

        let mut r = reader(&inbox, &latest);
        let n = r.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"new");
        assert_eq!(r.read(&mut buf).unwrap(), 0);
        assert!(inbox.lock().unwrap().is_closed());
    }
}
