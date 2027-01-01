#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::hermes_cli::web_routers::transfer::*;
use serde_json::json;
use std::{fs, path::Path};
use temp::Temp;
fn start(store: &Backups) -> String {
    store.append("", 0, b"abc").unwrap()["upload_id"]
        .as_str()
        .unwrap()
        .into()
}
fn put(t: &Temp, name: &str, bytes: &[u8]) {
    fs::write(t.0.join(name), bytes).unwrap()
}

mod bounds {
    use super::*;
    #[test]
    fn zero() {
        assert_eq!(checked_end(0, 0, 0), Ok(0))
    }
    #[test]
    fn first() {
        assert_eq!(checked_end(0, 0, 8388608), Ok(8388608))
    }
    #[test]
    fn long() {
        assert_eq!(checked_end(0, 0, 8388609), Err(413))
    }
    #[test]
    fn replay() {
        assert_eq!(checked_end(4, 0, 2), Ok(4))
    }
    #[test]
    fn overlap() {
        assert_eq!(checked_end(4, 2, 3), Ok(5))
    }
    #[test]
    fn gap() {
        assert_eq!(checked_end(4, 5, 0), Err(409))
    }
    #[test]
    fn max() {
        assert_eq!(checked_end(34359738368, 34359738368, 0), Ok(34359738368))
    }
    #[test]
    fn last() {
        assert_eq!(checked_end(34359738367, 34359738367, 1), Ok(34359738368))
    }
    #[test]
    fn beyond() {
        assert_eq!(checked_end(34359738368, 34359738368, 1), Err(413))
    }
    #[test]
    fn overflow() {
        assert_eq!(checked_end(u64::MAX, u64::MAX, 1), Err(413))
    }
    #[test]
    fn oversized() {
        assert_eq!(checked_end(1, 0, usize::MAX), Err(413))
    }
}

mod wire {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(decode_chunk(""), Ok(vec![]))
    }
    #[test]
    fn one() {
        assert_eq!(decode_chunk("YQ=="), Ok(vec![97]))
    }
    #[test]
    fn two() {
        assert_eq!(decode_chunk("YWI="), Ok(vec![97, 98]))
    }
    #[test]
    fn three() {
        assert_eq!(decode_chunk("YWJj"), Ok(vec![97, 98, 99]))
    }
    #[test]
    fn four() {
        assert_eq!(decode_chunk("YWJjZA=="), Ok(vec![97, 98, 99, 100]))
    }
    #[test]
    fn nul() {
        assert_eq!(decode_chunk("AAAA"), Ok(vec![0, 0, 0]))
    }
    #[test]
    fn high() {
        assert_eq!(decode_chunk("//8="), Ok(vec![255, 255]))
    }
    #[test]
    fn plus() {
        assert_eq!(decode_chunk("+w=="), Ok(vec![251]))
    }
    #[test]
    fn utf8() {
        assert_eq!(decode_chunk("5pel"), Ok(vec![230, 151, 165]))
    }
    #[test]
    fn short() {
        assert_eq!(decode_chunk("YQ"), Err(400))
    }
    #[test]
    fn bad_padding() {
        assert_eq!(decode_chunk("Y==="), Err(400))
    }
    #[test]
    fn inner() {
        assert_eq!(decode_chunk("a=a="), Err(400))
    }
    #[test]
    fn excess() {
        assert_eq!(decode_chunk("AAAA===="), Err(400))
    }
    #[test]
    fn spaces() {
        assert_eq!(decode_chunk("a b="), Err(400))
    }
    #[test]
    fn newline() {
        assert_eq!(decode_chunk("abc\n"), Err(400))
    }
    #[test]
    fn url() {
        assert_eq!(decode_chunk("-_=="), Err(400))
    }
    #[test]
    fn dot() {
        assert_eq!(decode_chunk("...."), Err(400))
    }
    #[test]
    fn non_ascii() {
        assert_eq!(decode_chunk("あa"), Err(400))
    }
    #[test]
    fn all_pad() {
        assert_eq!(decode_chunk("===="), Err(400))
    }
    #[test]
    fn bare() {
        assert_eq!(decode_chunk("abc"), Err(400))
    }
    #[test]
    fn long() {
        assert_eq!(decode_chunk("YQ==YQ=="), Err(400))
    }
    #[test]
    fn over() {
        assert_eq!(
            decode_chunk(&"A".repeat(4 * CHUNK_MAX.div_ceil(3) + 4)),
            Err(413)
        )
    }
    #[test]
    fn decoded_over() {
        assert_eq!(
            decode_chunk(&"A".repeat(4 * CHUNK_MAX.div_ceil(3))),
            Err(413)
        )
    }
    #[test]
    fn at_limit() {
        let mut raw = "A".repeat(4 * CHUNK_MAX.div_ceil(3) - 1);
        raw.push('=');
        assert_eq!(decode_chunk(&raw).unwrap().len(), CHUNK_MAX)
    }
}

mod ids {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(upload_name(""), Err(404))
    }
    #[test]
    fn short() {
        assert_eq!(upload_name("aaaaaaaaaaaaaaaaaaaaaaa"), Err(404))
    }
    #[test]
    fn long() {
        assert_eq!(upload_name("aaaaaaaaaaaaaaaaaaaaaaaaa"), Err(404))
    }
    #[test]
    fn upper() {
        assert_eq!(upload_name("AAAAAAAAAAAAAAAAAAAAAAAA"), Err(404))
    }
    #[test]
    fn slash() {
        assert_eq!(upload_name("////////////////////////"), Err(404))
    }
    #[test]
    fn unicode() {
        assert_eq!(upload_name("ああああああああ"), Err(404))
    }
    #[test]
    fn space() {
        assert_eq!(upload_name("                        "), Err(404))
    }
    #[test]
    fn dots() {
        assert_eq!(upload_name("........................"), Err(404))
    }
    #[test]
    fn other() {
        assert_eq!(upload_name("gggggggggggggggggggggggg"), Err(404))
    }
    #[test]
    fn mixed() {
        assert_eq!(upload_name("fffffffffffffffffffffffA"), Err(404))
    }
    #[test]
    fn valid() {
        assert_eq!(
            upload_name("0123456789abcdef01234567").unwrap(),
            "transfer-upload-0123456789abcdef01234567.zip"
        )
    }
    #[test]
    fn relative() {
        assert!(matches!(Backups::new(Path::new("relative")), Err(400)))
    }
}

mod create {
    use super::*;
    #[test]
    fn empty() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.append("", 0, &[]).unwrap()["received"], 0)
    }
    #[test]
    fn offset() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.append("", 1, b"abc"), Err(400));
        assert_eq!(t.0.read_dir().unwrap().count(), 0)
    }
    #[test]
    fn missing() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.append(&"a".repeat(24), 0, b"d"), Err(404))
    }
    #[test]
    fn invalid() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.append("bad", 0, b""), Err(404))
    }
    #[test]
    fn large() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.append("", 0, &vec![1; CHUNK_MAX + 1]), Err(413))
    }
    #[test]
    fn unique() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_ne!(start(&store), start(&store))
    }
    #[test]
    fn empty_dir() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("backup.zip", 0, 1), Err(404))
    }
    #[test]
    fn folder() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        fs::create_dir(t.0.join("dir.zip")).unwrap();
        assert_eq!(store.read_chunk("dir.zip", 0, 1), Err(404))
    }
    #[test]
    fn prune() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let name = upload_name(&"f".repeat(24)).unwrap();
        put(&t, &name, b"old");
        let file = fs::File::options()
            .write(true)
            .open(t.0.join(&name))
            .unwrap();
        file.set_modified(std::time::UNIX_EPOCH).unwrap();
        drop(file);
        put(&t, "save.zip", b"safe");
        let current = start(&store);
        assert!(!t.0.join(name).exists());
        assert!(t.0.join(upload_name(&current).unwrap()).exists());
        assert!(t.0.join("save.zip").exists())
    }
    #[test]
    fn recent() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let a = start(&store);
        start(&store);
        assert!(t.0.join(upload_name(&a).unwrap()).exists())
    }
    #[test]
    fn other() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let a = start(&store);
        let other = Backups::new(&t.0.join("other")).unwrap();
        assert_eq!(other.append(&a, 3, b"d"), Err(404))
    }
    #[test]
    fn record() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("imports.json", 0, 1), Err(403))
    }
    #[test]
    fn lock() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("imports.lock", 0, 1), Err(403))
    }
    #[test]
    fn hidden() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk(".secret.zip", 0, 1), Err(403))
    }
    #[test]
    fn part() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("transfer-upload-a.zip", 0, 1), Err(403))
    }
    #[test]
    fn upper() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("TRANSFER-UPLOAD-A.zip", 0, 1), Err(403))
    }
    #[test]
    fn dotdot() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("../payload.zip", 0, 1), Err(403))
    }
    #[test]
    fn sub() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("sub/a.zip", 0, 1), Err(403))
    }
    #[test]
    fn absolute() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("/outside.zip", 0, 1), Err(403))
    }
    #[test]
    fn backslash() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("a\\b.zip", 0, 1), Err(403))
    }
    #[test]
    fn text() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("backup.txt", 0, 1), Err(403))
    }
    #[test]
    fn no_ext() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        assert_eq!(store.read_chunk("backup", 0, 1), Err(403))
    }
}

mod append {
    use super::*;
    #[test]
    fn new_bytes() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(
            store.append(&id, 3, b"de"),
            Ok(json!({"upload_id":id,"received":5}))
        );
        assert_eq!(fs::read(path).unwrap(), b"abcde")
    }
    #[test]
    fn partial() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(
            store.append(&id, 2, b"cde"),
            Ok(json!({"upload_id":id,"received":5}))
        );
        assert_eq!(fs::read(path).unwrap(), b"abcde")
    }
    #[test]
    fn no_change() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(
            store.append(&id, 3, b""),
            Ok(json!({"upload_id":id,"received":3}))
        );
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn duplicate() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(
            store.append(&id, 0, b"abc"),
            Ok(json!({"upload_id":id,"received":3}))
        );
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn prefix() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(
            store.append(&id, 0, b"a"),
            Ok(json!({"upload_id":id,"received":3}))
        );
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn middle() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(
            store.append(&id, 1, b"b"),
            Ok(json!({"upload_id":id,"received":3}))
        );
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn retransmit() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(
            store.append(&id, 0, b"abcdef"),
            Ok(json!({"upload_id":id,"received":6}))
        );
        assert_eq!(fs::read(path).unwrap(), b"abcdef")
    }
    #[test]
    fn suffix() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(
            store.append(&id, 1, b"bc"),
            Ok(json!({"upload_id":id,"received":3}))
        );
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn end_empty() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(
            store.append(&id, 0, b""),
            Ok(json!({"upload_id":id,"received":3}))
        );
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn different() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(store.append(&id, 0, b"x"), Err(409));
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn mid_mismatch() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(store.append(&id, 1, b"bde"), Err(409));
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn past() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(store.append(&id, 4, b""), Err(409));
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn out_of_order() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(store.append(&id, 7, b"x"), Err(409));
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn different_end() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert_eq!(store.append(&id, 2, b"D"), Err(409));
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn late() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        store.append(&id, 3, b"def").unwrap();
        assert_eq!(store.append(&id, 0, b"abc").unwrap()["received"], 6);
        assert_eq!(fs::read(path).unwrap(), b"abcdef")
    }
    #[test]
    fn private() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        assert!(path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600)
        }
    }
    #[test]
    fn hardlink() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        fs::hard_link(&path, t.0.join("other.zip")).unwrap();
        assert_eq!(store.append(&id, 3, b"x"), Err(403));
        assert_eq!(fs::read(path).unwrap(), b"abc")
    }
    #[test]
    fn parallel() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        let id = start(&store);
        let path = t.0.join(upload_name(&id).unwrap());
        let handles = (0..8)
            .map(|i| {
                let id = id.clone();
                let store = store.clone();
                std::thread::spawn(move || store.append(&id, 3, &[i]))
            })
            .collect::<Vec<_>>();
        let results = handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(fs::read(path).unwrap().len(), 4)
    }
}

mod read {
    use super::*;
    #[test]
    fn all() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let offset: u64 = 0;
        assert_eq!(
            store.read_chunk("s.zip", offset, 3),
            Ok(json!({"data":"YWJj","size":3,"offset":offset,"done":true}))
        )
    }
    #[test]
    fn one() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let offset: u64 = 0;
        assert_eq!(
            store.read_chunk("s.zip", offset, 1),
            Ok(json!({"data":"YQ==","size":3,"offset":offset,"done":false}))
        )
    }
    #[test]
    fn two() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let offset: u64 = 0;
        assert_eq!(
            store.read_chunk("s.zip", offset, 2),
            Ok(json!({"data":"YWI=","size":3,"offset":offset,"done":false}))
        )
    }
    #[test]
    fn second() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let offset: u64 = 1;
        assert_eq!(
            store.read_chunk("s.zip", offset, 1),
            Ok(json!({"data":"Yg==","size":3,"offset":offset,"done":false}))
        )
    }
    #[test]
    fn last() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let offset: u64 = 2;
        assert_eq!(
            store.read_chunk("s.zip", offset, 5),
            Ok(json!({"data":"Yw==","size":3,"offset":offset,"done":true}))
        )
    }
    #[test]
    fn tail() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let offset: u64 = 1;
        assert_eq!(
            store.read_chunk("s.zip", offset, 2),
            Ok(json!({"data":"YmM=","size":3,"offset":offset,"done":true}))
        )
    }
    #[test]
    fn end() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let offset: u64 = 3;
        assert_eq!(
            store.read_chunk("s.zip", offset, 3),
            Ok(json!({"data":"","size":3,"offset":offset,"done":true}))
        )
    }
    #[test]
    fn past() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let offset: u64 = 5;
        assert_eq!(
            store.read_chunk("s.zip", offset, 1),
            Ok(json!({"data":"","size":3,"offset":offset,"done":true}))
        )
    }
    #[test]
    fn huge() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let offset: u64 = u64::MAX;
        assert_eq!(
            store.read_chunk("s.zip", offset, 1),
            Ok(json!({"data":"","size":3,"offset":offset,"done":true}))
        )
    }
    #[test]
    fn max() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let offset: u64 = 0;
        assert_eq!(
            store.read_chunk("s.zip", offset, 8388608),
            Ok(json!({"data":"YWJj","size":3,"offset":offset,"done":true}))
        )
    }
    #[test]
    fn zero() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        assert_eq!(store.read_chunk("s.zip", 0, 0), Err(400))
    }
    #[test]
    fn over() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        assert_eq!(store.read_chunk("s.zip", 0, CHUNK_MAX + 1), Err(400))
    }
    #[test]
    fn absolute() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        assert!(store
            .read_chunk(t.0.join("s.zip").to_str().unwrap(), 0, 3)
            .is_ok())
    }
    #[test]
    fn keep() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        assert_eq!(store.discard("s.zip"), Err(403));
        assert!(t.0.join("s.zip").exists())
    }
    #[test]
    fn discard() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let name = "transfer-profiles-a.tar";
        put(&t, name, b"tar");
        assert_eq!(store.discard(name), Ok(json!({"ok":true})));
        assert_eq!(store.discard(name), Err(404))
    }
    #[test]
    fn wrong_ext() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        let name = "transfer-profiles-a.zip";
        put(&t, name, b"x");
        assert_eq!(store.discard(name), Err(403))
    }
    #[test]
    fn links() {
        let t = Temp::new();
        let store = Backups::new(&t.0).unwrap();
        put(&t, "s.zip", b"abc");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(t.0.join("s.zip"), t.0.join("link.zip")).unwrap();
            assert_eq!(store.read_chunk("link.zip", 0, 3), Err(404));
        }
        assert!(store.read_chunk("s.zip", 0, 1).is_ok())
    }
}
