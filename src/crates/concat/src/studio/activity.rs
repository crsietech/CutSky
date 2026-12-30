// SPDX-License-Identifier: AGPL-3.0-or-later
//! Work visible in the preview header. A render reaching its final frame
//! is still running until the output has been muxed and applied.
use super::*;
use crate::ui::{ExportPhase, PreviewJob, PreviewJobs};
use concat_core::Halt;
use slint::{ComponentHandle, Model};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Activity {
    next: u64,
    live: BTreeMap<u64, (String, i32)>,
    serial: i32,
    last: String,
    outcome: i32,
}

fn percent(f: f32) -> i32 {
    if !f.is_finite() || f < 0.0 {
        -1
    } else {
        (f * 100.0).floor().min(99.0) as i32
    }
}

impl Activity {
    pub(super) fn begin(&mut self, name: &str) -> (u64, impl FnMut(f32) + Send + 'static + use<>) {
        self.next += 1;
        let id = self.next;
        self.live.insert(id, (name.into(), -1));
        let epoch = crate::host::project_epoch();
        let mut last = -1;
        (id, move |fraction| {
            let p = percent(fraction);
            if p <= last {
                return;
            }
            last = p;
            crate::host::on_ui_in_project(epoch, move |studio, _, _| {
                if let Some(job) = studio.activity.live.get_mut(&id) {
                    job.1 = p;
                }
            });
        })
    }

    pub(super) fn record(&mut self, name: &str, outcome: i32) {
        self.serial = self.serial.wrapping_add(1);
        self.last = name.into();
        self.outcome = outcome;
    }
    pub(super) fn result<T>(&mut self, name: &str, r: &Result<T, Halt>) {
        self.record(
            name,
            match r {
                Ok(_) => 1,
                Err(Halt::Cancelled) => 3,
                Err(Halt::Failed(_)) => 2,
            },
        );
    }
    pub(super) fn failed(&mut self) {
        self.outcome = 2;
    }
    pub(super) fn end(&mut self, id: u64, outcome: i32) {
        if let Some((name, _)) = self.live.remove(&id) {
            self.record(&name, outcome);
        }
    }
    pub(super) fn finish<T>(&mut self, id: u64, r: &Result<T, Halt>) {
        if let Some((name, _)) = self.live.remove(&id) {
            self.result(&name, r);
        }
    }
}

impl Studio {
    pub(super) fn publish_activity(&self, app: &App) {
        let g = app.global::<PreviewJobs>();
        let mut rows: Vec<_> = self
            .activity
            .live
            .values()
            .map(|(name, p)| PreviewJob {
                label: name.as_str().into(),
                percent: *p,
            })
            .collect();
        let mut add = |name: &str, f: f32| {
            rows.push(PreviewJob {
                label: name.into(),
                percent: percent(f),
            });
        };
        for (key, &(fetch, f)) in &self.cutout_jobs {
            add(
                if fetch {
                    "Download model"
                } else if self.region_job.as_ref() == Some(key) {
                    "Smart brush"
                } else {
                    "Remove background"
                },
                f,
            );
        }
        for &f in self.stabilize_jobs.values() {
            add("Stabilize", f);
        }
        for &(fetch, f) in self.voice_jobs.values() {
            add(
                if fetch {
                    "Download voice model"
                } else {
                    "Voice isolation"
                },
                f,
            );
        }
        for &(fetch, f) in self.enhance_jobs.values() {
            add(
                if fetch {
                    "Download model"
                } else {
                    "Enhance video"
                },
                f,
            );
        }
        if let Some((_, fetch, f)) = &self.enhance_previewing {
            add("Enhance preview", if *fetch { *f } else { -1.0 });
        }
        for &f in self.reverse_jobs.values() {
            add("Reverse", f);
        }
        for model in self
            .settings
            .transcribers
            .iter()
            .chain(&self.settings.voices)
        {
            if model.unpacking {
                add("Unpack model", -1.0);
            } else if let Some(done) = model.fetched {
                add(
                    &format!("Download {}", model.name),
                    if model.megabytes > 0.0 {
                        done / model.megabytes
                    } else {
                        -1.0
                    },
                );
            }
        }
        if let Some(f) = self.transcript.framing() {
            add("Frame shorts", f);
        }
        if self.captions.running {
            add("Captions", self.captions.activity_fraction());
        }
        if self.speech.running {
            add(
                if self.speech.cast.is_empty() {
                    "Text to speech"
                } else {
                    "Dialogue"
                },
                self.speech.pace.floor,
            );
        }
        if self.export.phase == ExportPhase::Running {
            add(if self.export.compounding { "Combining clips" } else { "Export" }, self.export.progress);
        }
        if let Some(m) = &self.merging {
            add("Merge clips", m.progress);
        }
        if !self.beats_pending.is_empty() {
            add("Detect beats", -1.0);
        }
        use crate::panes::transcript::Work;
        match self.transcript.work {
            Work::Listening => add("Transcribe", self.transcript.progress.0),
            Work::Looking => add("Analyze audio", -1.0),
            Work::Idle => {}
        }
        if !g.get_active().iter().eq(rows.iter().cloned()) {
            g.set_active(slint::ModelRc::new(slint::VecModel::from(rows)));
        }
        if g.get_serial() != self.activity.serial {
            g.set_finished(self.activity.last.as_str().into());
            g.set_outcome(self.activity.outcome);
            g.set_serial(self.activity.serial);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserve_complete_for_applied_jobs() {
        assert_eq!(percent(f32::NAN), -1);
        assert_eq!(percent(0.42), 42);
        assert_eq!(percent(1.0), 99);
        let mut a = Activity::default();
        let (one, _) = a.begin("Face");
        let (two, _) = a.begin("Light");
        a.finish::<()>(one, &Err(Halt::Cancelled));
        assert_eq!(a.outcome, 3);
        assert_eq!(a.live.len(), 1);
        a.finish::<()>(two, &Err(Halt::from("error")));
        assert_eq!(a.outcome, 2);
        assert!(a.live.is_empty());
        a.result("Export", &Ok(()));
        assert_eq!((a.serial, a.outcome), (3, 1));
    }
}
