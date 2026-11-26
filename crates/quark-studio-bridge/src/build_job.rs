//! One active desktop build. The final publication checkpoint closes the
//! cancellation window under the same lock that accepts cancellation requests.
use quark_json::JsonWriter;
use quark_project::BuildStep;
use std::sync::Mutex;

#[derive(Debug, Default)]
pub(crate) struct BuildJobs(Mutex<Option<Job>>);

#[derive(Debug)]
struct Job {
    id: String,
    stage: String,
    done: usize,
    total: usize,
    can_cancel: bool,
    cancelled: bool,
}

impl BuildJobs {
    pub(crate) fn run<T>(
        &self,
        id: &str,
        work: impl FnOnce(&mut dyn FnMut(BuildStep<'_>) -> bool) -> Result<T, String>,
    ) -> Result<T, String> {
        {
            let mut active = self.0.lock().map_err(|e| e.to_string())?;
            if active.is_some() {
                return Err("Another disc build is running.".into());
            }
            *active = Some(Job {
                id: id.into(),
                stage: "Preparing disc".into(),
                done: 0,
                total: 0,
                can_cancel: true,
                cancelled: false,
            });
        }
        let result = work(&mut |step| {
            let Ok(mut active) = self.0.lock() else {
                return false;
            };
            let Some(job) = active.as_mut() else {
                return false;
            };
            if job.cancelled {
                return false;
            }
            job.done = 0;
            job.total = 0;
            job.stage = match step {
                BuildStep::ReadMenu(name) => format!("Reading menu · {name}"),
                BuildStep::ReadTitle(name) => format!("Reading title · {name}"),
                BuildStep::Compile => "Compiling menus and title sets".into(),
                BuildStep::Mux {
                    vts,
                    title,
                    done,
                    total,
                } => {
                    job.done = done;
                    job.total = total;
                    if total == 0 {
                        format!("Analyzing VTS {vts} · Title {title}")
                    } else {
                        format!("Multiplexing VTS {vts} · Title {title}")
                    }
                }
                BuildStep::StageFiles => "Writing staged VIDEO_TS files".into(),
                BuildStep::Verify => "Verifying staged disc".into(),
                BuildStep::Publish => {
                    job.can_cancel = false;
                    "Publishing VIDEO_TS".into()
                }
                BuildStep::MasterIso => "Mastering ISO image".into(),
            };
            true
        });
        let finished = self.0.lock().map_err(|e| e.to_string())?.take();
        if finished.is_some_and(|job| job.cancelled) {
            return Err("Build cancelled.".into());
        }
        result
    }

    pub(crate) fn status(&self) -> Result<String, String> {
        let active = self.0.lock().map_err(|e| e.to_string())?;
        let mut w = JsonWriter::new();
        w.object(|o| {
            if let Some(job) = &*active {
                o.field("id", job.id.as_str());
                o.field("stage", job.stage.as_str());
                o.field("done", job.done);
                o.field("total", job.total);
                o.field("canCancel", job.can_cancel);
                o.field("cancelled", job.cancelled);
            }
        });
        Ok(w.finish())
    }

    pub(crate) fn cancel(&self, id: &str) -> Result<String, String> {
        let mut active = self.0.lock().map_err(|e| e.to_string())?;
        let Some(job) = active.as_mut().filter(|j| j.id == id && j.can_cancel) else {
            return Ok(r#"{"accepted":false}"#.into());
        };
        job.cancelled = true;
        Ok(r#"{"accepted":true}"#.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_is_scoped_and_ends_at_publication() {
        let jobs = BuildJobs::default();
        let result = jobs.run("first", |progress| {
            assert!(jobs.run("second", |_| Ok(())).is_err());
            assert!(progress(BuildStep::ReadMenu("Root")));
            assert_eq!(jobs.cancel("second")?, r#"{"accepted":false}"#);
            assert!(progress(BuildStep::Mux {
                vts: 1,
                title: 2,
                done: 32,
                total: 150
            }));
            let status = quark_json::parse_json(&jobs.status()?).unwrap();
            assert_eq!(status.get_str("id"), Some("first"));
            assert_eq!(jobs.cancel("first")?, r#"{"accepted":true}"#);
            assert!(!progress(BuildStep::Publish));
            Ok(())
        });
        assert_eq!(result.unwrap_err(), "Build cancelled.");
        assert_eq!(jobs.status().unwrap(), "{}");
        jobs.run("retry", |progress| {
            assert!(progress(BuildStep::Publish));
            assert_eq!(jobs.cancel("retry")?, r#"{"accepted":false}"#);
            assert!(progress(BuildStep::MasterIso));
            Ok(())
        })
        .unwrap();
    }
}
