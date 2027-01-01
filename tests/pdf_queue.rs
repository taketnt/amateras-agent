#[path = "transfer/pdf.rs"]
pub mod fixture;
use fixture::*;
use serde_json::json;
use std::fs;

use serde_json::Value;
fn refs(result: &Value) -> Value {
    Value::Array(
        result["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| json!({"path":v["path"],"mime":"image/png"}))
            .collect(),
    )
}
fn verify(result: &Value, first: u32, count: u32) {
    assert_eq!(result["attached"], true);
    assert_eq!(result["pages_attached"], count);
    let pages = result["pages"].as_array().unwrap();
    assert_eq!(pages.len(), count as usize);
    for (offset, item) in pages.iter().enumerate() {
        let number = first + offset as u32;
        assert_eq!(item["page"], number);
        assert_eq!(item["width"], 1);
        assert_eq!(item["height"], 1);
        assert_eq!(item["token_estimate"], 85);
        let path = std::path::Path::new(item["path"].as_str().unwrap());
        assert_eq!(item["name"], path.file_name().unwrap().to_str().unwrap());
        assert_eq!(fs::read(path).unwrap(), page(number));
    }
}
fn requested(first: u32, n: u32) -> Value {
    let mut p = input();
    p["first_page"] = json!(first);
    p["last_page"] = json!(first + n - 1);
    p
}

mod automatic {
    use super::*;
    #[test]
    fn single() {
        let mut s = Session::new();
        s.options().count = Some(1);
        let r = s.attach(requested(1, 1));
        verify(&r, 1, 1);
        assert_eq!(r["count"], 1);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn two() {
        let mut s = Session::new();
        s.options().count = Some(2);
        let r = s.attach(requested(1, 2));
        verify(&r, 1, 2);
        assert_eq!(r["count"], 2);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn offset() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(requested(6, 3));
        verify(&r, 6, 3);
        assert_eq!(r["count"], 3);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn ninth() {
        let mut s = Session::new();
        s.options().count = Some(2);
        let r = s.attach(requested(9, 2));
        verify(&r, 9, 2);
        assert_eq!(r["count"], 2);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn page_ten() {
        let mut s = Session::new();
        s.options().count = Some(1);
        let r = s.attach(requested(10, 1));
        verify(&r, 10, 1);
        assert_eq!(r["count"], 1);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn ten() {
        let mut s = Session::new();
        s.options().count = Some(10);
        let r = s.attach(requested(1, 10));
        verify(&r, 1, 10);
        assert_eq!(r["count"], 10);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn last_ten() {
        let mut s = Session::new();
        s.options().count = Some(10);
        let r = s.attach(requested(16, 10));
        verify(&r, 16, 10);
        assert_eq!(r["count"], 10);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn triple_digit() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(requested(99, 3));
        verify(&r, 99, 3);
        assert_eq!(r["count"], 3);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn middle() {
        let mut s = Session::new();
        s.options().count = Some(7);
        let r = s.attach(requested(42, 7));
        verify(&r, 42, 7);
        assert_eq!(r["count"], 7);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn first_high() {
        let mut s = Session::new();
        s.options().count = Some(1);
        let r = s.attach(requested(10000, 1));
        verify(&r, 10000, 1);
        assert_eq!(r["count"], 1);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn large() {
        let mut s = Session::new();
        s.options().count = Some(2);
        let r = s.attach(requested(1000000, 2));
        verify(&r, 1000000, 2);
        assert_eq!(r["count"], 2);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn long_number() {
        let mut s = Session::new();
        s.options().count = Some(8);
        let r = s.attach(requested(2147483640, 8));
        verify(&r, 2147483640, 8);
        assert_eq!(r["count"], 8);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
}

mod explicit {
    use super::*;
    #[test]
    fn single() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(1);
        s.options().reverse = true;
        let r = s.attach(requested(1, 1));
        verify(&r, 1, 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn two() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(2);
        s.options().reverse = true;
        let r = s.attach(requested(1, 2));
        verify(&r, 1, 2);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn offset() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(3);
        s.options().reverse = true;
        let r = s.attach(requested(6, 3));
        verify(&r, 6, 3);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn ninth() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(2);
        s.options().reverse = true;
        let r = s.attach(requested(9, 2));
        verify(&r, 9, 2);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn page_ten() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(1);
        s.options().reverse = true;
        let r = s.attach(requested(10, 1));
        verify(&r, 10, 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn ten() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(10);
        s.options().reverse = true;
        let r = s.attach(requested(1, 10));
        verify(&r, 1, 10);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn last_ten() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(10);
        s.options().reverse = true;
        let r = s.attach(requested(16, 10));
        verify(&r, 16, 10);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn triple_digit() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(3);
        s.options().reverse = true;
        let r = s.attach(requested(99, 3));
        verify(&r, 99, 3);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn middle() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(7);
        s.options().reverse = true;
        let r = s.attach(requested(42, 7));
        verify(&r, 42, 7);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn first_high() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(1);
        s.options().reverse = true;
        let r = s.attach(requested(10000, 1));
        verify(&r, 10000, 1);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn large() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(2);
        s.options().reverse = true;
        let r = s.attach(requested(1000000, 2));
        verify(&r, 1000000, 2);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn long_number() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(8);
        s.options().reverse = true;
        let r = s.attach(requested(2147483640, 8));
        verify(&r, 2147483640, 8);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn over_ten() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(11);
        s.options().reverse = true;
        let r = s.attach(requested(1, 11));
        verify(&r, 1, 11);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn twenty() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(20);
        s.options().reverse = true;
        let r = s.attach(requested(2, 20));
        verify(&r, 2, 20);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn full() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(25);
        s.options().reverse = true;
        let r = s.attach(requested(1, 25));
        verify(&r, 1, 25);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn last() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(25);
        s.options().reverse = true;
        let r = s.attach(requested(300, 25));
        verify(&r, 300, 25);
        assert_eq!(s.send(), prompt());
    }
}

mod capacity {
    use super::*;
    #[test]
    fn empty() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        s.options().count = Some(1);
        let r = s.attach(input());
        assert_eq!(r["count"], 1);
        expected.extend(refs(&r).as_array().unwrap().iter().cloned());
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn single() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        for _ in 0..1 {
            let img = s.image();
            expected.push(json!({"path":img["path"],"mime":"image/gif"}));
        }
        s.options().count = Some(1);
        let r = s.attach(input());
        assert_eq!(r["count"], 2);
        expected.extend(refs(&r).as_array().unwrap().iter().cloned());
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn one_left() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        for _ in 0..9 {
            let img = s.image();
            expected.push(json!({"path":img["path"],"mime":"image/gif"}));
        }
        s.options().count = Some(1);
        let r = s.attach(input());
        assert_eq!(r["count"], 10);
        expected.extend(refs(&r).as_array().unwrap().iter().cloned());
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn partial() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        for _ in 0..2 {
            let img = s.image();
            expected.push(json!({"path":img["path"],"mime":"image/gif"}));
        }
        s.options().count = Some(4);
        let r = s.attach(input());
        assert_eq!(r["count"], 6);
        expected.extend(refs(&r).as_array().unwrap().iter().cloned());
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn exact() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        for _ in 0..2 {
            let img = s.image();
            expected.push(json!({"path":img["path"],"mime":"image/gif"}));
        }
        s.options().count = Some(8);
        let r = s.attach(input());
        assert_eq!(r["count"], 10);
        expected.extend(refs(&r).as_array().unwrap().iter().cloned());
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn almost() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        for _ in 0..2 {
            let img = s.image();
            expected.push(json!({"path":img["path"],"mime":"image/gif"}));
        }
        s.options().count = Some(9);
        s.error(input(), 4019);
        assert_eq!(s.options().calls.len(), 1);
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn over() {
        let mut s = Session::new();
        let expected = Vec::<Value>::new();
        s.options().count = Some(11);
        s.error(input(), 4019);
        assert_eq!(s.options().calls.len(), 1);
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn full() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        for _ in 0..10 {
            let img = s.image();
            expected.push(json!({"path":img["path"],"mime":"image/gif"}));
        }
        s.options().count = Some(1);
        s.error(input(), 4019);
        assert_eq!(s.options().calls.len(), 0);
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn no_room() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        for _ in 0..9 {
            let img = s.image();
            expected.push(json!({"path":img["path"],"mime":"image/gif"}));
        }
        s.options().count = Some(2);
        s.error(input(), 4019);
        assert_eq!(s.options().calls.len(), 1);
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn large() {
        let mut s = Session::new();
        let expected = Vec::<Value>::new();
        s.options().count = Some(25);
        s.error(input(), 4019);
        assert_eq!(s.options().calls.len(), 1);
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn one_previous() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        for _ in 0..1 {
            let img = s.image();
            expected.push(json!({"path":img["path"],"mime":"image/gif"}));
        }
        s.options().count = Some(10);
        s.error(input(), 4019);
        assert_eq!(s.options().calls.len(), 1);
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn several() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        for _ in 0..5 {
            let img = s.image();
            expected.push(json!({"path":img["path"],"mime":"image/gif"}));
        }
        s.options().count = Some(5);
        let r = s.attach(input());
        assert_eq!(r["count"], 10);
        expected.extend(refs(&r).as_array().unwrap().iter().cloned());
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn extra() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        for _ in 0..5 {
            let img = s.image();
            expected.push(json!({"path":img["path"],"mime":"image/gif"}));
        }
        s.options().count = Some(6);
        s.error(input(), 4019);
        assert_eq!(s.options().calls.len(), 1);
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
    #[test]
    fn max() {
        let mut s = Session::new();
        let mut expected = Vec::new();
        s.options().count = Some(10);
        let r = s.attach(input());
        assert_eq!(r["count"], 10);
        expected.extend(refs(&r).as_array().unwrap().iter().cloned());
        let p = s.send();
        if expected.is_empty() {
            assert!(p.get("attachments").is_none())
        } else {
            assert_eq!(p["attachments"], json!(expected));
        }
    }
}

mod atomic {
    use super::*;
    #[test]
    fn none() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = Some(0);
            o.total = None;
            o.numbers = vec![];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn duplicate() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = None;
            o.total = None;
            o.numbers = vec![1, 1];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn skipped() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = None;
            o.total = None;
            o.numbers = vec![1, 3];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn nonconsecutive() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = None;
            o.total = None;
            o.numbers = vec![1, 2, 4];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn missing_first() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = None;
            o.total = None;
            o.numbers = vec![2, 3];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn zero() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = None;
            o.total = None;
            o.numbers = vec![0];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn outside() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = None;
            o.total = None;
            o.numbers = vec![26];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn large() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = None;
            o.total = None;
            o.numbers = vec![100000];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn over() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = Some(26);
            o.total = None;
            o.numbers = vec![];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn bad_first() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = Some(3);
            o.total = None;
            o.numbers = vec![];
            o.bad = Some(1);
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn bad_middle() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = Some(3);
            o.total = None;
            o.numbers = vec![];
            o.bad = Some(2);
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn bad_last() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = Some(3);
            o.total = None;
            o.numbers = vec![];
            o.bad = Some(3);
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn empty_total() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = Some(1);
            o.total = Some(0);
            o.numbers = vec![];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn total_short() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = Some(2);
            o.total = Some(1);
            o.numbers = vec![];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
    #[test]
    fn total_before_last() {
        let mut s = Session::new();
        let img = s.image();
        {
            let mut o = s.options();
            o.count = Some(4);
            o.total = Some(3);
            o.numbers = vec![];
            o.bad = None;
        }
        s.error(input(), 5028);
        assert_eq!(
            s.send()["attachments"],
            json!([{"path":img["path"],"mime":img["mime"]}])
        );
    }
}

mod visible {
    use super::*;
    #[test]
    fn unknown() {
        let mut s = Session::open(true);
        s.options().count = Some(1);
        s.options().total = None;
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1, 1));
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (1 page(s))]");
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn pair() {
        let mut s = Session::open(true);
        s.options().count = Some(2);
        s.options().total = None;
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1, 2));
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (2 page(s))]");
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn all() {
        let mut s = Session::open(true);
        s.options().count = Some(4);
        s.options().total = Some(4);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1, 4));
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (4 page(s))]");
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn partial() {
        let mut s = Session::open(true);
        s.options().count = Some(3);
        s.options().total = Some(4);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1, 3));
        assert_eq!(r["text"],"[User attached PDF: uploaded.pdf (pages 1-3 of 4 attached as images; read_file the full PDF at /visible/original.pdf)]");
        let o = s.options();
        assert_eq!(o.originals.len(), 1);
        assert_eq!(fs::read(&o.originals[0]).unwrap(), b"%PDF-1.7");
    }
    #[test]
    fn middle() {
        let mut s = Session::open(true);
        s.options().count = Some(3);
        s.options().total = Some(12);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(5, 3));
        assert_eq!(r["text"],"[User attached PDF: uploaded.pdf (pages 5-7 of 12 attached as images; read_file the full PDF at /visible/original.pdf)]");
        let o = s.options();
        assert_eq!(o.originals.len(), 1);
        assert_eq!(fs::read(&o.originals[0]).unwrap(), b"%PDF-1.7");
    }
    #[test]
    fn one_last() {
        let mut s = Session::open(true);
        s.options().count = Some(1);
        s.options().total = Some(9);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(9, 1));
        assert_eq!(r["text"],"[User attached PDF: uploaded.pdf (pages 9-9 of 9 attached as images; read_file the full PDF at /visible/original.pdf)]");
        let o = s.options();
        assert_eq!(o.originals.len(), 1);
        assert_eq!(fs::read(&o.originals[0]).unwrap(), b"%PDF-1.7");
    }
    #[test]
    fn last_five() {
        let mut s = Session::open(true);
        s.options().count = Some(5);
        s.options().total = Some(10);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(6, 5));
        assert_eq!(r["text"],"[User attached PDF: uploaded.pdf (pages 6-10 of 10 attached as images; read_file the full PDF at /visible/original.pdf)]");
        let o = s.options();
        assert_eq!(o.originals.len(), 1);
        assert_eq!(fs::read(&o.originals[0]).unwrap(), b"%PDF-1.7");
    }
    #[test]
    fn large() {
        let mut s = Session::open(true);
        s.options().count = Some(2);
        s.options().total = Some(9999);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1234, 2));
        assert_eq!(r["text"],"[User attached PDF: uploaded.pdf (pages 1234-1235 of 9999 attached as images; read_file the full PDF at /visible/original.pdf)]");
        let o = s.options();
        assert_eq!(o.originals.len(), 1);
        assert_eq!(fs::read(&o.originals[0]).unwrap(), b"%PDF-1.7");
    }
    #[test]
    fn offset_unknown() {
        let mut s = Session::open(true);
        s.options().count = Some(4);
        s.options().total = None;
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(20, 4));
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (4 page(s))]");
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn one_of_many() {
        let mut s = Session::open(true);
        s.options().count = Some(1);
        s.options().total = Some(20);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1, 1));
        assert_eq!(r["text"],"[User attached PDF: uploaded.pdf (pages 1-1 of 20 attached as images; read_file the full PDF at /visible/original.pdf)]");
        let o = s.options();
        assert_eq!(o.originals.len(), 1);
        assert_eq!(fs::read(&o.originals[0]).unwrap(), b"%PDF-1.7");
    }
}

mod no_retention {
    use super::*;
    #[test]
    fn unknown() {
        let mut s = Session::open(false);
        s.options().count = Some(1);
        s.options().total = None;
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1, 1));
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (1 page(s))]");
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn pair() {
        let mut s = Session::open(false);
        s.options().count = Some(2);
        s.options().total = None;
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1, 2));
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (2 page(s))]");
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn all() {
        let mut s = Session::open(false);
        s.options().count = Some(4);
        s.options().total = Some(4);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1, 4));
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (4 page(s))]");
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn partial() {
        let mut s = Session::open(false);
        s.options().count = Some(3);
        s.options().total = Some(4);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1, 3));
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-3 of 4 attached as images)]"
        );
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn middle() {
        let mut s = Session::open(false);
        s.options().count = Some(3);
        s.options().total = Some(12);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(5, 3));
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 5-7 of 12 attached as images)]"
        );
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn one_last() {
        let mut s = Session::open(false);
        s.options().count = Some(1);
        s.options().total = Some(9);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(9, 1));
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 9-9 of 9 attached as images)]"
        );
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn last_five() {
        let mut s = Session::open(false);
        s.options().count = Some(5);
        s.options().total = Some(10);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(6, 5));
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 6-10 of 10 attached as images)]"
        );
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn large() {
        let mut s = Session::open(false);
        s.options().count = Some(2);
        s.options().total = Some(9999);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1234, 2));
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1234-1235 of 9999 attached as images)]"
        );
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn offset_unknown() {
        let mut s = Session::open(false);
        s.options().count = Some(4);
        s.options().total = None;
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(20, 4));
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (4 page(s))]");
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn one_of_many() {
        let mut s = Session::open(false);
        s.options().count = Some(1);
        s.options().total = Some(20);
        s.options().visible = Some("/visible/original.pdf".into());
        let r = s.attach(requested(1, 1));
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-1 of 20 attached as images)]"
        );
        assert!(s.options().originals.is_empty());
    }
}

mod hidden_paths {
    use super::*;
    #[test]
    fn absent() {
        let mut s = Session::new();
        s.options().total = Some(12);
        s.options().visible = None;
        let r = s.attach(input());
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-1 of 12 attached as images)]"
        );
        assert_eq!(s.options().originals.len(), 1);
    }
    #[test]
    fn empty() {
        let mut s = Session::new();
        s.options().total = Some(12);
        s.options().visible = Some("".into());
        let r = s.attach(input());
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-1 of 12 attached as images)]"
        );
        assert_eq!(s.options().originals.len(), 1);
    }
    #[test]
    fn spaces() {
        let mut s = Session::new();
        s.options().total = Some(12);
        s.options().visible = Some("   ".into());
        let r = s.attach(input());
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-1 of 12 attached as images)]"
        );
        assert_eq!(s.options().originals.len(), 1);
    }
    #[test]
    fn newline() {
        let mut s = Session::new();
        s.options().total = Some(12);
        s.options().visible = Some("path\nanother".into());
        let r = s.attach(input());
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-1 of 12 attached as images)]"
        );
        assert_eq!(s.options().originals.len(), 1);
    }
    #[test]
    fn carriage() {
        let mut s = Session::new();
        s.options().total = Some(12);
        s.options().visible = Some("path\rreturn".into());
        let r = s.attach(input());
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-1 of 12 attached as images)]"
        );
        assert_eq!(s.options().originals.len(), 1);
    }
    #[test]
    fn tab() {
        let mut s = Session::new();
        s.options().total = Some(12);
        s.options().visible = Some("a\tb".into());
        let r = s.attach(input());
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-1 of 12 attached as images)]"
        );
        assert_eq!(s.options().originals.len(), 1);
    }
    #[test]
    fn control() {
        let mut s = Session::new();
        s.options().total = Some(12);
        s.options().visible = Some("secret\x1b".into());
        let r = s.attach(input());
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-1 of 12 attached as images)]"
        );
        assert_eq!(s.options().originals.len(), 1);
    }
    #[test]
    fn zero() {
        let mut s = Session::new();
        s.options().total = Some(12);
        s.options().visible = Some("ab\x00cd".into());
        let r = s.attach(input());
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-1 of 12 attached as images)]"
        );
        assert_eq!(s.options().originals.len(), 1);
    }
}

mod metadata {
    use super::*;
    #[test]
    fn absent() {
        let mut s = Session::new();
        let r = s.attach(input());
        assert_eq!(r["text"], "[User attached PDF: uploaded.pdf (1 page(s))]");
        let o = s.options();
        let range = o.calls[0].1;
        assert_eq!(range.first(), 1);
        assert_eq!(range.last(), 25);
    }
    #[test]
    fn explicit_start() {
        let mut s = Session::new();
        let mut p = input();
        p["first_page"] = json!(42);
        s.attach(p);
        assert_eq!(s.options().calls[0].1.last(), 66);
    }
    #[test]
    fn explicit_last() {
        let mut s = Session::new();
        let mut p = input();
        p["last_page"] = json!(7);
        s.attach(p);
        assert_eq!(s.options().calls[0].1.last(), 7);
    }
    #[test]
    fn cache_failure() {
        let mut s = Session::new();
        s.options().total = Some(4);
        fs::remove_dir(s.root().join("originals")).unwrap();
        let r = s.attach(input());
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-1 of 4 attached as images)]"
        );
        assert!(s.options().originals.is_empty());
    }
    #[test]
    fn same_source() {
        let mut s = Session::new();
        s.options().total = Some(10);
        s.attach(requested(1, 1));
        s.attach(requested(2, 1));
        let o = s.options();
        assert_eq!(o.originals[0], o.originals[1]);
    }
    #[test]
    fn distinct() {
        let mut s = Session::new();
        s.options().total = Some(5);
        s.attach(input());
        let p = s.pick("new.pdf");
        s.attach(p);
        let o = s.options();
        assert_ne!(o.originals[0], o.originals[1]);
    }
    #[test]
    fn hidden_original() {
        let mut s = Session::new();
        s.options().total = Some(4);
        let r = s.attach(input());
        assert!(!r["text"]
            .as_str()
            .unwrap()
            .contains(s.root().to_str().unwrap()));
    }
    #[test]
    fn manual() {
        let mut s = Session::new();
        s.options().total = Some(30);
        s.options().count = Some(25);
        s.explicit();
        let r = s.attach(input());
        assert_eq!(
            r["text"],
            "[User attached PDF: uploaded.pdf (pages 1-25 of 30 attached as images)]"
        );
    }
}

mod submission {
    use super::*;
    #[test]
    fn retry() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        let a = s.send();
        assert_eq!(a["attachments"], files);
        s.image();
        assert_eq!(s.send(), a);
    }
    #[test]
    fn new_id() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        assert_eq!(s.send()["attachments"], files);
        let mut p = prompt();
        p["submission_id"] = json!("next");
        s.call("prompt.submit", p.clone());
        assert_eq!(s.h.calls[1], p);
    }
    #[test]
    fn busy() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        s.h.busy = true;
        assert!(s.rpc("prompt.submit", prompt()).get("error").is_some());
        s.h.busy = false;
        assert_eq!(s.send()["attachments"], files);
    }
    #[test]
    fn voice() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        s.h.reply = Some(json!({"voice_stopped":true}));
        s.send();
        s.h.reply = None;
        assert_eq!(s.send()["attachments"], files);
    }
    #[test]
    fn detach_middle() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        let removed = s.call(
            "image.detach",
            json!({"session_id":"s","path":files[1]["path"]}),
        );
        assert_eq!(removed, json!({"count":2,"detached":true}));
        assert_eq!(s.send()["attachments"], json!([files[0], files[2]]));
    }
    #[test]
    fn detach_first() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        s.call(
            "image.detach",
            json!({"session_id":"s","path":files[0]["path"]}),
        );
        assert_eq!(s.send()["attachments"], json!([files[1], files[2]]));
    }
    #[test]
    fn detach_last() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        s.call(
            "image.detach",
            json!({"session_id":"s","path":files[2]["path"]}),
        );
        assert_eq!(s.send()["attachments"], json!([files[0], files[1]]));
    }
    #[test]
    fn detach_all() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        for f in files.as_array().unwrap() {
            s.call("image.detach", json!({"session_id":"s","path":f["path"]}));
        }
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn selected() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        let mut p = prompt();
        p["attachments"] = json!([files[2], files[0]]);
        s.call("prompt.submit", p.clone());
        assert_eq!(s.h.calls[0], p);
    }
    #[test]
    fn remove_after_select() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        let mut p = prompt();
        p["attachments"] = json!([files[1]]);
        s.call("prompt.submit", p);
        let mut next = prompt();
        next["submission_id"] = json!("next");
        s.call("prompt.submit", next.clone());
        assert_eq!(s.h.calls[1], next);
    }
    #[test]
    fn failure_keeps_queue() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        let mut p = prompt();
        p["attachments"] = json!([{"path":files[0]["path"],"mime":"image/jpeg"}]);
        assert!(s.rpc("prompt.submit", p).get("error").is_some());
        assert_eq!(s.send()["attachments"], files);
    }
    #[test]
    fn integrity() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        fs::write(files[1]["path"].as_str().unwrap(), page(9)).unwrap();
        assert!(s.rpc("prompt.submit", prompt()).get("error").is_some());
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn missing() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        fs::remove_file(files[1]["path"].as_str().unwrap()).unwrap();
        assert!(s.rpc("prompt.submit", prompt()).get("error").is_some());
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn link() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        fs::hard_link(files[1]["path"].as_str().unwrap(), s.root().join("extra")).unwrap();
        assert!(s.rpc("prompt.submit", prompt()).get("error").is_some());
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn sibling() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        s.other();
        let mut p = prompt();
        p["session_id"] = json!("other");
        p["attachments"] = files.clone();
        assert!(s.rpc("prompt.submit", p).get("error").is_some());
        assert_eq!(s.send()["attachments"], files);
    }
    #[test]
    fn isolation() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        s.other();
        let mut p = input();
        p["session_id"] = json!("other");
        let r = s.attach(p);
        assert_ne!(refs(&r), files);
        assert_eq!(s.send()["attachments"], files);
    }
    #[test]
    fn duplicate() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        let again = s.attach(input());
        assert_eq!(refs(&again), files);
        assert_eq!(again["count"], 6);
        assert_eq!(s.send()["attachments"].as_array().unwrap().len(), 6);
    }
    #[test]
    fn suppressed() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        s.explicit();
        assert_eq!(files.as_array().unwrap().len(), 3);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn file_conflict() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        fs::write(files[2]["path"].as_str().unwrap(), b"conflict").unwrap();
        s.error(input(), 5000);
        fs::write(files[2]["path"].as_str().unwrap(), page(3)).unwrap();
        assert_eq!(s.send()["attachments"], files);
    }
    #[test]
    fn appended_clip() {
        let mut s = Session::new();
        s.options().count = Some(3);
        let r = s.attach(input());
        let files = refs(&r);
        let clip = s.call(
            "media.attach_bytes",
            json!({"session_id":"s","ext":"wav","data":"QQ=="}),
        );
        let sent = s.send();
        assert_eq!(sent["attachments"][0], files[0]);
        assert_eq!(sent["attachments"][3]["path"], clip["path"]);
    }
}

mod delivery {
    use super::*;
    #[test]
    fn clip_first() {
        let mut s = Session::new();
        let clip = s.call(
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"Vg=="}),
        );
        let r = s.attach(input());
        assert_eq!(r["count"], 1);
        let sent = s.send();
        assert_eq!(sent["attachments"][0]["path"], clip["path"]);
        assert_eq!(sent["attachments"][1], refs(&r)[0]);
    }
    #[test]
    fn mixed_limit() {
        let mut s = Session::new();
        s.call(
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"Vg=="}),
        );
        s.options().count = Some(10);
        s.error(input(), 4019);
        assert_eq!(s.send()["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn identical() {
        let mut s = Session::new();
        s.options().same = true;
        s.options().count = Some(2);
        let r = s.attach(input());
        assert_eq!(r["pages"][0]["path"], r["pages"][1]["path"]);
        assert_eq!(r["pages"][1]["page"], 2);
        assert_eq!(s.send()["attachments"], refs(&r));
    }
    #[test]
    fn capabilities() {
        let mut s = Session::new();
        s.call(
            "client.capabilities",
            json!({"client":{"kind":"webapp","name":"test"}}),
        );
        s.options().count = Some(25);
        let r = s.attach(input());
        assert_eq!(r["count"], 25);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn mobile() {
        let mut s = Session::new();
        s.call(
            "client.capabilities",
            json!({"client":{"kind":"mobile","name":"test"}}),
        );
        s.options().count = Some(25);
        s.error(input(), 4019);
        assert_eq!(s.send(), prompt());
    }
    #[test]
    fn manual_subset() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(25);
        let f = refs(&s.attach(input()));
        let mut p = prompt();
        p["attachments"] = json!([f[24], f[12], f[0]]);
        s.call("prompt.submit", p.clone());
        assert_eq!(s.h.calls[0], p);
    }
    #[test]
    fn manual_too_many() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(11);
        let mut p = prompt();
        p["attachments"] = refs(&s.attach(input()));
        assert!(s.rpc("prompt.submit", p).get("error").is_some());
        assert!(s.h.calls.is_empty());
    }
    #[test]
    fn page_count() {
        let mut s = Session::new();
        s.options().count = Some(3);
        s.attach(input());
        let second = s.attach(requested(5, 3));
        assert_eq!(second["count"], 6);
        assert_eq!(second["pages_attached"], 3);
    }
    #[test]
    fn manual_storage() {
        let mut s = Session::new();
        s.explicit();
        s.options().count = Some(25);
        let r = s.attach(input());
        let mut p = prompt();
        p["attachments"] = json!(&refs(&r).as_array().unwrap()[..10]);
        s.call("prompt.submit", p.clone());
        assert_eq!(s.h.calls[0], p);
    }
}

mod legacy {
    use super::*;
    use amateras_agent::{
        gateway::session_controls::{AuthorityConnection, ControlResult},
        tui_gateway::method_ctx::Handler,
    };
    struct Fallback {
        owner: Owner,
        enabled: bool,
        calls: usize,
        invalid: bool,
    }
    impl Handler for Fallback {
        fn owns(&self, a: &AuthorityConnection, sid: &str) -> bool {
            self.owner.owns(a, sid)
        }
        fn accepts(&self, _: &AuthorityConnection, m: &str) -> bool {
            self.enabled && m == "pdf.attach"
        }
        fn call(&mut self, a: &AuthorityConnection, m: &str, p: &Value) -> ControlResult {
            if m != "pdf.attach" {
                return self.owner.call(a, m, p);
            }
            self.calls += 1;
            if self.invalid {
                return Ok(json!({}));
            }
            Ok(
                json!({"attached":true,"filename":"a.pdf","pages_attached":1,"pages":[{"page":1,"path":"page.png"}],"count":1,"text":"attached"}),
            )
        }
    }
    fn dispatch(enabled: bool, subscribe: bool, invalid: bool, draining: bool) -> (Value, usize) {
        let mut h = Fallback {
            owner: Owner::default(),
            enabled,
            calls: 0,
            invalid,
        };
        let mut t = transport("profile");
        if subscribe {
            let reply=t.dispatch(&mut h,&json!({"id":1,"jsonrpc":"2.0","method":"session.resume","params":{"session_id":"s"}}));
            assert!(reply.get("result").is_some());
        }
        t.draining(draining);
        let r = t.dispatch(
            &mut h,
            &json!({"id":2,"jsonrpc":"2.0","method":"pdf.attach","params":input()}),
        );
        (r, h.calls)
    }
    #[test]
    fn allowed() {
        let (r, n) = dispatch(true, true, false, false);
        assert_eq!(n, 1);
        assert_eq!(r["result"]["attached"], true);
    }
    #[test]
    fn denied() {
        let (r, n) = dispatch(false, true, false, false);
        assert_eq!(n, 0);
        assert_eq!(r["error"]["code"], 5028);
    }
    #[test]
    fn invalid_result() {
        let (r, n) = dispatch(true, true, true, false);
        assert_eq!(n, 1);
        assert_eq!(r["error"]["code"], -32603);
    }
    #[test]
    fn no_subscription() {
        let (r, n) = dispatch(true, false, false, false);
        assert_eq!(n, 0);
        assert_eq!(r["error"]["code"], 4001);
    }
    #[test]
    fn no_permission() {
        let (r, n) = dispatch(true, true, false, true);
        assert_eq!(n, 0);
        assert_eq!(r["error"]["code"], 4001);
    }
}
