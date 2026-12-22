//! The animal set built into the library, as the Tauri plugin builds it into its own (`tauri/animal_set.rs`): the
//! phone code this crate compiles (`tauri/src/phone/animals.rs`) writes it beside Friends' files at run time.

#[path = "../../../tauri/animal_set.rs"]
mod animal_set;

fn main() {
    animal_set::write(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../avatars/animals"));
}
