use amateras_agent::hermes_cli::web_routers::local_models::*;
use serde_json::{json, Value};
fn spec() -> JobSpec {
    JobSpec {
        kind: "model-download".into(),
        target: "Example (Q4)".into(),
        model_id: Some("example".into()),
        resumable: true,
    }
}
fn start() -> (LocalJobs, JobWorker) {
    let jobs = LocalJobs::default();
    let worker = jobs.start_at(spec(), 10.).unwrap();
    (jobs, worker)
}
fn rate(samples: &[(f64, u64)], total: Option<u64>) -> Option<(f64, Option<u64>)> {
    let mut window = RateWindow::default();
    samples
        .iter()
        .map(|&(t, b)| window.record(t, b, total))
        .last()
        .flatten()
}

mod transfer {
    use super::*;
    #[test]
    fn initial() {
        assert_eq!(rate(&[(0., 10)], Some(100)), None)
    }
    #[test]
    fn short() {
        assert_eq!(rate(&[(0., 0), (0.499, 1)], Some(100)), None)
    }
    #[test]
    fn stalled() {
        assert_eq!(rate(&[(0., 10), (1., 10)], Some(100)), None)
    }
    #[test]
    fn decreasing() {
        assert_eq!(rate(&[(0., 20), (2., 15)], Some(100)), None)
    }
    #[test]
    fn clock_back() {
        assert_eq!(rate(&[(5., 20), (2., 30)], Some(100)), None)
    }
    #[test]
    fn expired() {
        assert_eq!(rate(&[(0., 0), (8.01, 50)], Some(100)), None)
    }
    #[test]
    fn duplicate() {
        assert_eq!(rate(&[(1., 5), (1., 10)], Some(100)), None)
    }
    #[test]
    fn infinite() {
        assert_eq!(rate(&[(0., 0), (f64::INFINITY, 12)], Some(100)), None)
    }
    #[test]
    fn nan() {
        assert_eq!(rate(&[(0., 0), (f64::NAN, 3)], Some(100)), None)
    }
    #[test]
    fn invalid_first() {
        assert_eq!(rate(&[(f64::NAN, 0), (1., 1)], Some(100)), None)
    }
    #[test]
    fn half() {
        assert_eq!(rate(&[(0., 0), (0.5, 10)], Some(100)), Some((20., Some(4))))
    }
    #[test]
    fn boundary() {
        assert_eq!(rate(&[(0., 0), (8., 80)], Some(100)), Some((10., Some(2))))
    }
    #[test]
    fn burst() {
        assert_eq!(
            rate(&[(1., 0), (2., 49), (3., 50)], Some(100)),
            Some((25., Some(2)))
        )
    }
    #[test]
    fn complete() {
        assert_eq!(
            rate(&[(0., 0), (1., 100)], Some(100)),
            Some((100., Some(0)))
        )
    }
    #[test]
    fn overshoot() {
        assert_eq!(
            rate(&[(0., 0), (1., 110)], Some(100)),
            Some((110., Some(0)))
        )
    }
    #[test]
    fn rollover() {
        assert_eq!(
            rate(&[(0., 0), (5., 40), (10., 90)], Some(100)),
            Some((10., Some(1)))
        )
    }
    #[test]
    fn retry() {
        assert_eq!(
            rate(&[(0., 95), (1., 0), (2., 10)], Some(100)),
            Some((10., Some(9)))
        )
    }
    #[test]
    fn fresh_clock() {
        assert_eq!(
            rate(&[(9., 20), (1., 20), (2., 40)], Some(100)),
            Some((20., Some(3)))
        )
    }
    #[test]
    fn even_rounding() {
        assert_eq!(rate(&[(0., 0), (1., 40)], Some(100)), Some((40., Some(2))))
    }
    #[test]
    fn round_down() {
        assert_eq!(rate(&[(0., 40), (1., 80)], Some(100)), Some((40., Some(0))))
    }
    #[test]
    fn duplicate_last() {
        assert_eq!(
            rate(&[(0., 0), (2., 10), (2., 20)], Some(100)),
            Some((10., Some(8)))
        )
    }
    #[test]
    fn zero() {
        assert_eq!(rate(&[(0., 0), (1., 5)], Some(0)), Some((5., None)))
    }
    #[test]
    fn unknown() {
        assert_eq!(rate(&[(0., 0), (1., 5)], None), Some((5., None)))
    }
    #[test]
    fn large() {
        assert_eq!(
            rate(&[(1., u64::MAX - 2), (2., u64::MAX)], Some(u64::MAX)),
            Some((2., Some(0)))
        )
    }
}

mod registration {
    use super::*;
    #[test]
    fn invalid() {
        assert_eq!(LocalJobs::default().start_at(spec(), -1.).err(), Some(400))
    }
    #[test]
    fn nan() {
        assert_eq!(
            LocalJobs::default().start_at(spec(), f64::NAN).err(),
            Some(400)
        )
    }
    #[test]
    fn infinite() {
        assert_eq!(
            LocalJobs::default().start_at(spec(), f64::INFINITY).err(),
            Some(400)
        )
    }
    #[test]
    fn empty_type() {
        let mut s = spec();
        s.kind.clear();
        assert_eq!(LocalJobs::default().start(s).err(), Some(400))
    }
    #[test]
    fn empty_target() {
        let mut s = spec();
        s.target = " ".into();
        assert_eq!(LocalJobs::default().start(s).err(), Some(400))
    }
    #[test]
    fn distinct() {
        let (_, a) = start();
        let (_, b) = start();
        assert_ne!(a.id(), b.id())
    }
    #[test]
    fn id() {
        let (_, w) = start();
        assert_eq!(w.id().len(), 12);
        assert!(w.id().bytes().all(|b| b.is_ascii_hexdigit()))
    }
    #[test]
    fn queued() {
        let (j, w) = start();
        let row = j.get(w.id()).unwrap();
        assert_eq!(
            row,
            json!({"job_id":w.id(),"kind":"model-download","model_id":"example","target":"Example (Q4)","phase":"starting","status":"running","started_at":10.0,"total_bytes":null,"done_bytes":0,"error":null,"detail":"","can_pause":true,"pause_requested":false,"can_resume":false})
        )
    }
    #[test]
    fn runtime() {
        let j = LocalJobs::default();
        let mut s = spec();
        s.model_id = None;
        let w = j.start(s).unwrap();
        assert!(j.get(w.id()).unwrap()["model_id"].is_null())
    }
    #[test]
    fn none() {
        assert_eq!(LocalJobs::default().list(), Ok(json!({"jobs":[]})))
    }
    #[test]
    fn unknown() {
        assert_eq!(LocalJobs::default().get("gone"), Err(404))
    }
    #[test]
    fn unknown_resume() {
        assert_eq!(LocalJobs::default().resume("gone").err(), Some(404))
    }
    #[test]
    fn unknown_pause() {
        assert_eq!(LocalJobs::default().pause("gone"), Err(404))
    }
}

mod progress {
    use super::*;
    #[test]
    fn nothing() {
        let (j, w) = start();
        w.progress(0, 10, Value::Null).unwrap();
        assert_eq!(j.get(w.id()).unwrap()["percent"], 0)
    }
    #[test]
    fn half() {
        let (j, w) = start();
        w.progress(50, 100, Value::Null).unwrap();
        assert_eq!(j.get(w.id()).unwrap()["percent"], 50)
    }
    #[test]
    fn round() {
        let (j, w) = start();
        w.progress(2, 3, Value::Null).unwrap();
        assert_eq!(j.get(w.id()).unwrap()["percent"], 67)
    }
    #[test]
    fn clamp() {
        let (j, w) = start();
        w.progress(51, 50, Value::Null).unwrap();
        assert_eq!(j.get(w.id()).unwrap()["percent"], 100)
    }
    #[test]
    fn done() {
        let (j, w) = start();
        w.progress(100, 100, Value::Null).unwrap();
        assert_eq!(j.get(w.id()).unwrap()["percent"], 100)
    }
    #[test]
    fn tiny() {
        let (j, w) = start();
        w.progress(1, 200, Value::Null).unwrap();
        assert_eq!(j.get(w.id()).unwrap()["percent"], 0)
    }
    #[test]
    fn even() {
        let (j, w) = start();
        w.progress(3, 200, Value::Null).unwrap();
        assert_eq!(j.get(w.id()).unwrap()["percent"], 2)
    }
    #[test]
    fn ranges() {
        let (j, w) = start();
        w.progress(5, 10, json!({"pieces":[1,2]})).unwrap();
        assert_eq!(j.get(w.id()).unwrap()["ranges"]["pieces"], json!([1, 2]))
    }
    #[test]
    fn total_unknown() {
        let (j, w) = start();
        w.progress(4, 0, json!({})).unwrap();
        let row = j.get(w.id()).unwrap();
        assert!(row.get("percent").is_none());
        assert!(row["total_bytes"].is_null())
    }
    #[test]
    fn speed() {
        let (j, w) = start();
        w.progress_at(1., 0, 20, json!({})).unwrap();
        w.progress_at(3., 10, 20, json!({})).unwrap();
        let row = j.get(w.id()).unwrap();
        assert_eq!(row["bytes_per_sec"], 5.);
        assert_eq!(row["eta_seconds"], 2)
    }
    #[test]
    fn new_phase() {
        let (j, w) = start();
        w.progress_at(1., 0, 20, json!({})).unwrap();
        w.progress_at(2., 10, 20, json!({})).unwrap();
        w.step("starting-server", "start").unwrap();
        assert!(j.get(w.id()).unwrap().get("bytes_per_sec").is_none())
    }
    #[test]
    fn phase_text() {
        let (j, w) = start();
        w.step("downloading", "part one").unwrap();
        let v = j.get(w.id()).unwrap();
        assert_eq!(v["detail"], "part one");
        assert_eq!(v["phase"], "downloading")
    }
    #[test]
    fn starting_phase() {
        let (j, w) = start();
        w.step("starting", "").unwrap();
        assert_eq!(j.pause(w.id()), Ok(true))
    }
    #[test]
    fn model() {
        let (j, w) = start();
        w.step("downloading", "").unwrap();
        assert_eq!(j.pause(w.id()), Ok(true))
    }
    #[test]
    fn engine() {
        let (j, w) = start();
        w.step("downloading-runtime", "").unwrap();
        assert_eq!(j.pause(w.id()), Ok(true))
    }
    #[test]
    fn install() {
        let (j, w) = start();
        w.step("installing-runtime", "").unwrap();
        assert_eq!(j.pause(w.id()), Ok(true))
    }
    #[test]
    fn launch() {
        let (j, w) = start();
        w.step("starting-server", "").unwrap();
        assert_eq!(j.pause(w.id()), Ok(false))
    }
    #[test]
    fn restart() {
        let (j, w) = start();
        w.step("restarting", "").unwrap();
        assert_eq!(j.pause(w.id()), Ok(false))
    }
    #[test]
    fn assign() {
        let (j, w) = start();
        w.step("setting-default", "").unwrap();
        assert_eq!(j.pause(w.id()), Ok(false))
    }
    #[test]
    fn other() {
        let (j, w) = start();
        w.step("other", "").unwrap();
        assert_eq!(j.pause(w.id()), Ok(false))
    }
}

mod transitions {
    use super::*;
    #[test]
    fn pause() {
        let (j, w) = start();
        let id = w.id().to_owned();
        assert_eq!(j.pause(&id), Ok(true));
        let r = j.get(&id).unwrap();
        assert_eq!(r["pause_requested"], true);
        assert_eq!(r["status"], "running");
        assert_eq!(r["can_resume"], false)
    }
    #[test]
    fn duplicate() {
        let (j, w) = start();
        let id = w.id().to_owned();
        j.pause(&id).unwrap();
        assert_eq!(j.pause(&id), Ok(false))
    }
    #[test]
    fn pending() {
        let (j, w) = start();
        let id = w.id().to_owned();
        j.pause(&id).unwrap();
        assert!(j.resume(&id).unwrap().is_none())
    }
    #[test]
    fn ack() {
        let (j, w) = start();
        let id = w.id().to_owned();
        j.pause(&id).unwrap();
        assert_eq!(w.checkpoint(), Err(WorkerStop::Paused));
        let v = j.get(&id).unwrap();
        assert_eq!(v["can_resume"], true);
        assert_eq!(v["pause_requested"], false)
    }
    #[test]
    fn phase_guard() {
        let (j, w) = start();
        let id = w.id().to_owned();
        j.pause(&id).unwrap();
        assert_eq!(w.step("starting-server", ""), Err(WorkerStop::Paused));
        assert_eq!(j.get(&id).unwrap()["phase"], "starting")
    }
    #[test]
    fn finish_guard() {
        let (j, w) = start();
        let id = w.id().to_owned();
        j.pause(&id).unwrap();
        assert_eq!(w.finish("ready"), Err(WorkerStop::Paused));
        assert_eq!(j.get(&id).unwrap()["status"], "paused")
    }
    #[test]
    fn drop_pending() {
        let (j, w) = start();
        let id = w.id().to_owned();
        j.pause(&id).unwrap();
        drop(w);
        assert_eq!(j.get(&id).unwrap()["status"], "paused")
    }
    #[test]
    fn dropped() {
        let (j, w) = start();
        let id = w.id().to_owned();
        drop(w);
        assert_eq!(j.get(&id).unwrap()["status"], "error")
    }
    #[test]
    fn success() {
        let (j, w) = start();
        let id = w.id().to_owned();
        w.finish("ready").unwrap();
        let r = j.get(&id).unwrap();
        assert_eq!(r["detail"], "ready");
        assert_eq!(r["status"], "done");
        assert_eq!(j.pause(&id), Ok(false))
    }
    #[test]
    fn failure() {
        let (j, w) = start();
        let id = w.id().to_owned();
        w.fail("cancelled").unwrap();
        assert_eq!(j.get(&id).unwrap()["error"], "cancelled");
        assert!(j.resume(&id).unwrap().is_none())
    }
    #[test]
    fn retry() {
        let (j, w) = start();
        let id = w.id().to_owned();
        j.pause(&id).unwrap();
        w.checkpoint().unwrap_err();
        let next = j.resume(&id).unwrap().unwrap();
        assert_eq!(next.attempt(), 2);
        assert_eq!(next.id(), id);
        assert!(j.resume(&id).unwrap().is_none())
    }
    #[test]
    fn stale() {
        let (j, w) = start();
        let id = w.id().to_owned();
        j.pause(&id).unwrap();
        w.checkpoint().unwrap_err();
        let next = j.resume(&id).unwrap().unwrap();
        assert_eq!(w.finish("old"), Err(WorkerStop::Inactive));
        assert_eq!(j.get(&id).unwrap()["status"], "running");
        next.finish("new").unwrap()
    }
    #[test]
    fn speed() {
        let (j, w) = start();
        let id = w.id().to_owned();
        w.progress_at(1., 2, 50, json!({})).unwrap();
        w.progress_at(2., 4, 50, json!({})).unwrap();
        j.pause(&id).unwrap();
        w.checkpoint().unwrap_err();
        let next = j.resume(&id).unwrap().unwrap();
        next.progress_at(3., 8, 50, json!({})).unwrap();
        assert!(j.get(&id).unwrap().get("eta_seconds").is_none())
    }
    #[test]
    fn checkpoint() {
        let (j, w) = start();
        let id = w.id().to_owned();
        w.progress(34, 100, json!({"a":1})).unwrap();
        j.pause(&id).unwrap();
        w.checkpoint().unwrap_err();
        let next = j.resume(&id).unwrap().unwrap();
        let r = j.get(next.id()).unwrap();
        assert_eq!(r["done_bytes"], 34);
        assert_eq!(r["ranges"]["a"], 1)
    }
}
