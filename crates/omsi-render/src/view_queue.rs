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

impl Drop for ViewQueue {
    fn drop(&mut self) {
        // On teardown there is no next view to consume buffered writes.
        // Wait for the last submission without a second panic during unwinding.
        if let Some(view) = self.pending.take() {
            let _ = view.finished.recv();
        }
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
            let first = MirrorJob {
                writes: Vec::new(),
                deferred,
                encoders,
            };
            let result = run_jobs(&jobs, first, |job| {
                // Shared buffers may only change after the previous submission.
                for (buffer, offset, data) in job.writes {
                    queue.write_buffer(&buffer, offset, &data);
                }
                let commands: Vec<_> = job.encoders.into_par_iter().map(|e| e.finish()).collect();
                queue.submit(job.deferred.into_iter().chain(commands));
            });
            let _ = send.send(result);
        });
        self.pending.replace(Some(PendingView {
            next,
            finished,
            writes: Vec::new(),
        }));
    }
}

fn run_jobs<T>(
    jobs: &Mutex<Option<VecDeque<T>>>,
    mut job: T,
    mut submit: impl FnMut(T),
) -> std::thread::Result<()> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        loop {
            submit(job);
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
    if result.is_err() {
        // Close before reporting failure. Drop abandoned GPU resources outside the lock.
        let abandoned = jobs.lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(abandoned);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submission_order_and_close_are_atomic_with_append() {
        let jobs = Mutex::new(Some(VecDeque::from([2])));
        let mut seen = Vec::new();
        run_jobs(&jobs, 1, |n| {
            seen.push(n);
            if n == 2 {
                jobs.lock().unwrap().as_mut().unwrap().push_back(3);
            }
        })
        .unwrap();
        assert_eq!(seen, [1, 2, 3]);
        assert!(jobs.lock().unwrap().is_none());
    }

    #[test]
    fn panic_closes_queue_before_failure_is_reported() {
        let jobs = Mutex::new(Some(VecDeque::from([2])));
        let error = run_jobs(&jobs, 1, |_| panic!("submission failed")).unwrap_err();
        assert!(jobs.lock().unwrap().is_none());
        assert_eq!(error.downcast_ref::<&str>(), Some(&"submission failed"));
    }

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn writes_follow_submissions_across_worker_restart() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, raw) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let queue = ViewQueue::from(raw);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap();
        let src = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dst = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let copy = |offset| {
            let mut enc = device.create_command_encoder(&Default::default());
            enc.copy_buffer_to_buffer(&src, 0, &dst, offset, 4);
            enc
        };
        // Hold the only worker until both mirrors have been queued.
        let (release, wait) = std::sync::mpsc::channel();
        let (started, ready) = std::sync::mpsc::channel();
        pool.spawn(move || {
            started.send(()).unwrap();
            let _ = wait.recv();
        });
        ready.recv().unwrap();
        queue.write_buffer(&src, 0, &[1; 4]);
        queue.submit_mirror(&pool, vec![], vec![copy(0)]);
        queue.write_buffer(&src, 0, &[2; 4]);
        queue.submit_mirror(&pool, vec![copy(4).finish()], vec![]);
        release.send(()).unwrap();
        // Wait for closure without draining the pending view on the caller.
        let next = queue.pending.borrow().as_ref().unwrap().next.clone();
        let start = std::time::Instant::now();
        while next.lock().unwrap().is_some() {
            assert!(start.elapsed().as_secs() < 10);
            std::thread::yield_now();
        }
        queue.write_buffer(&src, 0, &[3; 4]);
        queue.submit_mirror(&pool, vec![], vec![copy(8)]);
        queue.write_buffer(&src, 0, &[4; 4]);
        queue.submit([copy(12).finish()]);
        let (send, recv) = std::sync::mpsc::channel();
        dst.slice(..)
            .map_async(wgpu::MapMode::Read, move |r| send.send(r).unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        recv.recv().unwrap().unwrap();
        assert_eq!(
            &*dst.slice(..).get_mapped_range(),
            &[1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4]
        );
    }
}
