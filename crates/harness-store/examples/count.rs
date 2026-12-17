//! `cargo run --example count -- FILE`: rows per table of an encrypted database, with the
//! key in Credential Manager. For checking a conversion by hand.
fn main() {
    let path = std::env::args().nth(1).expect("FILE");
    let db = harness_store::open_read_only(std::path::Path::new(&path)).unwrap();
    for table in ["sessions", "messages", "memories"] {
        let n: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap();
        println!("{table}: {n}");
    }
}
