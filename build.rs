// Embeds the SQL files in `migrations/` as a sorted `(version, description, sql)` table.
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=migrations");
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("migrations");
    let mut found = vec![];
    for e in fs::read_dir(&dir).expect("migrations directory") {
        let path = e.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".sql") else {
            continue;
        };
        let (ver, desc) = stem
            .split_once('_')
            .expect("migration name: <version>_<description>.sql");
        found.push((
            ver.parse::<i64>().expect("numeric migration version"),
            desc.replace('_', " "),
            path,
        ));
    }
    found.sort();
    let mut out = String::from("pub const MIGRATIONS: &[(i64, &str, &str)] = &[\n");
    for (v, d, p) in &found {
        out += &format!(
            "    ({v}, {d:?}, include_str!({:?})),\n",
            p.display().to_string()
        );
    }
    out += "];\n";
    fs::write(
        PathBuf::from(env::var("OUT_DIR").unwrap()).join("migrations.rs"),
        out,
    )
    .unwrap();
}
