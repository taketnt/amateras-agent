#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::gateway::{
    session_controls::AuthorityConnection, session_images::SessionMedia,
};
use serde_json::{json, Value};
use std::{fs, path::Path};
use temp::Temp;
fn actor() -> AuthorityConnection {
    let mut a =
        AuthorityConnection::new("work", "here", &json!({"user_id":"owner"}), false).unwrap();
    for sid in ["s", "other"] {
        a.attach(sid, 0, |_, _, _| true).unwrap();
    }
    a
}
fn probe(data: &[u8], _: &str) -> Option<&'static str> {
    match data.first()? {
        b'A' => Some("audio"),
        b'V' => Some("video"),
        b'X' => Some("image"),
        _ => None,
    }
}
fn cache(t: &Temp) -> SessionMedia {
    SessionMedia::new(&t.0.join("cache"), probe).unwrap()
}

fn clip(p: Value) -> Result<Value, String> {
    let t = Temp::new();
    let mut a = actor();
    let r = cache(&t)
        .attach(&mut a, "media.attach_bytes", &p, false)
        .map_err(|e| e.reason.to_string())?;
    assert_eq!(a.staged("s"), [json!({"path":r["path"],"mime":r["mime"]})]);
    assert_eq!(r["count"], 1);
    assert_eq!(r["bytes"], 1);
    assert_eq!(
        r["kind"],
        r["mime"].as_str().unwrap().split('/').next().unwrap()
    );
    assert!(Path::new(r["path"].as_str().unwrap()).is_file());
    Ok(r)
}
fn image(p: Value) -> Value {
    let t = Temp::new();
    let mut a = actor();
    let r = cache(&t)
        .attach(&mut a, "image.attach_bytes", &p, false)
        .unwrap();
    assert_eq!(a.staged("s")[0]["mime"], r["mime"]);
    assert_eq!(
        r["bytes"],
        fs::metadata(r["path"].as_str().unwrap()).unwrap().len()
    );
    r
}

mod formats {
    use super::*;
    #[test]
    fn store_mp3() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.MP3"})).unwrap();
        assert_eq!(r["mime"], "audio/mpeg");
        assert!(r["name"].as_str().unwrap().ends_with(".mp3"));
    }
    #[test]
    fn store_wav() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.WAV"})).unwrap();
        assert_eq!(r["mime"], "audio/wav");
        assert!(r["name"].as_str().unwrap().ends_with(".wav"));
    }
    #[test]
    fn store_m4a() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.M4A"})).unwrap();
        assert_eq!(r["mime"], "audio/mp4");
        assert!(r["name"].as_str().unwrap().ends_with(".m4a"));
    }
    #[test]
    fn store_aac() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.AAC"})).unwrap();
        assert_eq!(r["mime"], "audio/aac");
        assert!(r["name"].as_str().unwrap().ends_with(".aac"));
    }
    #[test]
    fn store_ogg() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.OGG"})).unwrap();
        assert_eq!(r["mime"], "audio/ogg");
        assert!(r["name"].as_str().unwrap().ends_with(".ogg"));
    }
    #[test]
    fn store_oga() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.OGA"})).unwrap();
        assert_eq!(r["mime"], "audio/ogg");
        assert!(r["name"].as_str().unwrap().ends_with(".oga"));
    }
    #[test]
    fn store_opus() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.OPUS"})).unwrap();
        assert_eq!(r["mime"], "audio/opus");
        assert!(r["name"].as_str().unwrap().ends_with(".opus"));
    }
    #[test]
    fn store_flac() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.FLAC"})).unwrap();
        assert_eq!(r["mime"], "audio/flac");
        assert!(r["name"].as_str().unwrap().ends_with(".flac"));
    }
    #[test]
    fn store_weba() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.WEBA"})).unwrap();
        assert_eq!(r["mime"], "audio/webm");
        assert!(r["name"].as_str().unwrap().ends_with(".weba"));
    }
    #[test]
    fn store_aiff() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.AIFF"})).unwrap();
        assert_eq!(r["mime"], "audio/aiff");
        assert!(r["name"].as_str().unwrap().ends_with(".aiff"));
    }
    #[test]
    fn store_aif() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.AIF"})).unwrap();
        assert_eq!(r["mime"], "audio/aiff");
        assert!(r["name"].as_str().unwrap().ends_with(".aif"));
    }
    #[test]
    fn store_amr() {
        let r = clip(json!({"session_id":"s","data":"QQ==","filename":"take.AMR"})).unwrap();
        assert_eq!(r["mime"], "audio/amr");
        assert!(r["name"].as_str().unwrap().ends_with(".amr"));
    }
    #[test]
    fn store_mp4() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.MP4"})).unwrap();
        assert_eq!(r["mime"], "video/mp4");
        assert!(r["name"].as_str().unwrap().ends_with(".mp4"));
    }
    #[test]
    fn store_m4v() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.M4V"})).unwrap();
        assert_eq!(r["mime"], "video/mp4");
        assert!(r["name"].as_str().unwrap().ends_with(".m4v"));
    }
    #[test]
    fn store_mov() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.MOV"})).unwrap();
        assert_eq!(r["mime"], "video/quicktime");
        assert!(r["name"].as_str().unwrap().ends_with(".mov"));
    }
    #[test]
    fn store_mkv() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.MKV"})).unwrap();
        assert_eq!(r["mime"], "video/x-matroska");
        assert!(r["name"].as_str().unwrap().ends_with(".mkv"));
    }
    #[test]
    fn store_avi() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.AVI"})).unwrap();
        assert_eq!(r["mime"], "video/x-msvideo");
        assert!(r["name"].as_str().unwrap().ends_with(".avi"));
    }
    #[test]
    fn store_mpeg() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.MPEG"})).unwrap();
        assert_eq!(r["mime"], "video/mpeg");
        assert!(r["name"].as_str().unwrap().ends_with(".mpeg"));
    }
    #[test]
    fn store_mpg() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.MPG"})).unwrap();
        assert_eq!(r["mime"], "video/mpeg");
        assert!(r["name"].as_str().unwrap().ends_with(".mpg"));
    }
    #[test]
    fn store_3gp() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.3GP"})).unwrap();
        assert_eq!(r["mime"], "video/3gpp");
        assert!(r["name"].as_str().unwrap().ends_with(".3gp"));
    }
    #[test]
    fn store_wmv() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.WMV"})).unwrap();
        assert_eq!(r["mime"], "video/x-ms-wmv");
        assert!(r["name"].as_str().unwrap().ends_with(".wmv"));
    }
    #[test]
    fn store_flv() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.FLV"})).unwrap();
        assert_eq!(r["mime"], "video/x-flv");
        assert!(r["name"].as_str().unwrap().ends_with(".flv"));
    }
    #[test]
    fn store_webm() {
        let r = clip(json!({"session_id":"s","data":"Vg==","filename":"take.WEBM"})).unwrap();
        assert_eq!(r["mime"], "video/webm");
        assert!(r["name"].as_str().unwrap().ends_with(".webm"));
    }
}

mod stream_disagreement {
    use super::*;
    #[test]
    fn probe_mp3() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .mp3 "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_wav() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .wav "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_m4a() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .m4a "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_aac() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .aac "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_ogg() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .ogg "}));
        assert_eq!(r.unwrap()["mime"], "video/ogg");
    }
    #[test]
    fn probe_oga() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .oga "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_opus() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .opus "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_flac() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .flac "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_weba() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .weba "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_aiff() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .aiff "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_aif() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .aif "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_amr() {
        let r = clip(json!({"session_id":"s","content_base64":"Vg==","ext":" .amr "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_mp4() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .mp4 "}));
        assert_eq!(r.unwrap()["mime"], "audio/mp4");
    }
    #[test]
    fn probe_m4v() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .m4v "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_mov() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .mov "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_mkv() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .mkv "}));
        assert_eq!(r.unwrap()["mime"], "audio/mkv");
    }
    #[test]
    fn probe_avi() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .avi "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_mpeg() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .mpeg "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_mpg() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .mpg "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_3gp() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .3gp "}));
        assert_eq!(r.unwrap()["mime"], "audio/3gp");
    }
    #[test]
    fn probe_wmv() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .wmv "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_flv() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .flv "}));
        assert_eq!(r.unwrap_err(), "invalid_params");
    }
    #[test]
    fn probe_webm() {
        let r = clip(json!({"session_id":"s","content_base64":"QQ==","ext":" .webm "}));
        assert_eq!(r.unwrap()["mime"], "audio/webm");
    }
}

mod encoding {
    use super::*;
    #[test]
    fn png() {
        let r = image(json!({"session_id":"s","filename":"wrong.exe","data":"iVBORw0KGgo="}));
        assert_eq!(r["mime"], "image/png");
    }
    #[test]
    fn jpg() {
        let r = image(json!({"session_id":"s","filename":"wrong.exe","data":"/9j/"}));
        assert_eq!(r["mime"], "image/jpeg");
    }
    #[test]
    fn gif87() {
        let r = image(json!({"session_id":"s","filename":"wrong.exe","data":"R0lGODdh"}));
        assert_eq!(r["mime"], "image/gif");
    }
    #[test]
    fn gif89() {
        let r = image(json!({"session_id":"s","filename":"wrong.exe","data":"R0lGODlh"}));
        assert_eq!(r["mime"], "image/gif");
    }
    #[test]
    fn webp() {
        let r = image(json!({"session_id":"s","filename":"wrong.exe","data":"UklGRgAAAABXRUJQ"}));
        assert_eq!(r["mime"], "image/webp");
    }
    #[test]
    fn spaces() {
        let r = image(json!({"session_id":"s","filename":"wrong.exe","data":" iVB ORw0K\n Ggo= "}));
        assert_eq!(r["mime"], "image/png");
    }
    #[test]
    fn data_url() {
        let r = image(
            json!({"session_id":"s","filename":"wrong.exe","data":"data:image/jpeg;base64,iVBORw0KGgo="}),
        );
        assert_eq!(r["mime"], "image/png");
    }
    #[test]
    fn line_wrap() {
        let r = image(
            json!({"session_id":"s","filename":"wrong.exe","data":"data:image/gif;base64,R0lG\r\nODlh"}),
        );
        assert_eq!(r["mime"], "image/gif");
    }
}

mod invalid_image {
    use super::*;
    #[test]
    fn missing() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn empty() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":""});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn leading_padding() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"=AAA"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn trailing_bits() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"iVBORw0KGgp="});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn padding_mid() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"R0lG=ODlh"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn too_much_padding() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"R0lGODlh==="});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn one_extra() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"R0lGODlh="});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn invalid_char() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"R0lGODlh!"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn url_safe() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"_9j_"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn missing_pad() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"iVBORw0KGgo"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn short() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"R0lG"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn plain() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"aGVsbG8="});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn not_image() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"data:text/plain;base64,R0lGODlh"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn no_separator() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"data:image/png;base64"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn wrong_encoding() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"data:image/png;hex,R0lGODlh"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn bad_bmp() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"Qk0="});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn unsupported() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"JVBERi0="});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn wrong_profile() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","profile":"else","data":"R0lGODlh"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn number() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":1});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn null_name() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","filename":null,"data":"R0lGODlh"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn array() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":[]});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn extra() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"R0lGODlh","path":"bad"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn forged_owner() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","data":"R0lGODlh","owner":"me"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn bad_first() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"s","content_base64":"!","data":"R0lGODlh"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
    #[test]
    fn not_subscribed() {
        let t = Temp::new();
        let mut a = actor();
        let p = json!({"session_id":"lost","data":"R0lGODlh"});
        assert!(cache(&t)
            .attach(&mut a, "image.attach_bytes", &p, false)
            .is_err());
        assert!(a.staged("s").is_empty());
    }
}

mod clip_inputs {
    use super::*;
    #[test]
    fn unknown() {
        assert!(clip(json!({"session_id":"s","ext":"mp2","data":"QQ=="})).is_err());
    }
    #[test]
    fn path_traversal() {
        assert!(clip(json!({"session_id":"s","ext":"../mp3","data":"QQ=="})).is_err());
    }
    #[test]
    fn multiple() {
        assert!(clip(json!({"session_id":"s","ext":"wav.mp3","data":"QQ=="})).is_err());
    }
    #[test]
    fn filename_only() {
        assert!(clip(json!({"session_id":"s","ext":"","data":"QQ==","filename":"take"})).is_err());
    }
    #[test]
    fn empty_suffix() {
        assert!(clip(json!({"session_id":"s","ext":"","data":"QQ==","filename":"take."})).is_err());
    }
    #[test]
    fn unknown_stream() {
        assert!(clip(json!({"session_id":"s","ext":"mp3","data":"WA=="})).is_err());
    }
    #[test]
    fn no_stream() {
        assert!(clip(json!({"session_id":"s","ext":"mp3","data":"AA=="})).is_err());
    }
    #[test]
    fn trailing_bits() {
        assert!(clip(json!({"session_id":"s","ext":"mp3","data":"QR=="})).is_err());
    }
    #[test]
    fn wrong_padding() {
        assert!(clip(json!({"session_id":"s","ext":"mp3","data":"QQ="})).is_err());
    }
    #[test]
    fn invalid_mime() {
        assert!(clip(json!({"session_id":"s","ext":"mp3","data":"data:audio/aac,QQ=="})).is_err());
    }
    #[test]
    fn empty_stream() {
        assert!(
            clip(json!({"session_id":"s","ext":"mp3","data":"data:audio/aac;base64,"})).is_err()
        );
    }
    #[test]
    fn not_string() {
        assert!(clip(json!({"session_id":"s","ext":"mp3","data":false})).is_err());
    }
    #[test]
    fn parameter() {
        assert!(
            clip(json!({"session_id":"s","ext":"mp3","data":"QQ==","mime":"audio/wav"})).is_err()
        );
    }
}

mod choice {
    use super::*;
    #[test]
    fn first() {
        assert_eq!(
            image(json!({"session_id":"s","content_base64":"R0lGODlh","data":"!"}))["mime"],
            "image/gif"
        );
    }
    #[test]
    fn fallback() {
        assert_eq!(
            image(json!({"session_id":"s","content_base64":"","data":"/9j/"}))["mime"],
            "image/jpeg"
        );
    }
    #[test]
    fn ext_over_name() {
        assert_eq!(
            clip(json!({"session_id":"s","ext":"WAV","filename":"bad.mov","data":"QQ=="})).unwrap()
                ["mime"],
            "audio/wav"
        );
    }
    #[test]
    fn data_url() {
        assert_eq!(clip(json!({"session_id":"s","filename":"a.aac","data":"data:application/octet-stream;base64,QQ=="})).unwrap()["mime"],"audio/aac");
    }
}
