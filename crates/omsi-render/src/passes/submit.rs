//! The frame's command buffers finished (side by side when there is much to finish) and
//! submitted.

use super::*;

type EarlyResult = std::sync::mpsc::Receiver<std::thread::Result<(wgpu::CommandBuffer, f64)>>;

impl Renderer {
    /// Once the depth work is encoded, the shadow encoder owns everything
    /// it needs. Finish it while the caller records the colour bundles.
    pub(crate) fn finish_shadow_early(
        &self,
        enc: &mut Encoders,
        f: &FrameCtx,
        plan: &DrawPlan,
    ) -> Option<EarlyResult> {
        let pool = self.encoding_pool.as_ref()?;
        if !f.with_overlays
            || f.masked_frame
            || f.projection.is_some()
            || plan.main_batches.len() < 2000
            || pool.current_num_threads() < 4
            || self.device.adapter_info().backend != wgpu::Backend::Vulkan
            || pool.current_thread_index().is_some()
        {
            return None;
        }
        Some(Self::finish_on_pool(
            self.profiling,
            pool,
            enc.shadow.take()?,
        ))
    }

    pub(crate) fn finish_structures_early(&mut self, f: &FrameCtx) -> Option<EarlyResult> {
        if !f.rt_frame
            || !f.with_overlays
            || f.projection.is_some()
            || self.device.adapter_info().backend != wgpu::Backend::Vulkan
            || !self
                .encoding_pool
                .as_ref()
                .is_some_and(|p| p.current_num_threads() >= 4 && p.current_thread_index().is_none())
        {
            return None;
        }
        let encoder = Self::early_structure_encoder(
            &self.device,
            self.rt.as_mut()?,
            self.targets.ao.is_some(),
        )?;
        Some(Self::finish_on_pool(
            self.profiling,
            self.encoding_pool.as_ref()?,
            encoder,
        ))
    }

    pub(crate) fn finish_on_pool(
        profiling: bool,
        pool: &rayon::ThreadPool,
        encoder: wgpu::CommandEncoder,
    ) -> EarlyResult {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        pool.spawn(move || {
            // Propagate an encoder failure through the normal render call.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let start = profiling.then(std::time::Instant::now);
                let commands = encoder.finish();
                (commands, start.map_or(0.0, |t| t.elapsed().as_secs_f64()))
            }));
            let _ = send.send(result);
        });
        receive
    }

    /// Finish the encoders and submit them: the shadow maps, the prepass, the main pass's
    /// parts, then the picture. `big`: finished on helper threads.
    pub(crate) fn finish_and_submit(
        &mut self,
        encoders: Encoders,
        early_shadow: Option<EarlyResult>,
        early_structures: Option<EarlyResult>,
        main_parts: Vec<wgpu::CommandEncoder>,
        big: bool,
        with_overlays: bool,
        use_pool: bool,
        clock: &mut StageClock,
        timers: PassTimers,
    ) {
        // Keep this vector in submission order, even when some passes are empty.
        // The indices also select the individual finish timers below.
        let jobs = encoders
            .shadow
            .into_iter()
            .map(|e| (0, e))
            .chain(encoders.prepass.into_iter().map(|e| (1, e)))
            .chain(main_parts.into_iter().map(|e| (5, e)))
            .chain([(2, encoders.picture)]);
        if self.pipeline_mirror
            && !with_overlays
            && early_shadow.is_none()
            && early_structures.is_none()
            && timers.timed.is_empty()
        {
            if let Some(pool) = self.encoding_pool.as_ref() {
                self.queue.submit_mirror(
                    pool,
                    self.take_deferred_commands(),
                    jobs.map(|(_, e)| e).collect(),
                );
                clock.stage(self, "finish", "mirror.dispatch");
                return;
            }
        }
        let profiling = self.profiling;
        let caller = std::thread::current().id();
        let start = profiling.then(std::time::Instant::now);
        let finish = |(kind, encoder): (usize, wgpu::CommandEncoder)| {
            let at = profiling.then(std::time::Instant::now);
            let commands = encoder.finish();
            let secs = at.map_or(0.0, |t| t.elapsed().as_secs_f64());
            (
                commands,
                kind,
                secs,
                profiling && std::thread::current().id() == caller,
            )
        };
        let done: Vec<_> = if big {
            // The final part draws the cab too. Start there, then restore order.
            let jobs: Vec<_> = jobs
                .rev()
                .map(|job| std::sync::Mutex::new(Some(job)))
                .collect();
            let pool = if use_pool {
                self.encoding_pool.as_ref()
            } else {
                None
            };
            let mut done = run_parts(pool, jobs.len(), |k| {
                let job = jobs[k]
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                    .expect("an encoder finished twice");
                finish(job)
            });
            done.reverse();
            done
        } else {
            jobs.map(finish).collect()
        };
        let mut finish_times = [0.0; 6];
        let first = early_shadow.map(|receive| {
            let (commands, secs) = receive
                .recv()
                .expect("shadow worker stopped")
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            finish_times[0] = secs;
            commands
        });
        let structures = early_structures.map(|receive| {
            let (commands, secs) = receive
                .recv()
                .expect("structure worker stopped")
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            if profiling {
                *self
                    .stats
                    .borrow_mut()
                    .entry("finish.structures")
                    .or_default() += secs;
            }
            commands
        });
        if let Some(start) = start {
            let mut own = 0.0;
            for &(_, kind, secs, on_caller) in &done {
                finish_times[kind] += secs;
                if on_caller {
                    own += secs;
                }
            }
            if big {
                finish_times[3] = (start.elapsed().as_secs_f64() - own).max(0.0);
            }
        }
        if self.profiling {
            // These overlap across helper threads; do not add them to the stage totals.
            let keys = if with_overlays {
                [
                    "finish.shadow",
                    "finish.prepass",
                    "finish.main",
                    "finish.wait",
                    "finish.wait prepass",
                    "finish.parts",
                ]
            } else {
                [
                    "mirror.finish.shadow",
                    "mirror.finish.prepass",
                    "mirror.finish.main",
                    "mirror.finish.wait",
                    "mirror.finish.wait prepass",
                    "mirror.finish.parts",
                ]
            };
            for (key, secs) in keys.into_iter().zip(finish_times) {
                *self.stats.borrow_mut().entry(key).or_default() += secs;
            }
        }
        clock.stage(self, "finish", "mirror.finish");
        // Mesh uploads and skinning are recorded in the shadow encoder.
        // Execute them before building the structures, then the depth and RT passes.
        let mut done = done.into_iter().peekable();
        let shadow = done.next_if(|job| job.1 == 0).map(|job| job.0);
        self.queue.submit(
            self.take_deferred_commands()
                .into_iter()
                .chain(first)
                .chain(shadow)
                .chain(structures)
                .chain(done.map(|(commands, ..)| commands)),
        );
        clock.stage(self, "submit", "mirror.submit");
        let timed = timers.timed;
        if let (Some(t), false) = (self.gpu_timers[timers.view].as_mut(), timed.is_empty()) {
            t.pending = timed;
            t.unresolved = true;
        }
    }
}
