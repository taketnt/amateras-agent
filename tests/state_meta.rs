use amateras_agent::persistence::{
    core::errors::PersistenceError as Error,
    housekeeping::state_meta::{MetaKey, MetaKeys, StateMetaRepository},
    sqlite::SQLiteStateMetaRepository,
};
use rusqlite::Connection;
fn setup() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE state_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);CREATE TABLE session_admissions(seq INTEGER PRIMARY KEY);").unwrap();
    db
}
fn key(s: &str) -> MetaKey<'_> {
    MetaKey::new(s).unwrap()
}
#[test]
fn snapshot_and_literal_prefix_preserve_order() {
    let mut db = setup();
    let mut repo = SQLiteStateMetaRepository::new(&mut db, false);
    for (k, v) in [
        ("A%_Å2", "x"),
        ("a%_Å1", "y"),
        ("a%_å1", "z"),
        ("a00Å1", "w"),
        ("A%_Å2", "new"),
    ] {
        repo.set(key(k), v).unwrap()
    }
    let keys = MetaKeys::new(&["a%_Å1", "A%_Å2", "missing", "a%_Å1"]).unwrap();
    assert_eq!(
        repo.get_many(&keys).unwrap(),
        [Some("y".into()), Some("new".into()), None, Some("y".into())]
    );
    let rows = repo.list_prefix(key("a%_Å")).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.value.as_str()).collect::<Vec<_>>(),
        ["new", "y"]
    );
}
#[test]
fn stale_and_read_only_writes_do_not_overwrite() {
    let mut db = setup();
    let k = key("k");
    let mut repo = SQLiteStateMetaRepository::new(&mut db, false);
    assert!(!repo.replace(k, "", "v").unwrap());
    repo.set(k, "v").unwrap();
    assert!(repo.replace(k, "v", "w").unwrap());
    assert!(!repo.replace(k, "v", "z").unwrap());
    let mut reader = SQLiteStateMetaRepository::new(&mut db, true);
    assert!(matches!(
        reader.set(k, "x"),
        Err(Error::PermanentStoreError(_))
    ));
    assert!(reader.replace(k, "w", "x").is_err());
    assert!(reader
        .set_at_admission_boundary(k, &|_| panic!(), None)
        .is_err());
    assert_eq!(reader.get(k).unwrap().as_deref(), Some("w"));
}
#[test]
fn boundary_uses_current_high_water_and_rolls_back_on_failure() {
    let mut db = setup();
    let k = key("mark");
    let encode = |n| format!("seq:{n}");
    let mut repo = SQLiteStateMetaRepository::new(&mut db, false);
    assert!(repo.set_at_admission_boundary(k, &encode, None).unwrap());
    db.execute("INSERT INTO session_admissions VALUES(42)", [])
        .unwrap();
    let mut repo = SQLiteStateMetaRepository::new(&mut db, false);
    assert!(!repo
        .set_at_admission_boundary(k, &encode, Some("bad"))
        .unwrap());
    assert!(repo
        .set_at_admission_boundary(k, &encode, Some("seq:0"))
        .unwrap());
    db.execute("DROP TABLE session_admissions", []).unwrap();
    let mut repo = SQLiteStateMetaRepository::new(&mut db, false);
    assert!(repo.set_at_admission_boundary(k, &encode, None).is_err());
    assert_eq!(repo.get(k).unwrap().as_deref(), Some("seq:42"));
    assert!(db.is_autocommit());
}
