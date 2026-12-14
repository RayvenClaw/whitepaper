// `sqlx::migrate!` only notices edited files; re-run when migrations are added or removed.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
