#[path = "transfer/queue.rs"]
pub mod fixture;
use fixture::*;

use amateras_agent::{approval::yolo::SessionFlags, gateway::session_busy_controls::BusyConfig};
fn config() -> BusyConfig {
    BusyConfig::new("s", "route", "tui", "", false)
}
fn get(key: &str) -> Value {
    json!({"session_id":"s","key":key})
}
fn set(key: &str, v: Value) -> Value {
    json!({"session_id":"s","key":key,"value":v})
}
fn write(t: &mut BusyConfig, key: &str, value: Value) -> ControlResult {
    t.busy_config(
        &actor(),
        &set(key, value),
        true,
        &mut SessionFlags::default(),
        |_| Ok(()),
    )
}
fn read(t: &mut BusyConfig, key: &str) -> Value {
    t.busy_config(
        &actor(),
        &get(key),
        false,
        &mut SessionFlags::default(),
        |_| panic!(),
    )
    .unwrap()
}

mod defaults {
    use super::*;
    #[test]
    fn terminal() {
        let t = BusyConfig::new("s", "route", "tui", "unknown", true);
        assert_eq!(t.mode(), "queue");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn classic() {
        let t = BusyConfig::new("s", "route", "cli", "unknown", true);
        assert_eq!(t.mode(), "interrupt");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn desktop() {
        let t = BusyConfig::new("s", "route", "desktop", "unknown", true);
        assert_eq!(t.mode(), "interrupt");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn graphical() {
        let t = BusyConfig::new("s", "route", "gui", "unknown", true);
        assert_eq!(t.mode(), "interrupt");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn acp() {
        let t = BusyConfig::new("s", "route", "acp", "unknown", true);
        assert_eq!(t.mode(), "interrupt");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn worker() {
        let t = BusyConfig::new("s", "route", "cron", "unknown", true);
        assert_eq!(t.mode(), "interrupt");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn empty() {
        let t = BusyConfig::new("s", "route", "", "unknown", true);
        assert_eq!(t.mode(), "interrupt");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn upper() {
        let t = BusyConfig::new("s", "route", "TUI", "unknown", true);
        assert_eq!(t.mode(), "interrupt");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn local() {
        let t = BusyConfig::new("s", "route", "local", "unknown", true);
        assert_eq!(t.mode(), "interrupt");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn oneshot() {
        let t = BusyConfig::new("s", "route", "oneshot", "unknown", true);
        assert_eq!(t.mode(), "interrupt");
        assert!(t.reasoning_visible());
    }
}

mod busy {
    use super::*;
    #[test]
    fn queue() {
        let mut t = config();
        let v = write(&mut t, "busy", json!("queue")).unwrap();
        assert_eq!(v, json!({"key":"busy","value":"queue","scope":"session"}));
        assert_eq!(read(&mut t, "busy"), v);
    }
    #[test]
    fn steer() {
        let mut t = config();
        let v = write(&mut t, "busy", json!("steer")).unwrap();
        assert_eq!(v, json!({"key":"busy","value":"steer","scope":"session"}));
        assert_eq!(read(&mut t, "busy"), v);
    }
    #[test]
    fn interrupt() {
        let mut t = config();
        let v = write(&mut t, "busy", json!("interrupt")).unwrap();
        assert_eq!(
            v,
            json!({"key":"busy","value":"interrupt","scope":"session"})
        );
        assert_eq!(read(&mut t, "busy"), v);
    }
    #[test]
    fn empty() {
        let mut t = config();
        reject(write(&mut t, "busy", json!("")), "invalid_params");
        assert_eq!(read(&mut t, "busy")["value"], "queue");
    }
    #[test]
    fn spaces() {
        let mut t = config();
        reject(write(&mut t, "busy", json!("  ")), "invalid_params");
        assert_eq!(read(&mut t, "busy")["value"], "queue");
    }
    #[test]
    fn nil() {
        let mut t = config();
        reject(write(&mut t, "busy", json!(null)), "invalid_params");
        assert_eq!(read(&mut t, "busy")["value"], "queue");
    }
    #[test]
    fn flag() {
        let mut t = config();
        reject(write(&mut t, "busy", json!(true)), "invalid_params");
        assert_eq!(read(&mut t, "busy")["value"], "queue");
    }
    #[test]
    fn number() {
        let mut t = config();
        reject(write(&mut t, "busy", json!(1)), "invalid_params");
        assert_eq!(read(&mut t, "busy")["value"], "queue");
    }
    #[test]
    fn array() {
        let mut t = config();
        reject(write(&mut t, "busy", json!([])), "invalid_params");
        assert_eq!(read(&mut t, "busy")["value"], "queue");
    }
    #[test]
    fn map() {
        let mut t = config();
        reject(write(&mut t, "busy", json!({})), "invalid_params");
        assert_eq!(read(&mut t, "busy")["value"], "queue");
    }
    #[test]
    fn mixed() {
        let mut t = config();
        reject(write(&mut t, "busy", json!("Queue")), "invalid_params");
        assert_eq!(read(&mut t, "busy")["value"], "queue");
    }
    #[test]
    fn padded() {
        let mut t = config();
        reject(write(&mut t, "busy", json!(" steer ")), "invalid_params");
        assert_eq!(read(&mut t, "busy")["value"], "queue");
    }
    #[test]
    fn bogus() {
        let mut t = config();
        reject(write(&mut t, "busy", json!("other")), "invalid_params");
        assert_eq!(read(&mut t, "busy")["value"], "queue");
    }
}

mod verbose {
    use super::*;
    #[test]
    fn off() {
        let mut t = config();
        let v = write(&mut t, "verbose", json!("off")).unwrap();
        assert_eq!(v, json!({"key":"verbose","value":"off","scope":"session"}));
        assert_eq!(read(&mut t, "verbose"), v);
    }
    #[test]
    fn new() {
        let mut t = config();
        let v = write(&mut t, "verbose", json!("new")).unwrap();
        assert_eq!(v, json!({"key":"verbose","value":"new","scope":"session"}));
        assert_eq!(read(&mut t, "verbose"), v);
    }
    #[test]
    fn all() {
        let mut t = config();
        let v = write(&mut t, "verbose", json!("all")).unwrap();
        assert_eq!(v, json!({"key":"verbose","value":"all","scope":"session"}));
        assert_eq!(read(&mut t, "verbose"), v);
    }
    #[test]
    fn verbose() {
        let mut t = config();
        let v = write(&mut t, "verbose", json!("verbose")).unwrap();
        assert_eq!(
            v,
            json!({"key":"verbose","value":"verbose","scope":"session"})
        );
        assert_eq!(read(&mut t, "verbose"), v);
    }
    #[test]
    fn empty() {
        let mut t = config();
        reject(write(&mut t, "verbose", json!("")), "invalid_params");
        assert_eq!(read(&mut t, "verbose")["value"], "all");
    }
    #[test]
    fn spaces() {
        let mut t = config();
        reject(write(&mut t, "verbose", json!("  ")), "invalid_params");
        assert_eq!(read(&mut t, "verbose")["value"], "all");
    }
    #[test]
    fn nil() {
        let mut t = config();
        reject(write(&mut t, "verbose", json!(null)), "invalid_params");
        assert_eq!(read(&mut t, "verbose")["value"], "all");
    }
    #[test]
    fn flag() {
        let mut t = config();
        reject(write(&mut t, "verbose", json!(true)), "invalid_params");
        assert_eq!(read(&mut t, "verbose")["value"], "all");
    }
    #[test]
    fn number() {
        let mut t = config();
        reject(write(&mut t, "verbose", json!(1)), "invalid_params");
        assert_eq!(read(&mut t, "verbose")["value"], "all");
    }
    #[test]
    fn array() {
        let mut t = config();
        reject(write(&mut t, "verbose", json!([])), "invalid_params");
        assert_eq!(read(&mut t, "verbose")["value"], "all");
    }
    #[test]
    fn map() {
        let mut t = config();
        reject(write(&mut t, "verbose", json!({})), "invalid_params");
        assert_eq!(read(&mut t, "verbose")["value"], "all");
    }
    #[test]
    fn mixed() {
        let mut t = config();
        reject(write(&mut t, "verbose", json!("Queue")), "invalid_params");
        assert_eq!(read(&mut t, "verbose")["value"], "all");
    }
    #[test]
    fn padded() {
        let mut t = config();
        reject(write(&mut t, "verbose", json!(" steer ")), "invalid_params");
        assert_eq!(read(&mut t, "verbose")["value"], "all");
    }
    #[test]
    fn bogus() {
        let mut t = config();
        reject(write(&mut t, "verbose", json!("other")), "invalid_params");
        assert_eq!(read(&mut t, "verbose")["value"], "all");
    }
}

mod cycle {
    use super::*;
    #[test]
    fn off() {
        let mut t = config();
        write(&mut t, "verbose", json!("off")).unwrap();
        write(&mut t, "verbose", json!("cycle")).unwrap();
        assert_eq!(t.tool_progress(), "new");
    }
    #[test]
    fn new() {
        let mut t = config();
        write(&mut t, "verbose", json!("new")).unwrap();
        write(&mut t, "verbose", json!("cycle")).unwrap();
        assert_eq!(t.tool_progress(), "all");
    }
    #[test]
    fn all() {
        let mut t = config();
        write(&mut t, "verbose", json!("all")).unwrap();
        write(&mut t, "verbose", json!("cycle")).unwrap();
        assert_eq!(t.tool_progress(), "verbose");
    }
    #[test]
    fn verbose() {
        let mut t = config();
        write(&mut t, "verbose", json!("verbose")).unwrap();
        write(&mut t, "verbose", json!("cycle")).unwrap();
        assert_eq!(t.tool_progress(), "off");
    }
}

mod show_reasoning {
    use super::*;
    #[test]
    fn yes() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!(true)).unwrap();
        assert_eq!(v["value"], "1");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn no() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!(false)).unwrap();
        assert_eq!(v["value"], "0");
        assert!(!t.reasoning_visible());
    }
    #[test]
    fn one() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!(1)).unwrap();
        assert_eq!(v["value"], "1");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn zero() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!(0)).unwrap();
        assert_eq!(v["value"], "0");
        assert!(!t.reasoning_visible());
    }
    #[test]
    fn on() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!("on")).unwrap();
        assert_eq!(v["value"], "1");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn off() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!("off")).unwrap();
        assert_eq!(v["value"], "0");
        assert!(!t.reasoning_visible());
    }
    #[test]
    fn true_text() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!("true")).unwrap();
        assert_eq!(v["value"], "1");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn false_text() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!("false")).unwrap();
        assert_eq!(v["value"], "0");
        assert!(!t.reasoning_visible());
    }
    #[test]
    fn one_text() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!("1")).unwrap();
        assert_eq!(v["value"], "1");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn zero_text() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!("0")).unwrap();
        assert_eq!(v["value"], "0");
        assert!(!t.reasoning_visible());
    }
    #[test]
    fn spaced() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!(" True ")).unwrap();
        assert_eq!(v["value"], "1");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn mixed() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!("oFf")).unwrap();
        assert_eq!(v["value"], "0");
        assert!(!t.reasoning_visible());
    }
    #[test]
    fn wide() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!("　ON　")).unwrap();
        assert_eq!(v["value"], "1");
        assert!(t.reasoning_visible());
    }
    #[test]
    fn upper() {
        let mut t = config();
        let v = write(&mut t, "show_reasoning", json!("FALSE")).unwrap();
        assert_eq!(v["value"], "0");
        assert!(!t.reasoning_visible());
    }
}

mod show_reasoning_invalid {
    use super::*;
    #[test]
    fn yes_word() {
        let mut t = config();
        reject(
            write(&mut t, "show_reasoning", json!("yes")),
            "invalid_params",
        );
    }
    #[test]
    fn no_word() {
        let mut t = config();
        reject(
            write(&mut t, "show_reasoning", json!("no")),
            "invalid_params",
        );
    }
    #[test]
    fn blank() {
        let mut t = config();
        reject(
            write(&mut t, "show_reasoning", json!(" ")),
            "invalid_params",
        );
    }
    #[test]
    fn empty() {
        let mut t = config();
        reject(write(&mut t, "show_reasoning", json!("")), "invalid_params");
    }
    #[test]
    fn negative() {
        let mut t = config();
        reject(write(&mut t, "show_reasoning", json!(-1)), "invalid_params");
    }
    #[test]
    fn two() {
        let mut t = config();
        reject(write(&mut t, "show_reasoning", json!(2)), "invalid_params");
    }
    #[test]
    fn number() {
        let mut t = config();
        reject(
            write(&mut t, "show_reasoning", json!("01")),
            "invalid_params",
        );
    }
    #[test]
    fn list() {
        let mut t = config();
        reject(
            write(&mut t, "show_reasoning", json!([true])),
            "invalid_params",
        );
    }
    #[test]
    fn object() {
        let mut t = config();
        reject(
            write(&mut t, "show_reasoning", json!({"flag":true})),
            "invalid_params",
        );
    }
    #[test]
    fn fraction() {
        let mut t = config();
        reject(
            write(&mut t, "show_reasoning", json!(1.2)),
            "invalid_params",
        );
    }
}

mod yolo {
    use super::*;
    #[test]
    fn yes() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(&actor(), &set("yolo", json!(true)), true, &mut flags, |v| {
                assert!(v);
                Ok(())
            })
            .unwrap();
        assert_eq!(v["value"], "1");
        assert!(flags.enabled("route"));
    }
    #[test]
    fn no() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(
                &actor(),
                &set("yolo", json!(false)),
                true,
                &mut flags,
                |v| {
                    assert!(!v);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(v["value"], "0");
        assert!(!flags.enabled("route"));
    }
    #[test]
    fn one() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(&actor(), &set("yolo", json!(1)), true, &mut flags, |v| {
                assert!(v);
                Ok(())
            })
            .unwrap();
        assert_eq!(v["value"], "1");
        assert!(flags.enabled("route"));
    }
    #[test]
    fn zero() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(&actor(), &set("yolo", json!(0)), true, &mut flags, |v| {
                assert!(!v);
                Ok(())
            })
            .unwrap();
        assert_eq!(v["value"], "0");
        assert!(!flags.enabled("route"));
    }
    #[test]
    fn on() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(&actor(), &set("yolo", json!("on")), true, &mut flags, |v| {
                assert!(v);
                Ok(())
            })
            .unwrap();
        assert_eq!(v["value"], "1");
        assert!(flags.enabled("route"));
    }
    #[test]
    fn off() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(
                &actor(),
                &set("yolo", json!("off")),
                true,
                &mut flags,
                |v| {
                    assert!(!v);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(v["value"], "0");
        assert!(!flags.enabled("route"));
    }
    #[test]
    fn true_text() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(
                &actor(),
                &set("yolo", json!("true")),
                true,
                &mut flags,
                |v| {
                    assert!(v);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(v["value"], "1");
        assert!(flags.enabled("route"));
    }
    #[test]
    fn false_text() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(
                &actor(),
                &set("yolo", json!("false")),
                true,
                &mut flags,
                |v| {
                    assert!(!v);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(v["value"], "0");
        assert!(!flags.enabled("route"));
    }
    #[test]
    fn one_text() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(&actor(), &set("yolo", json!("1")), true, &mut flags, |v| {
                assert!(v);
                Ok(())
            })
            .unwrap();
        assert_eq!(v["value"], "1");
        assert!(flags.enabled("route"));
    }
    #[test]
    fn zero_text() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(&actor(), &set("yolo", json!("0")), true, &mut flags, |v| {
                assert!(!v);
                Ok(())
            })
            .unwrap();
        assert_eq!(v["value"], "0");
        assert!(!flags.enabled("route"));
    }
    #[test]
    fn spaced() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(
                &actor(),
                &set("yolo", json!(" True ")),
                true,
                &mut flags,
                |v| {
                    assert!(v);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(v["value"], "1");
        assert!(flags.enabled("route"));
    }
    #[test]
    fn mixed() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(
                &actor(),
                &set("yolo", json!("oFf")),
                true,
                &mut flags,
                |v| {
                    assert!(!v);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(v["value"], "0");
        assert!(!flags.enabled("route"));
    }
    #[test]
    fn wide() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(
                &actor(),
                &set("yolo", json!("　ON　")),
                true,
                &mut flags,
                |v| {
                    assert!(v);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(v["value"], "1");
        assert!(flags.enabled("route"));
    }
    #[test]
    fn upper() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let v = t
            .busy_config(
                &actor(),
                &set("yolo", json!("FALSE")),
                true,
                &mut flags,
                |v| {
                    assert!(!v);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(v["value"], "0");
        assert!(!flags.enabled("route"));
    }
}

mod yolo_invalid {
    use super::*;
    #[test]
    fn yes_word() {
        let mut t = config();
        reject(write(&mut t, "yolo", json!("yes")), "invalid_params");
    }
    #[test]
    fn no_word() {
        let mut t = config();
        reject(write(&mut t, "yolo", json!("no")), "invalid_params");
    }
    #[test]
    fn blank() {
        let mut t = config();
        reject(write(&mut t, "yolo", json!(" ")), "invalid_params");
    }
    #[test]
    fn empty() {
        let mut t = config();
        reject(write(&mut t, "yolo", json!("")), "invalid_params");
    }
    #[test]
    fn negative() {
        let mut t = config();
        reject(write(&mut t, "yolo", json!(-1)), "invalid_params");
    }
    #[test]
    fn two() {
        let mut t = config();
        reject(write(&mut t, "yolo", json!(2)), "invalid_params");
    }
    #[test]
    fn number() {
        let mut t = config();
        reject(write(&mut t, "yolo", json!("01")), "invalid_params");
    }
    #[test]
    fn list() {
        let mut t = config();
        reject(write(&mut t, "yolo", json!([true])), "invalid_params");
    }
    #[test]
    fn object() {
        let mut t = config();
        reject(
            write(&mut t, "yolo", json!({"flag":true})),
            "invalid_params",
        );
    }
    #[test]
    fn fraction() {
        let mut t = config();
        reject(write(&mut t, "yolo", json!(1.2)), "invalid_params");
    }
}

mod tier {
    use super::*;
    #[test]
    fn pick_normal() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("normal")).unwrap();
        assert_eq!(r["value"], "normal");
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn pick_default() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("default")).unwrap();
        assert_eq!(r["value"], "normal");
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn pick_standard() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("standard")).unwrap();
        assert_eq!(r["value"], "normal");
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn pick_off() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("off")).unwrap();
        assert_eq!(r["value"], "normal");
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn pick_none() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("none")).unwrap();
        assert_eq!(r["value"], "normal");
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn pick_fast() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("fast")).unwrap();
        assert_eq!(r["value"], "priority");
        assert_eq!(t.service_tier, "priority");
    }
    #[test]
    fn pick_priority() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("priority")).unwrap();
        assert_eq!(r["value"], "priority");
        assert_eq!(t.service_tier, "priority");
    }
    #[test]
    fn pick_on() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("on")).unwrap();
        assert_eq!(r["value"], "priority");
        assert_eq!(t.service_tier, "priority");
    }
    #[test]
    fn pick_ultrafast() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("ultrafast")).unwrap();
        assert_eq!(r["value"], "ultrafast");
        assert_eq!(t.service_tier, "ultrafast");
    }
    #[test]
    fn pick_ultra() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("ultra")).unwrap();
        assert_eq!(r["value"], "ultrafast");
        assert_eq!(t.service_tier, "ultrafast");
    }
    #[test]
    fn pick_auto() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("auto")).unwrap();
        assert_eq!(r["value"], "auto");
        assert_eq!(t.service_tier, "auto");
    }
    #[test]
    fn pick_cold() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("cold")).unwrap();
        assert_eq!(r["value"], "cold");
        assert_eq!(t.service_tier, "cold");
    }
    #[test]
    fn pick_empty() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!("")).unwrap();
        assert_eq!(r["value"], "normal");
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn pick_spaced() {
        let mut t = config();
        let r = write(&mut t, "service_tier", json!(" FAST ")).unwrap();
        assert_eq!(r["value"], "priority");
        assert_eq!(t.service_tier, "priority");
    }
}

mod tier_invalid {
    use super::*;
    #[test]
    fn yes() {
        let mut t = config();
        assert!(write(&mut t, "service_tier", json!(true)).is_err());
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn no() {
        let mut t = config();
        assert!(write(&mut t, "service_tier", json!(false)).is_err());
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn number() {
        let mut t = config();
        assert!(write(&mut t, "service_tier", json!(0)).is_err());
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn object() {
        let mut t = config();
        assert!(write(&mut t, "service_tier", json!({})).is_err());
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn array() {
        let mut t = config();
        assert!(write(&mut t, "service_tier", json!([])).is_err());
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn nil() {
        let mut t = config();
        assert!(write(&mut t, "service_tier", json!(null)).is_err());
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn bad() {
        let mut t = config();
        assert!(write(&mut t, "service_tier", json!("fastest")).is_err());
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn prefix() {
        let mut t = config();
        assert!(write(&mut t, "service_tier", json!("fa")).is_err());
        assert_eq!(t.service_tier, "normal");
    }
    #[test]
    fn two() {
        let mut t = config();
        assert!(write(&mut t, "service_tier", json!("fast auto")).is_err());
        assert_eq!(t.service_tier, "normal");
    }
}

mod flags {
    use super::*;
    #[test]
    fn toggle() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        for expected in ["1", "0"] {
            let r = t
                .busy_config(&actor(), &get("yolo"), true, &mut flags, |_| Ok(()))
                .unwrap();
            assert_eq!(r["value"], expected);
        }
    }
    #[test]
    fn failure() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        assert!(t
            .busy_config(&actor(), &get("yolo"), true, &mut flags, |_| Err(
                AuthorityRefusal::new("error")
            ))
            .is_err());
        assert!(!flags.enabled("route"));
    }
    #[test]
    fn frozen() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        flags.freeze();
        let r = t
            .busy_config(&actor(), &get("yolo"), true, &mut flags, |_| panic!())
            .unwrap();
        assert_eq!(r["value"], "0");
    }
    #[test]
    fn read_only() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        flags.apply_launch_yolo("route");
        let r = t
            .busy_config(&actor(), &get("yolo"), false, &mut flags, |_| panic!())
            .unwrap();
        assert_eq!(r["value"], "1");
    }
    #[test]
    fn route() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        flags.apply_launch_yolo("other");
        let r = t
            .busy_config(&actor(), &get("yolo"), false, &mut flags, |_| panic!())
            .unwrap();
        assert_eq!(r["value"], "0");
    }
}

mod guard {
    use super::*;
    #[test]
    fn global() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let mut p = set("busy", json!("steer"));
        p["scope"] = json!("global");
        assert!(t
            .busy_config(&actor(), &p, true, &mut flags, |_| panic!())
            .is_err());
        assert_eq!(t.mode(), "queue");
    }
    #[test]
    fn confirm() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let mut p = set("busy", json!("steer"));
        p["confirm_expensive_model"] = json!(true);
        assert!(t
            .busy_config(&actor(), &p, true, &mut flags, |_| panic!())
            .is_err());
        assert_eq!(t.mode(), "queue");
    }
    #[test]
    fn profile() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let mut p = set("busy", json!("steer"));
        p["profile"] = json!("other");
        assert!(t
            .busy_config(&actor(), &p, true, &mut flags, |_| panic!())
            .is_err());
        assert_eq!(t.mode(), "queue");
    }
    #[test]
    fn wrong_session() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let mut p = set("busy", json!("steer"));
        p["session_id"] = json!("other");
        assert!(t
            .busy_config(&actor(), &p, true, &mut flags, |_| panic!())
            .is_err());
        assert_eq!(t.mode(), "queue");
    }
    #[test]
    fn unknown() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let mut p = set("busy", json!("steer"));
        p["key"] = json!("unknown");
        assert!(t
            .busy_config(&actor(), &p, true, &mut flags, |_| panic!())
            .is_err());
        assert_eq!(t.mode(), "queue");
    }
    #[test]
    fn blank() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let mut p = set("busy", json!("steer"));
        p["key"] = json!("  ");
        assert!(t
            .busy_config(&actor(), &p, true, &mut flags, |_| panic!())
            .is_err());
        assert_eq!(t.mode(), "queue");
    }
    #[test]
    fn nil() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let mut p = set("busy", json!("steer"));
        p["key"] = json!(null);
        assert!(t
            .busy_config(&actor(), &p, true, &mut flags, |_| panic!())
            .is_err());
        assert_eq!(t.mode(), "queue");
    }
    #[test]
    fn user() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let mut p = set("busy", json!("steer"));
        p["user_id"] = json!("other");
        assert!(t
            .busy_config(&actor(), &p, true, &mut flags, |_| panic!())
            .is_err());
        assert_eq!(t.mode(), "queue");
    }
    #[test]
    fn path() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let mut p = set("busy", json!("steer"));
        p["cwd"] = json!("here");
        assert!(t
            .busy_config(&actor(), &p, true, &mut flags, |_| panic!())
            .is_err());
        assert_eq!(t.mode(), "queue");
    }
    #[test]
    fn model() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        reject(
            t.busy_config(
                &actor(),
                &set("model", json!("x")),
                true,
                &mut flags,
                |_| panic!(),
            ),
            "use_session_mutation_model",
        );
    }
    #[test]
    fn read_with_value() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        assert!(t
            .busy_config(
                &actor(),
                &set("verbose", Value::Null),
                false,
                &mut flags,
                |_| panic!()
            )
            .is_err());
    }
    #[test]
    fn draining() {
        let mut t = config();
        let mut flags = SessionFlags::default();
        let mut a = actor();
        a.draining = true;
        assert!(t
            .busy_config(&a, &get("busy"), false, &mut flags, |_| panic!())
            .is_ok());
        assert!(t
            .busy_config(
                &a,
                &set("busy", json!("steer")),
                true,
                &mut flags,
                |_| panic!()
            )
            .is_err());
    }
}
