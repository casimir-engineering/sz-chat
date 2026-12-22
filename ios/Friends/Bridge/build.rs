#[path = "../../../stack/apps/pdf/portable/friends/tauri/animal_set.rs"]
mod animal_set;

fn main() {
    animal_set::write(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../stack/apps/pdf/portable/friends/avatars/animals"),
    );
}
