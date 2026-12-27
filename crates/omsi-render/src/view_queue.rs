//! Preserve write/submit ordering while the next mirror is recorded.
use std::cell::RefCell;
use std::sync::mpsc::Receiver;

type Finished = Receiver<std::thread::Result<()>>;

struct PendingView {
    finished: Finished,
    writes: Vec<(wgpu::Buffer, u64, Vec<u8>)>,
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
        self.drain_view();
        let queue = self.raw.clone();
        let (send, finished) = std::sync::mpsc::sync_channel(1);
        pool.spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // Indexed parallel collection preserves the command order.
                let commands: Vec<_> = encoders.into_par_iter().map(|e| e.finish()).collect();
                queue.submit(deferred.into_iter().chain(commands));
            }));
            let _ = send.send(result);
        });
        self.pending.replace(Some(PendingView {
            finished,
            writes: Vec::new(),
        }));
    }
}
