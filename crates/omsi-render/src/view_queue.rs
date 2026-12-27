//! Preserve write/submit ordering while the next mirror is recorded.
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

type Finished = Receiver<std::thread::Result<()>>;

type Writes = Vec<(wgpu::Buffer, u64, Vec<u8>)>;

struct MirrorJob {
    writes: Writes,
    deferred: Vec<wgpu::CommandBuffer>,
    encoders: Vec<wgpu::CommandEncoder>,
}

struct PendingView {
    finished: Finished,
    writes: Writes,
    // None once the worker stops accepting jobs. Both the last pop and
    // closing the queue happen under the same lock as appending a view.
    next: Arc<Mutex<Option<VecDeque<MirrorJob>>>>,
}

/// Renderer queue. During a mirror batch only, the preceding view can be
/// submitting on a worker. A raw queue access always drains that submission.
pub struct ViewQueue {
    raw: wgpu::Queue,
    pending: RefCell<Option<PendingView>>,
}

impl From<wgpu::Queue> for ViewQueue {
    fn from(raw: wgpu::Queue) -> Self {
        Self {
            raw,
            pending: RefCell::new(None),
        }
    }
}

impl std::ops::Deref for ViewQueue {
    type Target = wgpu::Queue;
    fn deref(&self) -> &Self::Target {
        self.drain_view();
        &self.raw
    }
}

impl ViewQueue {
    pub(crate) fn drain_view(&self) {
        if let Some(view) = self.pending.take() {
            view.finished
                .recv()
                .expect("mirror worker stopped")
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            for (buffer, offset, data) in view.writes {
                self.raw.write_buffer(&buffer, offset, &data);
            }
        }
    }

    pub(crate) fn timestamp_period(&self) -> f32 {
        self.raw.get_timestamp_period()
    }

    pub fn write_buffer(&self, buffer: &wgpu::Buffer, offset: u64, data: &[u8]) {
        let mut pending = self.pending.borrow_mut();
        if let Some(view) = pending.as_mut() {
            view.writes.push((buffer.clone(), offset, data.to_vec()));
        } else {
            self.raw.write_buffer(buffer, offset, data);
        }
    }

    pub(crate) fn submit_mirror(
        &self,
        pool: &rayon::ThreadPool,
        deferred: Vec<wgpu::CommandBuffer>,
        encoders: Vec<wgpu::CommandEncoder>,
    ) {
        use rayon::prelude::*;
        if let Some(view) = self.pending.borrow_mut().as_mut() {
            let mut next = view.next.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(jobs) = next.as_mut() {
                jobs.push_back(MirrorJob {
                    writes: std::mem::take(&mut view.writes),
                    deferred,
                    encoders,
                });
                return;
            }
        }
        self.drain_view();
        let next = Arc::new(Mutex::new(Some(VecDeque::<MirrorJob>::new())));
        let jobs = next.clone();
        let queue = self.raw.clone();
        let (send, finished) = std::sync::mpsc::sync_channel(1);
        pool.spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut job = MirrorJob {
                    writes: Vec::new(),
                    deferred,
                    encoders,
                };
                loop {
                    // Do not overwrite shared buffers until the preceding view
                    // has been submitted. Never wait for another pool worker.
                    for (buffer, offset, data) in job.writes {
                        queue.write_buffer(&buffer, offset, &data);
                    }
                    let commands: Vec<_> =
                        job.encoders.into_par_iter().map(|e| e.finish()).collect();
                    queue.submit(job.deferred.into_iter().chain(commands));
                    let mut next = jobs.lock().unwrap_or_else(|e| e.into_inner());
                    match next.as_mut().and_then(VecDeque::pop_front) {
                        Some(view) => job = view,
                        None => {
                            *next = None;
                            break;
                        }
                    }
                }
            }));
            let _ = send.send(result);
        });
        self.pending.replace(Some(PendingView {
            next,
            finished,
            writes: Vec::new(),
        }));
    }
}
