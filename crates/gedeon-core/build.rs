// Recompile le cœur quand une migration est ajoutée ou modifiée : `sqlx::migrate!`
// les embarque à la compilation.
fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
