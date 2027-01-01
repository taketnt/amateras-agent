use amateras_agent::gateway::{
    session_contract::AuthorityRefusal, session_controls::AuthorityConnection,
};
use serde_json::{json, Value};
fn actor() -> AuthorityConnection {
    let mut a =
        AuthorityConnection::new("work", "here", &json!({"user_id":"owner"}), false).unwrap();
    for sid in ["s", "other"] {
        a.attach(sid, 0, |_, _, _| true).unwrap();
    }
    a
}

fn item(path: &str) -> Value {
    json!({"path":path,"mime":"image/png"})
}
fn stage(a: &mut AuthorityConnection, n: usize) {
    for i in 0..n {
        a.stage_image("s", item(&i.to_string())).unwrap();
    }
}
fn request(id: &str) -> Value {
    json!({"session_id":"s","text":"hi","submission_id":id})
}
fn send(a: &mut AuthorityConnection, id: &str) -> Value {
    a.submit_with_media(&request(id), false, |_, p| Ok(p.clone()))
        .unwrap()
}
fn remove(a: &mut AuthorityConnection, path: &str) -> Value {
    a.unstage(&json!({"session_id":"s","path":path})).unwrap()
}

mod acceptance {
    use super::*;
    #[test]
    fn batch() {
        let mut a = actor();
        stage(&mut a, 2);
        let p = send(&mut a, "id");
        assert_eq!(p["attachments"], json!([item("0"), item("1")]));
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn second() {
        let mut a = actor();
        stage(&mut a, 2);
        send(&mut a, "id");
        assert_eq!(send(&mut a, "2"), request("2"));
    }
    #[test]
    fn retry() {
        let mut a = actor();
        stage(&mut a, 2);
        let first = send(&mut a, "id");
        stage(&mut a, 1);
        assert_eq!(send(&mut a, "id"), first);
        assert_eq!(a.staged("s"), [item("0")]);
    }
    #[test]
    fn failed() {
        let mut a = actor();
        stage(&mut a, 2);
        let r = a.submit_with_media(&request("id"), false, |_, _| {
            Err(AuthorityRefusal::new("retry"))
        });
        assert!(r.is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn failed_then_remove() {
        let mut a = actor();
        stage(&mut a, 2);
        a.submit_with_media(&request("id"), false, |_, _| {
            Err(AuthorityRefusal::new("retry"))
        })
        .unwrap_err();
        remove(&mut a, "1");
        assert_eq!(send(&mut a, "id")["attachments"], json!([item("0")]));
    }
    #[test]
    fn voice() {
        let mut a = actor();
        stage(&mut a, 2);
        a.submit_with_media(&request("id"), false, |_, _| {
            Ok(json!({"voice_stopped":true}))
        })
        .unwrap();
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn voice_explicit() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut r = request("id");
        r["attachments"] = json!(null);
        a.submit_with_media(&r, true, |_, _| Ok(json!({"voice_stopped":true})))
            .unwrap();
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn no_id() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a
            .submit_with_media(&json!({"session_id":"s"}), false, |_, _| panic!())
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn input_id() {
        let mut a = actor();
        stage(&mut a, 2);
        let q = json!({"session_id":"s","input_id":"alt"});
        let first = a
            .submit_with_media(&q, false, |_, v| Ok(v.clone()))
            .unwrap();
        assert_eq!(send(&mut a, "alt")["attachments"], first["attachments"]);
    }
    #[test]
    fn prefers_submission() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut p = request("id");
        p["input_id"] = json!("alt");
        a.submit_with_media(&p, false, |_, _| Ok(json!({})))
            .unwrap();
        assert_eq!(send(&mut a, "alt"), request("alt"));
    }
    #[test]
    fn fallback() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut p = request("");
        p["input_id"] = json!("alt");
        a.submit_with_media(&p, false, |_, _| Ok(json!({})))
            .unwrap();
        assert!(send(&mut a, "alt").get("attachments").is_some());
    }
    #[test]
    fn explicit_client() {
        let mut a = actor();
        stage(&mut a, 2);
        let q = request("id");
        assert_eq!(
            a.submit_with_media(&q, true, |_, p| Ok(p.clone())).unwrap(),
            q
        );
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn explicit_retry() {
        let mut a = actor();
        stage(&mut a, 2);
        send(&mut a, "id");
        stage(&mut a, 1);
        let q = request("id");
        assert_eq!(
            a.submit_with_media(&q, true, |_, p| Ok(p.clone())).unwrap(),
            q
        );
        assert_eq!(a.staged("s").len(), 1);
    }
    #[test]
    fn sibling() {
        let mut a = actor();
        stage(&mut a, 2);
        a.stage_image("other", item("other")).unwrap();
        send(&mut a, "id");
        assert_eq!(a.staged("other"), [item("other")]);
    }
    #[test]
    fn sibling_key() {
        let mut a = actor();
        stage(&mut a, 2);
        send(&mut a, "id");
        let mut p = request("id");
        p["session_id"] = json!("other");
        assert_eq!(
            a.submit_with_media(&p, false, |_, p| Ok(p.clone()))
                .unwrap(),
            p
        );
    }
    #[test]
    fn detach_retry() {
        let mut a = actor();
        stage(&mut a, 2);
        send(&mut a, "id");
        a.detach("s");
        a.attach("s", 0, |_, _, _| true).unwrap();
        assert_eq!(send(&mut a, "id"), request("id"));
    }
    #[test]
    fn sibling_detach() {
        let mut a = actor();
        stage(&mut a, 2);
        let p = send(&mut a, "id");
        a.detach("other");
        assert_eq!(send(&mut a, "id"), p);
    }
    #[test]
    fn eviction() {
        let mut a = actor();
        stage(&mut a, 2);
        send(&mut a, "first");
        for i in 0..64 {
            send(&mut a, &i.to_string());
        }
        assert_eq!(send(&mut a, "first"), request("first"));
    }
    #[test]
    fn retention() {
        let mut a = actor();
        stage(&mut a, 2);
        let p = send(&mut a, "first");
        for i in 0..63 {
            send(&mut a, &i.to_string());
        }
        assert_eq!(send(&mut a, "first"), p);
    }
    #[test]
    fn fifo() {
        let mut a = actor();
        stage(&mut a, 2);
        send(&mut a, "first");
        for i in 0..63 {
            send(&mut a, &i.to_string());
        }
        send(&mut a, "first");
        send(&mut a, "new");
        assert_eq!(send(&mut a, "first"), request("first"));
    }
    #[test]
    fn detached() {
        let mut a = actor();
        stage(&mut a, 2);
        a.detach("s");
        assert!(a.staged("s").is_empty());
        assert!(a
            .submit_with_media(&request("id"), false, |_, _| panic!())
            .is_err());
    }
    #[test]
    fn closed() {
        let mut a = actor();
        stage(&mut a, 2);
        a.close();
        assert!(a.staged("s").is_empty());
        assert!(a
            .submit_with_media(&request("id"), false, |_, _| panic!())
            .is_err());
    }
    #[test]
    fn draining() {
        let mut a = actor();
        stage(&mut a, 2);
        a.draining = true;
        assert!(a
            .submit_with_media(&request("id"), false, |_, _| panic!())
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn no_implicit() {
        let mut a = actor();
        stage(&mut a, 2);
        a.admitted("s");
        send(&mut a, "id");
        stage(&mut a, 1);
        assert_eq!(send(&mut a, "id"), request("id"));
        assert_eq!(a.staged("s").len(), 1);
    }
    #[test]
    fn visible_during_submit() {
        let mut a = actor();
        stage(&mut a, 2);
        a.submit_with_media(&request("id"), false, |conn, p| {
            assert_eq!(conn.staged("s"), p["attachments"].as_array().unwrap());
            Ok(json!(true))
        })
        .unwrap();
        assert!(a.staged("s").is_empty());
    }
}

mod composer {
    use super::*;
    #[test]
    fn null() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!(null);
        let r = a.submit_with_media(&q, true, |_, p| Ok(p.clone())).unwrap();
        assert_eq!(r, q);
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn null_refused() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!(null);
        a.submit_with_media(&q, true, |_, _| Err(AuthorityRefusal::new("busy")))
            .unwrap_err();
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn one() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("x")]);
        let r = a.submit_with_media(&q, true, |_, p| Ok(p.clone())).unwrap();
        assert_eq!(r, q);
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn one_refused() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("x")]);
        a.submit_with_media(&q, true, |_, _| Err(AuthorityRefusal::new("busy")))
            .unwrap_err();
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn order() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("1"), item("0")]);
        let r = a.submit_with_media(&q, true, |_, p| Ok(p.clone())).unwrap();
        assert_eq!(r, q);
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn order_refused() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("1"), item("0")]);
        a.submit_with_media(&q, true, |_, _| Err(AuthorityRefusal::new("busy")))
            .unwrap_err();
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn duplicate() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("0"), item("0")]);
        let r = a.submit_with_media(&q, true, |_, p| Ok(p.clone())).unwrap();
        assert_eq!(r, q);
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn duplicate_refused() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("0"), item("0")]);
        a.submit_with_media(&q, true, |_, _| Err(AuthorityRefusal::new("busy")))
            .unwrap_err();
        assert_eq!(a.staged("s").len(), 2);
    }
}

mod plain {
    use super::*;
    #[test]
    fn null() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!(null);
        let r = a
            .submit_with_media(&q, false, |_, p| Ok(p.clone()))
            .unwrap();
        assert_eq!(r, q);
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn null_refused() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!(null);
        a.submit_with_media(&q, false, |_, _| Err(AuthorityRefusal::new("busy")))
            .unwrap_err();
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn one() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("x")]);
        let r = a
            .submit_with_media(&q, false, |_, p| Ok(p.clone()))
            .unwrap();
        assert_eq!(r, q);
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn one_refused() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("x")]);
        a.submit_with_media(&q, false, |_, _| Err(AuthorityRefusal::new("busy")))
            .unwrap_err();
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn order() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("1"), item("0")]);
        let r = a
            .submit_with_media(&q, false, |_, p| Ok(p.clone()))
            .unwrap();
        assert_eq!(r, q);
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn order_refused() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("1"), item("0")]);
        a.submit_with_media(&q, false, |_, _| Err(AuthorityRefusal::new("busy")))
            .unwrap_err();
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn duplicate() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("0"), item("0")]);
        let r = a
            .submit_with_media(&q, false, |_, p| Ok(p.clone()))
            .unwrap();
        assert_eq!(r, q);
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn duplicate_refused() {
        let mut a = actor();
        stage(&mut a, 2);
        let mut q = request("id");
        q["attachments"] = json!([item("0"), item("0")]);
        a.submit_with_media(&q, false, |_, _| Err(AuthorityRefusal::new("busy")))
            .unwrap_err();
        assert_eq!(a.staged("s").len(), 2);
    }
}

mod invalid_requests {
    use super::*;
    #[test]
    fn empty() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a
            .submit_with_media(&json!({}), false, |_, _| panic!())
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn null() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a
            .submit_with_media(&json!(null), false, |_, _| panic!())
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn empty_session() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a
            .submit_with_media(
                &json!({"session_id":"","submission_id":"x"}),
                false,
                |_, _| panic!()
            )
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn wrong_profile() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a
            .submit_with_media(
                &json!({"profile":"bad","session_id":"s","submission_id":"x"}),
                false,
                |_, _| panic!()
            )
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn empty_id() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a
            .submit_with_media(
                &json!({"session_id":"s","submission_id":""}),
                false,
                |_, _| panic!()
            )
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn number_id() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a
            .submit_with_media(
                &json!({"session_id":"s","submission_id":3}),
                false,
                |_, _| panic!()
            )
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn null_id() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a
            .submit_with_media(
                &json!({"session_id":"s","submission_id":null}),
                false,
                |_, _| panic!()
            )
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn unknown() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a
            .submit_with_media(
                &json!({"session_id":"xxx","input_id":"x"}),
                false,
                |_, _| panic!()
            )
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn bad_alt() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a
            .submit_with_media(
                &json!({"session_id":"s","input_id":[]}),
                false,
                |_, _| panic!()
            )
            .is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
}

mod removal {
    use super::*;
    #[test]
    fn one_image() {
        let mut a = actor();
        for key in "i".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "i");
        assert_eq!(r, json!({"detached":true,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            ""
        );
    }
    #[test]
    fn one_missing() {
        let mut a = actor();
        for key in "i".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "not");
        assert_eq!(r, json!({"detached":false,"count":1}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "i"
        );
    }
    #[test]
    fn same_image() {
        let mut a = actor();
        for key in "ii".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "i");
        assert_eq!(r, json!({"detached":true,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            ""
        );
    }
    #[test]
    fn same_missing() {
        let mut a = actor();
        for key in "ii".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "not");
        assert_eq!(r, json!({"detached":false,"count":2}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "ii"
        );
    }
    #[test]
    fn clip_clip() {
        let mut a = actor();
        for key in "a".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "a");
        assert_eq!(r, json!({"detached":true,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            ""
        );
    }
    #[test]
    fn clip_missing() {
        let mut a = actor();
        for key in "a".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "not");
        assert_eq!(r, json!({"detached":false,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "a"
        );
    }
    #[test]
    fn two_clips_clip() {
        let mut a = actor();
        for key in "aa".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "a");
        assert_eq!(r, json!({"detached":true,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "a"
        );
    }
    #[test]
    fn two_clips_missing() {
        let mut a = actor();
        for key in "aa".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "not");
        assert_eq!(r, json!({"detached":false,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "aa"
        );
    }
    #[test]
    fn video_video() {
        let mut a = actor();
        for key in "v".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "v");
        assert_eq!(r, json!({"detached":true,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            ""
        );
    }
    #[test]
    fn video_missing() {
        let mut a = actor();
        for key in "v".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "not");
        assert_eq!(r, json!({"detached":false,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "v"
        );
    }
    #[test]
    fn mixed_image() {
        let mut a = actor();
        for key in "iav".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "i");
        assert_eq!(r, json!({"detached":true,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "av"
        );
    }
    #[test]
    fn mixed_clip() {
        let mut a = actor();
        for key in "iav".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "a");
        assert_eq!(r, json!({"detached":true,"count":1}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "iv"
        );
    }
    #[test]
    fn mixed_video() {
        let mut a = actor();
        for key in "iav".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "v");
        assert_eq!(r, json!({"detached":true,"count":1}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "ia"
        );
    }
    #[test]
    fn mixed_missing() {
        let mut a = actor();
        for key in "iav".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "not");
        assert_eq!(r, json!({"detached":false,"count":1}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "iav"
        );
    }
    #[test]
    fn repeated_video_video() {
        let mut a = actor();
        for key in "vvv".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "v");
        assert_eq!(r, json!({"detached":true,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "vv"
        );
    }
    #[test]
    fn repeated_video_missing() {
        let mut a = actor();
        for key in "vvv".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "not");
        assert_eq!(r, json!({"detached":false,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "vvv"
        );
    }
    #[test]
    fn max_image() {
        let mut a = actor();
        for key in "iaaviaavia".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "i");
        assert_eq!(r, json!({"detached":true,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "aavaava"
        );
    }
    #[test]
    fn max_clip() {
        let mut a = actor();
        for key in "iaaviaavia".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "a");
        assert_eq!(r, json!({"detached":true,"count":3}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "iaviaavia"
        );
    }
    #[test]
    fn max_video() {
        let mut a = actor();
        for key in "iaaviaavia".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "v");
        assert_eq!(r, json!({"detached":true,"count":3}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "iaaiaavia"
        );
    }
    #[test]
    fn max_missing() {
        let mut a = actor();
        for key in "iaaviaavia".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "not");
        assert_eq!(r, json!({"detached":false,"count":3}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            "iaaviaavia"
        );
    }
    #[test]
    fn none_missing() {
        let mut a = actor();
        for key in "".chars() {
            let mime = match key {
                'i' => "image/png",
                'a' => "audio/wav",
                _ => "video/mp4",
            };
            a.stage_image("s", json!({"path":key,"mime":mime})).unwrap();
        }
        let r = remove(&mut a, "not");
        assert_eq!(r, json!({"detached":false,"count":0}));
        assert_eq!(
            a.staged("s")
                .iter()
                .map(|v| v["path"].as_str().unwrap())
                .collect::<String>(),
            ""
        );
    }
}

mod remove_denied {
    use super::*;
    #[test]
    fn empty() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a.unstage(&json!({"session_id":"s","path":""})).is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn blank() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a.unstage(&json!({"session_id":"s","path":" "})).is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn absent() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a.unstage(&json!({"session_id":"s","path":null})).is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn number() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a.unstage(&json!({"session_id":"s","path":1})).is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn nested() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a.unstage(&json!({"session_id":"s","path":{}})).is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn list() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a.unstage(&json!({"session_id":"s","path":[]})).is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
    #[test]
    fn flag() {
        let mut a = actor();
        stage(&mut a, 2);
        assert!(a.unstage(&json!({"session_id":"s","path":true})).is_err());
        assert_eq!(a.staged("s").len(), 2);
    }
}
