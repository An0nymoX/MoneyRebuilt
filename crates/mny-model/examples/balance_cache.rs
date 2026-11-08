//! Lists accounts whose cached balance in Money's account list
//! (`XACCT.amtBalance`, masked) disagrees with their transactions — what
//! makes Money warn "Votre liste des comptes présente un solde incorrect".
//!
//! `cargo run -p mny-model --example balance_cache -- file.mny`  (MNY_PASSWORD if needed)

fn main() {
    let path = std::env::args().nth(1).expect("path");
    let db = mny_jet::Database::open(&path, std::env::var("MNY_PASSWORD").ok().as_deref()).expect("open");
    let book = mny_model::Book::from_database(&db).expect("load");
    let problems = mny_model::mnysave::balance_cache_mismatches(&db, &book).expect("check");
    for p in &problems {
        println!("{p}");
    }
    println!("{} account balance caches disagree", problems.len());
}
