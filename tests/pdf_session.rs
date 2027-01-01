#[path = "transfer/pdf.rs"]
pub mod fixture;
use amateras_agent::tui_gateway::methods_prompt::*;
use fixture::*;
use serde_json::json;
use std::fs;

mod payloads {
    use super::*;
    #[test]
    fn content() {
        let mut s = Session::new();
        let r = s.attach(json!({"session_id":"s","content_base64":"JVBERi0xLjc="}));
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
    #[test]
    fn data() {
        let mut s = Session::new();
        let r = s.attach(json!({"session_id":"s","data":"JVBERi0xLjc="}));
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
    #[test]
    fn fallback() {
        let mut s = Session::new();
        let r = s.attach(json!({"session_id":"s","data":"JVBERi0xLjc=","content_base64":""}));
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
    #[test]
    fn null() {
        let mut s = Session::new();
        let r = s.attach(json!({"session_id":"s","data":"JVBERi0xLjc=","content_base64":null}));
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
    #[test]
    fn primary() {
        let mut s = Session::new();
        let r = s.attach(json!({"session_id":"s","content_base64":"JVBERi0xLjc=","data":"bad"}));
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
    #[test]
    fn path() {
        let mut s = Session::new();
        let r =
            s.attach(json!({"session_id":"s","content_base64":"JVBERi0xLjc=","path":"missing"}));
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
    #[test]
    fn url() {
        let mut s = Session::new();
        let r =
            s.attach(json!({"session_id":"s","data":"data:application/pdf;base64,JVBERi0xLjc="}));
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
    #[test]
    fn wrapped() {
        let mut s = Session::new();
        let r = s.attach(json!({"session_id":"s","data":"JVBE\nRi0xLjc="}));
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
    #[test]
    fn same_profile() {
        let mut s = Session::new();
        let r =
            s.attach(json!({"session_id":"s","profile":"work","content_base64":"JVBERi0xLjc="}));
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
    #[test]
    fn spaces() {
        let mut s = Session::new();
        let r = s.attach(json!({"session_id":"s","content_base64":"  JVBERi0xLjc=  "}));
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
}

mod display_names {
    use super::*;
    #[test]
    fn default() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!(null);
        let r = s.attach(p);
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (1 page(s))]");
    }
    #[test]
    fn empty() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("");
        let r = s.attach(p);
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (1 page(s))]");
    }
    #[test]
    fn whitespace() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("   ");
        let r = s.attach(p);
        assert_eq!(r["filename"], "uploaded.pdf");
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (1 page(s))]");
    }
    #[test]
    fn unix() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("/a/b/test.pdf");
        let r = s.attach(p);
        assert_eq!(r["filename"], "test.pdf");
        assert_eq!(r["text"], "[User attached PDF: test.pdf (1 page(s))]");
    }
    #[test]
    fn windows() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("C:\\Documents\\Report.PDF");
        let r = s.attach(p);
        assert_eq!(r["filename"], "Report.PDF");
        assert_eq!(r["text"], "[User attached PDF: Report.PDF (1 page(s))]");
    }
    #[test]
    fn multi() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("a/b\\c.pdf");
        let r = s.attach(p);
        assert_eq!(r["filename"], "c.pdf");
        assert_eq!(r["text"], "[User attached PDF: c.pdf (1 page(s))]");
    }
    #[test]
    fn unicode() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("仕様書 (最終版).pdf");
        let r = s.attach(p);
        assert_eq!(r["filename"], "仕様書 (最終版).pdf");
        assert_eq!(
            r["text"],
            "[User attached PDF: 仕様書 (最終版).pdf (1 page(s))]"
        );
    }
    #[test]
    fn control() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("A\n\rB.pdf");
        let r = s.attach(p);
        assert_eq!(r["filename"], "A_B.pdf");
        assert_eq!(r["text"], "[User attached PDF: A_B.pdf (1 page(s))]");
    }
    #[test]
    fn tabs() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("a\tb.pdf");
        let r = s.attach(p);
        assert_eq!(r["filename"], "a_b.pdf");
        assert_eq!(r["text"], "[User attached PDF: a_b.pdf (1 page(s))]");
    }
    #[test]
    fn dot() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("..");
        let r = s.attach(p);
        assert_eq!(r["filename"], "attachment");
        assert_eq!(r["text"], "[User attached PDF: attachment (1 page(s))]");
    }
    #[test]
    fn path() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("../hidden.pdf");
        let r = s.attach(p);
        assert_eq!(r["filename"], "hidden.pdf");
        assert_eq!(r["text"], "[User attached PDF: hidden.pdf (1 page(s))]");
    }
    #[test]
    fn other() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("review.bin");
        let r = s.attach(p);
        assert_eq!(r["filename"], "review.bin");
        assert_eq!(r["text"], "[User attached PDF: review.bin (1 page(s))]");
    }
    #[test]
    fn trim() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("  data.pdf  ");
        let r = s.attach(p);
        assert_eq!(r["filename"], "data.pdf");
        assert_eq!(r["text"], "[User attached PDF: data.pdf (1 page(s))]");
    }
    #[test]
    fn spaces() {
        let mut s = Session::new();
        let mut p = input();
        p["filename"] = json!("a b c.pdf");
        let r = s.attach(p);
        assert_eq!(r["filename"], "a b c.pdf");
        assert_eq!(r["text"], "[User attached PDF: a b c.pdf (1 page(s))]");
    }
}

mod invalid {
    use super::*;
    #[test]
    fn missing() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s"}), 4015);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn nulls() {
        let mut s = Session::new();
        s.error(
            json!({"session_id":"s","content_base64":null,"path":null,"data":null}),
            4015,
        );
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn empty() {
        let mut s = Session::new();
        s.error(
            json!({"session_id":"s","content_base64":"","path":""}),
            4015,
        );
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn spaces() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","path":"  "}), 4015);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn unpicked() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","path":"unregistered.pdf"}), 4016);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn uri() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","path":"file:///doc.pdf"}), 4016);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn remote() {
        let mut s = Session::new();
        s.error(
            json!({"session_id":"s","path":"https://example.invalid/doc.pdf"}),
            4016,
        );
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn bad_magic() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","data":"R0lGODlh"}), 4017);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn base64() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","content_base64":"!!!"}), 4017);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn precedence() {
        let mut s = Session::new();
        s.error(
            json!({"session_id":"s","content_base64":"x","data":"JVBERi0xLjc="}),
            4017,
        );
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn type_url() {
        let mut s = Session::new();
        s.error(
            json!({"session_id":"s","data":"data:image/png;base64,JVBERi0xLjc="}),
            4017,
        );
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn bad_first() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","first_page":-1}), 4015);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn bad_last() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","last_page":0}), 4015);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reversed() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","first_page":3,"last_page":2}), 4015);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn over() {
        let mut s = Session::new();
        s.error(
            json!({"session_id":"s","first_page":8,"last_page":33}),
            4019,
        );
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn profile() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","profile":"else"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn foreign() {
        let mut s = Session::new();
        s.error(json!({"session_id":"missing"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn unsubscribed() {
        let mut s = Session::new();
        s.error(json!({"session_id":"other"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn empty_session() {
        let mut s = Session::new();
        s.error(json!({"session_id":""}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_source() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","source":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_mime() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","mime":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_cwd() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","cwd":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_pdfinfo() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","pdfinfo":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_pdftoppm() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","pdftoppm":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_args() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","args":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_timeout() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","timeout":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_dpi() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","dpi":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_executable() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","executable":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_pages() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","pages":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_page() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","page":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_storage() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","storage":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_url() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","url":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_command() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","command":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_root() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","root":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_task_id() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","task_id":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_owner() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","owner":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_attachments() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","attachments":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_output() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","output":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn reject_format() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","format":"x"}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn path_array() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","path":[]}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn path_object() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","path":{}}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn path_bool() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","path":true}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn filename_array() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","filename":[]}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn filename_object() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","filename":{}}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn filename_bool() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","filename":true}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn content_base64_array() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","content_base64":[]}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn content_base64_object() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","content_base64":{}}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn content_base64_bool() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","content_base64":true}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn data_array() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","data":[]}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn data_object() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","data":{}}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn data_bool() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","data":true}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn profile_array() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","profile":[]}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn profile_object() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","profile":{}}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn profile_bool() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","profile":true}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn session_id_array() {
        let mut s = Session::new();
        s.error(json!({"session_id":[]}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn session_id_object() {
        let mut s = Session::new();
        s.error(json!({"session_id":{}}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn session_id_bool() {
        let mut s = Session::new();
        s.error(json!({"session_id":true}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn first_page_array() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","first_page":[]}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn first_page_object() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","first_page":{}}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn first_page_bool() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","first_page":true}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn last_page_array() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","last_page":[]}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn last_page_object() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","last_page":{}}), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn last_page_bool() {
        let mut s = Session::new();
        s.error(json!({"session_id":"s","last_page":true}), 4001);
        assert!(s.options().calls.is_empty());
    }
}

mod permissions {
    use super::*;
    #[test]
    fn revoked() {
        let mut s = Session::new();
        s.h.revoked = true;
        s.error(input(), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn closed() {
        let mut s = Session::new();
        s.t.close();
        s.error(input(), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn draining() {
        let mut s = Session::new();
        s.t.draining(true);
        s.error(input(), 4001);
        assert!(s.options().calls.is_empty());
    }
    #[test]
    fn recovered() {
        let mut s = Session::new();
        s.t.draining(true);
        s.error(input(), 4001);
        s.t.draining(false);
        s.attach(input());
        assert_eq!(s.options().calls.len(), 1);
    }
    #[test]
    fn detached() {
        let mut s = Session::new();
        s.call(
            "session.detach",
            json!({"session_id":"s","subscription_id":"sub"}),
        );
        assert_eq!(
            s.t.select_pdf("s", &s.file("x.pdf")),
            Err(PdfError::Permission)
        );
    }
    #[test]
    fn wrong_detach() {
        let mut s = Session::new();
        s.call(
            "session.detach",
            json!({"session_id":"s","subscription_id":"wrong"}),
        );
        s.attach(input());
        assert_eq!(s.options().calls.len(), 1);
    }
    #[test]
    fn reconnect() {
        let mut s = Session::new();
        s.t.reconnect(grant("profile")).unwrap();
        s.call("session.resume", json!({"session_id":"s"}));
        s.t.enable_media("s", &s.root().join("cache"), probe)
            .unwrap();
        s.error(input(), 5028);
    }
    #[test]
    fn unknown() {
        let mut s = Session::new();
        assert!(s
            .t
            .enable_pdf(
                "other",
                PdfAttachments::new(Renderer::default(), None).unwrap()
            )
            .is_err());
    }
    #[test]
    fn no_media() {
        let mut s = Session::new();
        s.call("session.resume", json!({"session_id":"other"}));
        assert!(s
            .t
            .enable_pdf(
                "other",
                PdfAttachments::new(Renderer::default(), None).unwrap()
            )
            .is_err());
    }
    #[test]
    fn duplicate() {
        let mut s = Session::new();
        assert!(s
            .t
            .enable_pdf("s", PdfAttachments::new(Renderer::default(), None).unwrap())
            .is_err());
        s.attach(input());
        assert_eq!(s.options().calls.len(), 1);
    }
    #[test]
    fn absent() {
        let mut s = Session::new();
        s.call("session.resume", json!({"session_id":"other"}));
        s.t.enable_media("other", &s.root().join("cache"), probe)
            .unwrap();
        s.error(json!({"session_id":"other","data":"JVBERi0="}), 5028);
    }
}

mod picked {
    use super::*;
    #[test]
    fn mutated() {
        let mut s = Session::new();
        let mut p = s.pick("report.PDF");
        let path = std::path::PathBuf::from(p["path"].as_str().unwrap());
        fs::write(path, b"%PDF-2.0").unwrap();
        p["filename"] = json!("fake");
        let r = s.attach(p);
        assert_eq!(r["filename"], "report.PDF");
        assert_eq!(s.options().calls[0].0, b"%PDF-1.6");
    }
    #[test]
    fn deleted() {
        let mut s = Session::new();
        let mut p = s.pick("report.PDF");
        let path = std::path::PathBuf::from(p["path"].as_str().unwrap());
        fs::remove_file(path).unwrap();
        p["data"] = json!(null);
        s.attach(p);
        assert_eq!(s.options().calls[0].0, b"%PDF-1.6");
    }
    #[test]
    fn trimmed() {
        let mut s = Session::new();
        let mut p = s.pick("report.PDF");
        let path = std::path::PathBuf::from(p["path"].as_str().unwrap());
        p["path"] = json!(format!("  {}  ", path.display()));
        s.attach(p);
        assert_eq!(s.options().calls.len(), 1);
    }
    #[test]
    fn content() {
        let mut s = Session::new();
        let mut p = s.pick("report.PDF");
        let path = std::path::PathBuf::from(p["path"].as_str().unwrap());
        p["data"] = json!("JVBERi0xLjc=");
        fs::remove_file(path).unwrap();
        s.attach(p);
        assert_eq!(s.options().calls[0].0, b"%PDF-1.7");
    }
    #[test]
    fn invalid_data() {
        let mut s = Session::new();
        let mut p = s.pick("report.PDF");
        let path = std::path::PathBuf::from(p["path"].as_str().unwrap());
        assert!(path.exists());
        p["data"] = json!("!");
        s.error(p, 4017);
    }
    #[test]
    fn forgotten() {
        let mut s = Session::new();
        let mut p = s.pick("report.PDF");
        let path = std::path::PathBuf::from(p["path"].as_str().unwrap());
        p["data"] = json!("");
        assert!(s.t.forget_pdf("s", &path));
        assert!(!s.t.forget_pdf("s", &path));
        s.error(p, 4016);
    }
    #[test]
    fn sibling() {
        let mut s = Session::new();
        let mut p = s.pick("report.PDF");
        let path = std::path::PathBuf::from(p["path"].as_str().unwrap());
        s.other();
        p["session_id"] = json!("other");
        s.error(p, 4016);
        assert!(!s.t.forget_pdf("other", &path));
    }
    #[test]
    fn new_selection() {
        let mut s = Session::new();
        let mut p = s.pick("report.PDF");
        let path = std::path::PathBuf::from(p["path"].as_str().unwrap());
        fs::write(&path, b"%PDF-2.0").unwrap();
        s.t.select_pdf("s", &path).unwrap();
        p["first_page"] = json!(3);
        s.attach(p);
        assert_eq!(s.options().calls[0].0, b"%PDF-2.0");
    }
    #[test]
    fn failed_selection() {
        let mut s = Session::new();
        let mut p = s.pick("report.PDF");
        let path = std::path::PathBuf::from(p["path"].as_str().unwrap());
        fs::write(&path, b"invalid").unwrap();
        assert!(s.t.select_pdf("s", &path).is_err());
        p["first_page"] = json!(2);
        s.attach(p);
        assert_eq!(s.options().calls[0].0, b"%PDF-1.6");
    }
}

mod renderer_failures {
    use super::*;
    #[test]
    fn permission() {
        let mut s = Session::new();
        s.options().error = Some(PdfError::Permission);
        s.error(input(), PdfError::Permission.code());
        assert_eq!(s.options().calls.len(), 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn parameters() {
        let mut s = Session::new();
        s.options().error = Some(PdfError::Parameters);
        s.error(input(), PdfError::Parameters.code());
        assert_eq!(s.options().calls.len(), 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn source() {
        let mut s = Session::new();
        s.options().error = Some(PdfError::Source);
        s.error(input(), PdfError::Source.code());
        assert_eq!(s.options().calls.len(), 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn payload() {
        let mut s = Session::new();
        s.options().error = Some(PdfError::Payload);
        s.error(input(), PdfError::Payload.code());
        assert_eq!(s.options().calls.len(), 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn toolarge() {
        let mut s = Session::new();
        s.options().error = Some(PdfError::TooLarge);
        s.error(input(), PdfError::TooLarge.code());
        assert_eq!(s.options().calls.len(), 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn toomany() {
        let mut s = Session::new();
        s.options().error = Some(PdfError::TooMany);
        s.error(input(), PdfError::TooMany.code());
        assert_eq!(s.options().calls.len(), 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn unavailable() {
        let mut s = Session::new();
        s.options().error = Some(PdfError::Unavailable);
        s.error(input(), PdfError::Unavailable.code());
        assert_eq!(s.options().calls.len(), 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn timeout() {
        let mut s = Session::new();
        s.options().error = Some(PdfError::Timeout);
        s.error(input(), PdfError::Timeout.code());
        assert_eq!(s.options().calls.len(), 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn render() {
        let mut s = Session::new();
        s.options().error = Some(PdfError::Render);
        s.error(input(), PdfError::Render.code());
        assert_eq!(s.options().calls.len(), 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn storage() {
        let mut s = Session::new();
        s.options().error = Some(PdfError::Storage);
        s.error(input(), PdfError::Storage.code());
        assert_eq!(s.options().calls.len(), 1);
        assert_eq!(s.send(), prompt());
    }
}
