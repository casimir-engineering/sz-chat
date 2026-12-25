//! What a file or a message is on the page that lists a chat's photos, files, links and voice messages.

use super::previews::is_voice_file;
use super::segments::next_link;
use super::SnapshotBuilder;

const SEEN: [&str; 19] = [
    "3gp", "avi", "avif", "bmp", "gif", "heic", "heif", "jpeg", "jpg", "m4v", "mkv", "mov", "mp4",
    "mpeg", "mpg", "png", "tiff", "webm", "webp",
];

impl SnapshotBuilder {
    /// By a file's name: a voice message (`Some(true)`), a photo or video (`Some(false)`), or any other file.
    pub fn kind_of_file(&self, name: &str) -> Option<bool> {
        if is_voice_file(name) {
            return Some(true);
        }
        let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
        SEEN.contains(&ext.as_str()).then_some(false)
    }

    /// Whether the views show an address of the web as a link in `text`; one of an e-mail is none.
    pub fn has_web_link(&self, text: &str) -> bool {
        let mut from = 0;
        while let Some((_, end, url)) = next_link(text, from) {
            if url.starts_with("http") {
                return true;
            }
            from = end;
        }
        false
    }
}
